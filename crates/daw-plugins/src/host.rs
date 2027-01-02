//! CLAP plugin host wrapper built on `clack-host 0.2.0` and `clack-extensions 0.2.0`.
//!
//! Includes:
//! - Main-thread instance owner with `state`, `params`, `latency`, `gui`, `timer`, `posix_fd`
//! - X11/XWayland editor host windows (`conn.sync()` before `set_parent()` per Phase 0)
//! - Throttled `POLLOUT` reactor polling (prevents busy-spin on plugins like Dexed per Phase 0)
//! - Real-time-safe `ExternalAudioProcessor` implementation for `daw-engine`

#[cfg(any(unix, windows))]
use clack_extensions::gui::{GuiApiType, GuiConfiguration, Window};
use clack_extensions::audio_ports::{AudioPortInfoBuffer, PluginAudioPorts};
use clack_extensions::gui::{GuiSize, HostGui, HostGuiImpl, PluginGui};
use clack_extensions::render::PluginRender;
use clack_extensions::latency::{HostLatency, HostLatencyImpl, PluginLatency};
use clack_extensions::log::{HostLog, HostLogImpl, LogSeverity};
use clack_extensions::params::{
    HostParams, HostParamsImplMainThread, HostParamsImplShared, ParamClearFlags, ParamInfoBuffer,
    ParamRescanFlags, PluginParams,
};
#[cfg(unix)]
use clack_extensions::posix_fd::{FdFlags, HostPosixFd, HostPosixFdImpl, PluginPosixFd};
use clack_extensions::state::{HostState, HostStateImpl, PluginState};
use clack_extensions::timer::{HostTimer, HostTimerImpl, PluginTimer, TimerId};
use clack_host::entry::PluginEntry;
use clack_host::events::event_types::{
    MidiEvent, NoteOffEvent, NoteOnEvent, ParamValueEvent, TransportEvent, TransportFlags,
};
use clack_host::events::{EventFlags, EventHeader, Match, Pckn};
use clack_host::events::io::EventBuffer;
use clack_host::prelude::*;
use clack_host::process::audio_buffers::{
    AudioPortBuffer, AudioPortBufferType, AudioPorts, InputChannel,
};
use clack_host::process::StartedPluginAudioProcessor;
use clack_host::utils::{BeatTime, ClapId, SecondsTime};
use daw_engine::{ExternalAudioProcessor, MAX_CHUNK_FRAMES};
use crate::EditorAction;
#[cfg(windows)]
use crate::win32_window::PluginWindow;
#[cfg(unix)]
use crate::x11_wrapper::X11WrapperWindow;
use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::ffi::CString;
#[cfg(unix)]
use std::ffi::c_ulong;
use std::io::Cursor;
#[cfg(unix)]
use std::os::unix::io::RawFd;
use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct ClapParamInfo {
    pub id: u32,
    pub name: String,
    pub min: f64,
    pub max: f64,
    pub default: f64,
    pub current: f64,
}

pub struct TaktShared {
    callback_requested: AtomicBool,
    flush_requested: AtomicBool,
    gui_closed: AtomicBool,
    /// Window size the plugin asked for, packed; 0 when it did not. Only used on Windows.
    gui_resize: AtomicU64,
    ports_ext: OnceLock<Option<PluginAudioPorts>>,
    gui_ext: OnceLock<Option<PluginGui>>,
    timer_ext: OnceLock<Option<PluginTimer>>,
    #[cfg(unix)]
    posix_fd_ext: OnceLock<Option<PluginPosixFd>>,
    params_ext: OnceLock<Option<PluginParams>>,
    state_ext: OnceLock<Option<PluginState>>,
    latency_ext: OnceLock<Option<PluginLatency>>,
    render_ext: OnceLock<Option<PluginRender>>,
    restart_requested: AtomicBool,
}

impl TaktShared {
    fn new() -> Self {
        Self {
            callback_requested: AtomicBool::new(false),
            flush_requested: AtomicBool::new(false),
            gui_closed: AtomicBool::new(false),
            gui_resize: AtomicU64::new(0),
            ports_ext: OnceLock::new(),
            gui_ext: OnceLock::new(),
            timer_ext: OnceLock::new(),
            #[cfg(unix)]
            posix_fd_ext: OnceLock::new(),
            params_ext: OnceLock::new(),
            state_ext: OnceLock::new(),
            latency_ext: OnceLock::new(),
            render_ext: OnceLock::new(),
            restart_requested: AtomicBool::new(false),
        }
    }
}

impl<'a> SharedHandler<'a> for TaktShared {
    fn initializing(&self, instance: InitializingPluginHandle<'a>) {
        let _ = self.ports_ext.set(instance.get_extension());
        let _ = self.gui_ext.set(instance.get_extension());
        let _ = self.timer_ext.set(instance.get_extension());
        #[cfg(unix)]
        let _ = self.posix_fd_ext.set(instance.get_extension());
        let _ = self.params_ext.set(instance.get_extension());
        let _ = self.state_ext.set(instance.get_extension());
        let _ = self.latency_ext.set(instance.get_extension());
        let _ = self.render_ext.set(instance.get_extension());
    }
    fn request_restart(&self) {
        self.restart_requested.store(true, Ordering::SeqCst);
    }
    fn request_process(&self) {}
    fn request_callback(&self) {
        self.callback_requested.store(true, Ordering::SeqCst);
    }
}

impl HostLogImpl for TaktShared {
    fn log(&self, _severity: LogSeverity, _message: &str) {
        // Keep plugin stdout quiet during normal DAW operation.
    }
}

impl HostGuiImpl for TaktShared {
    fn resize_hints_changed(&self) {}
    fn request_resize(&self, new_size: GuiSize) -> Result<(), HostError> {
        self.gui_resize.store(new_size.pack_to_u64(), Ordering::SeqCst);
        Ok(())
    }
    fn request_show(&self) -> Result<(), HostError> {
        Ok(())
    }
    fn request_hide(&self) -> Result<(), HostError> {
        Ok(())
    }
    fn closed(&self, _was_destroyed: bool) {
        self.gui_closed.store(true, Ordering::SeqCst);
    }
}

impl HostParamsImplShared for TaktShared {
    fn request_flush(&self) {
        self.flush_requested.store(true, Ordering::SeqCst);
    }
}

struct TimerEntry {
    period: Duration,
    next_fire: Instant,
}

pub struct TaktMainThread<'a> {
    _shared: &'a TaktShared,
    instance: OnceCell<InitializedPluginHandle<'a>>,
    next_timer_id: RefCell<u32>,
    timers: RefCell<HashMap<TimerId, TimerEntry>>,
    #[cfg(unix)]
    fds: RefCell<HashMap<RawFd, FdFlags>>,
    latency_changed: RefCell<bool>,
    state_dirty: RefCell<bool>,
}

impl<'a> MainThreadHandler<'a> for TaktMainThread<'a> {
    fn initialized(&self, instance: InitializedPluginHandle<'a>) {
        let _ = self.instance.set(instance);
    }
}

impl<'a> HostTimerImpl for TaktMainThread<'a> {
    fn register_timer(&self, period_ms: u32) -> Result<TimerId, HostError> {
        let mut next = self.next_timer_id.borrow_mut();
        let id = TimerId(*next);
        *next += 1;
        let period = Duration::from_millis(period_ms.max(8) as u64);
        self.timers.borrow_mut().insert(
            id,
            TimerEntry {
                period,
                next_fire: Instant::now() + period,
            },
        );
        Ok(id)
    }

    fn unregister_timer(&self, timer_id: TimerId) -> Result<(), HostError> {
        self.timers.borrow_mut().remove(&timer_id);
        Ok(())
    }
}

#[cfg(unix)]
impl<'a> HostPosixFdImpl for TaktMainThread<'a> {
    fn register_fd(&self, fd: RawFd, flags: FdFlags) -> Result<(), HostError> {
        self.fds.borrow_mut().insert(fd, flags);
        Ok(())
    }
    fn modify_fd(&self, fd: RawFd, flags: FdFlags) -> Result<(), HostError> {
        self.fds.borrow_mut().insert(fd, flags);
        Ok(())
    }
    fn unregister_fd(&self, fd: RawFd) -> Result<(), HostError> {
        self.fds.borrow_mut().remove(&fd);
        Ok(())
    }
}

impl<'a> HostLatencyImpl for TaktMainThread<'a> {
    fn changed(&self) {
        *self.latency_changed.borrow_mut() = true;
    }
}

impl<'a> HostStateImpl for TaktMainThread<'a> {
    fn mark_dirty(&self) {
        *self.state_dirty.borrow_mut() = true;
    }
}

impl<'a> HostParamsImplMainThread for TaktMainThread<'a> {
    fn rescan(&self, _flags: ParamRescanFlags) {}
    fn clear(&self, _param_id: ClapId, _flags: ParamClearFlags) {}
}

pub struct TaktClapHost;

impl HostHandlers for TaktClapHost {
    type Shared<'a> = TaktShared;
    type MainThread<'a> = TaktMainThread<'a>;
    type AudioProcessor<'a> = ();

    fn declare_extensions(builder: &mut HostExtensions<Self>, _shared: &Self::Shared<'_>) {
        builder
            .register::<HostLog>()
            .register::<HostGui>()
            .register::<HostTimer>()
            .register::<HostLatency>()
            .register::<HostState>()
            .register::<HostParams>();
        #[cfg(unix)]
        {
            builder.register::<HostPosixFd>();
        }
    }
}

/// Real-time audio processor handed off to `daw-engine` (zero allocations inside `process`).
pub struct ClapAudioProc {
    started: Option<StartedPluginAudioProcessor<TaktClapHost>>,
    in_ports: AudioPorts,
    out_ports: AudioPorts,
    /// Number of channels of every input and output port. The first one is the main port.
    in_layout: Vec<usize>,
    out_layout: Vec<usize>,
    /// One buffer for each channel, port after port.
    ins: Vec<[f32; MAX_CHUNK_FRAMES]>,
    outs: Vec<[f32; MAX_CHUNK_FRAMES]>,
    in_events: EventBuffer,
    out_events: EventBuffer,
    is_instrument: bool,
    latency: u32,
    sample_rate: u32,
    time_sig_num: u16,
    time_sig_den: u16,
    steady_time: u64,
    beat: Option<f64>,
}

impl ClapAudioProc {
    pub fn stop_for_deactivate(mut self) -> Option<clack_host::process::StoppedPluginAudioProcessor<TaktClapHost>> {
        self.started.take().map(|s| s.stop_processing())
    }
}

impl Drop for ClapAudioProc {
    fn drop(&mut self) {
        if let Some(s) = self.started.take() {
            let _ = s.stop_processing();
        }
    }
}

impl ExternalAudioProcessor for ClapAudioProc {
    fn note_on(&mut self, pitch: u8, velocity: u8) {
        let vel = (velocity as f64 / 127.0).clamp(0.0, 1.0);
        let ev = NoteOnEvent::new(0, Pckn::new(0u16, 0u16, pitch as u16, Match::All), vel);
        self.in_events.push(&ev);
    }

    fn note_off(&mut self, pitch: u8) {
        let ev = NoteOffEvent::new(0, Pckn::new(0u16, 0u16, pitch as u16, Match::All), 0.0);
        self.in_events.push(&ev);
    }

    fn pitch_bend(&mut self, value: i16) {
        let raw = (value as i32 + 8192).clamp(0, 16383);
        let ev = MidiEvent::new(0, 0, [0xE0, (raw & 0x7F) as u8, ((raw >> 7) & 0x7F) as u8]);
        self.in_events.push(&ev);
    }

    fn control_change(&mut self, cc: u8, value: u8) {
        self.in_events.push(&MidiEvent::new(0, 0, [0xB0, cc & 0x7F, value & 0x7F]));
    }

    fn set_param(&mut self, param_id: u32, value: f64) {
        if let Some(cid) = ClapId::from_raw(param_id) {
            let ev = ParamValueEvent::new(0, cid, Pckn::match_all(), value);
            self.in_events.push(&ev);
        }
    }

    fn all_notes_off(&mut self) {
        let ev = MidiEvent::new(0, 0, [0xB0, 123, 0]);
        self.in_events.push(&ev);
        // For instruments that do not listen to MIDI.
        self.in_events.push(&NoteOffEvent::new(0, Pckn::match_all(), 0.0));
    }

    fn reset(&mut self) {
        if let Some(s) = &mut self.started {
            s.reset();
        }
        self.in_events.clear();
    }

    fn set_beat(&mut self, quarter_notes: f64) {
        self.beat = Some(quarter_notes);
    }

    fn set_time_signature(&mut self, num: u16, den: u16) {
        self.time_sig_num = num.max(1);
        self.time_sig_den = den.max(1);
    }

    fn process(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        is_playing: bool,
        sample_pos: u64,
        tempo_bpm: f64,
    ) {
        let Some(started) = &mut self.started else {
            return;
        };
        let n = left.len().min(right.len()).min(MAX_CHUNK_FRAMES);
        if n == 0 {
            return;
        }
        for buf in self.ins.iter_mut().chain(&mut self.outs) {
            buf[..n].fill(0.0);
        }
        if !self.is_instrument {
            let stereo = self.in_layout.first().is_some_and(|&c| c > 1);
            match &mut self.ins[..] {
                [l, r, ..] if stereo => crate::to_plugin(&left[..n], &right[..n], &mut l[..n], Some(&mut r[..n])),
                [l, ..] => crate::to_plugin(&left[..n], &right[..n], &mut l[..n], None),
                [] => {}
            }
        }
        self.out_events.clear();

        // Every port the plugin has gets its buffers: extra inputs (sidechain) stay silent and extra
        // outputs are not used.
        let mut ins = &mut self.ins[..];
        let in_bufs = self.in_ports.with_input_buffers(self.in_layout.iter().map(|&channels| {
            let (port, rest) = std::mem::take(&mut ins).split_at_mut(channels);
            ins = rest;
            AudioPortBuffer {
                latency: 0,
                channels: AudioPortBufferType::f32_input_only(port.iter_mut().map(|c| InputChannel::variable(&mut c[..n]))),
            }
        }));
        let mut outs = &mut self.outs[..];
        let mut out_bufs = self.out_ports.with_output_buffers(self.out_layout.iter().map(|&channels| {
            let (port, rest) = std::mem::take(&mut outs).split_at_mut(channels);
            outs = rest;
            AudioPortBuffer {
                latency: 0,
                channels: AudioPortBufferType::f32_output_only(port.iter_mut().map(|c| &mut c[..n])),
            }
        }));

        let sr = self.sample_rate.max(1) as f64;
        let bpm = tempo_bpm.max(1.0);
        let secs = sample_pos as f64 / sr;
        let beats = self.beat.take().unwrap_or(secs * bpm / 60.0);
        let sig_num = self.time_sig_num.max(1);
        let sig_den = self.time_sig_den.max(1);
        let beats_per_bar = (sig_num as f64 * 4.0 / sig_den as f64).max(1.0);
        let bar_num = (beats / beats_per_bar).floor() as i32;
        let mut flags = TransportFlags::HAS_TEMPO
            | TransportFlags::HAS_BEATS_TIMELINE
            | TransportFlags::HAS_SECONDS_TIMELINE
            | TransportFlags::HAS_TIME_SIGNATURE;
        if is_playing {
            flags |= TransportFlags::IS_PLAYING;
        }
        let transport = TransportEvent {
            header: EventHeader::new_core(0, EventFlags::empty()),
            flags,
            song_pos_beats: BeatTime::from_float(beats),
            song_pos_seconds: SecondsTime::from_float(secs),
            tempo: bpm,
            tempo_inc: 0.0,
            loop_start_beats: BeatTime::from_float(0.0),
            loop_end_beats: BeatTime::from_float(0.0),
            loop_start_seconds: SecondsTime::from_float(0.0),
            loop_end_seconds: SecondsTime::from_float(0.0),
            bar_start: BeatTime::from_float(bar_num as f64 * beats_per_bar),
            bar_number: bar_num,
            time_signature_numerator: sig_num,
            time_signature_denominator: sig_den,
        };
        let res = started.process(
            &in_bufs,
            &mut out_bufs,
            &self.in_events.as_input(),
            &mut self.out_events.as_output(),
            Some(self.steady_time),
            Some(&transport),
        );
        self.in_events.clear();
        self.steady_time = self.steady_time.wrapping_add(n as u64);

        if res.is_ok()
            && let Some(l) = self.outs.first()
        {
            let r = if self.out_layout[0] > 1 { &self.outs[1] } else { l };
            crate::from_plugin(&l[..n], &r[..n], &mut left[..n], &mut right[..n], self.is_instrument);
        }
    }

    fn latency_samples(&self) -> u32 {
        self.latency
    }
}

/// Main-thread owner of an instantiated CLAP plugin and its optional X11/XWayland editor window.
pub struct ClapHostedInstance {
    // Keep `_entry` alive as long as `instance` lives!
    instance: PluginInstance<TaktClapHost>,
    _entry: PluginEntry,
    pub plugin_id: String,
    pub plugin_name: String,
    pub is_instrument: bool,
    #[cfg(unix)]
    editor: Option<X11WrapperWindow>,
    #[cfg(windows)]
    editor: Option<PluginWindow>,
}

impl ClapHostedInstance {
    pub fn load(
        path: &Path,
        plugin_id: &str,
        plugin_name: &str,
        is_instrument: bool,
    ) -> Result<Self, String> {
        let entry = unsafe { PluginEntry::load(path) }
            .map_err(|e| format!("Failed to load CLAP bundle {}: {e}", path.display()))?;
        let pid_c = CString::new(plugin_id).map_err(|_| "Invalid plugin ID string".to_string())?;
        let host_info = HostInfo::new(
            "Anti-Logic",
            "PatchTrail",
            "https://github.com/PatchTrail/Anti-Logic",
            "1.0.0",
        )
        .map_err(|e| format!("HostInfo error: {e}"))?;

        let instance = PluginInstance::<TaktClapHost>::new(
            |_| TaktShared::new(),
            |shared| TaktMainThread {
                _shared: shared,
                instance: OnceCell::new(),
                next_timer_id: RefCell::new(1),
                timers: RefCell::new(HashMap::new()),
                #[cfg(unix)]
                fds: RefCell::new(HashMap::new()),
                latency_changed: RefCell::new(false),
                state_dirty: RefCell::new(false),
            },
            &entry,
            &pid_c,
            &host_info,
        )
        .map_err(|e| format!("Failed to instantiate CLAP plugin {plugin_id}: {e}"))?;

        Ok(Self {
            instance,
            _entry: entry,
            plugin_id: plugin_id.to_string(),
            plugin_name: plugin_name.to_string(),
            is_instrument,
            #[cfg(any(unix, windows))]
            editor: None,
        })
    }

    pub fn activate_processor(&mut self, sample_rate: u32) -> Result<ClapAudioProc, String> {
        let cfg = PluginAudioConfiguration {
            sample_rate: sample_rate as f64,
            min_frames_count: 1,
            max_frames_count: MAX_CHUNK_FRAMES as u32,
        };
        let stopped = self
            .instance
            .activate(|_, _| (), cfg)
            .map_err(|e| format!("Failed to activate {}: {e}", self.plugin_name))?;
        let latency = self.latency_samples();
        let (in_layout, out_layout) = (self.port_layout(true), self.port_layout(false));
        let started = stopped
            .start_processing()
            .map_err(|_| format!("Failed to start processing for {}", self.plugin_name))?;

        Ok(ClapAudioProc {
            started: Some(started),
            in_ports: AudioPorts::with_capacity(in_layout.iter().sum(), in_layout.len()),
            out_ports: AudioPorts::with_capacity(out_layout.iter().sum(), out_layout.len()),
            ins: vec![[0.0; MAX_CHUNK_FRAMES]; in_layout.iter().sum()],
            outs: vec![[0.0; MAX_CHUNK_FRAMES]; out_layout.iter().sum()],
            in_layout,
            out_layout,
            in_events: EventBuffer::with_capacity(1024),
            out_events: EventBuffer::with_capacity(1024),
            is_instrument: self.is_instrument,
            latency,
            sample_rate: sample_rate.max(1),
            time_sig_num: 4,
            time_sig_den: 4,
            steady_time: 0,
            beat: None,
        })
    }

    /// Exports are faster than real time: plugins that stream from the disk have to wait for it.
    pub fn set_offline(&mut self) {
        if let Some(ext) = self.instance.access_shared_handler(|s| s.render_ext.get().copied().flatten()) {
            let _ = ext.set(&self.instance.plugin_handle(), clack_extensions::render::RenderMode::Offline);
        }
    }

    /// Once after the plugin asked to be switched off and on, for example to change its latency.
    pub fn take_restart_request(&mut self) -> bool {
        self.instance.access_shared_handler(|s| s.restart_requested.swap(false, Ordering::SeqCst))
    }

    /// Switch the plugin off and on. `None` while the old processor still exists.
    pub fn reactivate(&mut self, sample_rate: u32) -> Option<Result<ClapAudioProc, String>> {
        if self.instance.is_active() && self.instance.try_deactivate().is_err() {
            return None;
        }
        self.instance.access_shared_handler(|s| s.restart_requested.store(false, Ordering::SeqCst));
        Some(self.activate_processor(sample_rate))
    }

    pub fn deactivate_processor(&mut self, proc: ClapAudioProc) {
        if let Some(stopped) = proc.stop_for_deactivate() {
            self.instance.deactivate(stopped);
        }
    }

    /// Number of channels of every audio port. Without the extension a plugin has one stereo port.
    fn port_layout(&mut self, is_input: bool) -> Vec<usize> {
        let Some(ext) = self.instance.access_shared_handler(|s| s.ports_ext.get().copied().flatten()) else {
            return vec![2];
        };
        let handle = self.instance.plugin_handle();
        let mut info = AudioPortInfoBuffer::new();
        (0..ext.count(&handle, is_input))
            .map(|i| ext.get(&handle, i, is_input, &mut info).map_or(0, |p| p.channel_count as usize))
            .collect()
    }

    /// The new latency, when the plugin said that it changed.
    pub fn latency_change(&mut self) -> Option<u32> {
        self.instance
            .access_handler(|h| h.latency_changed.replace(false))
            .then(|| self.latency_samples())
    }

    pub fn latency_samples(&mut self) -> u32 {
        let lat_ext = self.instance.access_shared_handler(|s| s.latency_ext.get().copied().flatten());
        let Some(lat) = lat_ext else {
            return 0;
        };
        let handle = self.instance.plugin_handle();
        lat.get(&handle)
    }

    pub fn params(&mut self, max_count: usize) -> Vec<ClapParamInfo> {
        let params_ext = self.instance.access_shared_handler(|s| s.params_ext.get().copied().flatten());
        let Some(pext) = params_ext else {
            return Vec::new();
        };
        let handle = self.instance.plugin_handle();
        let count = (pext.count(&handle) as usize).min(max_count);
        let mut buf = ParamInfoBuffer::new();
        let mut out = Vec::with_capacity(count);
        for idx in 0..count {
            if let Some(info) = pext.get_info(&handle, idx as u32, &mut buf) {
                let current = pext.get_value(&handle, info.id).unwrap_or(info.default_value);
                let name = String::from_utf8_lossy(info.name).into_owned();
                out.push(ClapParamInfo {
                    id: info.id.get(),
                    name,
                    min: info.min_value,
                    max: info.max_value,
                    default: info.default_value,
                    current,
                });
            }
        }
        out
    }

    pub fn save_state(&mut self) -> Result<Vec<u8>, String> {
        let state_ext = self.instance.access_shared_handler(|s| s.state_ext.get().copied().flatten());
        let Some(sext) = state_ext else {
            return Ok(Vec::new());
        };
        let mut bytes = Vec::new();
        let handle = self.instance.plugin_handle();
        sext.save(&handle, &mut bytes)
            .map_err(|e| format!("State save failed for {}: {e}", self.plugin_name))?;
        Ok(bytes)
    }

    pub fn load_state(&mut self, bytes: &[u8]) -> Result<(), String> {
        if bytes.is_empty() {
            return Ok(());
        }
        let state_ext = self.instance.access_shared_handler(|s| s.state_ext.get().copied().flatten());
        let Some(sext) = state_ext else {
            return Ok(());
        };
        let mut cursor = Cursor::new(bytes);
        let handle = self.instance.plugin_handle();
        sext.load(&handle, &mut cursor)
            .map_err(|e| format!("State load failed for {}: {e}", self.plugin_name))
    }

    /// Open the plugin's X11/XWayland editor window wrapped in Anti-Logic's dark header chrome.
    pub fn open_editor(&mut self) -> Result<(), String> {
        self.open_editor_with_meta("", 0x2F84F5)
    }

    #[cfg(windows)]
    pub fn open_editor_with_meta(&mut self, track_name: &str, _accent_rgb: u32) -> Result<(), String> {
        if self.editor.is_some() {
            return Ok(());
        }
        let gui = self
            .instance
            .access_shared_handler(|s| s.gui_ext.get().copied().flatten())
            .ok_or_else(|| format!("{} exposes no CLAP GUI", self.plugin_name))?;
        let handle = self.instance.plugin_handle();
        let config = GuiConfiguration { api_type: GuiApiType::WIN32, is_floating: false };
        if !gui.is_api_supported(&handle, config) {
            return Err(format!("{} has no window that Anti-Logic can show", self.plugin_name));
        }
        let window = PluginWindow::new(&crate::window_title(&self.plugin_name, track_name), 800, 500)?;
        gui.create(&handle, config).map_err(|e| format!("GUI create failed: {e}"))?;
        let _ = gui.set_scale(&handle, f64::from(window.scale()));
        if let Some(size) = gui.get_size(&handle) {
            window.fit(size.width, size.height);
        }
        // SAFETY: `close_editor` destroys the plugin's GUI before the window is dropped.
        if let Err(e) = unsafe { gui.set_parent(&handle, Window::from_win32_hwnd(window.handle())) } {
            gui.destroy(&handle);
            return Err(format!("GUI set_parent failed: {e}"));
        }
        window.set_resizable(gui.can_resize(&handle));
        let _ = gui.show(&handle);
        window.show();
        self.editor = Some(window);
        Ok(())
    }

    #[cfg(unix)]
    pub fn open_editor_with_meta(&mut self, track_name: &str, accent_rgb: u32) -> Result<(), String> {
        if self.editor.is_some() {
            return Ok(());
        }
        let gui_ext = self
            .instance
            .access_shared_handler(|s| s.gui_ext.get().copied().flatten())
            .ok_or_else(|| format!("{} exposes no CLAP GUI", self.plugin_name))?;
        let handle = self.instance.plugin_handle();
        let x11_embed = gui_ext.is_api_supported(
            &handle,
            GuiConfiguration {
                api_type: GuiApiType::X11,
                is_floating: false,
            },
        );
        let x11_float = gui_ext.is_api_supported(
            &handle,
            GuiConfiguration {
                api_type: GuiApiType::X11,
                is_floating: true,
            },
        );
        if !x11_embed && !x11_float {
            return Err(format!("{} supports no X11 GUI", self.plugin_name));
        }

        let cfg = GuiConfiguration {
            api_type: GuiApiType::X11,
            is_floating: !x11_embed,
        };
        gui_ext
            .create(&handle, cfg)
            .map_err(|e| format!("GUI create failed: {e}"))?;
        let size = gui_ext.get_size(&handle).unwrap_or(GuiSize {
            width: 800,
            height: 500,
        });
        let track_label = if track_name.trim().is_empty() {
            format!("ANTI-LOGIC  |  {}", self.plugin_name)
        } else {
            format!("ANTI-LOGIC  |  {}  -  {}", track_name.trim(), self.plugin_name)
        };
        let title = if track_name.trim().is_empty() {
            format!("Anti-Logic - {}", self.plugin_name)
        } else {
            format!("Anti-Logic - {} ({})", self.plugin_name, track_name.trim())
        };
        let ed = X11WrapperWindow::open(
            &title,
            track_label,
            accent_rgb,
            size.width as u16,
            size.height as u16,
            x11_embed,
        )
        .inspect_err(|_| gui_ext.destroy(&handle))?;
        let clap_win = Window::from_x11_handle(ed.child_window_id() as c_ulong);
        if x11_embed {
            unsafe { gui_ext.set_parent(&handle, clap_win) }.map_err(|e| {
                gui_ext.destroy(&handle);
                format!("GUI set_parent failed: {e}")
            })?;
        } else {
            let _ = unsafe { gui_ext.set_transient(&handle, clap_win) };
            if let Ok(ct) = CString::new(title) {
                gui_ext.suggest_title(&handle, &ct);
            }
        }
        let _ = gui_ext.show(&handle);
        self.editor = Some(ed);
        Ok(())
    }

    #[cfg(windows)]
    pub fn poll_editor(&mut self) -> Vec<EditorAction> {
        if self.instance.access_shared_handler(|s| s.callback_requested.swap(false, Ordering::SeqCst)) {
            self.instance.call_on_main_thread_callback();
        }
        for (timers, id) in self.due_timers() {
            timers.on_timer(&self.instance.plugin_handle(), id);
        }
        let asked_to_close = self.instance.access_shared_handler(|s| s.gui_closed.swap(false, Ordering::SeqCst));
        let wanted = self.instance.access_shared_handler(|s| s.gui_resize.swap(0, Ordering::SeqCst));
        // Only while the editor is open: plugins also report changes while loading, which are not edits.
        let reported = self.instance.access_handler(|h| h.state_dirty.replace(false));
        let Some(window) = &self.editor else {
            return Vec::new();
        };
        if asked_to_close || window.take_close() {
            self.close_editor();
            return vec![EditorAction::Closed];
        }
        let mut actions = Vec::new();
        if reported {
            actions.push(EditorAction::StateDirty);
        }
        if wanted != 0 {
            let size = GuiSize::unpack_from_u64(wanted);
            window.fit(size.width, size.height);
        } else if let Some((width, height)) = window.take_resize()
            && let Some(gui) = self.instance.access_shared_handler(|s| s.gui_ext.get().copied().flatten())
        {
            let handle = self.instance.plugin_handle();
            let asked = GuiSize { width, height };
            let size = gui.adjust_size(&handle, asked).unwrap_or(asked);
            let _ = gui.set_size(&handle, size);
            window.size_child(size.width, size.height);
        }
        actions
    }

    /// Timers of the plugin that have to go off now.
    fn due_timers(&mut self) -> Vec<(PluginTimer, TimerId)> {
        let Some(ext) = self.instance.access_shared_handler(|s| s.timer_ext.get().copied().flatten()) else {
            return Vec::new();
        };
        let now = Instant::now();
        self.instance.access_handler(|h| {
            let mut timers = h.timers.borrow_mut();
            let due = timers.iter_mut().filter(|(_, t)| now >= t.next_fire);
            due.map(|(&id, t)| {
                t.next_fire = now + t.period;
                (ext, id)
            })
            .collect()
        })
    }

    /// Pump plugin main-thread callbacks, timers, throttled POSIX FDs, and wrapper X11 events.
    #[cfg(unix)]
    pub fn poll_editor(&mut self) -> Vec<EditorAction> {
        let mut actions = Vec::new();
        if self.instance.access_shared_handler(|s| s.callback_requested.swap(false, Ordering::SeqCst)) {
            self.instance.call_on_main_thread_callback();
        }
        if self.instance.access_shared_handler(|s| s.gui_closed.swap(false, Ordering::SeqCst)) {
            self.close_editor();
            actions.push(EditorAction::Closed);
            return actions;
        }
        let now = Instant::now();
        for (timers, id) in self.due_timers() {
            timers.on_timer(&self.instance.plugin_handle(), id);
        }

        // Only while the editor is open: plugins also report changes while loading, which are not edits.
        let reported = self.instance.access_handler(|h| h.state_dirty.replace(false));
        let Some(ed) = self.editor.as_mut() else {
            return actions;
        };
        if reported {
            actions.push(EditorAction::StateDirty);
        }
        // Throttle POSIX FD dispatch (~4 ms min interval) so writable-only FDs (e.g. Dexed POLLOUT)
        // never pin a CPU core.
        let throttle_ok = ed.last_fd_dispatch.elapsed() >= Duration::from_millis(4);
        let plugin_fds: Vec<(RawFd, i16)> = if throttle_ok {
            self.instance.access_handler(|h| {
                h.fds
                    .borrow()
                    .iter()
                    .map(|(&fd, &flags)| {
                        let mut ev = 0i16;
                        if flags.contains(FdFlags::READ) {
                            ev |= libc::POLLIN;
                        }
                        if flags.contains(FdFlags::WRITE) {
                            ev |= libc::POLLOUT;
                        }
                        if flags.contains(FdFlags::ERROR) {
                            ev |= libc::POLLERR;
                        }
                        (fd, ev)
                    })
                    .collect()
            })
        } else {
            Vec::new()
        };
        let outcome = ed.poll_events(&plugin_fds);
        actions.extend(outcome.actions);

        if throttle_ok && !plugin_fds.is_empty() {
            ed.last_fd_dispatch = now;
            if let Some(Some(fext)) = self.instance.access_shared_handler(|s| s.posix_fd_ext.get().copied()) {
                let handle = self.instance.plugin_handle();
                for (fd, rev) in outcome.fd_events {
                    let mut fl = FdFlags::empty();
                    if (rev & libc::POLLIN) != 0 {
                        fl |= FdFlags::READ;
                    }
                    if (rev & libc::POLLOUT) != 0 {
                        fl |= FdFlags::WRITE;
                    }
                    if (rev & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL)) != 0 {
                        fl |= FdFlags::ERROR;
                    }
                    fext.on_fd(&handle, fd, fl);
                }
            }
        }
        if outcome.should_close {
            self.close_editor();
            actions.push(EditorAction::Closed);
            return actions;
        }
        if let Some((w, h)) = outcome.resize_to {
            let req = GuiSize { width: w, height: h };
            ed.resize_child(req.width, req.height);
            if let Some(Some(gui_ext)) = self.instance.access_shared_handler(|s| s.gui_ext.get().copied()) {
                let handle = self.instance.plugin_handle();
                if gui_ext.can_resize(&handle) {
                    let adj = gui_ext.adjust_size(&handle, req).unwrap_or(req);
                    let _ = gui_ext.set_size(&handle, adj);
                    ed.resize_child(adj.width, adj.height);
                }
            }
        }
        actions
    }

    pub fn close_editor(&mut self) {
        #[cfg(any(unix, windows))]
        if let Some(ed) = self.editor.take() {
            if let Some(Some(gui_ext)) = self.instance.access_shared_handler(|s| s.gui_ext.get().copied()) {
                let handle = self.instance.plugin_handle();
                let _ = gui_ext.hide(&handle);
                gui_ext.destroy(&handle);
            }
            #[cfg(unix)]
            ed.close();
            #[cfg(windows)]
            drop(ed);
        }
    }

    pub fn is_editor_open(&self) -> bool {
        self.editor.is_some()
    }
}

impl Drop for ClapHostedInstance {
    fn drop(&mut self) {
        self.close_editor();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scanner;
    use daw_core::{Clip, Device, DeviceId, DeviceKind, MidiNote, Project, Tick, TrackId};
    use daw_engine::{ArrangementSnapshot, AudioEngine, LiveProcessorPayload};
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn phase4_exit_load_clap_synth_and_fx_automate_save_state_and_bounce() {
        let bundles = scanner::discover_clap_bundles(&[Path::new("/usr/lib/clap").to_path_buf()]);
        let dexed_path = bundles.iter().find(|p| p.to_string_lossy().contains("Dexed.clap"));
        let rev_path = bundles.iter().find(|p| p.to_string_lossy().contains("DragonflyHallReverb.clap"));
        let (Some(dexed_path), Some(rev_path)) = (dexed_path, rev_path) else {
            eprintln!("Skipping CLAP test: Dexed/DragonflyHallReverb not installed");
            return;
        };

        // Load synth + effect via real clack-host 0.2.0!
        let synth_list = scanner::scan_bundle_in_process(dexed_path).unwrap();
        let fx_list = scanner::scan_bundle_in_process(rev_path).unwrap();
        assert!(!synth_list.is_empty() && synth_list[0].is_instrument);
        assert!(!fx_list.is_empty() && !fx_list[0].is_instrument);

        let mut synth = ClapHostedInstance::load(
            dexed_path,
            &synth_list[0].id,
            &synth_list[0].name,
            true,
        )
        .unwrap();
        let mut fx = ClapHostedInstance::load(
            rev_path,
            &fx_list[0].id,
            &fx_list[0].name,
            false,
        )
        .unwrap();

        let fx_params = fx.params(16);
        assert!(!fx_params.is_empty(), "Dragonfly Hall Reverb must expose parameters");
        let saved_synth_state = synth.save_state().unwrap();
        let saved_fx_state = fx.save_state().unwrap();
        assert!(!saved_fx_state.is_empty(), "CLAP effect must return serialized state");

        // Reload state back cleanly to simulate reopening a saved project.
        synth.load_state(&saved_synth_state).unwrap();
        fx.load_state(&saved_fx_state).unwrap();

        let synth_proc = synth.activate_processor(48_000).unwrap();
        let fx_proc = fx.activate_processor(48_000).unwrap();
        let synth_lat = synth_proc.latency_samples();
        let fx_lat = fx_proc.latency_samples();

        let mut proj = Project::new_starter();
        let synth_dev = DeviceId(501);
        let fx_dev = DeviceId(502);
        proj.tracks[0].instrument = Some(Device {
            id: synth_dev,
            bypassed: false,
            kind: DeviceKind::Clap {
                plugin_id: synth.plugin_id.clone(),
                format: daw_core::PluginFormat::Clap,
                plugin_name: synth.plugin_name.clone(),
                state: saved_synth_state,
                param_values: Vec::new(),
            },
        });
        proj.tracks[0].strip.effects.push(Device {
            id: fx_dev,
            bypassed: false,
            kind: DeviceKind::Clap {
                plugin_id: fx.plugin_id.clone(),
                format: daw_core::PluginFormat::Clap,
                plugin_name: fx.plugin_name.clone(),
                state: saved_fx_state,
                param_values: vec![(fx_params[0].id, fx_params[0].default)],
            },
        });
        // Add automation on the first effect parameter!
        proj.tracks[0].automation.push(daw_core::AutomationLane {
            target: daw_core::ParamId::Device {
                device: fx_dev,
                param: fx_params[0].id,
            },
            points: vec![
                daw_core::AutomationPoint { tick: Tick::ZERO, value: fx_params[0].min as f32, curve: daw_core::AutomationCurve::Linear },
                daw_core::AutomationPoint { tick: Tick::from_beats(1), value: fx_params[0].max as f32, curve: daw_core::AutomationCurve::Linear },
            ],
            mode: daw_core::AutomationMode::Absolute,
        });
        if let Clip::Midi { notes, .. } = &mut proj.tracks[0].clips[0] {
            *notes = vec![MidiNote {
                id: daw_core::NoteId(1),
                pitch: 60,
                start: Tick::ZERO,
                length: Tick::from_beats(1),
                velocity: 110,
                muted: false,
            }];
        }

        let mut latencies = HashMap::new();
        latencies.insert(synth_dev, synth_lat);
        latencies.insert(fx_dev, fx_lat);
        // Add a second silent track so PDC delay calculation is exercised!
        proj.tracks.push(daw_core::Track {
            id: TrackId(99),
            name: "Ref".into(),
            strip: Default::default(),
            solo: false,
            instrument: None,
            clips: Vec::new(),
            automation: Vec::new(),
            color_index: 1,
            locked: false,
        });

        let snap = Arc::new(ArrangementSnapshot::compile(&proj, 48_000, &HashMap::new(), &latencies));
        assert_eq!(snap.tracks[0].pdc_delay_samples, 0);
        assert_eq!(snap.tracks[1].pdc_delay_samples, (synth_lat + fx_lat) as usize);

        let mut eng = AudioEngine::new(48_000, Arc::new(AtomicBool::new(false)), None, None, None);
        eng.set_snapshot_direct(snap);
        eng.install_processor_direct(synth_dev, LiveProcessorPayload::External(Box::new(synth_proc)));
        eng.install_processor_direct(fx_dev, LiveProcessorPayload::External(Box::new(fx_proc)));
        eng.set_playing(true);

        let mut l = vec![0.0f32; 24_000];
        let mut r = vec![0.0f32; 24_000];
        eng.process_planar(&mut l, &mut r);
        let peak = l.iter().chain(r.iter()).map(|x| x.abs()).fold(0.0f32, f32::max);
        assert!(peak.is_finite() && peak > 0.001, "expected CLAP synth+FX audio output, got peak={peak}");
    }
}
