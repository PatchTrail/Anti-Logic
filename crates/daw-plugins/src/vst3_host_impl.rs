//! Linux VST3 plugin host wrapper built on `vst3-host 0.13.1` (MIT) and shared `x11_wrapper`.
//!
//! Uses `Vst3Host` in-process (matching `ClapHostedInstance`) with `ControlLink` for lock-free
//! main-thread parameter/state/editor access while `Vst3AudioProc` runs inside `daw-engine`.

use crate::EditorAction;
use crate::host::ClapParamInfo;
#[cfg(windows)]
use crate::win32_window::PluginWindow;
#[cfg(unix)]
use crate::x11_wrapper::X11WrapperWindow;
use daw_engine::{ExternalAudioProcessor, MAX_CHUNK_FRAMES};
use std::path::Path;
#[cfg(any(unix, windows))]
use vst3_host::WindowHandle;
use vst3_host::{AudioBuffers, ControlLink, MidiChannel, MidiEvent, Plugin, Vst3Host};

/// Make every buffer `n` silent frames long. The plugin processes as many frames as the buffers are
/// long, whatever `block_size` says. They were made for MAX_CHUNK_FRAMES, so this never allocates.
fn silent_frames(bufs: &mut AudioBuffers, n: usize) {
    bufs.block_size = n;
    for buf in bufs.inputs.iter_mut().chain(&mut bufs.outputs) {
        buf.clear();
        buf.resize(n, 0.0);
    }
}

/// Real-time audio processor handed to `daw-engine` (implements `ExternalAudioProcessor`).
pub struct Vst3AudioProc {
    plugin: Plugin,
    bufs: AudioBuffers,
    is_instrument: bool,
    latency: u32,
    sample_rate: f64,
    last_playing: Option<bool>,
    last_tempo: f64,
    last_ts_num: i32,
    last_ts_den: i32,
    beat: Option<f64>,
    /// The plugin's main input and output have only one channel.
    mono_in: bool,
    mono_out: bool,
}

impl Vst3AudioProc {
    fn new(plugin: Plugin, sample_rate: u32, is_instrument: bool) -> Self {
        let latency = plugin.latency_samples();
        let in_ch = if is_instrument { 0 } else { 2 };
        let layout = plugin.audio_bus_layout().ok();
        let mono = |buses: Option<&Vec<vst3_host::AudioBusConfig>>| {
            buses.is_some_and(|b| b.iter().find(|b| b.active).is_some_and(|b| b.channel_count == 1))
        };
        let mono_in = mono(layout.as_ref().map(|l| &l.inputs));
        let mono_out = mono(layout.as_ref().map(|l| &l.outputs));
        let bufs = AudioBuffers::new(in_ch, 2, MAX_CHUNK_FRAMES, sample_rate as f64);
        Self {
            plugin,
            bufs,
            is_instrument,
            latency,
            sample_rate: sample_rate.max(1) as f64,
            last_playing: None,
            last_tempo: 0.0,
            last_ts_num: 4,
            last_ts_den: 4,
            beat: None,
            mono_in,
            mono_out,
        }
    }
}

impl ExternalAudioProcessor for Vst3AudioProc {
    fn note_on(&mut self, pitch: u8, velocity: u8) {
        let _ = self.plugin.send_midi_event_at(
            MidiEvent::NoteOn {
                channel: MidiChannel::Ch1,
                note: pitch,
                velocity: velocity.max(1),
            },
            0,
        );
    }

    fn note_off(&mut self, pitch: u8) {
        let _ = self.plugin.send_midi_event_at(
            MidiEvent::NoteOff {
                channel: MidiChannel::Ch1,
                note: pitch,
                velocity: 0,
            },
            0,
        );
    }

    fn pitch_bend(&mut self, value: i16) {
        let mapped = (value as i32 + 8192).clamp(0, 16_383) as u16;
        let _ = self.plugin.send_midi_event_at(
            MidiEvent::PitchBend {
                channel: MidiChannel::Ch1,
                value: mapped,
            },
            0,
        );
    }

    fn control_change(&mut self, cc: u8, value: u8) {
        let event = MidiEvent::ControlChange { channel: MidiChannel::Ch1, controller: cc & 0x7F, value: value & 0x7F };
        let _ = self.plugin.send_midi_event_at(event, 0);
    }

    fn set_param(&mut self, param_id: u32, value: f64) {
        let _ = self.plugin.set_parameter(param_id, value.clamp(0.0, 1.0));
    }

    fn all_notes_off(&mut self) {
        let _ = self.plugin.midi_panic();
    }

    fn reset(&mut self) {
        let _ = self.plugin.reset_processing();
    }

    fn set_beat(&mut self, quarter_notes: f64) {
        self.beat = Some(quarter_notes);
    }

    fn set_time_signature(&mut self, num: u16, den: u16) {
        let n = num.max(1) as i32;
        let d = match den {
            1 | 2 | 4 | 8 | 16 | 32 => den as i32,
            _ => 4,
        };
        if n != self.last_ts_num || d != self.last_ts_den {
            self.last_ts_num = n;
            self.last_ts_den = d;
            let _ = self.plugin.set_time_signature(n, d);
        }
    }

    fn process(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        is_playing: bool,
        sample_pos: u64,
        tempo_bpm: f64,
    ) {
        let n = left.len().min(right.len()).min(MAX_CHUNK_FRAMES);
        if n == 0 {
            return;
        }
        if self.last_playing != Some(is_playing) {
            self.last_playing = Some(is_playing);
            let _ = self.plugin.set_playing(is_playing);
        }
        let bpm = tempo_bpm.max(1.0);
        if bpm.is_finite() && (bpm - self.last_tempo).abs() > 1e-4 {
            self.last_tempo = bpm;
            let _ = self.plugin.set_tempo(bpm);
        }
        let quarter_notes = self.beat.take().unwrap_or((sample_pos as f64 / self.sample_rate) * bpm / 60.0);
        if quarter_notes.is_finite() {
            let _ = self.plugin.set_transport_position(vst3_host::TransportPosition {
                samples: sample_pos as i64,
                quarter_notes,
            });
        }
        silent_frames(&mut self.bufs, n);
        if !self.is_instrument && self.bufs.inputs.len() >= 2 {
            let [l, r, ..] = &mut self.bufs.inputs[..] else { return };
            crate::to_plugin(&left[..n], &right[..n], l, (!self.mono_in).then_some(r));
        }
        if self.plugin.process_audio(&mut self.bufs).is_ok() && self.bufs.outputs.len() >= 2 {
            let out_r = &self.bufs.outputs[usize::from(!self.mono_out)];
            crate::from_plugin(&self.bufs.outputs[0], out_r, &mut left[..n], &mut right[..n], self.is_instrument);
        }
    }

    fn latency_samples(&self) -> u32 {
        self.latency
    }
}

/// Main-thread owner of a VST3 plugin's `ControlLink` and optional shared X11 wrapper window.
pub struct Vst3HostedInstance {
    link: ControlLink,
    pub plugin_id: String,
    pub plugin_name: String,
    pub is_instrument: bool,
    pub latency: u32,
    #[cfg(unix)]
    editor: Option<X11WrapperWindow>,
    #[cfg(windows)]
    editor: Option<PluginWindow>,
}

impl Vst3HostedInstance {
    /// Load, restore optional saved state, activate processing, and split into `(main_thread, audio_proc)`.
    pub fn load_split(
        path: &Path,
        plugin_id: &str,
        plugin_name: &str,
        is_instrument: bool,
        sample_rate: u32,
        saved_state: &[u8],
        offline: bool,
    ) -> Result<(Self, Vst3AudioProc), String> {
        let mut host = Vst3Host::builder()
            .sample_rate(sample_rate as f64)
            .block_size(MAX_CHUNK_FRAMES)
            .with_process_isolation(false)
            .build()
            .map_err(|e| format!("VST3 host init failed: {e}"))?;
        // One file can hold several plugins: ask for the one that was chosen.
        let class = plugin_id.strip_prefix("vst3:").unwrap_or_default();
        let has_class = || {
            vst3_host::discovery::list_plugin_classes(path)
                .is_ok_and(|f| f.classes.iter().any(|c| c.class_id.eq_ignore_ascii_case(class)))
        };
        let loaded = if !class.is_empty() && has_class() {
            host.load_plugin_class(path, class)
        } else {
            host.load_plugin(path)
        };
        let mut plugin = loaded
            .map_err(|e| format!("Failed to load VST3 {}: {e}", path.display()))?;
        if !saved_state.is_empty() {
            let _ = plugin.load_state(saved_state);
        }
        if offline {
            let _ = plugin.set_process_mode(vst3_host::ProcessMode::Offline);
        }
        plugin
            .start_processing()
            .map_err(|e| format!("Failed to start VST3 {plugin_name}: {e}"))?;
        let link = plugin
            .control_link()
            .ok_or_else(|| format!("VST3 {plugin_name} exposed no control link"))?;
        let latency = plugin.latency_samples();
        let proc = Vst3AudioProc::new(plugin, sample_rate, is_instrument);
        let inst = Self {
            link,
            plugin_id: plugin_id.to_string(),
            plugin_name: plugin_name.to_string(),
            is_instrument,
            latency,
            #[cfg(any(unix, windows))]
            editor: None,
        };
        Ok((inst, proc))
    }

    pub fn params(&mut self, max_count: usize) -> Vec<ClapParamInfo> {
        let Ok(list) = self.link.get_parameters() else {
            return Vec::new();
        };
        list.into_iter()
            .take(max_count)
            .map(|p| ClapParamInfo {
                id: p.id,
                name: p.name,
                min: p.min,
                max: p.max,
                default: p.default,
                current: p.value,
            })
            .collect()
    }

    /// The new latency, when the plugin said that it changed.
    pub fn latency_change(&mut self) -> Option<u32> {
        if !self.link.take_restart_flags().latency_changed() {
            return None;
        }
        self.latency = self.link.latency_samples()?;
        Some(self.latency)
    }

    pub fn save_state(&mut self) -> Result<Vec<u8>, String> {
        self.link
            .save_state()
            .map_err(|e| format!("VST3 state save failed for {}: {e}", self.plugin_name))
    }

    #[cfg(windows)]
    pub fn open_editor_with_meta(&mut self, track_name: &str, _accent_rgb: u32) -> Result<(), String> {
        if self.editor.is_some() {
            return Ok(());
        }
        let window = PluginWindow::new(&crate::window_title(&self.plugin_name, track_name), 900, 560)?;
        // SAFETY: `close_editor` detaches the plugin before the window is dropped.
        let handle = unsafe { WindowHandle::from_hwnd(window.handle()) };
        self.link
            .open_editor(handle)
            .map_err(|e| format!("VST3 GUI open failed for {}: {e}", self.plugin_name))?;
        let _ = self.link.set_editor_scale_factor(window.scale());
        if let Some(Ok((w, h))) = self.link.editor_size()
            && w > 0
            && h > 0
        {
            window.fit(w as u32, h as u32);
        }
        window.show();
        self.editor = Some(window);
        Ok(())
    }

    #[cfg(unix)]
    pub fn open_editor_with_meta(&mut self, track_name: &str, accent_rgb: u32) -> Result<(), String> {
        if self.editor.is_some() {
            return Ok(());
        }
        let track_label = if track_name.trim().is_empty() {
            format!("ANTI-LOGIC  |  {}  [VST3]", self.plugin_name)
        } else {
            format!("ANTI-LOGIC  |  {}  -  {}  [VST3]", track_name.trim(), self.plugin_name)
        };
        let title = if track_name.trim().is_empty() {
            format!("Anti-Logic - {} [VST3]", self.plugin_name)
        } else {
            format!("Anti-Logic - {} ({}) [VST3]", self.plugin_name, track_name.trim())
        };
        let mut ed = X11WrapperWindow::open(&title, track_label, accent_rgb, 900, 560, true)?;
        let handle = WindowHandle::from_x11(ed.child_window_id());
        if let Err(e) = self.link.open_editor(handle) {
            ed.close();
            return Err(format!("VST3 GUI open failed for {}: {e}", self.plugin_name));
        }
        if let Some(Ok((w, h))) = self.link.editor_size()
            && w >= 200
            && h >= 120
        {
            ed.resize_to_plugin(w as u16, h as u16);
        }
        self.editor = Some(ed);
        Ok(())
    }

    #[cfg(windows)]
    pub fn poll_editor(&mut self) -> Vec<EditorAction> {
        let _ = self.link.service();
        let Some(window) = &self.editor else {
            return Vec::new();
        };
        if window.take_close() {
            self.close_editor();
            return vec![EditorAction::Closed];
        }
        if let Some((w, h)) = self.link.take_editor_resize_request()
            && w > 0
            && h > 0
        {
            window.fit(w as u32, h as u32);
        }
        Vec::new()
    }

    #[cfg(unix)]
    pub fn poll_editor(&mut self) -> Vec<EditorAction> {
        let mut actions = Vec::new();
        // Drive Linux IRunLoop timers & FDs so VSTGUI editors paint and respond cleanly.
        self.link.service_run_loop();
        let _ = self.link.service();

        let Some(ed) = self.editor.as_mut() else {
            return actions;
        };
        if let Some((rw, rh)) = self.link.take_editor_resize_request()
            && rw >= 200
            && rh >= 120
        {
            ed.resize_to_plugin(rw as u16, rh as u16);
        }
        let outcome = ed.poll_events(&[]);
        actions.extend(outcome.actions);
        if outcome.should_close {
            self.close_editor();
            actions.push(EditorAction::Closed);
            return actions;
        }
        if let Some((w, h)) = outcome.resize_to {
            ed.resize_child(w, h);
        }
        actions
    }

    pub fn close_editor(&mut self) {
        #[cfg(any(unix, windows))]
        if let Some(ed) = self.editor.take() {
            let _ = self.link.close_editor();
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

impl Drop for Vst3HostedInstance {
    fn drop(&mut self) {
        self.close_editor();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugins_get_exactly_the_frames_of_the_block() {
        let mut bufs = vst3_host::AudioBuffers::new(2, 2, daw_engine::MAX_CHUNK_FRAMES, 48_000.0);
        let place = bufs.outputs[0].as_ptr();
        for n in [256, 1, 100, 256] {
            super::silent_frames(&mut bufs, n);
            assert!(bufs.inputs.iter().chain(&bufs.outputs).all(|b| b.len() == n));
            bufs.outputs[0].fill(1.0);
        }
        assert_eq!(bufs.outputs[0].as_ptr(), place); // not allocated again
    }

    #[test]
    fn vst3_round_trip_if_installed() {
        let dexed = Path::new("/usr/lib/vst3/Dexed.vst3");
        let hall = Path::new("/usr/lib/vst3/DragonflyHallReverb.vst3");
        if !dexed.exists() || !hall.exists() {
            return;
        }
        let (mut synth, mut synth_proc) =
            Vst3HostedInstance::load_split(dexed, "vst3.dexed", "Dexed", true, 48_000, &[], false)
                .expect("load Dexed VST3");
        assert!(!synth.params(16).is_empty(), "Dexed VST3 should expose params");
        synth_proc.note_on(60, 100);
        let mut l = [0.0f32; MAX_CHUNK_FRAMES];
        let mut r = [0.0f32; MAX_CHUNK_FRAMES];
        let mut energy = 0.0f32;
        for _ in 0..24 {
            l.fill(0.0);
            r.fill(0.0);
            synth_proc.process(&mut l, &mut r, true, 0, 120.0);
            energy += l.iter().map(|s| s * s).sum::<f32>();
        }
        assert!(energy > 1e-4, "Dexed VST3 should generate audio after NoteOn (energy={energy})");
        let state = synth.save_state().expect("save Dexed VST3 state");
        assert!(!state.is_empty(), "saved VST3 state should be non-empty");

        let (mut fx, mut fx_proc) =
            Vst3HostedInstance::load_split(hall, "vst3.hall", "Dragonfly Hall Reverb", false, 48_000, &[], false)
                .expect("load Dragonfly Hall VST3");
        assert!(!fx.params(16).is_empty(), "Dragonfly Hall VST3 should expose params");
        fx_proc.set_time_signature(3, 4);
        l[0] = 0.8;
        r[0] = 0.8;
        fx_proc.process(&mut l, &mut r, true, 0, 120.0);
        fx_proc.set_time_signature(7, 8);
        let mut fx_energy = 0.0f32;
        for blk in 0..8u64 {
            l.fill(0.0);
            r.fill(0.0);
            fx_proc.process(&mut l, &mut r, true, (blk + 1) * MAX_CHUNK_FRAMES as u64, 140.0);
            fx_energy += l.iter().map(|s| s * s).sum::<f32>();
        }
        assert!(fx_energy > 1e-6, "Dragonfly Hall VST3 should produce reverb tail (energy={fx_energy})");
        let _ = fx.save_state();
    }
}
