//! PipeWire/`cpal` audio stream wrapper and lock-free SPSC queues connecting UI and audio thread.

mod input;
pub use input::{AudioInputRecorder, interleaved_to_stereo, list_input_devices};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, SampleFormat, Stream, StreamConfig};
use daw_core::{DeviceId, ParamId, TrackId};
use daw_engine::{
    ArrangementSnapshot, AudioEngine, EngineCommand, LiveMidiMsg, LiveProcessorPayload,
    MonitorRing, RetiredItem, TelemetryMsg, TrackMeters, TransportCmd,
};
use rtrb::{Consumer, Producer, RingBuffer};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};
use std::time::Instant;

const CMD_QUEUE_CAP: usize = 4096;
const TELEMETRY_QUEUE_CAP: usize = 128;
/// Larger than the command queue plus every device slot, so the audio thread never has to free memory.
const RETIRED_QUEUE_CAP: usize = CMD_QUEUE_CAP + 512;

#[derive(Debug, Clone)]
pub struct AudioBackendInfo {
    pub host_name: String,
    pub device_name: String,
    pub sample_rate: u32,
    pub channels: u16,
    pub requested_buffer: u32,
    pub rt_policy: String,
    pub rt_priority: i32,
    pub nice: i32,
}

pub struct AudioHost {
    _stream: Stream,
    pub sample_rate: u32,
    pub channels: u16,
    pub requested_buffer: u32,
    pub host_name: String,
    pub device_name: String,
    cmd_tx: Producer<EngineCommand>,
    telemetry_rx: Consumer<TelemetryMsg>,
    retired_rx: Consumer<RetiredItem>,
    pub all_notes_off_flag: Arc<AtomicBool>,
    sched_policy: Arc<AtomicI32>,
    sched_prio: Arc<AtomicI32>,
    sched_nice: Arc<AtomicI32>,
    xrun_count: Arc<AtomicU64>,
    non_rt_warnings: Arc<AtomicU64>,
    monitor_ring: Arc<MonitorRing>,
    midi_inbox: Arc<daw_engine::MidiInbox>,
    track_meters: Arc<TrackMeters>,
}

#[cfg(unix)]
fn policy_name(policy: i32) -> &'static str {
    match policy {
        libc::SCHED_OTHER => "SCHED_OTHER",
        libc::SCHED_FIFO => "SCHED_FIFO",
        libc::SCHED_RR => "SCHED_RR",
        libc::SCHED_BATCH => "SCHED_BATCH",
        libc::SCHED_IDLE => "SCHED_IDLE",
        _ => "UNKNOWN",
    }
}

#[cfg(not(unix))]
fn policy_name(_policy: i32) -> &'static str {
    "OS-Default"
}

/// Best-effort direct POSIX `SCHED_FIFO` elevation if DBus/rtkit wasn't available
/// (for users in `@audio` / `@realtime` with `rtprio` limits).
#[cfg(unix)]
fn try_elevate_thread_sched_fifo(priority: i32) {
    unsafe {
        let policy = libc::sched_getscheduler(0);
        if policy == libc::SCHED_FIFO || policy == libc::SCHED_RR {
            return;
        }
        let param = libc::sched_param {
            sched_priority: priority,
        };
        let _ = libc::pthread_setschedparam(libc::pthread_self(), libc::SCHED_FIFO, &param);
    }
}

#[cfg(not(unix))]
fn try_elevate_thread_sched_fifo(_priority: i32) {}

/// Helpers must run as urgently as the audio thread, which may have to wait for them.
/// Where the system does not allow that, songs play on one core, as they always did.
fn become_audio_helper() -> bool {
    #[cfg(unix)]
    {
        try_elevate_thread_sched_fifo(65);
        // SAFETY: only reads the policy of this thread.
        let policy = unsafe { libc::sched_getscheduler(0) };
        policy == libc::SCHED_FIFO || policy == libc::SCHED_RR
    }
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetCurrentThread() -> *mut std::ffi::c_void;
            fn SetThreadPriority(thread: *mut std::ffi::c_void, priority: i32) -> i32;
        }
        const TIME_CRITICAL: i32 = 15;
        // SAFETY: changes the priority of this thread only.
        unsafe { SetThreadPriority(GetCurrentThread(), TIME_CRITICAL) != 0 }
    }
    #[cfg(not(any(unix, windows)))]
    false
}

/// Two cores stay free for the audio thread and the window.
fn helper_count() -> usize {
    std::thread::available_parallelism().map_or(0, |n| n.get().saturating_sub(2)).min(3)
}

impl AudioHost {
    /// Open the default output at `preferred_sample_rate`, or at the device's own rate when it
    /// refuses that one. Check `info().sample_rate` for the rate actually in use.
    pub fn start(
        preferred_sample_rate: u32,
        buffer_frames: u32,
        initial_snapshot: Arc<ArrangementSnapshot>,
    ) -> Result<Self, String> {
        Self::start_at(preferred_sample_rate, buffer_frames, initial_snapshot.clone()).or_else(|err| {
            match Self::default_output_rate() {
                Some(rate) if rate != preferred_sample_rate => {
                    Self::start_at(rate, buffer_frames, initial_snapshot).map_err(|_| err)
                }
                _ => Err(err),
            }
        })
    }

    fn default_output_rate() -> Option<u32> {
        #[cfg(target_os = "linux")]
        let host = cpal::host_from_id(cpal::HostId::PipeWire).unwrap_or_else(|_| cpal::default_host());
        #[cfg(not(target_os = "linux"))]
        let host = cpal::default_host();
        Some(host.default_output_device()?.default_output_config().ok()?.sample_rate())
    }

    fn start_at(
        preferred_sample_rate: u32,
        buffer_frames: u32,
        initial_snapshot: Arc<ArrangementSnapshot>,
    ) -> Result<Self, String> {
        #[cfg(target_os = "linux")]
        let host = cpal::host_from_id(cpal::HostId::PipeWire).unwrap_or_else(|_| cpal::default_host());
        #[cfg(not(target_os = "linux"))]
        let host = cpal::default_host();
        let host_name = format!("{:?}", host.id());
        let device = host
            .default_output_device()
            .ok_or_else(|| "No default audio output device found".to_string())?;
        let device_name = device
            .description()
            .map(|d| d.to_string())
            .unwrap_or_else(|_| "Default Output".into());
        let default_cfg = device
            .default_output_config()
            .map_err(|e| format!("Failed to query default output config: {e}"))?;

        let sample_rate = preferred_sample_rate.max(8_000);
        let channels = default_cfg.channels().min(2).max(1);
        let cfg = StreamConfig {
            channels,
            sample_rate,
            buffer_size: BufferSize::Fixed(buffer_frames),
        };

        let (cmd_tx, cmd_rx) = RingBuffer::new(CMD_QUEUE_CAP);
        let (telemetry_tx, telemetry_rx) = RingBuffer::new(TELEMETRY_QUEUE_CAP);
        let (retired_tx, retired_rx) = RingBuffer::new(RETIRED_QUEUE_CAP);
        let all_notes_off_flag = Arc::new(AtomicBool::new(false));
        let sched_policy = Arc::new(AtomicI32::new(-1));
        let sched_prio = Arc::new(AtomicI32::new(0));
        let sched_nice = Arc::new(AtomicI32::new(0));
        let xrun_count = Arc::new(AtomicU64::new(0));
        let non_rt_warnings = Arc::new(AtomicU64::new(0));

        let mut engine = AudioEngine::new(
            sample_rate,
            all_notes_off_flag.clone(),
            Some(cmd_rx),
            Some(telemetry_tx),
            Some(retired_tx),
        );
        let monitor_ring = Arc::new(MonitorRing::new());
        monitor_ring.set_sample_rate(sample_rate);
        engine.set_monitor_ring(monitor_ring.clone());
        let midi_inbox = Arc::new(daw_engine::MidiInbox::default());
        engine.set_midi_inbox(midi_inbox.clone());
        engine.set_team(daw_engine::Team::new(helper_count(), false, become_audio_helper));
        let track_meters = engine.track_meters();
        engine.set_snapshot_direct(initial_snapshot);

        let sp = sched_policy.clone();
        let spr = sched_prio.clone();
        let sn = sched_nice.clone();
        let xruns = xrun_count.clone();
        let xruns_err = xrun_count.clone();
        let warn_cnt = non_rt_warnings.clone();
        let sched_done = AtomicBool::new(false);

        let stream = match default_cfg.sample_format() {
            SampleFormat::F32 => device.build_output_stream(
                cfg,
                move |data: &mut [f32], _| {
                    if !sched_done.swap(true, Ordering::Relaxed) {
                        try_elevate_thread_sched_fifo(65);
                        #[cfg(unix)]
                        unsafe {
                            let pol = libc::sched_getscheduler(0);
                            let mut param = std::mem::zeroed::<libc::sched_param>();
                            let _ = libc::sched_getparam(0, &mut param);
                            let nice = libc::getpriority(libc::PRIO_PROCESS, 0);
                            sp.store(pol, Ordering::Relaxed);
                            spr.store(param.sched_priority, Ordering::Relaxed);
                            sn.store(nice, Ordering::Relaxed);
                        }
                        #[cfg(not(unix))]
                        {
                            sp.store(0, Ordering::Relaxed);
                            spr.store(0, Ordering::Relaxed);
                            sn.store(0, Ordering::Relaxed);
                        }
                    }
                    let t0 = Instant::now();
                    let frames = (data.len() / channels as usize).max(1);
                    let budget_us = (frames as f64 * 1_000_000.0 / sample_rate as f64).max(1.0);
                    engine.last_xruns = xruns.load(Ordering::Relaxed);
                    engine.process_interleaved(data, channels as usize);
                    let elapsed_us = t0.elapsed().as_secs_f64() * 1_000_000.0;
                    engine.last_cpu_load = (elapsed_us / budget_us) as f32;
                    if elapsed_us > budget_us {
                        xruns.fetch_add(1, Ordering::Relaxed);
                    }
                },
                move |err| {
                    let msg = err.to_string();
                    // Phase 0 finding: cpal reports non-fatal rtkit/DBus promotion failures here.
                    if msg.contains("real-time priority") || msg.contains("AudioThreadPriorityError") {
                        warn_cnt.fetch_add(1, Ordering::Relaxed);
                    } else {
                        xruns_err.fetch_add(1, Ordering::Relaxed);
                        eprintln!("[daw-audio] stream error: {msg}");
                    }
                },
                None,
            ),
            other => return Err(format!("Unsupported output sample format: {other:?}")),
        }
        .map_err(|e| format!("Failed to build output stream: {e}"))?;

        stream
            .play()
            .map_err(|e| format!("Failed to start output stream: {e}"))?;

        Ok(Self {
            _stream: stream,
            sample_rate,
            channels,
            requested_buffer: buffer_frames,
            host_name,
            device_name,
            cmd_tx,
            telemetry_rx,
            retired_rx,
            all_notes_off_flag,
            sched_policy,
            sched_prio,
            sched_nice,
            xrun_count,
            non_rt_warnings,
            monitor_ring,
            midi_inbox,
            track_meters,
        })
    }

    /// Loudest sample of a track since the last call.
    pub fn take_track_peak(&self, track: daw_core::TrackId) -> f32 {
        self.track_meters.take(track)
    }

    /// Where MIDI devices put their notes.
    pub fn midi_inbox(&self) -> &Arc<daw_engine::MidiInbox> {
        &self.midi_inbox
    }

    /// Reusable lock-free monitor ring shared with `AudioInputRecorder`.
    pub fn monitor_ring(&self) -> Arc<MonitorRing> {
        self.monitor_ring.clone()
    }

    pub fn info(&self) -> AudioBackendInfo {
        let pol = self.sched_policy.load(Ordering::Relaxed);
        AudioBackendInfo {
            host_name: self.host_name.clone(),
            device_name: self.device_name.clone(),
            sample_rate: self.sample_rate,
            channels: self.channels,
            requested_buffer: self.requested_buffer,
            rt_policy: if pol < 0 {
                "pending".into()
            } else {
                policy_name(pol).into()
            },
            rt_priority: self.sched_prio.load(Ordering::Relaxed),
            nice: self.sched_nice.load(Ordering::Relaxed),
        }
    }

    pub fn non_rt_warnings(&self) -> u64 {
        self.non_rt_warnings.load(Ordering::Relaxed)
    }

    pub fn xruns(&self) -> u64 {
        self.xrun_count.load(Ordering::Relaxed)
    }

    pub fn send_snapshot(&mut self, snap: Arc<ArrangementSnapshot>) -> bool {
        self.cmd_tx.push(EngineCommand::SetSnapshot(snap)).is_ok()
    }

    pub fn install_processor(&mut self, device: DeviceId, payload: LiveProcessorPayload) -> bool {
        self.cmd_tx
            .push(EngineCommand::InstallProcessor { device, payload })
            .is_ok()
    }

    pub fn send_transport(&mut self, cmd: TransportCmd) -> bool {
        self.cmd_tx.push(EngineCommand::Transport(cmd)).is_ok()
    }

    pub fn send_param(&mut self, target: ParamId, value: f32) -> bool {
        self.cmd_tx.push(EngineCommand::SetParam { target, value }).is_ok()
    }

    pub fn send_live_midi(&mut self, track: TrackId, msg: LiveMidiMsg) -> bool {
        if self.cmd_tx.push(EngineCommand::LiveMidi { track, msg }).is_err() {
            // Blueprint safety guarantee: a full queue must NEVER cause a stuck note.
            if matches!(msg, LiveMidiMsg::NoteOff { .. }) {
                self.all_notes_off_flag.store(true, Ordering::Release);
            }
            return false;
        }
        true
    }

    pub fn all_notes_off(&mut self) {
        if self.cmd_tx.push(EngineCommand::AllNotesOff).is_err() {
            self.all_notes_off_flag.store(true, Ordering::Release);
        }
    }

    /// Drain all pending telemetry messages and return the newest one (meters are drop-safe).
    pub fn poll_telemetry(&mut self) -> Option<TelemetryMsg> {
        let mut latest = None;
        while let Ok(msg) = self.telemetry_rx.pop() {
            latest = Some(msg);
        }
        latest
    }

    /// Safely drop retired snapshots/SoundFonts/processors on the main thread (never on RT!).
    pub fn reclaim_retired(&mut self) -> usize {
        let mut count = 0;
        while let Ok(item) = self.retired_rx.pop() {
            drop(item);
            count += 1;
        }
        count
    }
}
