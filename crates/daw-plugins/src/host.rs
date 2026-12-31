//! CLAP plugin host wrapper built on `clack-host 0.2.0` and `clack-extensions 0.2.0`.
//!
//! Includes:
//! - Main-thread instance owner with `state`, `params`, `latency`, `gui`, `timer`, `posix_fd`
//! - X11/XWayland editor host windows (`conn.sync()` before `set_parent()` per Phase 0)
//! - Throttled `POLLOUT` reactor polling (prevents busy-spin on plugins like Dexed per Phase 0)
//! - Real-time-safe `ExternalAudioProcessor` implementation for `daw-engine`

use clack_extensions::gui::{
    GuiApiType, GuiConfiguration, GuiSize, HostGui, HostGuiImpl, PluginGui, Window,
};
use clack_extensions::latency::{HostLatency, HostLatencyImpl, PluginLatency};
use clack_extensions::log::{HostLog, HostLogImpl, LogSeverity};
use clack_extensions::params::{
    HostParams, HostParamsImplMainThread, HostParamsImplShared, ParamClearFlags, ParamInfoBuffer,
    ParamRescanFlags, PluginParams,
};
use clack_extensions::posix_fd::{FdFlags, HostPosixFd, HostPosixFdImpl, PluginPosixFd};
use clack_extensions::state::{HostState, HostStateImpl, PluginState};
use clack_extensions::timer::{HostTimer, HostTimerImpl, PluginTimer, TimerId};
use clack_host::entry::PluginEntry;
use clack_host::events::event_types::{MidiEvent, NoteOffEvent, NoteOnEvent, ParamValueEvent};
use clack_host::events::io::EventBuffer;
use clack_host::events::{Match, Pckn};
use clack_host::prelude::*;
use clack_host::process::audio_buffers::{
    AudioPortBuffer, AudioPortBufferType, AudioPorts, InputChannel,
};
use clack_host::process::StartedPluginAudioProcessor;
use clack_host::utils::ClapId;
use daw_engine::{ExternalAudioProcessor, MAX_CHUNK_FRAMES};
use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::ffi::{CString, c_ulong};
use std::io::Cursor;
use std::os::unix::io::{AsRawFd, RawFd};
use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::protocol::Event as XEvent;
use x11rb::protocol::xproto::{
    AtomEnum, ChangeGCAux, ClientMessageEvent, ConfigureWindowAux, ConnectionExt, CreateGCAux,
    CreateWindowAux, EventMask, PropMode, Rectangle as XRect, WindowClass,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as WrapperExt;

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
    gui_ext: OnceLock<Option<PluginGui>>,
    timer_ext: OnceLock<Option<PluginTimer>>,
    posix_fd_ext: OnceLock<Option<PluginPosixFd>>,
    params_ext: OnceLock<Option<PluginParams>>,
    state_ext: OnceLock<Option<PluginState>>,
    latency_ext: OnceLock<Option<PluginLatency>>,
}

impl TaktShared {
    fn new() -> Self {
        Self {
            callback_requested: AtomicBool::new(false),
            flush_requested: AtomicBool::new(false),
            gui_closed: AtomicBool::new(false),
            gui_ext: OnceLock::new(),
            timer_ext: OnceLock::new(),
            posix_fd_ext: OnceLock::new(),
            params_ext: OnceLock::new(),
            state_ext: OnceLock::new(),
            latency_ext: OnceLock::new(),
        }
    }
}

impl<'a> SharedHandler<'a> for TaktShared {
    fn initializing(&self, instance: InitializingPluginHandle<'a>) {
        let _ = self.gui_ext.set(instance.get_extension());
        let _ = self.timer_ext.set(instance.get_extension());
        let _ = self.posix_fd_ext.set(instance.get_extension());
        let _ = self.params_ext.set(instance.get_extension());
        let _ = self.state_ext.set(instance.get_extension());
        let _ = self.latency_ext.set(instance.get_extension());
    }
    fn request_restart(&self) {}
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
    fn request_resize(&self, _new_size: GuiSize) -> Result<(), HostError> {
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
            .register::<HostPosixFd>()
            .register::<HostLatency>()
            .register::<HostState>()
            .register::<HostParams>();
    }
}

/// Real-time audio processor handed off to `daw-engine` (zero allocations inside `process`).
pub struct ClapAudioProc {
    started: Option<StartedPluginAudioProcessor<TaktClapHost>>,
    in_ports: AudioPorts,
    out_ports: AudioPorts,
    in_l: [f32; MAX_CHUNK_FRAMES],
    in_r: [f32; MAX_CHUNK_FRAMES],
    out_l: [f32; MAX_CHUNK_FRAMES],
    out_r: [f32; MAX_CHUNK_FRAMES],
    in_events: EventBuffer,
    out_events: EventBuffer,
    is_instrument: bool,
    latency: u32,
    steady_time: u64,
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

    fn set_param(&mut self, param_id: u32, value: f64) {
        if let Some(cid) = ClapId::from_raw(param_id) {
            let ev = ParamValueEvent::new(0, cid, Pckn::match_all(), value);
            self.in_events.push(&ev);
        }
    }

    fn all_notes_off(&mut self) {
        let ev = MidiEvent::new(0, 0, [0xB0, 123, 0]);
        self.in_events.push(&ev);
    }

    fn reset(&mut self) {
        if let Some(s) = &mut self.started {
            s.reset();
        }
        self.in_events.clear();
    }

    fn process(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        _is_playing: bool,
        _sample_pos: u64,
        _tempo_bpm: f64,
    ) {
        let Some(started) = &mut self.started else {
            return;
        };
        let n = left.len().min(right.len()).min(MAX_CHUNK_FRAMES);
        if n == 0 {
            return;
        }
        if !self.is_instrument {
            self.in_l[..n].copy_from_slice(&left[..n]);
            self.in_r[..n].copy_from_slice(&right[..n]);
        } else {
            self.in_l[..n].fill(0.0);
            self.in_r[..n].fill(0.0);
        }
        self.out_l[..n].fill(0.0);
        self.out_r[..n].fill(0.0);
        self.out_events.clear();

        let in_l_s = &mut self.in_l[..n];
        let in_r_s = &mut self.in_r[..n];
        let out_l_s = &mut self.out_l[..n];
        let out_r_s = &mut self.out_r[..n];

        let in_bufs = if self.is_instrument {
            let empty: [AudioPortBuffer<[InputChannel<'_, f32>; 0], std::array::IntoIter<InputChannel<'static, f64>, 0>>; 0] = [];
            self.in_ports.with_input_buffers(empty)
        } else {
            self.in_ports.with_input_buffers([AudioPortBuffer {
                latency: 0,
                channels: AudioPortBufferType::f32_input_only([
                    InputChannel::variable(in_l_s),
                    InputChannel::variable(in_r_s),
                ]),
            }])
        };
        let mut out_bufs = self.out_ports.with_output_buffers([AudioPortBuffer {
            latency: 0,
            channels: AudioPortBufferType::f32_output_only([out_l_s, out_r_s]),
        }]);

        let res = started.process(
            &in_bufs,
            &mut out_bufs,
            &self.in_events.as_input(),
            &mut self.out_events.as_output(),
            Some(self.steady_time),
            None,
        );
        self.in_events.clear();
        self.steady_time = self.steady_time.wrapping_add(n as u64);

        if res.is_ok() {
            if self.is_instrument {
                for i in 0..n {
                    left[i] += self.out_l[i];
                    right[i] += self.out_r[i];
                }
            } else {
                left[..n].copy_from_slice(&self.out_l[..n]);
                right[..n].copy_from_slice(&self.out_r[..n]);
            }
        }
    }

    fn latency_samples(&self) -> u32 {
        self.latency
    }
}

const WRAPPER_HEADER_H: u16 = 38;
const WRAPPER_BG: u32 = 0x2C2C30;
const WRAPPER_BORDER: u32 = 0x111113;
const WRAPPER_BEVEL: u32 = 0x3C3C42;
const WRAPPER_BTN_BG: u32 = 0x343438;
const WRAPPER_BTN_BLUE: u32 = 0x235EC4;
const WRAPPER_BTN_CLOSE: u32 = 0x7A242B;
const WRAPPER_TEXT: u32 = 0xE8E8EC;

/// User action triggered from Anti-Logic's floating X11 plugin wrapper header bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorAction {
    Closed,
    SaveState,
    ShowControls,
}

#[derive(Clone, Copy)]
struct BtnRect {
    x: i16,
    y: i16,
    w: u16,
    h: u16,
}

impl BtnRect {
    fn contains(self, px: i16, py: i16) -> bool {
        px >= self.x
            && px <= self.x + self.w as i16
            && py >= self.y
            && py <= self.y + self.h as i16
    }
}

fn wrapper_buttons(total_w: u16) -> (BtnRect, BtnRect, BtnRect, BtnRect) {
    let w = total_w as i16;
    let close = BtnRect { x: (w - 40).max(8), y: 7, w: 32, h: 24 };
    let pin = BtnRect { x: close.x - 52, y: 7, w: 46, h: 24 };
    let save = BtnRect { x: pin.x - 58, y: 7, w: 52, h: 24 };
    let controls = BtnRect { x: save.x - 78, y: 7, w: 72, h: 24 };
    (controls, save, pin, close)
}

struct EditorWindow {
    conn: RustConnection,
    outer_id: u32,
    win_id: u32,
    gc: u32,
    width: u16,
    height: u16,
    embedded: bool,
    pinned: bool,
    track_label: String,
    accent_rgb: u32,
    wm_protocols: Option<u32>,
    wm_delete_window: Option<u32>,
    net_wm_state: Option<u32>,
    net_wm_state_above: Option<u32>,
    last_fd_dispatch: Instant,
}

impl EditorWindow {
    fn draw_header(&self) {
        if !self.embedded {
            return;
        }
        let c = &self.conn;
        let fill = |x: i16, y: i16, w: u16, h: u16, col: u32| {
            let _ = c.change_gc(self.gc, &ChangeGCAux::new().foreground(col));
            let _ = c.poly_fill_rectangle(self.outer_id, self.gc, &[XRect { x, y, width: w, height: h }]);
        };
        let label = |x: i16, y: i16, fg: u32, bg: u32, txt: &str| {
            let _ = c.change_gc(self.gc, &ChangeGCAux::new().foreground(fg).background(bg));
            let bytes: Vec<u8> = txt.bytes().take(200).map(|b| if b.is_ascii() { b } else { b' ' }).collect();
            let _ = c.image_text8(self.outer_id, self.gc, x, y, &bytes);
        };

        fill(0, 0, self.width, WRAPPER_HEADER_H, WRAPPER_BG);
        fill(0, 0, self.width, 1, WRAPPER_BEVEL);
        fill(0, (WRAPPER_HEADER_H - 1) as i16, self.width, 1, WRAPPER_BORDER);
        // Track-color accent bar on the left edge
        fill(0, 0, 5, WRAPPER_HEADER_H, self.accent_rgb);

        let (controls, save, pin, close) = wrapper_buttons(self.width);
        let max_chars = ((controls.x - 22).max(16) / 6) as usize;
        let mut title = self.track_label.clone();
        if title.len() > max_chars && max_chars > 3 {
            title.truncate(max_chars - 3);
            title.push_str("...");
        }
        label(14, 23, WRAPPER_TEXT, WRAPPER_BG, &title);

        let draw_btn = |r: BtnRect, bg: u32, txt: &str, tx_off: i16| {
            fill(r.x, r.y, r.w, r.h, WRAPPER_BEVEL);
            fill(r.x + 1, r.y + 1, r.w.saturating_sub(2), r.h.saturating_sub(2), bg);
            label(r.x + tx_off, r.y + 16, WRAPPER_TEXT, bg, txt);
        };
        draw_btn(controls, WRAPPER_BTN_BG, "Controls", 11);
        draw_btn(save, WRAPPER_BTN_BG, "Save", 12);
        draw_btn(pin, if self.pinned { WRAPPER_BTN_BLUE } else { WRAPPER_BTN_BG }, "Pin", 13);
        draw_btn(close, WRAPPER_BTN_CLOSE, "X", 13);
        let _ = c.flush();
    }

    fn toggle_pin(&mut self) {
        self.pinned = !self.pinned;
        if let (Some(state_atom), Some(above_atom)) = (self.net_wm_state, self.net_wm_state_above) {
            let action = if self.pinned { 1u32 } else { 0u32 }; // _NET_WM_STATE_ADD / REMOVE
            let ev = ClientMessageEvent::new(
                32,
                self.outer_id,
                state_atom,
                [action, above_atom, 0, 1, 0],
            );
            let _ = self.conn.send_event(
                false,
                self.conn.setup().roots[0].root,
                EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                ev,
            );
        }
        self.draw_header();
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
    editor: Option<EditorWindow>,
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
        let started = stopped
            .start_processing()
            .map_err(|_| format!("Failed to start processing for {}", self.plugin_name))?;

        Ok(ClapAudioProc {
            started: Some(started),
            in_ports: AudioPorts::with_capacity(2, 1),
            out_ports: AudioPorts::with_capacity(2, 1),
            in_l: [0.0; MAX_CHUNK_FRAMES],
            in_r: [0.0; MAX_CHUNK_FRAMES],
            out_l: [0.0; MAX_CHUNK_FRAMES],
            out_r: [0.0; MAX_CHUNK_FRAMES],
            in_events: EventBuffer::with_capacity(128),
            out_events: EventBuffer::with_capacity(128),
            is_instrument: self.is_instrument,
            latency,
            steady_time: 0,
        })
    }

    pub fn deactivate_processor(&mut self, proc: ClapAudioProc) {
        if let Some(stopped) = proc.stop_for_deactivate() {
            self.instance.deactivate(stopped);
        }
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

        let (conn, screen_num) =
            RustConnection::connect(None).map_err(|e| format!("X11 connect failed: {e}"))?;
        let screen = &conn.setup().roots[screen_num];
        let outer_id = conn.generate_id().map_err(|e| format!("X11 id error: {e}"))?;
        let win_id = conn.generate_id().map_err(|e| format!("X11 child id error: {e}"))?;
        let gc = conn.generate_id().map_err(|e| format!("X11 gc id error: {e}"))?;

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
        let p_w = (size.width as u16).max(320);
        let p_h = (size.height as u16).max(200);
        let header_h = if x11_embed { WRAPPER_HEADER_H } else { 0 };

        conn.create_window(
            x11rb::COPY_DEPTH_FROM_PARENT,
            outer_id,
            screen.root,
            0,
            0,
            p_w,
            p_h.saturating_add(header_h),
            0,
            WindowClass::INPUT_OUTPUT,
            screen.root_visual,
            &CreateWindowAux::new()
                .background_pixel(WRAPPER_BG)
                .event_mask(EventMask::EXPOSURE | EventMask::STRUCTURE_NOTIFY | EventMask::BUTTON_PRESS),
        )
        .map_err(|e| format!("X11 create_window failed: {e}"))?;

        let _ = conn.create_gc(gc, outer_id, &CreateGCAux::new().foreground(WRAPPER_TEXT).background(WRAPPER_BG));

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
        let _ = conn.change_property8(
            PropMode::REPLACE,
            outer_id,
            AtomEnum::WM_NAME,
            AtomEnum::STRING,
            title.as_bytes(),
        );
        let _ = conn.change_property8(
            PropMode::REPLACE,
            outer_id,
            AtomEnum::WM_CLASS,
            AtomEnum::STRING,
            b"anti-logic\0Anti-Logic\0",
        );
        if let (Some(net_wm_name), Some(utf8_string)) = (
            conn.intern_atom(false, b"_NET_WM_NAME").ok().and_then(|c| c.reply().ok()),
            conn.intern_atom(false, b"UTF8_STRING").ok().and_then(|c| c.reply().ok()),
        ) {
            let _ = conn.change_property8(
                PropMode::REPLACE,
                outer_id,
                net_wm_name.atom,
                utf8_string.atom,
                title.as_bytes(),
            );
            if let Some(gtk_dark) = conn.intern_atom(false, b"_GTK_THEME_VARIANT").ok().and_then(|c| c.reply().ok()) {
                let _ = conn.change_property8(PropMode::REPLACE, outer_id, gtk_dark.atom, utf8_string.atom, b"dark");
            }
        }
        let wm_protocols = conn.intern_atom(false, b"WM_PROTOCOLS").ok().and_then(|c| c.reply().ok()).map(|r| r.atom);
        let wm_delete_window = conn.intern_atom(false, b"WM_DELETE_WINDOW").ok().and_then(|c| c.reply().ok()).map(|r| r.atom);
        if let (Some(proto), Some(del)) = (wm_protocols, wm_delete_window) {
            let _ = conn.change_property32(PropMode::REPLACE, outer_id, proto, AtomEnum::ATOM, &[del]);
        }
        let net_wm_state = conn.intern_atom(false, b"_NET_WM_STATE").ok().and_then(|c| c.reply().ok()).map(|r| r.atom);
        let net_wm_state_above = conn.intern_atom(false, b"_NET_WM_STATE_ABOVE").ok().and_then(|c| c.reply().ok()).map(|r| r.atom);

        let child_id = if x11_embed {
            conn.create_window(
                x11rb::COPY_DEPTH_FROM_PARENT,
                win_id,
                outer_id,
                0,
                header_h as i16,
                p_w,
                p_h,
                0,
                WindowClass::INPUT_OUTPUT,
                screen.root_visual,
                &CreateWindowAux::new()
                    .background_pixel(screen.black_pixel)
                    .event_mask(EventMask::EXPOSURE | EventMask::STRUCTURE_NOTIFY),
            )
            .map_err(|e| format!("X11 create child window failed: {e}"))?;
            let _ = conn.map_window(win_id);
            win_id
        } else {
            outer_id
        };

        let _ = conn.map_window(outer_id);
        // Phase 0 critical fix: sync X11 before plugin opens its own Xlib connection for set_parent().
        conn.sync().map_err(|e| format!("X11 sync failed: {e}"))?;

        let clap_win = Window::from_x11_handle(child_id as c_ulong);
        if x11_embed {
            unsafe { gui_ext.set_parent(&handle, clap_win) }
                .map_err(|e| format!("GUI set_parent failed: {e}"))?;
        } else {
            let _ = unsafe { gui_ext.set_transient(&handle, clap_win) };
            if let Ok(ct) = CString::new(title) {
                gui_ext.suggest_title(&handle, &ct);
            }
        }
        let _ = gui_ext.show(&handle);
        let ed = EditorWindow {
            conn,
            outer_id,
            win_id: child_id,
            gc,
            width: p_w,
            height: p_h.saturating_add(header_h),
            embedded: x11_embed,
            pinned: false,
            track_label,
            accent_rgb,
            wm_protocols,
            wm_delete_window,
            net_wm_state,
            net_wm_state_above,
            last_fd_dispatch: Instant::now(),
        };
        ed.draw_header();
        self.editor = Some(ed);
        Ok(())
    }

    /// Pump plugin main-thread callbacks, timers, throttled POSIX FDs, and wrapper X11 events.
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
        let due: Vec<TimerId> = self.instance.access_handler(|h| {
            let mut timers = h.timers.borrow_mut();
            let mut out = Vec::new();
            for (&id, entry) in timers.iter_mut() {
                if now >= entry.next_fire {
                    out.push(id);
                    entry.next_fire = now + entry.period;
                }
            }
            out
        });
        if let Some(Some(text)) = self.instance.access_shared_handler(|s| s.timer_ext.get().copied()) {
            let handle = self.instance.plugin_handle();
            for id in due {
                text.on_timer(&handle, id);
            }
        }

        let Some(ed) = self.editor.as_mut() else {
            return actions;
        };
        // Phase 0 critical fix: throttle POSIX FD dispatch (~4 ms min interval) so writable-only
        // FDs (e.g. Dexed POLLOUT) never pin a CPU core!
        let throttle_ok = ed.last_fd_dispatch.elapsed() >= Duration::from_millis(4);
        let x_fd = ed.conn.stream().as_raw_fd();
        let plugin_fds: Vec<(RawFd, FdFlags)> = if throttle_ok {
            self.instance.access_handler(|h| {
                h.fds.borrow().iter().map(|(&fd, &fl)| (fd, fl)).collect()
            })
        } else {
            Vec::new()
        };
        let mut pollfds = Vec::with_capacity(1 + plugin_fds.len());
        pollfds.push(libc::pollfd {
            fd: x_fd,
            events: libc::POLLIN,
            revents: 0,
        });
        for &(fd, flags) in &plugin_fds {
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
            pollfds.push(libc::pollfd { fd, events: ev, revents: 0 });
        }
        unsafe {
            libc::poll(pollfds.as_mut_ptr(), pollfds.len() as libc::nfds_t, 0);
        }
        if throttle_ok && !plugin_fds.is_empty() {
            ed.last_fd_dispatch = now;
            if let Some(Some(fext)) = self.instance.access_shared_handler(|s| s.posix_fd_ext.get().copied()) {
                let handle = self.instance.plugin_handle();
                for (i, &(fd, _)) in plugin_fds.iter().enumerate() {
                    let rev = pollfds[i + 1].revents;
                    if rev != 0 {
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
        }

        let mut resize_to: Option<GuiSize> = None;
        let mut need_redraw = false;
        let mut should_close = false;
        while let Ok(Some(ev)) = ed.conn.poll_for_event() {
            match ev {
                XEvent::Expose(exp) if exp.window == ed.outer_id => {
                    need_redraw = true;
                }
                XEvent::ButtonPress(bp) if bp.event == ed.outer_id && ed.embedded => {
                    let (controls, save, pin, close) = wrapper_buttons(ed.width);
                    if controls.contains(bp.event_x, bp.event_y) {
                        actions.push(EditorAction::ShowControls);
                    } else if save.contains(bp.event_x, bp.event_y) {
                        actions.push(EditorAction::SaveState);
                    } else if pin.contains(bp.event_x, bp.event_y) {
                        ed.toggle_pin();
                    } else if close.contains(bp.event_x, bp.event_y) {
                        should_close = true;
                    }
                }
                XEvent::ClientMessage(cm)
                    if cm.window == ed.outer_id
                        && Some(cm.type_) == ed.wm_protocols
                        && Some(cm.data.as_data32()[0]) == ed.wm_delete_window =>
                {
                    should_close = true;
                }
                XEvent::ConfigureNotify(cfg) if cfg.window == ed.outer_id && ed.embedded => {
                    if cfg.width != ed.width || cfg.height != ed.height {
                        ed.width = cfg.width;
                        ed.height = cfg.height;
                        need_redraw = true;
                        let child_h = cfg.height.saturating_sub(WRAPPER_HEADER_H).max(120);
                        resize_to = Some(GuiSize {
                            width: cfg.width as u32,
                            height: child_h as u32,
                        });
                    }
                }
                _ => {}
            }
        }
        if need_redraw {
            ed.draw_header();
        }
        let _ = ed.conn.flush();
        if should_close {
            self.close_editor();
            actions.push(EditorAction::Closed);
            return actions;
        }
        if let Some(req) = resize_to {
            let _ = ed.conn.configure_window(
                ed.win_id,
                &ConfigureWindowAux::new().width(req.width).height(req.height),
            );
            let _ = ed.conn.flush();
            if let Some(Some(gui_ext)) = self.instance.access_shared_handler(|s| s.gui_ext.get().copied()) {
                let handle = self.instance.plugin_handle();
                if gui_ext.can_resize(&handle) {
                    let adj = gui_ext.adjust_size(&handle, req).unwrap_or(req);
                    let _ = gui_ext.set_size(&handle, adj);
                    let _ = ed.conn.configure_window(
                        ed.win_id,
                        &ConfigureWindowAux::new().width(adj.width).height(adj.height),
                    );
                    let _ = ed.conn.flush();
                }
            }
        }
        actions
    }

    pub fn close_editor(&mut self) {
        if let Some(ed) = self.editor.take() {
            if let Some(Some(gui_ext)) = self.instance.access_shared_handler(|s| s.gui_ext.get().copied()) {
                let handle = self.instance.plugin_handle();
                let _ = gui_ext.hide(&handle);
                gui_ext.destroy(&handle);
            }
            let _ = ed.conn.free_gc(ed.gc);
            if ed.win_id != ed.outer_id {
                let _ = ed.conn.destroy_window(ed.win_id);
            }
            let _ = ed.conn.destroy_window(ed.outer_id);
            let _ = ed.conn.flush();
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
