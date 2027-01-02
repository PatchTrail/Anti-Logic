//! Lock-free live microphone / audio-input capture using `cpal` + SPSC `rtrb` ring buffers.
//! Supports PipeWire (Linux) and default OS host (Windows/other) with `F32`, `I16`, and `I32`
//! sample formats, live input gain trim, optional headphone-safe `MonitorRing` forwarding,
//! and zero heap allocation inside the audio capture callback.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Device, SampleFormat, Stream, StreamConfig};
use daw_engine::MonitorRing;
use rtrb::{Consumer, Producer, RingBuffer};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

/// ~5.4 seconds at 48 kHz stereo (or ~10.9 seconds mono), drained every UI frame tick.
const INPUT_RING_CAP: usize = 524_288;

fn audio_host() -> cpal::Host {
    #[cfg(target_os = "linux")]
    {
        cpal::host_from_id(cpal::HostId::PipeWire).unwrap_or_else(|_| cpal::default_host())
    }
    #[cfg(not(target_os = "linux"))]
    {
        cpal::default_host()
    }
}

fn device_label(device: &Device) -> String {
    device
        .description()
        .map(|d| d.name().to_string())
        .unwrap_or_else(|_| "Audio Input".into())
}

fn device_node_id(device: &Device) -> String {
    device
        .id()
        .map(|id| id.to_string())
        .unwrap_or_default()
}

/// Detect output-sink monitor loopbacks (e.g. PipeWire `Audio/Sink` exposed as `Duplex`
/// with `STREAM_CAPTURE_SINK=true`) so users never accidentally record desktop playback.
fn is_sink_monitor_hint(name: &str, node_id: &str, is_duplex: bool) -> bool {
    let low_name = name.trim().to_ascii_lowercase();
    let low_id = node_id.to_ascii_lowercase();
    if low_name == "default_input"
        || low_id.contains("input_default")
        || low_id.contains(".monitor")
        || low_id.contains("alsa_output.")
        || low_id.contains("easyeffects_sink")
        || low_name.ends_with(" sink")
        || low_name.contains("monitor of ")
    {
        return true;
    }
    #[cfg(target_os = "linux")]
    {
        // In cpal's PipeWire backend, `Audio/Sink` nodes are mapped to `DeviceDirection::Duplex`
        // while real capture microphones (`Audio/Source`) are `DeviceDirection::Input`.
        if is_duplex {
            return true;
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = is_duplex;
    false
}

fn is_sink_monitor_device(device: &Device) -> bool {
    let Ok(desc) = device.description() else {
        return false;
    };
    let is_duplex = desc.direction() != cpal::DeviceDirection::Input;
    is_sink_monitor_hint(desc.name(), &device_node_id(device), is_duplex)
}

fn format_input_entries(devices: impl IntoIterator<Item = (String, String)>) -> Vec<String> {
    let items: Vec<(String, String)> = devices.into_iter().collect();
    let mut name_counts = std::collections::HashMap::<String, usize>::new();
    for (name, _) in &items {
        *name_counts.entry(name.clone()).or_insert(0) += 1;
    }
    let mut out = Vec::new();
    for (name, node_id) in items {
        if name.is_empty() {
            continue;
        }
        let label = if name_counts.get(&name).copied().unwrap_or(0) > 1 && !node_id.is_empty() {
            let short = node_id.split(':').next_back().unwrap_or(&node_id);
            format!("{name} [{short}]")
        } else {
            name
        };
        if !out.contains(&label) {
            out.push(label);
        }
    }
    out
}

/// Enumerate available real audio input devices (excluding output sink monitors and duplicates).
pub fn list_input_devices() -> Vec<String> {
    let host = audio_host();
    let Ok(devices) = host.input_devices() else {
        return Vec::new();
    };
    let filtered: Vec<(String, String)> = devices
        .filter(|dev| !is_sink_monitor_device(dev))
        .map(|dev| (device_label(&dev), device_node_id(&dev)))
        .collect();
    format_input_entries(filtered)
}

/// Convert interleaved PCM (`channels >= 1`) into planar stereo `(left, right)`.
/// Mono signals are duplicated equally to both channels; extra channels beyond 2 are ignored.
pub fn interleaved_to_stereo(interleaved: &[f32], channels: u16) -> (Vec<f32>, Vec<f32>) {
    let ch = channels.max(1) as usize;
    let frames = interleaved.len() / ch;
    let mut left = Vec::with_capacity(frames);
    let mut right = Vec::with_capacity(frames);
    if ch == 1 {
        left.extend_from_slice(&interleaved[..frames]);
        right.extend_from_slice(&interleaved[..frames]);
    } else {
        for frame in interleaved.chunks_exact(ch) {
            left.push(frame[0]);
            right.push(frame[1]);
        }
    }
    (left, right)
}

#[inline]
fn update_peak_atomic(peak_bits: &AtomicU32, sample: f32) {
    let abs = sample.abs();
    let mut cur = peak_bits.load(Ordering::Relaxed);
    while abs > f32::from_bits(cur) {
        match peak_bits.compare_exchange_weak(
            cur,
            abs.to_bits(),
            Ordering::Relaxed,
            Ordering::Relaxed,
        ) {
            Ok(_) => break,
            Err(actual) => cur = actual,
        }
    }
}

/// State owned by the input callback: gain, metering, capture ring and live monitor feed.
struct CaptureRt {
    tx: Producer<f32>,
    peak_bits: Arc<AtomicU32>,
    dropped: Arc<AtomicU64>,
    gain_bits: Arc<AtomicU32>,
    monitor: Option<Arc<MonitorRing>>,
    channels: usize,
    sample_rate: u32,
    /// Linear resampler to the output rate: last input sample and position of the next output.
    mon_last: f32,
    mon_pos: f64,
}

impl CaptureRt {
    fn process<T: Copy>(&mut self, data: &[T], to_f32: impl Fn(T) -> f32) {
        let gain = f32::from_bits(self.gain_bits.load(Ordering::Relaxed)).clamp(0.0, 8.0);
        for frame in data.chunks(self.channels) {
            let frame = &frame[..frame.len().min(2)];
            // Whole frames only: storing half a frame would swap left and right for the rest of the take.
            let room = self.tx.slots() >= frame.len();
            for (ch, &raw) in frame.iter().enumerate() {
                let sample = to_f32(raw);
                let v = if sample.is_finite() { (sample * gain).clamp(-2.0, 2.0) } else { 0.0 };
                update_peak_atomic(&self.peak_bits, v);
                if !room || self.tx.push(v).is_err() {
                    self.dropped.fetch_add(1, Ordering::Relaxed);
                }
                if ch == 0 {
                    self.monitor_sample(v);
                }
            }
        }
    }

    #[inline]
    fn monitor_sample(&mut self, v: f32) {
        let Some(ring) = self.monitor.as_ref().filter(|m| m.is_enabled()) else {
            return;
        };
        let out_rate = ring.sample_rate();
        if out_rate == 0 || out_rate == self.sample_rate {
            ring.push(v);
            return;
        }
        let step = self.sample_rate as f64 / out_rate as f64;
        while self.mon_pos < 1.0 {
            ring.push(self.mon_last + (v - self.mon_last) * self.mon_pos as f32);
            self.mon_pos += step;
        }
        self.mon_pos -= 1.0;
        self.mon_last = v;
    }
}

/// Live audio-input capture stream backed by lock-free SPSC ring buffers.
pub struct AudioInputRecorder {
    stream: Stream,
    rx: Consumer<f32>,
    peak_bits: Arc<AtomicU32>,
    dropped_samples: Arc<AtomicU64>,
    gain_bits: Arc<AtomicU32>,
    sample_rate: u32,
    channels: u16,
    device_name: String,
}

impl AudioInputRecorder {
    /// Start capturing from `preferred_device` (or the system default input if `None`).
    /// Optionally forwards mono frames into `monitor_ring` for headphone-safe live monitoring.
    pub fn start(
        preferred_device: Option<&str>,
        initial_gain_linear: f32,
        monitor_ring: Option<Arc<MonitorRing>>,
    ) -> Result<Self, String> {
        let host = audio_host();
        let device = if let Some(target) = preferred_device.filter(|s| !s.is_empty() && *s != "System Default") {
            let candidates: Vec<Device> = host
                .input_devices()
                .map(|it| it.filter(|d| !is_sink_monitor_device(d)).collect())
                .unwrap_or_default();
            // Build display labels matching `list_input_devices` so disambiguated names resolve exactly.
            let mut name_counts = std::collections::HashMap::<String, usize>::new();
            for d in &candidates {
                *name_counts.entry(device_label(d)).or_insert(0) += 1;
            }
            candidates
                .into_iter()
                .find(|d| {
                    let name = device_label(d);
                    let node_id = device_node_id(d);
                    let short = node_id.split(':').next_back().unwrap_or(&node_id);
                    let full_label = if name_counts.get(&name).copied().unwrap_or(0) > 1 && !node_id.is_empty() {
                        format!("{name} [{short}]")
                    } else {
                        name.clone()
                    };
                    full_label == target || name == target || node_id == target || short == target
                })
                // Gracefully fall back to the OS default mic if a stale monitor name (e.g. "Easy Effects Sink") was saved.
                .or_else(|| host.default_input_device())
        } else {
            host.default_input_device()
        }
        .ok_or_else(|| "No audio input device (microphone) found".to_string())?;

        let device_name = device_label(&device);
        let default_cfg = device
            .default_input_config()
            .map_err(|e| format!("Failed to query input config for '{device_name}': {e}"))?;

        let sample_rate = default_cfg.sample_rate().max(8_000);
        // Windows only opens a device with all of its channels. The first two are recorded.
        let device_channels = if cfg!(windows) { default_cfg.channels().max(1) } else { default_cfg.channels().clamp(1, 2) };
        let channels = device_channels.min(2);
        let cfg = StreamConfig {
            channels: device_channels,
            sample_rate,
            buffer_size: cpal::BufferSize::Default,
        };

        let (tx, rx) = RingBuffer::<f32>::new(INPUT_RING_CAP);
        let peak_bits = Arc::new(AtomicU32::new(0.0f32.to_bits()));
        let dropped_samples = Arc::new(AtomicU64::new(0));
        let gain_bits = Arc::new(AtomicU32::new(initial_gain_linear.clamp(0.0, 8.0).to_bits()));

        let mut rt = CaptureRt {
            tx,
            peak_bits: peak_bits.clone(),
            dropped: dropped_samples.clone(),
            gain_bits: gain_bits.clone(),
            monitor: monitor_ring,
            channels: device_channels as usize,
            sample_rate,
            mon_last: 0.0,
            mon_pos: 0.0,
        };
        let on_err = |err| eprintln!("[daw-audio] input stream error: {err}");
        let stream = match default_cfg.sample_format() {
            SampleFormat::F32 => {
                device.build_input_stream(cfg, move |data: &[f32], _| rt.process(data, |s| s), on_err, None)
            }
            SampleFormat::I16 => device.build_input_stream(
                cfg,
                move |data: &[i16], _| rt.process(data, |s| s as f32 / i16::MAX as f32),
                on_err,
                None,
            ),
            SampleFormat::I32 => device.build_input_stream(
                cfg,
                move |data: &[i32], _| rt.process(data, |s| s as f32 / i32::MAX as f32),
                on_err,
                None,
            ),
            other => {
                return Err(format!(
                    "Unsupported input sample format {other:?} on '{device_name}'"
                ));
            }
        }
        .map_err(|e| format!("Failed to build input stream on '{device_name}': {e}"))?;

        stream
            .play()
            .map_err(|e| format!("Failed to start input stream on '{device_name}': {e}"))?;

        Ok(Self {
            stream,
            rx,
            peak_bits,
            dropped_samples,
            gain_bits,
            sample_rate,
            channels,
            device_name,
        })
    }

    /// Update live input gain multiplier (linear, e.g. `db_to_linear(gain_db)`).
    pub fn set_gain_linear(&self, gain: f32) {
        self.gain_bits
            .store(gain.clamp(0.0, 8.0).to_bits(), Ordering::Relaxed);
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn channels(&self) -> u16 {
        self.channels
    }

    pub fn device_name(&self) -> &str {
        &self.device_name
    }

    pub fn dropped_samples(&self) -> u64 {
        self.dropped_samples.load(Ordering::Relaxed)
    }

    /// Read and clear the peak magnitude captured since the last UI poll.
    pub fn take_peak(&self) -> f32 {
        f32::from_bits(self.peak_bits.swap(0.0f32.to_bits(), Ordering::Relaxed))
    }

    /// Drain all currently buffered interleaved samples into `dst` (or discard when `dst` is `None`).
    pub fn drain_into(&mut self, mut dst: Option<&mut Vec<f32>>) -> usize {
        // Leave a frame the callback is still writing for the next call.
        let ready = self.rx.slots();
        let count = ready - ready % (self.channels.max(1) as usize);
        for _ in 0..count {
            let Ok(sample) = self.rx.pop() else { break };
            if let Some(buf) = dst.as_deref_mut() {
                buf.push(sample);
            }
        }
        count
    }

    /// Stop the stream cleanly, drain any remaining buffered frames, and return the captured metadata.
    #[allow(dead_code)]
    pub fn stop(self, dst: &mut Vec<f32>) -> (u32, u16, u64) {
        let Self {
            stream,
            mut rx,
            dropped_samples,
            sample_rate,
            channels,
            ..
        } = self;
        let _ = stream.pause();
        drop(stream);
        while let Ok(sample) = rx.pop() {
            dst.push(sample);
        }
        (
            sample_rate,
            channels,
            dropped_samples.load(Ordering::Relaxed),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn capture(ring_cap: usize, sample_rate: u32, monitor: Option<Arc<MonitorRing>>) -> (CaptureRt, Consumer<f32>) {
        let (tx, rx) = RingBuffer::new(ring_cap);
        let rt = CaptureRt {
            tx,
            peak_bits: Arc::new(AtomicU32::new(0)),
            dropped: Arc::new(AtomicU64::new(0)),
            gain_bits: Arc::new(AtomicU32::new(1.0f32.to_bits())),
            monitor,
            channels: 2,
            sample_rate,
            mon_last: 0.0,
            mon_pos: 0.0,
        };
        (rt, rx)
    }

    #[test]
    fn full_capture_ring_drops_whole_frames() {
        let (mut rt, mut rx) = capture(5, 48_000, None); // room for 2.5 stereo frames
        rt.process(&[0.1f32, -0.1, 0.2, -0.2, 0.3, -0.3], |s| s);
        assert_eq!(rt.dropped.load(Ordering::Relaxed), 2);
        for _ in 0..4 {
            rx.pop().unwrap();
        }
        rt.process(&[0.4f32, -0.4], |s| s);
        assert!(rx.pop().unwrap() > 0.0 && rx.pop().unwrap() < 0.0, "left/right must stay aligned");
    }

    #[test]
    fn monitor_feed_is_resampled_to_output_rate() {
        for (rate, expected) in [(48_000u32, 480usize), (16_000, 1440), (96_000, 240)] {
            let ring = Arc::new(MonitorRing::new());
            ring.set_sample_rate(48_000);
            ring.set_enabled(true);
            let (mut rt, _rx) = capture(4096, rate, Some(ring.clone()));
            rt.process(&[0.5f32; 960], |s| s); // 480 stereo frames
            assert!(ring.len().abs_diff(expected) <= 3, "{rate} Hz: got {}", ring.len());
        }
    }

    #[test]
    fn interleaved_to_stereo_handles_mono_stereo_and_partial_frame() {
        let (ml, mr) = interleaved_to_stereo(&[0.25, -0.5, 0.75], 1);
        assert_eq!(ml, vec![0.25, -0.5, 0.75]);
        assert_eq!(mr, ml);

        let (sl, sr) = interleaved_to_stereo(&[0.1, -0.1, 0.2, -0.2, 0.99], 2);
        assert_eq!(sl, vec![0.1, 0.2]);
        assert_eq!(sr, vec![-0.1, -0.2]);

        let (ql, qr) = interleaved_to_stereo(&[0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8], 4);
        assert_eq!(ql, vec![0.1, 0.5]);
        assert_eq!(qr, vec![0.2, 0.6]);
    }

    #[test]
    fn push_sample_rt_scales_gain_tracks_peak_and_drops_without_alloc() {
        let (tx, mut rx) = RingBuffer::<f32>::new(2);
        let peak = Arc::new(AtomicU32::new(0.0f32.to_bits()));
        let dropped = Arc::new(AtomicU64::new(0));
        let mut rt = CaptureRt {
            tx,
            peak_bits: peak.clone(),
            dropped: dropped.clone(),
            gain_bits: Arc::new(AtomicU32::new(2.0f32.to_bits())),
            monitor: None,
            channels: 1,
            sample_rate: 48_000,
            mon_last: 0.0,
            mon_pos: 0.0,
        };
        rt.process(&[0.25f32, -0.4, f32::NAN], |s| s);
        assert!((f32::from_bits(peak.load(Ordering::Relaxed)) - 0.8).abs() < 1e-6);
        assert_eq!(dropped.load(Ordering::Relaxed), 1);
        assert!((rx.pop().unwrap() - 0.5).abs() < 1e-6);
        assert!((rx.pop().unwrap() + 0.8).abs() < 1e-6);
    }

    #[test]
    fn filters_pipewire_sink_monitors_and_disambiguates_duplicates() {
        assert!(is_sink_monitor_hint("Easy Effects Sink", "pipewire:easyeffects_sink", true));
        assert!(is_sink_monitor_hint("Bloody GR285 Analog Stereo", "pipewire:alsa_output.usb-GTAI_Bloody_GR285-00.analog-stereo", true));
        assert!(is_sink_monitor_hint("Monitor of Built-in Audio", "alsa_output.pci.monitor", false));
        assert!(is_sink_monitor_hint("default_input", "pipewire:input_default", false));
        assert!(!is_sink_monitor_hint("Bloody GR285 Analog Stereo", "pipewire:alsa_input.usb-GTAI_Bloody_GR285-00.analog-stereo", false));
        assert!(!is_sink_monitor_hint("Easy Effects Source", "pipewire:easyeffects_source", false));

        let labels = format_input_entries(vec![
            ("USB Mic".into(), "pipewire:usb_mic_1".into()),
            ("USB Mic".into(), "pipewire:usb_mic_2".into()),
            ("Built-in Mic".into(), "pipewire:internal_mic".into()),
        ]);
        assert_eq!(labels, vec!["USB Mic [usb_mic_1]", "USB Mic [usb_mic_2]", "Built-in Mic"]);
    }
}
