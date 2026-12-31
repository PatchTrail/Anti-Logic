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
        .map(|d| d.to_string())
        .unwrap_or_else(|_| "Audio Input".into())
}

/// Enumerate available audio input devices (deduplicated, safe fallback if none are present).
pub fn list_input_devices() -> Vec<String> {
    let host = audio_host();
    let Ok(devices) = host.input_devices() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for dev in devices {
        let name = device_label(&dev);
        if !name.is_empty() && !out.contains(&name) {
            out.push(name);
        }
    }
    out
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

#[inline]
fn push_sample_rt(
    tx: &mut Producer<f32>,
    peak_bits: &AtomicU32,
    dropped: &AtomicU64,
    gain: f32,
    sample: f32,
) -> f32 {
    let scaled = if sample.is_finite() {
        (sample * gain).clamp(-2.0, 2.0)
    } else {
        0.0
    };
    update_peak_atomic(peak_bits, scaled);
    if tx.push(scaled).is_err() {
        dropped.fetch_add(1, Ordering::Relaxed);
    }
    scaled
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
            host.input_devices()
                .ok()
                .and_then(|mut it| it.find(|d| device_label(d) == target))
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
        let channels = default_cfg.channels().clamp(1, 2);
        let cfg = StreamConfig {
            channels,
            sample_rate,
            buffer_size: cpal::BufferSize::Default,
        };

        let (mut tx, rx) = RingBuffer::<f32>::new(INPUT_RING_CAP);
        let peak_bits = Arc::new(AtomicU32::new(0.0f32.to_bits()));
        let dropped_samples = Arc::new(AtomicU64::new(0));
        let gain_bits = Arc::new(AtomicU32::new(initial_gain_linear.clamp(0.0, 8.0).to_bits()));

        let pb = peak_bits.clone();
        let dr = dropped_samples.clone();
        let gb = gain_bits.clone();
        let ch_usize = channels as usize;
        let stream = match default_cfg.sample_format() {
            SampleFormat::F32 => {
                let mring = monitor_ring.clone();
                device.build_input_stream(
                    cfg,
                    move |data: &[f32], _| {
                        let gain = f32::from_bits(gb.load(Ordering::Relaxed)).clamp(0.0, 8.0);
                        for (idx, &s) in data.iter().enumerate() {
                            let v = push_sample_rt(&mut tx, &pb, &dr, gain, s);
                            if idx % ch_usize == 0
                                && let Some(mr) = &mring
                                && mr.is_enabled()
                            {
                                mr.push(v);
                            }
                        }
                    },
                    |err| eprintln!("[daw-audio] input stream error: {err}"),
                    None,
                )
            }
            SampleFormat::I16 => {
                let mring = monitor_ring.clone();
                device.build_input_stream(
                    cfg,
                    move |data: &[i16], _| {
                        let gain = f32::from_bits(gb.load(Ordering::Relaxed)).clamp(0.0, 8.0);
                        for (idx, &s) in data.iter().enumerate() {
                            let v = push_sample_rt(&mut tx, &pb, &dr, gain, s as f32 / i16::MAX as f32);
                            if idx % ch_usize == 0
                                && let Some(mr) = &mring
                                && mr.is_enabled()
                            {
                                mr.push(v);
                            }
                        }
                    },
                    |err| eprintln!("[daw-audio] input stream error: {err}"),
                    None,
                )
            }
            SampleFormat::I32 => {
                let mring = monitor_ring;
                device.build_input_stream(
                    cfg,
                    move |data: &[i32], _| {
                        let gain = f32::from_bits(gb.load(Ordering::Relaxed)).clamp(0.0, 8.0);
                        for (idx, &s) in data.iter().enumerate() {
                            let v = push_sample_rt(&mut tx, &pb, &dr, gain, s as f32 / i32::MAX as f32);
                            if idx % ch_usize == 0
                                && let Some(mr) = &mring
                                && mr.is_enabled()
                            {
                                mr.push(v);
                            }
                        }
                    },
                    |err| eprintln!("[daw-audio] input stream error: {err}"),
                    None,
                )
            }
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
        let mut count = 0usize;
        while let Ok(sample) = self.rx.pop() {
            if let Some(buf) = dst.as_deref_mut() {
                buf.push(sample);
            }
            count += 1;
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
        let (mut tx, mut rx) = RingBuffer::<f32>::new(2);
        let peak = AtomicU32::new(0.0f32.to_bits());
        let dropped = AtomicU64::new(0);
        push_sample_rt(&mut tx, &peak, &dropped, 2.0, 0.25);
        push_sample_rt(&mut tx, &peak, &dropped, 2.0, -0.4);
        push_sample_rt(&mut tx, &peak, &dropped, 2.0, f32::NAN);
        assert!((f32::from_bits(peak.load(Ordering::Relaxed)) - 0.8).abs() < 1e-6);
        assert_eq!(dropped.load(Ordering::Relaxed), 1);
        assert!((rx.pop().unwrap() - 0.5).abs() < 1e-6);
        assert!((rx.pop().unwrap() + 0.8).abs() < 1e-6);
    }
}
