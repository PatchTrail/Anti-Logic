//! Anti-Logic — Cohesive Logic Pro-inspired dark studio composition environment
//! (timeline with cached layers & inline M/S, auto-framed piano roll + drum lanes,
//! automation curves, instrument & FX smart controls, CLAP & VST3 hosting, atomic project I/O).

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod agent_api;
mod agent_edits;
mod ai_task;
mod free_plugins;
mod poly_notes;
mod agent_bridge;
mod app_canvas;
mod render_plugins;
mod arm;
mod app_devices;
mod app_io;
mod app_mic;
mod app_tracks;
mod audio_files;
use app_devices::load_external_plugin;
mod clean_vocal;
mod clip_ops;
mod clip_speed;
mod export_job;
mod headless;
mod automation_view;
mod chords;
mod clap_browser;
mod config;
mod freeze;
mod mixer;
mod icons;
mod keyboard;
mod keymap;
mod keys_strip;
mod kit_library;
mod kits;
mod looper;
mod manual;
mod midi_input;
mod midi_io;
mod takes;
mod templates;
mod neural_models;
mod neural_worker;
mod piano_roll;
mod project_io;
mod settings;
mod theme;
mod timeline;
mod tour;
mod types;
mod v2_actions;
mod waveform_view;
mod views;
mod widgets;

use daw_audio::AudioHost;
use daw_core::{
    Asset, AssetId, AssetKind, AssetLocation, AutomationCurve, AutomationLane, AutomationPoint,
    Clip, ClipId, DRUM_BANK_B_BASE_NOTE, DRUM_BASE_NOTE, DRUM_PAD_COUNT, Device, DeviceId,
    DeviceKind, DrumPadParamId, EffectParams,
    IdGen, MidiNote, NoteId, ParamId, PluginFormat, Project, SOUNDFONT_PARAMS, SYNTH_PARAMS,
    SYNTH_WAVEFORMS, SoundFontParamId, SynthParamId, SynthParams, TICKS_PER_QUARTER, TempoEvent,
    TempoMap, Tick, Track, TrackId, UndoStack, ticks_per_bar,
};
use daw_engine::{
    ArrangementSnapshot, AudioBuffer, BuiltinEffectDsp, DrumSampler, ExternalAudioProcessor,
    LiveMidiMsg, LiveProcessorPayload, PadBuffer, SubtractiveSynth, TransportCmd,
};
use daw_plugins::{
    ClapHostedInstance, ClapParamInfo, EditorAction, HostedPlugin, Lv2HostedInstance, ScannedPlugin,
    Vst3HostedInstance,
};
use automation_view::{AutomationCanvas, AutomationMsg};
use icons::{IconKind, icon};
use iced::event::{self, Event};
use iced::keyboard::Event as KbEvent;
use iced::mouse;
use iced::widget::canvas::Cache;
use iced::widget::canvas::Canvas;
use iced::widget::{
    Stack, button, container, image, mouse_area, pick_list, row, scrollable, slider, space,
    text, text_input,
};
use iced::window::Event as WinEvent;
use iced::{Element, Length, Point, Size, Subscription};
use headless::{run_headless_bounce, run_headless_soak};
use keyboard::{DrumKeyAction, KeyAction, TypingKeyboard};
use types::*;
use widgets::*;
use keys_strip::{KeysStripCanvas, KeysStripMsg};
use piano_roll::{PianoRollCanvas, PianoRollMsg};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use timeline::{TimelineCanvas, TimelineMsg, TimelineOverviewCanvas, WaveformPeaks};

const DEFAULT_SR: u32 = 48_000;
const DEFAULT_BUFFER: u32 = 128;


/// Notices when the computer cannot keep up, because the meters do not show it.
#[derive(Default)]
struct DropoutWatch {
    seen: u64,
    since: Option<(Instant, u64)>,
    warned: Option<Instant>,
}

impl DropoutWatch {
    /// How many there were, if it is time to say something: several within a few seconds, and
    /// not again for a minute. `total` may also start over when the audio device is reopened.
    fn check(&mut self, total: u64, playing: bool, now: Instant) -> Option<u64> {
        let new = total.saturating_sub(self.seen);
        self.seen = total;
        if !playing {
            self.since = None;
            return None;
        }
        if self.since.is_some_and(|(t, _)| now.duration_since(t).as_secs() >= 10) {
            self.since = None;
        }
        if new == 0 {
            return None;
        }
        let (start, count) = self.since.unwrap_or((now, 0));
        let count = count + new;
        self.since = Some((start, count));
        if count < 3 || self.warned.is_some_and(|t| now.duration_since(t).as_secs() < 60) {
            return None;
        }
        self.warned = Some(now);
        Some(count)
    }
}

struct TaktApp {
    project: Project,
    project_folder: Option<PathBuf>,
    project_file: Option<PathBuf>,
    ids: IdGen,
    undo: UndoStack,
    audio: Option<AudioHost>,
    kb: TypingKeyboard,
    playing: bool,
    recording: bool,
    playhead_samples: u64,
    peak_l: f32,
    peak_r: f32,
    lufs: f32,
    lufs_now: f32,
    audio_helpers: u32,
    /// Where the AI Bridge wants a picture of the window.
    screenshot_to: Option<(PathBuf, std::sync::mpsc::Sender<(u16, serde_json::Value)>)>,
    true_peak: f32,
    cpu_load: f32,
    xruns: u64,
    dropouts: DropoutWatch,
    status_line: String,
    notice: String,
    selected_track: Option<TrackId>,
    /// Tracks with the record dot on: at most one that plays notes and one audio track.
    armed_tracks: Vec<TrackId>,
    asio_drivers: Vec<String>,
    /// Live notes that sound now, and the track each was sent to.
    live_notes: HashMap<u8, TrackId>,
    selected_clip: Option<ClipId>,
    selected_notes: HashSet<NoteId>,
    piano_isolate_notes: bool,
    piano_px_per_beat: f32,
    piano_pitch_span: i32,
    kb_modifiers: iced::keyboard::Modifiers,
    selected_drum_pad: u8,
    drum_active_bank_b: bool,
    inspector_open: bool,
    drawer_open: bool,
    inspector_mode: PanelMode,
    editor_mode: PanelMode,
    inspector_w: f32,
    drawer_ratio: f32,
    win_size: Size,
    drag_handle: DragHandle,
    drag_start_pos: Point,
    drag_start_val: (f32, f32, f32, f32),
    cursor_pos: Point,
    manual_open: bool,
    tour_state: tour::TourState,
    listening_shortcut: Option<keymap::ShortcutAction>,
    manual_section: manual::ManualSection,
    settings_open: bool,
    settings_tab: SettingsTab,
    file_menu_open: bool,
    recent_menu_open: bool,
    clip_menu: Option<(TrackId, ClipId, f32, f32)>,
    app_config: config::AppConfig,
    keymap: keymap::KeyMap,
    installed_models: Vec<neural_models::InstalledModel>,
    chord_mood: chords::ChordMoodPreset,
    missing_assets: Vec<String>,
    layout_name_draft: String,
    plugin_path_draft: String,
    keys_strip_open: bool,
    looper_open: bool,
    looper_bars: u8,
    mic_bar_open: bool,
    mic_armed: bool,
    mic_monitor_on: bool,
    mic_live_bins: Vec<f32>,
    mic_input: Option<daw_audio::AudioInputRecorder>,
    mic_devices: Vec<String>,
    mic_level: f32,
    mic_peak_hold: f32,
    mic_rec_active: bool,
    mic_rec_start_tick: Tick,
    /// The loop at the moment recording began, in samples.
    mic_rec_loop: Option<(u64, u64)>,
    mic_rec_target_track: Option<TrackId>,
    mic_auto_created_track: Option<TrackId>,
    mic_rec_buffer: Vec<f32>,
    mic_rec_sr: u32,
    mic_rec_channels: u16,
    mic_rec_dropped: u64,
    mic_take_counter: u32,
    metronome_on: bool,
    quantize_idx: usize,
    prev_melodic_oct: Option<i8>,
    last_note_label: String,
    clap_browser_open: bool,
    free_plugins_open: bool,
    clap_browser_search: String,
    clap_browser_format: Option<PluginFormat>,
    clap_param_filter: String,
    clap_show_all_params: bool,
    fx_scope_master: bool,
    drawer_tab: DrawerTab,
    piano_low_pitch: i32,
    piano_scroll_x_beats: f32,
    piano_follow_playhead: bool,
    timeline_follow_playhead: bool,
    scroll_x_beats: f32,
    scroll_y_px: f32,
    px_per_beat: f32,
    grid_cache: Cache,
    clips_cache: Cache,
    peaks: HashMap<AssetId, WaveformPeaks>,
    audio_assets: HashMap<AssetId, AudioBuffer>,
    soundfonts: HashMap<AssetId, Arc<rustysynth::SoundFont>>,
    scanned_plugins: Vec<ScannedPlugin>,
    plugin_scan_rx: Option<std::sync::mpsc::Receiver<(Vec<ScannedPlugin>, Vec<String>)>>,
    /// Plugins that the last scan could not use, and why.
    plugin_scan_failures: Vec<String>,
    save_dialog_rx: Option<std::sync::mpsc::Receiver<Option<PathBuf>>>,
    bounce_dialog_rx: Option<std::sync::mpsc::Receiver<Option<PathBuf>>>,
    share_dialog_rx: Option<std::sync::mpsc::Receiver<Option<PathBuf>>>,
    export_job: Option<export_job::ExportJob>,
    track_peaks: HashMap<TrackId, f32>,
    ai_task: Option<ai_task::AiTask>,
    speed_draft: Option<clip_speed::SpeedDraft>,
    midi_inputs: Option<midi_input::MidiInputs>,
    last_task_notice: String,
    /// Result of the last export, for the AI Bridge.
    last_export: Option<serde_json::Value>,
    /// Plugin settings as they were when its window opened; formats that do not announce changes.
    editor_baselines: HashMap<DeviceId, Vec<u8>>,
    agent_bridge: Option<agent_bridge::AgentBridgeHandle>,
    agent_bridge_error: Option<String>,
    clap_instances: HashMap<DeviceId, HostedPlugin>,
    /// Plugins being switched off and on, because they asked for it.
    restarting: Vec<DeviceId>,
    render_plugins: render_plugins::RenderPlugins,
    /// When to read the knobs of open plugin windows again.
    next_knob_check: Instant,
    clap_params: HashMap<DeviceId, Vec<ClapParamInfo>>,
    device_latencies: HashMap<DeviceId, u32>,
    /// How far the sound is behind the playhead (delay compensation), in samples.
    song_latency: u64,
    /// Installed plugins of this song that did not start, and why.
    plugin_errors: HashMap<DeviceId, String>,
    auto_scope: AutomationScope,
    auto_target_idx: usize,
    auto_clip_target_idx: usize,
    clip_preview_raw: bool,
    auto_curve: AutomationCurve,
    tempo_map: TempoMap,
    bpm_draft: String,
    track_name_draft: String,
    logo_handle: image::Handle,
    recording_notes: HashMap<u8, (ClipId, Tick, u8)>, // pitch -> (clip, start_tick, vel)
    /// Pitch wheel movements (song position, value) not yet written into `recording_clip`.
    recording_wheel: Vec<(Tick, i16)>,
    wheel_held: bool,
    /// The clip the last note was recorded into.
    recording_clip: Option<ClipId>,
    sample_rate: u32,
    pending_recovery: Option<PathBuf>,
    close_confirm_open: bool,
    pending_action: Option<PendingDiscardAction>,
    text_focus: [bool; 4],
    last_autosave: Instant,
    dirty: bool,
}

impl TaktApp {
    fn new() -> Self {
        Self::new_with_open(None)
    }

    fn new_with_open(open_folder: Option<PathBuf>) -> Self {
        Self::new_with_options(open_folder, None)
    }

    fn new_with_options(open_folder: Option<PathBuf>, cli_agent_port: Option<u16>) -> Self {
        let mut app_config = config::load_config();
        let project = Project::new_starter();
        let ids = project.next_id_gen();
        let selected_track = project.tracks.first().map(|t| t.id);
        let selected_clip = project
            .tracks
            .first()
            .and_then(|t| t.clips.first())
            .map(|c| c.id());
        let track_name_draft = project
            .tracks
            .first()
            .map(|t| t.name.clone())
            .unwrap_or_default();
        let tempo_map = project.build_tempo_map();
        let bpm_draft = looper::bpm_text(tempo_map.initial_bpm());

        let req_sr = app_config.sample_rate.max(8_000);
        let snap = Arc::new(ArrangementSnapshot::compile(
            &project,
            req_sr,
            &HashMap::new(),
            &HashMap::new(),
        ));
        let mut sound_notice = String::new();
        if app_config.asio_starting {
            app_config.asio_starting = false;
            if let Some(driver) = app_config.asio_driver.take() {
                sound_notice = format!("'{driver}' did not work last time, so Windows sound is used. You can choose it again in Prefs > Audio & Theme.");
            }
            let _ = config::save_config(&app_config);
        }
        if app_config.asio_driver.is_some() {
            app_config.asio_starting = true; // cleared once sound is running
            let _ = config::save_config(&app_config);
        }
        let asio = app_config.asio_driver.as_deref();
        let (audio, status_line, sample_rate) = match AudioHost::start_with(asio, req_sr, app_config.buffer_size, snap) {
            Ok(mut host) => {
                if let (Some(driver), Some(why)) = (asio, host.fallback_reason()) {
                    sound_notice = format!("Windows sound is used, because '{driver}' did not start: {why}");
                }
                let info = host.info();
                let actual_sr = info.sample_rate.max(8_000);
                if actual_sr != req_sr {
                    // Stream negotiated a different rate (e.g. PipeWire forced 48 kHz); recompile immediately.
                    host.send_snapshot(Arc::new(ArrangementSnapshot::compile(
                        &project,
                        actual_sr,
                        &HashMap::new(),
                        &HashMap::new(),
                    )));
                }
                let st = format!(
                    "{} {}Hz/{}f",
                    info.host_name, actual_sr, info.requested_buffer
                );
                (Some(host), st, actual_sr)
            }
            Err(e) => (None, format!("Audio offline: {e}"), req_sr),
        };
        // Also offered when a project was opened directly: the crashed session's work must not be
        // silently replaced by this session's autosaves.
        let pending_recovery = project_io::find_recovery_file(&project_io::default_autosave_dir());
        if open_folder.is_none() {
            let _ = project_io::prune_default_stale_sessions(None);
        }

        let installed_models = app_config
            .neural_models_dir
            .as_deref()
            .map(neural_models::scan_models_dir)
            .unwrap_or_default();
        let mut kb = TypingKeyboard::default();
        kb.split_numpad_banks = app_config.drum_split_numpad_banks;
        let mut app = Self {
            project,
            project_folder: None,
            project_file: None,
            ids,
            undo: UndoStack::new(),
            audio,
            kb,
            playing: false,
            recording: false,
            playhead_samples: 0,
            peak_l: 0.0,
            peak_r: 0.0,
            lufs: daw_engine::SILENCE_LUFS,
            lufs_now: daw_engine::SILENCE_LUFS,
            audio_helpers: 0,
            screenshot_to: None,
            true_peak: 0.0,
            cpu_load: 0.0,
            xruns: 0,
            dropouts: DropoutWatch::default(),
            status_line,
            notice: sound_notice,
            selected_track,
            armed_tracks: Vec::new(),
            asio_drivers: daw_audio::list_asio_drivers(),
            live_notes: HashMap::new(),
            selected_clip,
            selected_notes: HashSet::new(),
            piano_isolate_notes: false,
            piano_px_per_beat: 74.0,
            piano_pitch_span: 28,
            kb_modifiers: iced::keyboard::Modifiers::empty(),
            selected_drum_pad: 0,
            drum_active_bank_b: false,
            inspector_open: true,
            drawer_open: true,
            inspector_mode: PanelMode::Docked,
            editor_mode: PanelMode::Docked,
            inspector_w: 248.0,
            drawer_ratio: 0.58,
            win_size: Size::new(1440.0, 860.0),
            drag_handle: DragHandle::None,
            drag_start_pos: Point::ORIGIN,
            drag_start_val: (0.0, 0.0, 0.0, 0.0),
            cursor_pos: Point::ORIGIN,
            manual_open: false,
            tour_state: if open_folder.is_none() && !app_config.onboarding_complete {
                tour::TourState::WelcomePrompt
            } else {
                tour::TourState::Inactive
            },
            listening_shortcut: None,
            manual_section: manual::ManualSection::Layout,
            settings_open: false,
            settings_tab: SettingsTab::Audio,
            file_menu_open: false,
            recent_menu_open: false,
            clip_menu: None,
            keys_strip_open: app_config.keys_strip_open,
            looper_open: app_config.looper_open,
            looper_bars: app_config.default_looper_bars.clamp(1, 16),
            mic_bar_open: false,
            mic_armed: false,
            mic_monitor_on: false,
            mic_live_bins: Vec::new(),
            mic_input: None,
            mic_devices: vec!["System Default".into()],
            mic_level: 0.0,
            mic_peak_hold: 0.0,
            mic_rec_active: false,
            mic_rec_start_tick: Tick::ZERO,
            mic_rec_loop: None,
            mic_rec_target_track: None,
            mic_auto_created_track: None,
            mic_rec_buffer: Vec::new(),
            mic_rec_sr: sample_rate,
            mic_rec_channels: 1,
            mic_rec_dropped: 0,
            mic_take_counter: 0,
            metronome_on: false,
            quantize_idx: app_config.default_quantize_idx.min(looper::QUANTIZE_OPTIONS.len().saturating_sub(1)),
            app_config,
            keymap: keymap::load_keymap(),
            installed_models,
            chord_mood: chords::ChordMoodPreset::DMajorMelancholy,
            missing_assets: Vec::new(),
            layout_name_draft: String::new(),
            plugin_path_draft: String::new(),
            prev_melodic_oct: None,
            last_note_label: "--".into(),
            clap_browser_open: false,
            clap_browser_search: String::new(),
            clap_browser_format: None,
            free_plugins_open: false,
            clap_param_filter: String::new(),
            clap_show_all_params: false,
            fx_scope_master: false,
            drawer_tab: DrawerTab::PianoRoll,
            piano_low_pitch: 48,
            piano_scroll_x_beats: 0.0,
            piano_follow_playhead: true,
            timeline_follow_playhead: true,
            scroll_x_beats: 0.0,
            scroll_y_px: 0.0,
            px_per_beat: 52.0,
            grid_cache: Cache::default(),
            clips_cache: Cache::default(),
            peaks: HashMap::new(),
            audio_assets: HashMap::new(),
            soundfonts: HashMap::new(),
            scanned_plugins: config::load_plugin_cache(),
            plugin_scan_rx: None,
            plugin_scan_failures: Vec::new(),
            save_dialog_rx: None,
            bounce_dialog_rx: None,
            share_dialog_rx: None,
            export_job: None,
            track_peaks: HashMap::new(),
            ai_task: None,
            speed_draft: None,
            midi_inputs: None,
            last_task_notice: String::new(),
            last_export: None,
            editor_baselines: HashMap::new(),
            agent_bridge: None,
            agent_bridge_error: None,
            clap_instances: HashMap::new(),
            restarting: Vec::new(),
            render_plugins: render_plugins::RenderPlugins::new(),
            next_knob_check: Instant::now(),
            clap_params: HashMap::new(),
            device_latencies: HashMap::new(),
            song_latency: 0,
            plugin_errors: HashMap::new(),
            auto_scope: AutomationScope::Track,
            auto_target_idx: 0,
            auto_clip_target_idx: 0,
            clip_preview_raw: false,
            auto_curve: AutomationCurve::Linear,
            tempo_map,
            bpm_draft,
            track_name_draft,
            logo_handle: image::Handle::from_rgba(
                32,
                32,
                include_bytes!("../../../assets/branding/emblem-32.rgba").to_vec(),
            ),
            recording_notes: HashMap::new(),
            recording_wheel: Vec::new(),
            wheel_held: false,
            recording_clip: None,
            sample_rate,
            pending_recovery,
            close_confirm_open: false,
            pending_action: None,
            text_focus: [false; 4],
            last_autosave: Instant::now(),
            dirty: false,
        };
        if let Some(target) = open_folder {
            app.load_folder(&target);
        } else {
            match app.app_config.startup_mode {
                config::StartupProjectMode::Demo => app.load_bundled_demo(),
                config::StartupProjectMode::Blank => app.force_new_project(),
            }
        }
        if app.scanned_plugins.is_empty() && audio_files::has_active_external_plugins(&app.project) {
            app.start_plugin_scan();
        }
        if let Some(port) = cli_agent_port {
            let tok = std::env::var("ANTI_LOGIC_AGENT_TOKEN")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(config::generate_agent_token);
            app.start_agent_bridge_cli(port, tok);
        } else {
            app.sync_agent_bridge();
        }
        if app.app_config.midi_input {
            app.midi_inputs = Some(midi_input::MidiInputs::start());
        }
        app.auto_frame_piano_roll();
        theme::apply(app.app_config.theme_preset);
        app
    }


    fn tour_on_action(&mut self, ev: tour::TourEvent) {
        let tour::TourState::Active(idx) = self.tour_state else {
            return;
        };
        let advance = matches!(
            (idx, ev),
            (0, tour::TourEvent::Played)
                | (1, tour::TourEvent::LoopedClip)
                | (2, tour::TourEvent::DuplicatedTrack)
                | (3, tour::TourEvent::ToggledLoopRec)
                | (4, tour::TourEvent::LockedOrFlippedDrum)
                | (5, tour::TourEvent::OpenedPluginsOrPrefs)
        );
        if advance {
            if idx + 1 < tour::TOUR_STEPS.len() {
                self.tour_state = tour::TourState::Active(idx + 1);
                self.looper_open |= idx + 1 == 3; // the next step points at it
            } else {
                self.tour_state = tour::TourState::Inactive;
                self.app_config.onboarding_complete = true;
                let _ = config::save_config(&self.app_config);
                self.notice = "Tour complete — have fun creating in Anti-Logic!".into();
            }
        }
    }

    fn is_track_locked(&self, tid: TrackId) -> bool {
        self.project.tracks.iter().any(|t| t.id == tid && t.locked)
    }

    fn sync_drafts(&mut self) {
        self.tempo_map = self.project.build_tempo_map();
        self.bpm_draft = looper::bpm_text(self.tempo_map.initial_bpm());
        self.track_name_draft = self
            .selected_track
            .and_then(|id| self.project.tracks.iter().find(|t| t.id == id))
            .map(|t| t.name.clone())
            .unwrap_or_default();
    }

    fn update(&mut self, msg: Message) -> iced::Task<Message> {
        if self.file_menu_open
            && !matches!(
                msg,
                Message::ToggleFileMenu | Message::FrameTick | Message::AppEvent(_) | Message::TextFocusResult(_, _)
            )
        {
            self.file_menu_open = false;
        }
        match msg {
            Message::Rewind => {
                self.playhead_samples = 0;
                if let Some(a) = &mut self.audio {
                    a.send_transport(TransportCmd::Seek(0));
                }
            }
            Message::TogglePlay => {
                self.playing = !self.playing;
                if !self.playing {
                    if self.mic_rec_active {
                        self.finish_mic_recording();
                    }
                    self.flush_recording_notes();
                    self.recording = false;
                    self.recording_notes.clear();
                }
                if let Some(a) = &mut self.audio {
                    a.send_transport(if self.playing {
                        TransportCmd::Play
                    } else {
                        TransportCmd::Stop
                    });
                }
                if self.playing {
                    self.tour_on_action(tour::TourEvent::Played);
                }
            }
            Message::Stop => {
                if self.mic_rec_active {
                    self.finish_mic_recording();
                }
                self.flush_recording_notes();
                self.playing = false;
                self.recording = false;
                self.recording_notes.clear();
                self.playhead_samples = 0;
                if let Some(a) = &mut self.audio {
                    a.send_transport(TransportCmd::Stop);
                    a.send_transport(TransportCmd::Seek(0));
                }
            }
            Message::ToggleRecord => {
                if self.recording {
                    if self.mic_rec_active {
                        self.finish_mic_recording();
                    }
                    self.flush_recording_notes();
                    self.recording = false;
                } else {
                    self.recording = true;
                    if self.mic_armed {
                        self.begin_mic_recording();
                    }
                    if !self.playing {
                        self.playing = true;
                        if let Some(a) = &mut self.audio {
                            a.send_transport(TransportCmd::Play);
                        }
                    }
                }
            }
            Message::ToggleMicBar => self.toggle_mic_bar(),
            Message::ToggleMicArm => self.toggle_mic_arm(),
            Message::RefreshMicDevices => {
                self.refresh_mic_devices();
                self.notice = format!("Detected {} audio input option(s)", self.mic_devices.len());
            }
            Message::SelectMicDevice(name) => self.select_mic_device(name),
            Message::SetMicGainDb(db) => self.set_mic_gain_db(db),
            Message::SetMicLatencyOffsetMs(ms) => {
                self.app_config.mic_latency_offset_ms = ms.clamp(-100.0, 100.0);
                let _ = config::save_config(&self.app_config);
            }
            Message::ToggleMicMonitor => self.toggle_mic_monitor(),
            Message::ToggleLoopRecord => {
                self.looper_open = true;
                self.tour_on_action(tour::TourEvent::ToggledLoopRec);
                if self.recording {
                    if self.mic_rec_active {
                        self.finish_mic_recording();
                    }
                    self.flush_recording_notes();
                    self.recording = false;
                    self.notice = "Loop overdub stopped — playback continuing".into();
                } else {
                    let target = self.midi_target().or(self.selected_track);
                    if let Some(tid) = target {
                        if self.is_track_locked(tid) {
                            self.notice = "Track is locked — unlock it or select another track to loop-record".into();
                            return iced::Task::none();
                        }
                        let is_audio = self
                            .project
                            .tracks
                            .iter()
                            .find(|t| t.id == tid)
                            .is_some_and(|t| t.instrument.is_none());
                        if is_audio {
                            self.notice = "Select a Synth, Drum, or SoundFont track for MIDI loop recording (use Mic for Audio)".into();
                            return iced::Task::none();
                        }
                    }
                    let bar_ticks = ticks_per_bar(self.project.time_sig);
                    let before = self.project.clone();
                    let (loop_start, loop_len) = if self.project.loop_end.0 > self.project.loop_start.0 {
                        (
                            self.project.loop_start,
                            Tick(self.project.loop_end.0 - self.project.loop_start.0),
                        )
                    } else {
                        let len = Tick(bar_ticks * self.looper_bars.max(1) as i64);
                        self.project.loop_start = Tick::ZERO;
                        self.project.loop_end = len;
                        (Tick::ZERO, len)
                    };
                    self.project.loop_enabled = true;
                    let active_bars = ((loop_len.0 as f64 / bar_ticks.max(1) as f64).round() as i64).max(1);
                    let mut loop_clip = None;
                    if let Some(tid) = target
                        && let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid)
                    {
                        // Takes wrap around the loop, so only a clip starting exactly at the loop can hold them.
                        let existing = self.selected_clip.filter(|cid| {
                            t.clips.iter().any(|c| {
                                c.id() == *cid
                                    && matches!(c, Clip::Midi { start, content_offset_ticks, .. }
                                        if *start == loop_start && *content_offset_ticks == Tick::ZERO)
                            })
                        });
                        if let Some(cid) = existing {
                            if let Some(Clip::Midi { start, length, .. }) =
                                t.clips.iter_mut().find(|c| c.id() == cid)
                            {
                                if *start == loop_start && length.0 < loop_len.0 {
                                    *length = loop_len;
                                }
                            }
                        } else if let Some(c) = t
                            .clips
                            .iter_mut()
                            .find(|c| matches!(c, Clip::Midi { start, content_offset_ticks, .. }
                                if *start == loop_start && *content_offset_ticks == Tick::ZERO))
                        {
                            if let Clip::Midi { length, .. } = c
                                && length.0 < loop_len.0
                            {
                                *length = loop_len;
                            }
                            loop_clip = Some(c.id());
                        } else {
                            let cid = self.ids.clip();
                            t.clips.push(Clip::Midi {
                                id: cid,
                                name: format!("Loop {active_bars}b"),
                                start: loop_start,
                                length: loop_len,
                                content_offset_ticks: Tick::ZERO,
                                fade_in_ticks: Tick::ZERO,
                                fade_out_ticks: Tick::ZERO,
                                fade_in_curve: AutomationCurve::Linear,
                                fade_out_curve: AutomationCurve::Linear,
                                notes: Vec::new(),
                                pitch_bend: Vec::new(),
                                loop_enabled: false,
                                gain_db: 0.0,
                                automation: Vec::new(),
                            });
                            loop_clip = Some(cid);
                        }
                    }
                    if loop_clip.is_some() && target == self.selected_track {
                        self.selected_clip = loop_clip;
                    }
                    self.commit_edit("Arm Loop Record", before);
                    self.recording = true;
                    if !self.playing {
                        self.playing = true;
                        if let Some(a) = &mut self.audio {
                            a.send_transport(TransportCmd::Play);
                        }
                    }
                    self.notice = format!(
                        "Loop overdubbing {active_bars} bar(s) — press R to layer/play, F1-F9 to mute"
                    );
                }
            }
            Message::ToggleLooperBar => {
                self.looper_open = !self.looper_open;
            }
            Message::SetLooperBars(bars) => {
                self.looper_bars = bars.clamp(1, 16);
                let bar_ticks = ticks_per_bar(self.project.time_sig);
                let before = self.project.clone();
                self.project.loop_enabled = true;
                self.project.loop_start = Tick::ZERO;
                self.project.loop_end = Tick(bar_ticks * self.looper_bars as i64);
                self.commit_edit("Set Loop Length", before);
                self.notice = format!("Loop length: {} bar(s)", self.looper_bars);
            }
            Message::CycleTimeSig => {
                const SIGS: &[(u8, u8)] = &[(4, 4), (3, 4), (6, 8), (5, 4), (7, 8), (2, 4)];
                let idx = SIGS.iter().position(|&s| s == self.project.time_sig).unwrap_or(0);
                let next = SIGS[(idx + 1) % SIGS.len()];
                let before = self.project.clone();
                self.project.time_sig = next;
                self.commit_edit("Change Time Signature", before);
                self.invalidate_timeline();
                self.notice = format!("Time signature: {}/{}", next.0, next.1);
            }
            Message::CycleQuantizeGrid => {
                self.quantize_idx = (self.quantize_idx + 1) % looper::QUANTIZE_OPTIONS.len();
                let label = looper::QUANTIZE_OPTIONS[self.quantize_idx].0;
                self.app_config.default_quantize_idx = self.quantize_idx;
                let _ = config::save_config(&self.app_config);
                self.notice = format!("Quantize grid: {label}");
            }
            Message::ToggleSettings => {
                self.settings_open = !self.settings_open;
                if !self.settings_open {
                    self.listening_shortcut = None;
                }
                self.kb.enabled = !self.settings_open;
                if self.settings_open {
                    self.tour_on_action(tour::TourEvent::OpenedPluginsOrPrefs);
                }
            }
            Message::SetConfigSampleRate(sr) => {
                self.app_config.sample_rate = sr;
                let _ = config::save_config(&self.app_config);
                self.notice = format!("Saved sample rate {sr} Hz (restart to apply)");
            }
            Message::SetConfigBufferSize(buf) => {
                self.app_config.buffer_size = buf;
                let _ = config::save_config(&self.app_config);
                self.notice = format!("Saved buffer {buf} frames (restart to apply)");
            }
            Message::SetSoundOutput(output) => {
                self.notice = format!("Saved sound output: {output} (restart to apply)");
                self.app_config.asio_driver = output.0;
                self.app_config.asio_starting = false;
                let _ = config::save_config(&self.app_config);
            }
            Message::PickExportDir => {
                if let Some(dir) = rfd::FileDialog::new().set_title("Choose Default Export Folder").pick_folder() {
                    self.app_config.export_dir = Some(dir.clone());
                    let _ = config::save_config(&self.app_config);
                    self.notice = format!("Default export folder: {}", dir.display());
                }
            }
            Message::PluginPathDraftChanged(s) => {
                self.kb.enabled = false;
                self.plugin_path_draft = s;
            }
            Message::RemoveCustomPluginDir(dir) => {
                let c = &mut self.app_config;
                for list in [&mut c.custom_clap_paths, &mut c.custom_vst3_paths, &mut c.custom_lv2_paths] {
                    list.retain(|d| *d != dir);
                }
                let _ = config::save_config(&self.app_config);
            }
            Message::CopyBridgeToken => {
                let token = self.agent_bridge.as_ref().map_or(&self.app_config.agent_bridge_token, |b| &b.token).clone();
                self.notice = "Token copied".into();
                return iced::clipboard::write(token);
            }
            Message::AddCustomPluginDir => {
                let raw = self.plugin_path_draft.trim().to_string();
                if !raw.is_empty() && !std::path::Path::new(&raw).is_dir() {
                    self.notice = format!("There is no folder called {raw}");
                } else if !raw.is_empty() {
                    let p = PathBuf::from(&raw);
                    if !self.app_config.custom_clap_paths.contains(&p) {
                        self.app_config.custom_clap_paths.push(p.clone());
                    }
                    if !self.app_config.custom_vst3_paths.contains(&p) {
                        self.app_config.custom_vst3_paths.push(p.clone());
                    }
                    if !self.app_config.custom_lv2_paths.contains(&p) {
                        self.app_config.custom_lv2_paths.push(p);
                    }
                    self.plugin_path_draft.clear();
                    let _ = config::save_config(&self.app_config);
                    self.notice = "Plugin folder added. Scan again in Plugins to find what is in it.".into();
                }
            }
            Message::LayoutNameDraftChanged(s) => {
                self.kb.enabled = false;
                self.layout_name_draft = s;
            }
            Message::SaveCurrentLayout => {
                let name = self.layout_name_draft.trim().to_string();
                if !name.is_empty() {
                    self.app_config.saved_layouts.retain(|l| l.name != name);
                    self.app_config.saved_layouts.push(config::SavedLayout {
                        name: name.clone(),
                        inspector_open: self.inspector_open,
                        drawer_open: self.drawer_open,
                        inspector_w: self.inspector_w,
                        drawer_ratio: self.drawer_ratio,
                        keys_strip_open: self.keys_strip_open,
                        looper_open: self.looper_open,
                    });
                    self.layout_name_draft.clear();
                    let _ = config::save_config(&self.app_config);
                    self.notice = format!("Saved layout '{name}'");
                }
            }
            Message::LoadSavedLayout(name) => {
                if let Some(lay) = self.app_config.saved_layouts.iter().find(|l| l.name == name).cloned() {
                    self.inspector_open = lay.inspector_open;
                    self.drawer_open = lay.drawer_open;
                    self.inspector_w = lay.inspector_w.clamp(205.0, 420.0);
                    self.drawer_ratio = lay.drawer_ratio.clamp(0.28, 0.80);
                    self.set_typing_keys(lay.keys_strip_open);
                    self.looper_open = lay.looper_open;
                    self.invalidate_timeline();
                    self.notice = format!("Loaded layout '{name}'");
                }
            }
            Message::DeleteSavedLayout(name) => {
                self.app_config.saved_layouts.retain(|l| l.name != name);
                let _ = config::save_config(&self.app_config);
                self.notice = format!("Deleted layout '{name}'");
            }
            Message::ToggleMetronome => {
                self.metronome_on = !self.metronome_on;
                if let Some(a) = &mut self.audio {
                    a.send_transport(TransportCmd::SetMetronome(self.metronome_on));
                }
                self.notice = format!("Metronome: {}", if self.metronome_on { "ON" } else { "OFF" });
            }
            Message::QuantizeActiveClip => {
                self.clip_menu = None;
                let (label, grid) = looper::QUANTIZE_OPTIONS
                    .get(self.quantize_idx)
                    .copied()
                    .unwrap_or(("1/16", 240));
                if let (Some(tid), Some(cid)) = (self.selected_track, self.selected_clip) {
                    if self.is_track_locked(tid) {
                        self.notice = "Track is locked — unlock it to quantize".into();
                        return iced::Task::none();
                    }
                    let before = self.project.clone();
                    if let Some(Clip::Midi { notes, start, length, content_offset_ticks, .. }) =
                        self.find_clip_mut(tid, cid)
                    {
                        // Keep notes inside their own clip, not inside the cycle range: a clip longer
                        // than the cycle would get its later notes piled up at the cycle's end.
                        let clip_end = Tick(content_offset_ticks.0.max(0) + length.0.max(1));
                        for n in notes.iter_mut() {
                            let bound = if n.start < clip_end { clip_end } else { Tick(i64::MAX / 4) };
                            looper::quantize_clip_notes(std::slice::from_mut(n), grid, bound, start.0 - content_offset_ticks.0);
                        }
                        let count = notes.len();
                        self.commit_edit("Quantize Loop Clip", before);
                        self.notice = format!("Quantized {count} note(s) to {label}");
                    }
                }
            }
            Message::ClearActiveLoopClip => {
                if let (Some(tid), Some(cid)) = (self.selected_track, self.selected_clip) {
                    if self.is_track_locked(tid) {
                        self.notice = "Track is locked — unlock it to clear clip".into();
                        return iced::Task::none();
                    }
                    let before = self.project.clone();
                    if let Some(Clip::Midi { notes, pitch_bend, .. }) = self.find_clip_mut(tid, cid) {
                        notes.clear();
                        pitch_bend.clear();
                        self.recording_notes.clear();
                        self.recording_wheel.clear();
                        self.commit_edit("Clear Loop Clip", before);
                        self.notice = "Cleared active clip notes (Ctrl+Z / Undo to restore)".into();
                    }
                }
            }
            Message::ClearLoop => {
                if self.project.loop_enabled || self.project.loop_end.0 > self.project.loop_start.0 {
                    let before = self.project.clone();
                    self.project.loop_enabled = false;
                    self.project.loop_start = Tick::ZERO;
                    self.project.loop_end = Tick::ZERO;
                    self.commit_edit("Free Loop Range", before);
                    self.invalidate_timeline();
                    self.notice = "Freed loop range (Cycle off — Undo to restore)".into();
                } else {
                    self.notice = "No active loop range".into();
                }
            }
            Message::ToggleLoop => {
                let before = self.project.clone();
                if !self.project.loop_enabled && self.project.loop_end.0 <= self.project.loop_start.0 {
                    let bar = daw_core::ticks_per_bar(self.project.time_sig);
                    self.project.loop_start = Tick::ZERO;
                    self.project.loop_end = Tick(bar * self.looper_bars.max(4) as i64);
                }
                self.project.loop_enabled = !self.project.loop_enabled;
                self.commit_edit("Toggle Loop", before);
                self.invalidate_timeline();
            }
            Message::Panic => {
                self.kb.release_all();
                self.recording_notes.clear();
                if let Some(a) = &mut self.audio {
                    a.all_notes_off();
                }
            }
            Message::BpmInputChanged(s) => {
                self.text_focus[0] = true;
                self.kb.enabled = false;
                self.bpm_draft = s;
            }
            Message::BpmCommit => {
                self.text_focus = [false; 4];
                self.kb.enabled = !self.settings_open;
                // "nan" and "inf" parse as numbers but would make the project unsaveable.
                let unchanged = self.bpm_draft.trim() == looper::bpm_text(self.project.build_tempo_map().initial_bpm());
                if let Some(bpm) = self.bpm_draft.trim().parse::<f64>().ok().filter(|b| b.is_finite() && !unchanged) {
                    let clamped = bpm.clamp(20.0, 400.0);
                    let before = self.project.clone();
                    if self.project.tempo_map.is_empty() {
                        self.project.tempo_map.push(TempoEvent::new(Tick::ZERO, clamped));
                    } else {
                        self.project.tempo_map[0].bpm = clamped;
                    }
                    self.commit_edit("Change Tempo", before);
                }
                self.bpm_draft = looper::bpm_text(self.project.build_tempo_map().initial_bpm());
            }
            Message::NewProject(template) => {
                if self.has_unsaved_changes() {
                    self.pending_action = Some(PendingDiscardAction::NewProject(template));
                    self.close_confirm_open = true;
                } else {
                    self.new_from_template(template);
                }
            }
            Message::SaveProject => {
                if let Some(alo_path) = self.project_file.clone() {
                    match self.save_to(&alo_path) {
                        Ok(saved) => {
                            // Keep `self.project_folder` as the private session dir so future imports
                            // and neural cache files never scatter stray folders beside the `.alo`.
                            if self.project_folder.is_none() {
                                self.project_folder = project_io::create_session_dir(&saved.display().to_string()).ok();
                            }
                            self.project_file = Some(saved.clone());
                            self.app_config.push_recent(saved.clone());
                            let _ = config::save_config(&self.app_config);
                            self.clear_own_recovery();
                            self.dirty = false;
                            self.notice = format!("Saved {}", saved.file_name().unwrap_or_default().to_string_lossy());
                            if self.pending_action.is_some() {
                                return self.finish_pending_action();
                            }
                        }
                        Err(e) => {
                            self.pending_action = None;
                            self.notice = format!("Save error: {e}");
                        }
                    }
                } else if let Some(dir) = self
                    .project_folder
                    .clone()
                    .filter(|d| !project_io::is_session_dir(d))
                {
                    let ready = self.prepare_for_saving();
                    match ready.and_then(|()| project_io::save_project_folder(&dir, &self.project)) {
                        Ok(()) => {
                            self.app_config.push_recent(dir.clone());
                            let _ = config::save_config(&self.app_config);
                            self.clear_own_recovery();
                            self.dirty = false;
                            self.notice = "Saved. To get one file you can share, use File > Save As.".into();
                            if self.pending_action.is_some() {
                                return self.finish_pending_action();
                            }
                        }
                        Err(e) => {
                            self.pending_action = None;
                            self.notice = format!("Save error: {e}");
                        }
                    }
                } else {
                    return self.update(Message::SaveProjectAs);
                }
            }
            Message::SaveProjectAs => {
                if self.save_dialog_rx.is_some() {
                    self.notice = "Save dialog is already open…".into();
                    return iced::Task::none();
                }
                let stem = project_file_stem(&self.project.name);
                let init_dir = self
                    .project_file
                    .as_ref()
                    .and_then(|p| p.parent())
                    .or(self.project_folder.as_deref())
                    .map(PathBuf::from);
                let (tx, rx) = std::sync::mpsc::channel();
                self.save_dialog_rx = Some(rx);
                self.notice = "Choose where to save project (.alo)…".into();
                // Run the native portal file dialog off the UI thread so the window never freezes.
                std::thread::spawn(move || {
                    let mut dlg = rfd::FileDialog::new()
                        .set_title("Save Self-Contained Project (.alo)")
                        .add_filter("Anti-Logic Project (.alo)", &["alo"])
                        .set_file_name(format!("{stem}.alo"));
                    if let Some(dir) = init_dir
                        && dir.exists()
                    {
                        dlg = dlg.set_directory(dir);
                    }
                    let _ = tx.send(dlg.save_file());
                });
            }
            Message::OpenProject => {
                if self.has_unsaved_changes() {
                    self.pending_action = Some(PendingDiscardAction::OpenDialog);
                    self.close_confirm_open = true;
                } else {
                    self.open_project_dialog();
                }
            }
            Message::ToggleRecentMenu => {
                self.recent_menu_open = !self.recent_menu_open;
            }
            Message::OpenRecentProject(path) => {
                self.recent_menu_open = false;
                if self.has_unsaved_changes() {
                    self.pending_action = Some(PendingDiscardAction::OpenRecent(path));
                    self.close_confirm_open = true;
                } else if path.exists() {
                    self.load_folder(&path);
                } else {
                    self.notice = format!("This song is not there any more: {}", path.file_name().unwrap_or_default().to_string_lossy());
                }
            }
            Message::RemoveRecentProject(path) => {
                self.app_config.recent_projects.retain(|p| p != &path);
                let _ = config::save_config(&self.app_config);
            }
            Message::ImportAudio => {
                if let Some(src) = rfd::FileDialog::new()
                    .set_title("Import Audio")
                    .add_filter("Audio", &["wav", "flac", "mp3", "m4a", "aac", "ogg", "WAV", "FLAC", "MP3", "M4A"])
                    .pick_file()
                {
                    if let Err(e) = self.import_audio_path(&src) {
                        self.notice = e;
                    }
                }
            }
            Message::BounceWav => {
                if self.bounce_dialog_rx.is_some() || self.export_job.is_some() {
                    self.notice = "Audio export already in progress…".into();
                    return iced::Task::none();
                }
                let stem = project_file_stem(&self.project.name);
                let init_dir = self
                    .app_config
                    .export_dir
                    .clone()
                    .filter(|d| d.exists());
                let (tx, rx) = std::sync::mpsc::channel();
                self.bounce_dialog_rx = Some(rx);
                self.notice = "Choose export audio file…".into();
                // Run the native portal save dialog off the UI thread so the window never freezes.
                std::thread::spawn(move || {
                    let mut dlg = rfd::FileDialog::new()
                        .set_title("Export Audio (WAV / MP3 / AAC / FLAC)")
                        .set_file_name(format!("{stem}.wav"))
                        .add_filter("WAV Audio (*.wav)", &["wav"])
                        .add_filter("MP3 Audio 320k (*.mp3)", &["mp3"])
                        .add_filter("AAC Audio M4A 256k (*.m4a)", &["m4a"])
                        .add_filter("AAC Raw ADTS (*.aac)", &["aac"])
                        .add_filter("FLAC Lossless (*.flac)", &["flac"]);
                    if let Some(dir) = init_dir {
                        dlg = dlg.set_directory(dir);
                    }
                    let _ = tx.send(dlg.save_file());
                });
            }
            Message::SelectAutoScope(scope) => {
                self.auto_scope = scope;
            }
            Message::SelectAutoTarget(choice) => match self.auto_scope {
                AutomationScope::Track => {
                    let choices = self.automation_choices();
                    if let Some(pos) = choices.iter().position(|c| c.target == choice.target) {
                        self.auto_target_idx = pos;
                    }
                }
                AutomationScope::Clip => {
                    let choices = self.clip_automation_choices();
                    if let Some(pos) = choices.iter().position(|c| c.target == choice.target) {
                        self.auto_clip_target_idx = pos;
                    }
                }
            },
            Message::ToggleAutoMode => {
                let choices = self.automation_choices();
                if let (Some(tid), false) = (self.selected_track, choices.is_empty()) {
                    if self.is_track_locked(tid) {
                        self.notice = "Track is locked — unlock it to edit automation".into();
                        return iced::Task::none();
                    }
                    let sel = &choices[self.auto_target_idx.min(choices.len() - 1)];
                    if !matches!(sel.target, ParamId::TrackGain(_) | ParamId::TrackPan(_)) {
                        return iced::Task::none();
                    }
                    let before = self.project.clone();
                    let new_mode = if let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid) {
                        let lane = if let Some(l) = t.automation.iter_mut().find(|l| l.target == sel.target) {
                            l
                        } else {
                            t.automation.push(AutomationLane {
                                target: sel.target.clone(),
                                points: Vec::new(),
                                mode: daw_core::AutomationMode::Absolute,
                            });
                            t.automation.last_mut().unwrap()
                        };
                        lane.mode = match lane.mode {
                            daw_core::AutomationMode::Absolute => daw_core::AutomationMode::Relative,
                            daw_core::AutomationMode::Relative => daw_core::AutomationMode::Absolute,
                        };
                        lane.mode
                    } else {
                        return iced::Task::none();
                    };
                    self.commit_edit("Toggle Automation Mode", before);
                    self.notice = match new_mode {
                        daw_core::AutomationMode::Absolute => "Track automation: Absolute (sets exact fader value)".into(),
                        daw_core::AutomationMode::Relative => "Track automation: +Fader (adds onto track fader)".into(),
                    };
                }
            }
            Message::ClipGainChanged(db) => {
                if let (Some(tid), Some(cid)) = (self.selected_track, self.selected_clip) {
                    if self.is_track_locked(tid) {
                        self.notice = "Track is locked — unlock it to edit clip gain".into();
                        return iced::Task::none();
                    }
                    self.undo.begin_group("Edit Clip Gain", &self.project);
                    if let Some(c) = self.find_clip_mut(tid, cid) {
                        c.set_gain_db(db);
                    }
                    self.push_snapshot();
                    self.notice = format!("Clip Gain: {db:+.1} dB (pre-FX)");
                }
            }
            Message::ResetClipGain => {
                if let (Some(tid), Some(cid)) = (self.selected_track, self.selected_clip) {
                    if self.is_track_locked(tid) {
                        self.notice = "Track is locked — unlock it to edit clip gain".into();
                        return iced::Task::none();
                    }
                    let before = self.project.clone();
                    if let Some(c) = self.find_clip_mut(tid, cid) {
                        c.set_gain_db(0.0);
                    }
                    self.commit_edit("Reset Clip Gain", before);
                    self.notice = "Clip Gain reset to 0.0 dB".into();
                }
            }
            Message::ResetClipGainFor(tid, cid) => {
                self.clip_menu = None;
                if self.is_track_locked(tid) {
                    self.notice = "Track is locked — unlock it to edit clip gain".into();
                    return iced::Task::none();
                }
                let before = self.project.clone();
                if let Some(c) = self.find_clip_mut(tid, cid) {
                    c.set_gain_db(0.0);
                }
                self.commit_edit("Reset Clip Gain", before);
                self.invalidate_timeline();
                self.notice = "Clip Gain reset to 0.0 dB".into();
            }
            Message::ToggleClipReverse(tid, cid) => {
                self.clip_menu = None;
                if self.is_track_locked(tid) {
                    self.notice = "Track is locked — unlock it to reverse clips".into();
                    return iced::Task::none();
                }
                let before = self.project.clone();
                let mut now_rev = false;
                if let Some(c) = self.find_clip_mut(tid, cid) {
                    now_rev = !c.is_reversed();
                    c.set_reversed(now_rev);
                }
                self.commit_edit(if now_rev { "Reverse Clip" } else { "Un-reverse Clip" }, before);
                self.invalidate_timeline();
                self.notice = if now_rev {
                    "Clip reversed non-destructively (Undo to revert)".into()
                } else {
                    "Clip restored to forward playback".into()
                };
            }
            Message::NormalizeClip(tid, cid) => {
                self.clip_menu = None;
                if self.is_track_locked(tid) {
                    self.notice = "Track is locked — unlock it to normalize clips".into();
                    return iced::Task::none();
                }
                let params = self
                    .project
                    .tracks
                    .iter()
                    .find(|t| t.id == tid)
                    .and_then(|t| t.clips.iter().find(|c| c.id() == cid))
                    .and_then(|c| match c {
                        Clip::Audio { asset, source_offset, source_length, .. } => {
                            self.audio_assets
                                .get(asset)
                                .and_then(|buf| clip_ops::compute_normalize_gain_db(buf, *source_offset, *source_length, -1.0))
                        }
                        _ => None,
                    });
                if let Some(db) = params {
                    let before = self.project.clone();
                    if let Some(c) = self.find_clip_mut(tid, cid) {
                        c.set_gain_db(db);
                    }
                    self.commit_edit("Normalize Clip (-1 dBFS)", before);
                    self.invalidate_timeline();
                    self.notice = if db >= 12.0 {
                        "Clip is very quiet: raised by the maximum +12 dB, still below -1 dBFS".into()
                    } else {
                        format!("Normalized clip to -1.0 dBFS (gain {db:+.1} dB)")
                    };
                } else {
                    self.notice = "Clip is silent or audio buffer missing — nothing to normalize".into();
                }
            }
            Message::OpenClipAutomation(tid, cid) => {
                self.selected_track = Some(tid);
                self.selected_clip = Some(cid);
                self.auto_scope = AutomationScope::Clip;
                self.drawer_open = true;
                self.drawer_tab = DrawerTab::Automation;
            }
            Message::Waveform(wmsg) => return self.handle_waveform_msg(wmsg),
            Message::ToggleClipPreviewRaw => {
                if self.clip_preview_raw {
                    self.clip_preview_raw = false;
                    self.compile_and_send_snapshot();
                    self.notice = "Clip Preview off — playing full track mix".into();
                } else if let (Some(tid), Some(cid)) = (self.selected_track, self.selected_clip) {
                    let clip_start_opt = self
                        .project
                        .tracks
                        .iter()
                        .find(|t| t.id == tid)
                        .and_then(|t| t.clips.iter().find(|c| c.id() == cid))
                        .map(|c| (c.start(), self.clip_duration_ticks(c)));
                    if let Some((c_start, c_len)) = clip_start_opt {
                        self.clip_preview_raw = true;
                        self.compile_and_send_snapshot();
                        if !self.playing {
                            let ph = self.current_tick();
                            if ph < c_start || ph > Tick(c_start.0 + c_len.0) {
                                let s = self.tempo_map.tick_to_samples(c_start, self.sample_rate);
                                self.playhead_samples = s;
                                if let Some(a) = &mut self.audio {
                                    a.send_transport(TransportCmd::Seek(s));
                                }
                            }
                            self.playing = true;
                            if let Some(a) = &mut self.audio {
                                a.send_transport(TransportCmd::Play);
                            }
                        }
                        self.notice = "Previewing clip only — track volume, pan, automation & FX bypassed".into();
                    }
                }
            }
            Message::SelectAutoCurve(label) => {
                self.auto_curve = match label.as_str() {
                    "Step" => AutomationCurve::Step,
                    "EaseIn" => AutomationCurve::EaseIn,
                    "EaseOut" => AutomationCurve::EaseOut,
                    _ => AutomationCurve::Linear,
                };
            }
            Message::ApplyAutoPreset(preset) => match self.auto_scope {
                AutomationScope::Track => {
                    let choices = self.automation_choices();
                    if let (Some(tid), false) = (self.selected_track, choices.is_empty()) {
                        if self.is_track_locked(tid) {
                            self.notice = "Track is locked — unlock it to edit automation".into();
                            return iced::Task::none();
                        }
                        let sel = &choices[self.auto_target_idx.min(choices.len() - 1)];
                        let min_val = f32::from_bits(sel.min_bits);
                        let max_val = f32::from_bits(sel.max_bits);
                        let total_ticks = self
                            .project
                            .end_tick(&self.tempo_map, self.sample_rate)
                            .0
                            .max(daw_core::ticks_per_bar(self.project.time_sig) * 4);
                        let bar_ticks = daw_core::ticks_per_bar(self.project.time_sig);
                        let target_val = if matches!(sel.target, ParamId::TrackGain(_)) {
                            self.project
                                .tracks
                                .iter()
                                .find(|t| t.id == tid)
                                .map(|t| t.strip.gain_db.clamp(min_val, max_val))
                                .unwrap_or(max_val)
                        } else {
                            max_val
                        };
                        let pts = automation_view::build_fade_preset(
                            preset,
                            min_val,
                            target_val,
                            total_ticks,
                            bar_ticks,
                        );
                        let before = self.project.clone();
                        if let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid) {
                            if pts.is_empty() {
                                t.automation.retain(|l| l.target != sel.target);
                            } else if let Some(lane) = t.automation.iter_mut().find(|l| l.target == sel.target) {
                                lane.points = pts;
                            } else {
                                t.automation.push(AutomationLane {
                                    target: sel.target.clone(),
                                    points: pts,
                                    mode: daw_core::AutomationMode::Absolute,
                                });
                            }
                        }
                        self.commit_edit("Apply Automation Fade", before);
                        self.notice = match preset {
                            automation_view::AutoPreset::FadeIn => "Applied 4-bar Fade In (Undo to revert)".into(),
                            automation_view::AutoPreset::FadeOut => "Applied 4-bar Fade Out (Undo to revert)".into(),
                            automation_view::AutoPreset::Swell => "Applied Gentle Swell across song (Undo to revert)".into(),
                            automation_view::AutoPreset::Clear => "Cleared automation lane (Undo to restore)".into(),
                        };
                    }
                }
                AutomationScope::Clip => {
                    let choices = self.clip_automation_choices();
                    if let (Some(tid), Some(cid), false) =
                        (self.selected_track, self.selected_clip, choices.is_empty())
                    {
                        if self.is_track_locked(tid) {
                            self.notice = "Track is locked — unlock it to edit clip automation".into();
                            return iced::Task::none();
                        }
                        let sel = choices[self.auto_clip_target_idx.min(choices.len() - 1)].clone();
                        let min_val = f32::from_bits(sel.min_bits);
                        let target_val = if matches!(sel.target, ParamId::ClipGain(_)) {
                            0.0
                        } else {
                            f32::from_bits(sel.max_bits)
                        };
                        let clip_len = self
                            .project
                            .tracks
                            .iter()
                            .find(|t| t.id == tid)
                            .and_then(|t| t.clips.iter().find(|c| c.id() == cid))
                            .map(|c| self.clip_duration_ticks(c).0)
                            .unwrap_or(3840);
                        let fade_span = (clip_len / 4).max(240);
                        let pts = automation_view::build_fade_preset(
                            preset,
                            min_val,
                            target_val,
                            clip_len,
                            fade_span,
                        );
                        let before = self.project.clone();
                        if let Some(c) = self.find_clip_mut(tid, cid) {
                            let lanes = c.automation_mut();
                            if pts.is_empty() {
                                lanes.retain(|l| l.target != sel.target);
                            } else if let Some(lane) = lanes.iter_mut().find(|l| l.target == sel.target) {
                                lane.points = pts;
                            } else {
                                lanes.push(AutomationLane {
                                    target: sel.target.clone(),
                                    points: pts,
                                    mode: daw_core::AutomationMode::Relative,
                                });
                            }
                        }
                        self.commit_edit("Apply Clip Automation Fade", before);
                        self.notice = match preset {
                            automation_view::AutoPreset::FadeIn => "Applied clip Fade In (Undo to revert)".into(),
                            automation_view::AutoPreset::FadeOut => "Applied clip Fade Out (Undo to revert)".into(),
                            automation_view::AutoPreset::Swell => "Applied clip Swell (Undo to revert)".into(),
                            automation_view::AutoPreset::Clear => "Cleared clip automation lane (Undo to restore)".into(),
                        };
                    }
                }
            },
            Message::Automation(amsg) => match amsg {
                AutomationMsg::AddOrMovePoint {
                    track,
                    clip,
                    target,
                    tick,
                    value,
                    index,
                } => {
                    if self.is_track_locked(track) {
                        self.notice = "Track is locked — unlock it to edit automation".into();
                        return iced::Task::none();
                    }
                    if index.is_some() {
                        self.undo.begin_group("Edit Automation", &self.project);
                    }
                    let before = if index.is_none() {
                        Some(self.project.clone())
                    } else {
                        None
                    };
                    let curve = self.auto_curve;
                    let lanes_opt = if let Some(cid) = clip {
                        self.find_clip_mut(track, cid).map(|c| c.automation_mut())
                    } else {
                        self.project
                            .tracks
                            .iter_mut()
                            .find(|t| t.id == track)
                            .map(|t| &mut t.automation)
                    };
                    if let Some(lanes) = lanes_opt {
                        let default_mode = if clip.is_some() {
                            daw_core::AutomationMode::Relative
                        } else {
                            daw_core::AutomationMode::Absolute
                        };
                        let lane = if let Some(l) = lanes.iter_mut().find(|l| l.target == target) {
                            l
                        } else {
                            lanes.push(AutomationLane {
                                target: target.clone(),
                                points: Vec::new(),
                                mode: default_mode,
                            });
                            lanes.last_mut().unwrap()
                        };
                        if let Some(i) = index {
                            // A dragged point stops at its neighbours, so its index stays valid for the
                            // whole drag (re-sorting would hand the drag over to another point).
                            let lo = i.checked_sub(1).and_then(|p| lane.points.get(p)).map_or(Tick::ZERO, |p| p.tick.max(Tick::ZERO));
                            let hi = lane.points.get(i + 1).map_or(Tick(i64::MAX), |p| p.tick).max(lo);
                            if let Some(pt) = lane.points.get_mut(i) {
                                pt.tick = tick.clamp(lo, hi);
                                pt.value = value;
                            }
                        } else {
                            lane.points.push(AutomationPoint {
                                tick,
                                value,
                                curve,
                            });
                        }
                        lane.sort_points();
                    }
                    if let Some(b) = before {
                        self.commit_edit("Add Automation Point", b);
                    } else {
                        self.push_snapshot();
                    }
                }
                AutomationMsg::DeletePoint {
                    track,
                    clip,
                    target,
                    index,
                } => {
                    if self.is_track_locked(track) {
                        self.notice = "Track is locked — unlock it to edit automation".into();
                        return iced::Task::none();
                    }
                    let before = self.project.clone();
                    let lanes_opt = if let Some(cid) = clip {
                        self.find_clip_mut(track, cid).map(|c| c.automation_mut())
                    } else {
                        self.project
                            .tracks
                            .iter_mut()
                            .find(|t| t.id == track)
                            .map(|t| &mut t.automation)
                    };
                    if let Some(lanes) = lanes_opt
                        && let Some(l) = lanes.iter_mut().find(|l| l.target == target)
                        && index < l.points.len()
                    {
                        l.points.remove(index);
                    }
                    self.commit_edit("Delete Automation Point", before);
                }
                AutomationMsg::EndDrag => self.undo.commit_group(&self.project),
            },
            Message::Undo => {
                let prev = Self::project_device_kinds(&self.project);
                let knobs = Self::plugin_knobs(&self.project);
                if let Some(lbl) = self.undo.undo(&mut self.project) {
                    self.hydrate_missing_devices(&prev);
                    self.move_plugin_knobs(&knobs);
                    self.heal_selection();
                    self.sync_drafts();
                    self.push_snapshot();
                    self.invalidate_timeline();
                    self.notice = format!("Undo: {lbl}");
                }
            }
            Message::Redo => {
                let prev = Self::project_device_kinds(&self.project);
                let knobs = Self::plugin_knobs(&self.project);
                if let Some(lbl) = self.undo.redo(&mut self.project) {
                    self.hydrate_missing_devices(&prev);
                    self.move_plugin_knobs(&knobs);
                    self.heal_selection();
                    self.sync_drafts();
                    self.push_snapshot();
                    self.invalidate_timeline();
                    self.notice = format!("Redo: {lbl}");
                }
            }            Message::Timeline(tmsg) => return self.handle_timeline_msg(tmsg),
            Message::PianoRoll(pmsg) => return self.handle_piano_roll_msg(pmsg),
            Message::TextFocusResult(idx, focused) => {
                if let Some(slot) = self.text_focus.get_mut(idx) {
                    *slot = focused;
                }
                self.kb.enabled = !self.settings_open && !self.text_focus.iter().any(|&b| b);
            }
            Message::AppEvent(ev) => return self.handle_app_event(ev),
            Message::FrameTick => {
                let task = self.handle_frame_tick();
                if self.screenshot_to.is_some() {
                    let shot = iced::window::oldest().and_then(iced::window::screenshot).map(Message::ScreenshotTaken);
                    return iced::Task::batch([task, shot]);
                }
                return task;
            }
            Message::ExportThemeJson => self.export_theme_json_action(),
            Message::OctaveDown => self.kb.octave = (self.kb.octave - 1).clamp(1, 7),
            Message::OctaveUp => self.kb.octave = (self.kb.octave + 1).clamp(1, 7),
            Message::VelocityDown => self.kb.velocity = self.kb.velocity.saturating_sub(12).max(16),
            Message::VelocityUp => self.kb.velocity = (self.kb.velocity + 12).min(127),
            Message::ZoomIn => {
                self.px_per_beat = (self.px_per_beat * 1.25).min(200.0);
                self.invalidate_timeline();
            }
            Message::ZoomOut => {
                self.px_per_beat = (self.px_per_beat / 1.25).max(2.0);
                self.invalidate_timeline();
            }
            Message::FitTimeline => {
                let total_beats = self
                    .project
                    .end_tick(&self.tempo_map, self.sample_rate)
                    .as_beats_f64()
                    .max(8.0) as f32;
                let insp = if self.inspector_open && matches!(self.inspector_mode, PanelMode::Docked) {
                    self.inspector_w + 14.0
                } else {
                    0.0
                };
                let avail_w = (self.win_size.width - insp - timeline::HEADER_WIDTH - 40.0).max(200.0);
                self.px_per_beat = (avail_w / total_beats).clamp(2.0, 200.0);
                self.scroll_x_beats = 0.0;
                self.invalidate_timeline();
            }
            Message::ToggleInspector => {
                if self.inspector_open && !matches!(self.inspector_mode, PanelMode::Minimized) {
                    self.inspector_open = false;
                } else {
                    self.inspector_open = true;
                    return self.update(Message::RedockPanel(PanelId::Inspector));
                }
            }
            Message::ToggleDrawer => {
                if self.drawer_open && !matches!(self.editor_mode, PanelMode::Minimized) {
                    self.drawer_open = false;
                    // Clamp scroll_y_px to the expanded timeline height so no empty tail lingers
                    let body_h = (self.win_size.height - 96.0).max(240.0);
                    let view_h = (body_h - timeline::RULER_HEIGHT - 36.0).max(1.0);
                    let total_h = self.project.tracks.len() as f32 * timeline::TRACK_HEIGHT;
                    let max_y = (total_h - view_h + 12.0).max(0.0);
                    self.scroll_y_px = self.scroll_y_px.clamp(0.0, max_y);
                    self.invalidate_timeline();
                } else {
                    self.drawer_open = true;
                    return self.update(Message::RedockPanel(PanelId::Editor));
                }
            }
            Message::SelectDrawerTab(tab) => {
                self.drawer_open = true;
                if matches!(self.editor_mode, PanelMode::Minimized) {
                    self.editor_mode = PanelMode::Docked;
                }
                self.drawer_tab = tab;
            }
            Message::SetPanelMode(id, mode) => match id {
                PanelId::Inspector => {
                    self.inspector_open = true;
                    self.inspector_mode = mode;
                }
                PanelId::Editor => {
                    self.drawer_open = true;
                    self.editor_mode = mode;
                }
            },
            Message::RedockPanel(id) => match id {
                PanelId::Inspector => {
                    self.inspector_open = true;
                    if self.win_size.width < 720.0 {
                        self.inspector_mode = PanelMode::Minimized;
                        self.notice = "Not enough width to redock Inspector — minimized to bottom dock rail.".into();
                    } else {
                        self.inspector_mode = PanelMode::Docked;
                    }
                    self.invalidate_timeline();
                }
                PanelId::Editor => {
                    self.drawer_open = true;
                    if self.win_size.height < 520.0 {
                        self.editor_mode = PanelMode::Minimized;
                        self.notice = "Not enough height to redock Editor — minimized to bottom dock rail.".into();
                    } else {
                        self.editor_mode = PanelMode::Docked;
                    }
                    self.invalidate_timeline();
                }
            },
            Message::BeginDrag(handle) => {
                self.drag_handle = handle;
                self.drag_start_pos = self.cursor_pos;
                self.drag_start_val = match handle {
                    DragHandle::InspectorSplit => (self.inspector_w, 0.0, 0.0, 0.0),
                    DragHandle::EditorSplit => (self.drawer_ratio, 0.0, 0.0, 0.0),
                    DragHandle::FloatMove(PanelId::Inspector) | DragHandle::FloatResize(PanelId::Inspector) => {
                        match self.inspector_mode {
                            PanelMode::Undocked { x, y, w, h } => (x, y, w, h),
                            _ => (24.0, 72.0, 290.0, 560.0),
                        }
                    }
                    DragHandle::FloatMove(PanelId::Editor) | DragHandle::FloatResize(PanelId::Editor) => {
                        match self.editor_mode {
                            PanelMode::Undocked { x, y, w, h } => (x, y, w, h),
                            _ => (280.0, 360.0, 920.0, 380.0),
                        }
                    }
                    DragHandle::None => (0.0, 0.0, 0.0, 0.0),
                };
            }
            Message::ToggleManual => self.manual_open = !self.manual_open,
            Message::SelectManualSection(s) => self.manual_section = s,
            Message::PianoOctDown => self.piano_low_pitch = (self.piano_low_pitch - 12).clamp(12, 84),
            Message::PianoOctUp => self.piano_low_pitch = (self.piano_low_pitch + 12).clamp(12, 84),
            Message::PianoZoomIn => {
                self.piano_px_per_beat = (self.piano_px_per_beat * 1.25).clamp(24.0, 260.0);
            }
            Message::PianoZoomOut => {
                self.piano_px_per_beat = (self.piano_px_per_beat / 1.25).clamp(24.0, 260.0);
            }
            Message::PianoZoomFit => {
                if let (Some(tid), Some(cid)) = (self.selected_track, self.selected_clip)
                    && let Some(Clip::Midi { length, .. }) = self.find_clip_mut(tid, cid)
                {
                    let beats = length.as_beats_f64().max(1.0) as f32;
                    let insp = if self.inspector_open && matches!(self.inspector_mode, PanelMode::Docked) {
                        self.inspector_w
                    } else {
                        0.0
                    };
                    let avail = (self.win_size.width - insp - 110.0).max(320.0);
                    self.piano_px_per_beat = (avail / beats).clamp(24.0, 260.0);
                    self.piano_scroll_x_beats = 0.0;
                }
            }
            Message::ToggleTimelineFollow => {
                self.timeline_follow_playhead = !self.timeline_follow_playhead;
                self.notice = format!(
                    "Timeline Follow Playhead: {}",
                    if self.timeline_follow_playhead { "ON" } else { "OFF" }
                );
            }
            Message::TogglePianoFollow => {
                self.piano_follow_playhead = !self.piano_follow_playhead;
                self.notice = format!(
                    "Piano Roll Follow Playhead: {}",
                    if self.piano_follow_playhead { "ON" } else { "OFF" }
                );
            }
            Message::ToggleIsolateNotes => {
                if self.piano_isolate_notes {
                    self.piano_isolate_notes = false;
                    self.compile_and_send_snapshot();
                    self.notice = "Note isolation OFF (all clip notes audible)".into();
                } else if self.selected_notes.is_empty() {
                    self.notice = "Shift+LMB drag in Piano Roll to select notes to isolate".into();
                } else {
                    self.piano_isolate_notes = true;
                    self.compile_and_send_snapshot();
                    self.notice = format!(
                        "Isolating {} selected note(s) (non-destructive preview)",
                        self.selected_notes.len()
                    );
                }
            }
            Message::ToggleSelectedNoteMute => {
                if let (Some(tid), Some(cid)) = (self.selected_track, self.selected_clip)
                    && !self.selected_notes.is_empty()
                {
                    if self.is_track_locked(tid) {
                        self.notice = "Track is locked — unlock it to edit notes".into();
                        return iced::Task::none();
                    }
                    let sel = self.selected_notes.clone();
                    let before = self.project.clone();
                    if let Some(Clip::Midi { notes, .. }) = self.find_clip_mut(tid, cid) {
                        let any_unmuted = notes.iter().any(|n| sel.contains(&n.id) && !n.muted);
                        for n in notes.iter_mut() {
                            if sel.contains(&n.id) {
                                n.muted = any_unmuted;
                            }
                        }
                    }
                    self.commit_edit("Toggle Note Mute", before);
                }
            }
            Message::DeleteSelectedNote => {
                if let (Some(tid), Some(cid)) = (self.selected_track, self.selected_clip)
                    && !self.selected_notes.is_empty()
                {
                    if self.is_track_locked(tid) {
                        self.notice = "Track is locked — unlock it to delete notes".into();
                        return iced::Task::none();
                    }
                    let sel = self.selected_notes.clone();
                    let count = sel.len();
                    let before = self.project.clone();
                    if let Some(Clip::Midi { notes, .. }) = self.find_clip_mut(tid, cid) {
                        notes.retain(|n| !sel.contains(&n.id));
                    }
                    self.selected_notes.clear();
                    self.piano_isolate_notes = false;
                    self.commit_edit(
                        if count == 1 { "Delete Note" } else { "Delete Notes" },
                        before,
                    );
                    self.notice = format!("Deleted {count} note(s) (Undo to restore)");
                }
            }
            Message::DeleteSelectedClip => {
                if let (Some(tid), Some(cid)) = (self.selected_track, self.selected_clip) {
                    return self.update(Message::Timeline(TimelineMsg::DeleteClip(tid, cid)));
                }
            }
            Message::CloseClipMenu => {
                self.clip_menu = None;
            }
            Message::EditClipInPianoRoll(tid, cid) => {
                self.clip_menu = None;
                self.selected_track = Some(tid);
                self.selected_clip = Some(cid);
                self.drawer_open = true;
                self.drawer_tab = DrawerTab::PianoRoll;
                self.auto_frame_piano_roll();
                self.sync_drafts();
            }
            Message::ToggleSelectedClipLoop => {
                if let (Some(tid), Some(cid)) = (self.selected_track, self.selected_clip) {
                    return self.update(Message::ToggleClipLoop(tid, cid));
                }
                self.notice = "Select a clip first (then press Ctrl+L to loop)".into();
            }
            Message::ToggleClipLoop(tid, cid) => {
                self.clip_menu = None;
                if self.is_track_locked(tid) {
                    self.notice = "Track is locked — unlock it to toggle clip loop".into();
                    return iced::Task::none();
                }
                let before = self.project.clone();
                let mut now_looped = false;
                if let Some(c) = self.find_clip_mut(tid, cid) {
                    now_looped = !c.loop_enabled();
                    c.set_loop_enabled(now_looped);
                }
                self.commit_edit(if now_looped { "Loop Clip" } else { "Unloop Clip" }, before);
                self.invalidate_timeline();
                if now_looped {
                    self.tour_on_action(tour::TourEvent::LoopedClip);
                }
                self.notice = if now_looped {
                    "Clip looping until next clip / song end (Ctrl+L to stop)".into()
                } else {
                    "Clip loop off".into()
                };
            }
            Message::ApplyClipFadeIn(tid, cid, fade_ticks) => {
                self.clip_menu = None;
                if self.is_track_locked(tid) {
                    self.notice = "Track is locked — unlock it to edit fades".into();
                    return iced::Task::none();
                }
                let before = self.project.clone();
                let tm = self.tempo_map.clone();
                let sr = self.sample_rate;
                if let Some(c) = self.find_clip_mut(tid, cid) {
                    let len_t = match c {
                        Clip::Midi { length, .. } => *length,
                        Clip::Audio { start, source_length, .. } => {
                            let s0 = tm.tick_to_samples(*start, sr);
                            Tick((tm.samples_to_tick(s0 + *source_length, sr).0 - start.0).max(240))
                        }
                    };
                    let fo = c.fade_out_ticks();
                    c.set_fades(fade_ticks, fo, len_t);
                    self.commit_edit("Fade In", before);
                    self.invalidate_timeline();
                    self.notice = "Applied Fade In (drag corner dot to fine-tune)".into();
                }
            }
            Message::ApplyClipFadeOut(tid, cid, fade_ticks) => {
                self.clip_menu = None;
                if self.is_track_locked(tid) {
                    self.notice = "Track is locked — unlock it to edit fades".into();
                    return iced::Task::none();
                }
                let before = self.project.clone();
                let tm = self.tempo_map.clone();
                let sr = self.sample_rate;
                if let Some(c) = self.find_clip_mut(tid, cid) {
                    let len_t = match c {
                        Clip::Midi { length, .. } => *length,
                        Clip::Audio { start, source_length, .. } => {
                            let s0 = tm.tick_to_samples(*start, sr);
                            Tick((tm.samples_to_tick(s0 + *source_length, sr).0 - start.0).max(240))
                        }
                    };
                    let fi = c.fade_in_ticks();
                    c.set_fades(fi, fade_ticks, len_t);
                    self.commit_edit("Fade Out", before);
                    self.invalidate_timeline();
                    self.notice = "Applied Fade Out (drag corner dot to fine-tune)".into();
                }
            }
            Message::SetClipFadeInCurve(tid, cid, curve) => {
                self.clip_menu = None;
                if self.is_track_locked(tid) {
                    self.notice = "Track is locked — unlock it to edit fades".into();
                    return iced::Task::none();
                }
                let before = self.project.clone();
                if let Some(c) = self.find_clip_mut(tid, cid) {
                    c.set_fade_in_curve(curve);
                    self.commit_edit("Fade In Curve", before);
                    self.invalidate_timeline();
                    self.notice = format!("Fade In curve: {curve:?}");
                }
            }
            Message::SetClipFadeOutCurve(tid, cid, curve) => {
                self.clip_menu = None;
                if self.is_track_locked(tid) {
                    self.notice = "Track is locked — unlock it to edit fades".into();
                    return iced::Task::none();
                }
                let before = self.project.clone();
                if let Some(c) = self.find_clip_mut(tid, cid) {
                    c.set_fade_out_curve(curve);
                    self.commit_edit("Fade Out Curve", before);
                    self.invalidate_timeline();
                    self.notice = format!("Fade Out curve: {curve:?}");
                }
            }
            Message::ClearClipFades(tid, cid) => {
                self.clip_menu = None;
                if self.is_track_locked(tid) {
                    self.notice = "Track is locked — unlock it to edit fades".into();
                    return iced::Task::none();
                }
                let before = self.project.clone();
                if let Some(c) = self.find_clip_mut(tid, cid) {
                    c.set_fades(Tick::ZERO, Tick::ZERO, Tick(1));
                    self.commit_edit("Clear Fades", before);
                    self.invalidate_timeline();
                    self.notice = "Cleared clip fades".into();
                }
            }
            Message::RecoverAutosave => {
                if let Some(rec) = self.pending_recovery.take() {
                    match project_io::load_recovery_envelope(&rec) {
                        Ok(env) => {
                            // From now on it is the recovery file of this window.
                            let own = project_io::own_recovery_file(&project_io::default_autosave_dir());
                            let _ = std::fs::rename(&rec, own);
                            self.reset_transport_and_views_for_project_load();
                            self.project = env.project;
                            self.project_folder = env.project_folder;
                            self.project_file = env.alo_file;
                            self.ids = self.project.next_id_gen();
                            self.undo.clear();
                            self.selected_track = self.project.tracks.first().map(|t| t.id);
                            self.selected_clip = self
                                .project
                                .tracks
                                .first()
                                .and_then(|t| t.clips.first())
                                .map(|c| c.id());
                            self.audio_assets.clear();
                            self.peaks.clear();
                            self.soundfonts.clear();
                            let mut warnings = Vec::new();
                            let folder = self.project_folder.clone();
                            self.reload_assets_opt(folder.as_deref(), &mut warnings);
                            self.missing_assets = warnings.clone();
                            self.hydrate_all_devices();
                            self.auto_frame_piano_roll();
                            self.sync_drafts();
                            self.compile_and_send_snapshot();
                            self.invalidate_timeline();
                            self.tour_state = tour::TourState::Inactive;
                            self.dirty = true;
                            // Keep recovery.json on disk until the user successfully saves or explicitly discards,
                            // so another crash before the next autosave tick cannot lose the recovered work.
                            self.last_autosave = Instant::now();
                            self.notice = if warnings.is_empty() {
                                format!("Recovered '{}'", self.project.name)
                            } else {
                                format!("Recovered '{}' (missing: {})", self.project.name, warnings.join(", "))
                            };
                        }
                        Err(e) => {
                            self.notice = format!("Could not load recovery file: {e}");
                        }
                    }
                }
            }
            Message::DiscardAutosave => {
                if let Some(rec) = self.pending_recovery.take() {
                    project_io::clear_recovery(&rec);
                    self.notice = "Discarded autosaved recovery snapshot".into();
                }
            }
            Message::WindowCloseRequested if self.export_job.is_some() => {
                self.notice = "An export is still running. Wait for it, or cancel it first.".into();
            }
            Message::WindowCloseRequested => {
                if self.has_unsaved_changes() {
                    self.pending_action = Some(PendingDiscardAction::Quit);
                    self.close_confirm_open = true;
                } else {
                    return self.quit();
                }
            }
            Message::ConfirmSaveAndQuit => {
                self.close_confirm_open = false;
                if self.pending_action.is_none() {
                    self.pending_action = Some(PendingDiscardAction::Quit);
                }
                return self.update(Message::SaveProject);
            }
            Message::ConfirmDiscardAndQuit => {
                self.close_confirm_open = false;
                self.clear_own_recovery();
                return self.finish_pending_action();
            }
            Message::CancelQuit => {
                self.close_confirm_open = false;
                self.pending_action = None;
            }
            Message::SetThemePreset(preset) => self.set_theme_preset(preset),
            Message::SetStartupMode(mode) => self.set_startup_mode(mode),
            Message::ToggleSplitNumpadBanks => {
                self.app_config.drum_split_numpad_banks = !self.app_config.drum_split_numpad_banks;
                self.kb.split_numpad_banks = self.app_config.drum_split_numpad_banks;
                let _ = config::save_config(&self.app_config);
                self.notice = if self.kb.split_numpad_banks {
                    "Drum split mode ON: Number row = Bank A, Numpad = Bank B (hold 0 or Shift for pads 9–16)".into()
                } else {
                    "Drum split mode OFF: Number row & Numpad play active bank (hold 0, Numpad . or Shift for pads 9–16)".into()
                };
            }
            Message::ToggleAgentBridge => {
                self.app_config.agent_bridge_enabled = !self.app_config.agent_bridge_enabled;
                if self.app_config.agent_bridge_enabled && self.app_config.agent_bridge_token.trim().is_empty() {
                    self.app_config.agent_bridge_token = config::generate_agent_token();
                }
                let _ = config::save_config(&self.app_config);
                self.sync_agent_bridge();
            }
            Message::RegenerateAgentToken => {
                self.app_config.agent_bridge_token = config::generate_agent_token();
                let _ = config::save_config(&self.app_config);
                self.sync_agent_bridge();
                self.notice = "Generated a new AI Agent Bridge bearer token".into();
            }
            Message::ImportMidiFile => self.import_midi_dialog(),
            Message::ExportMidiFile => self.export_midi_dialog(),
            Message::CancelExport => self.cancel_export(),
            Message::BounceStems => self.bounce_stems_dialog(),
            Message::DismissMissingAssets => self.missing_assets.clear(),
            Message::DismissNotice => self.notice.clear(),
            Message::ToggleFileMenu => {
                self.file_menu_open = !self.file_menu_open;
                if self.file_menu_open {
                    self.clip_menu = None;
                }
            }
            Message::SelectSettingsTab(tab) => self.settings_tab = tab,
            Message::CreateClipOnSelectedTrack => {
                if let Some(tid) = self.selected_track {
                    let tick = self.current_tick();
                    let bar = daw_core::ticks_per_bar(self.project.time_sig);
                    let snapped = Tick((tick.0 / bar) * bar);
                    return self.update(Message::Timeline(TimelineMsg::CreateMidiClip {
                        track: tid,
                        start: snapped,
                    }));
                }
            }
            Message::ResetKeyMap => self.reset_keymap(),
            Message::StartKeyCapture(act) => {
                self.listening_shortcut = Some(act);
                self.kb.enabled = false;
                self.notice = format!("Press a key combo for '{}' (Esc to cancel)", act.label());
            }
            Message::CancelKeyCapture => {
                self.listening_shortcut = None;
                self.kb.enabled = !self.settings_open;
                self.notice = "Cancelled shortcut capture".into();
            }
            Message::StartGuidedTour => {
                self.manual_open = false;
                self.settings_open = false;
                self.clap_browser_open = false;
                self.listening_shortcut = None;
                self.kb.enabled = true;
                if self.has_unsaved_changes() {
                    self.pending_action = Some(PendingDiscardAction::StartTour);
                    self.close_confirm_open = true;
                } else {
                    self.load_tour_demo();
                    self.tour_state = tour::TourState::Active(0);
                }
            }
            Message::SkipGuidedTourToPrefs => {
                self.manual_open = false;
                self.tour_state = tour::TourState::Inactive;
                self.app_config.onboarding_complete = true;
                let _ = config::save_config(&self.app_config);
                self.settings_open = true;
                self.kb.enabled = false;
                self.notice = "Set your custom Plugins & Export folders, or click Rebind to customize hotkeys.".into();
            }
            Message::DismissTourBanner | Message::TourStop => {
                self.tour_state = tour::TourState::Inactive;
                self.app_config.onboarding_complete = true;
                let _ = config::save_config(&self.app_config);
            }
            Message::TourNext => {
                if let tour::TourState::Active(i) = self.tour_state {
                    if i + 1 < tour::TOUR_STEPS.len() {
                        let next = i + 1;
                        self.tour_state = tour::TourState::Active(next);
                        // Auto-open the Looper bar on Step 4 so LOOP REC [R] is visibly on screen.
                        if next == 3 {
                            self.looper_open = true;
                        }
                    } else {
                        self.tour_state = tour::TourState::Inactive;
                        self.app_config.onboarding_complete = true;
                        let _ = config::save_config(&self.app_config);
                    }
                }
            }
            Message::TourBack => {
                if let tour::TourState::Active(i) = self.tour_state {
                    self.tour_state = tour::TourState::Active(i.saturating_sub(1));
                }
            }
            Message::PickModelsDir => {
                if let Some(dir) = rfd::FileDialog::new().set_title("Choose Optional Neural Models Folder").pick_folder() {
                    self.installed_models = neural_models::scan_models_dir(&dir);
                    self.app_config.neural_models_dir = Some(dir.clone());
                    let _ = config::save_config(&self.app_config);
                    self.notice = format!("Found {} model(s) in {}", self.installed_models.len(), dir.display());
                }
            }
            Message::RescanModels => {
                self.installed_models = self
                    .app_config
                    .neural_models_dir
                    .as_deref()
                    .map(neural_models::scan_models_dir)
                    .unwrap_or_default();
                self.notice = format!("Detected {} local model(s)", self.installed_models.len());
            }
            Message::SelectChordMood(mood) => {
                self.chord_mood = mood;
                self.notice = format!("Chord preset: {} (click +Chords to insert)", mood.label());
            }
            Message::InsertChordProgression(mood) => {
                let prev = Self::project_device_kinds(&self.project);
                let before = self.project.clone();
                let start = Tick((self.current_tick().0 / ticks_per_bar(self.project.time_sig)) * ticks_per_bar(self.project.time_sig));
                let added = chords::insert_chord_progression(&mut self.project, &mut self.ids, mood, start);
                self.hydrate_missing_devices(&prev);
                self.selected_track = self.project.tracks.last().map(|t| t.id);
                self.selected_clip = self.project.tracks.last().and_then(|t| t.clips.first()).map(|c| c.id());
                self.sync_drafts();
                self.commit_edit("Insert Chord Progression", before);
                self.invalidate_timeline();
                self.notice = format!("Added {added} editable tracks ({})", mood.label());
            }
            Message::DuplicateClip(tid, cid) => {
                self.clip_menu = None;
                if self.is_track_locked(tid) {
                    self.notice = "Track is locked — unlock it to duplicate clips".into();
                    return iced::Task::none();
                }
                let before = self.project.clone();
                let mut new_cid = None;
                let tm = self.tempo_map.clone();
                let assets = self.project.assets.clone();
                if let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid)
                    && let Some(orig) = t.clips.iter().find(|c| c.id() == cid).cloned()
                {
                    let audio_len = match &orig {
                        Clip::Audio { start, asset, source_length, .. } => {
                            let sr_a = assets
                                .iter()
                                .find(|a| a.id == *asset)
                                .and_then(|a| match a.kind {
                                    AssetKind::Audio { sample_rate, .. } => Some(sample_rate),
                                    _ => None,
                                })
                                .unwrap_or(self.sample_rate);
                            let s0 = tm.tick_to_samples(*start, self.sample_rate);
                            let dur_s = (*source_length as f64 * self.sample_rate as f64 / sr_a.max(1) as f64).round() as u64;
                            Tick((tm.samples_to_tick(s0 + dur_s, self.sample_rate).0 - start.0).max(240))
                        }
                        Clip::Midi { .. } => Tick::ZERO,
                    };
                    let dup = clip_ops::duplicate_clip(&orig, &mut self.ids, audio_len);
                    new_cid = Some(dup.id());
                    t.clips.push(dup);
                }
                if let Some(nc) = new_cid {
                    self.selected_track = Some(tid);
                    self.selected_clip = Some(nc);
                    self.heal_selection();
                    self.commit_edit("Duplicate Clip", before);
                    self.invalidate_timeline();
                    self.notice = "Duplicated clip (Undo to revert)".into();
                }
            }
            Message::SplitClipAtPlayhead(tid, cid) => {
                let at = self.current_tick();
                if let Err(e) = self.split_clip(tid, cid, at) {
                    self.notice = e;
                }
            }
            Message::CrossfadeClip(tid, cid) => {
                if let Err(e) = self.crossfade_clip(tid, cid, clip_ops::CROSSFADE_SECS) {
                    self.notice = e;
                }
            }
            Message::DraftClipSpeed(draft) => self.speed_draft = Some(draft),
            Message::ApplyClipSpeed(tid, cid) => {
                if let Some(d) = self.speed_draft.filter(|d| d.clip == cid)
                    && let Err(e) = self.set_clip_speed(tid, cid, d.speed, d.semitones)
                {
                    self.notice = e;
                }
            }
            Message::PickTake(tid, cid, n) => {
                if let Err(e) = self.pick_take(tid, cid, n) {
                    self.notice = e;
                }
            }
            Message::ResetClipSpeed(tid, cid) => {
                if let Err(e) = self.set_clip_speed(tid, cid, 1.0, 0.0) {
                    self.notice = e;
                }
            }
            Message::FitClipToBars(tid, cid) => {
                if let Err(e) = self.fit_clip_to_bars(tid, cid) {
                    self.notice = e;
                }
            }
            Message::PickWorkerPath => self.pick_neural_worker(),
            Message::ClearWorkerPath => self.clear_neural_worker(),
            Message::SeparateClipStems(tid, cid, two_stems) => {
                if let Err(e) = self.separate_clip_stems(tid, cid, two_stems) {
                    self.notice = e;
                }
            }
            Message::CleanClip(tid, cid, strength) => {
                if let Err(e) = self.clean_clip(tid, cid, strength) {
                    self.notice = e;
                }
            }
            Message::ToggleCleanVersion(tid, cid) => {
                if let Err(e) = self.toggle_clean_version(tid, cid) {
                    self.notice = e;
                }
            }
            Message::AddVocalPolish(tid) => {
                if let Err(e) = self.add_vocal_polish(tid) {
                    self.notice = e;
                }
            }
            Message::Mixer(msg) => self.update_mixer(msg),
            Message::ToggleFreeze(tid) => {
                if let Err(e) = self.toggle_freeze(tid) {
                    self.notice = e;
                }
            }
            Message::SaveSharingCopy => {
                let stem = project_file_stem(&self.project.name);
                let (tx, rx) = std::sync::mpsc::channel();
                self.share_dialog_rx = Some(rx);
                std::thread::spawn(move || {
                    let dlg = rfd::FileDialog::new()
                        .set_title("Save a Copy for Sharing")
                        .add_filter("Anti-Logic Project (.alo)", &["alo"])
                        .set_file_name(format!("{stem}-shared.alo"));
                    let _ = tx.send(dlg.save_file());
                });
            }
            Message::InstallSeparation => self.install_separation_engine(),
            Message::ScreenshotTaken(shot) => self.save_screenshot(&shot),
            Message::SetMidiInput(on) => self.set_midi_input(on),
            Message::SetVoiceModel(model) => {
                self.app_config.voice_model = model;
                let _ = config::save_config(&self.app_config);
            }
            Message::CancelAiTask => self.cancel_ai_task(),
            Message::ExtractPolyMidi(tid, cid) => {
                if let Err(e) = self.clip_to_notes(tid, cid) {
                    self.notice = e;
                }
            }
            Message::ConvertClipToMidi(tid, cid) => {
                self.clip_menu = None;
                let found = self
                    .project
                    .tracks
                    .iter()
                    .find(|t| t.id == tid)
                    .and_then(|t| t.clips.iter().find(|c| c.id() == cid))
                    .and_then(|c| match c {
                        Clip::Audio { name, start, asset, source_offset, source_length, reversed, .. } => {
                            Some((name.clone(), *start, *asset, *source_offset, *source_length, *reversed))
                        }
                        _ => None,
                    });
                let Some((cname, cstart, aid, mut off, len, reversed)) = found else {
                    self.notice = "Select an audio clip to extract melody MIDI".into();
                    return iced::Task::none();
                };
                let Some(mut buf) = self.audio_assets.get(&aid).cloned() else {
                    self.notice = "Audio asset not loaded for melody extraction".into();
                    return iced::Task::none();
                };
                if reversed {
                    // Analyse what is actually heard: the clip's window, played backwards.
                    let end = ((off + len) as usize).min(buf.len());
                    let start = (off as usize).min(end);
                    buf = daw_engine::AudioBuffer::from_vecs(
                        buf.left[start..end].iter().rev().copied().collect(),
                        buf.right[start..end].iter().rev().copied().collect(),
                    );
                    off = 0;
                }
                let tm = self.tempo_map.clone();
                let midi_clip = clip_ops::extract_melody_to_midi(
                    &buf,
                    off,
                    len,
                    cstart,
                    &cname,
                    &tm,
                    self.sample_rate,
                    &mut self.ids,
                );
                let note_count = match &midi_clip {
                    Clip::Midi { notes, .. } => notes.len(),
                    _ => 0,
                };
                self.add_notes_track(format!("{cname} MIDI"), midi_clip, "Turn Melody into Notes");
                self.notice = format!("Found {note_count} notes. They are on the new track '{cname} MIDI'.");
            }            other => match self.handle_track_msg(other) {
                Ok(task) => return task,
                Err(_) => {}
            },
        }
        iced::Task::none()
    }

    fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([
            event::listen().map(Message::AppEvent),
            iced::window::frames().map(|_| Message::FrameTick),
            Subscription::run(heartbeat),
            iced::window::close_requests().map(|_| Message::WindowCloseRequested),
        ])
    }

}


/// A minimised window gets no frames on Windows, but recording and plugins still need attention.
fn heartbeat() -> iced::futures::channel::mpsc::Receiver<Message> {
    let (mut tx, rx) = iced::futures::channel::mpsc::channel(1);
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_millis(100));
            if tx.try_send(Message::FrameTick).is_err_and(|e| e.is_disconnected()) {
                return;
            }
        }
    });
    rx
}

fn project_file_stem(name: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for c in name.trim().chars() {
        if c.is_alphanumeric() || c == '_' {
            out.push(c);
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    let trimmed = out.trim_end_matches('-');
    if trimmed.is_empty() {
        "Untitled".to_string()
    } else {
        trimmed.to_string()
    }
}

/// The app has no console window of its own. Started from one, it still writes there.
#[cfg(windows)]
fn use_console_of_parent() {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn AttachConsole(process: u32) -> i32;
    }
    const PARENT: u32 = u32::MAX;
    // SAFETY: fails without effect when there is none.
    unsafe { AttachConsole(PARENT) };
}

fn main() -> iced::Result {
    #[cfg(windows)]
    use_console_of_parent();
    let args: Vec<String> = std::env::args().collect();
    if let Some(pos) = args.iter().position(|a| a == "--bounce") {
        let Some(folder) = args.get(pos + 1) else {
            eprintln!("Usage: anti-logic --bounce <project_folder> <output.wav>");
            std::process::exit(1);
        };
        let Some(out_wav) = args.get(pos + 2) else {
            eprintln!("Usage: anti-logic --bounce <project_folder> <output.wav>");
            std::process::exit(1);
        };
        if let Err(e) = run_headless_bounce(std::path::Path::new(folder), std::path::Path::new(out_wav)) {
            eprintln!("Bounce failed: {e}");
            std::process::exit(1);
        }
        return Ok(());
    }
    if let Some(pos) = args.iter().position(|a| a == "--headless-soak") {
        let secs = args.get(pos + 1).and_then(|s| s.parse().ok()).unwrap_or(4);
        if let Err(e) = run_headless_soak(secs) {
            eprintln!("Soak failed: {e}");
            std::process::exit(1);
        }
        return Ok(());
    }
    let cli_agent_port = args
        .iter()
        .position(|a| a == "--agent-port")
        .and_then(|pos| args.get(pos + 1))
        .and_then(|s| s.parse::<u16>().ok());
    let open_folder = args
        .iter()
        .position(|a| a == "--open")
        .and_then(|pos| args.get(pos + 1))
        .map(PathBuf::from)
        .or_else(|| {
            args.get(1)
                .filter(|a| !a.starts_with('-') && a.to_ascii_lowercase().ends_with(".alo"))
                .map(PathBuf::from)
        });
    let _ = TaktApp::new;
    #[cfg_attr(not(target_os = "linux"), allow(unused_mut))]
    let mut win = iced::window::Settings {
        size: Size::new(1440.0, 860.0),
        exit_on_close_request: false,
        icon: iced::window::icon::from_rgba(
            include_bytes!("../../../assets/branding/icon-64.rgba").to_vec(),
            64,
            64,
        )
        .ok(),
        ..Default::default()
    };
    #[cfg(target_os = "linux")]
    {
        win.platform_specific.application_id = "anti-logic".to_string();
    }

    iced::application(
        move || TaktApp::new_with_options(open_folder.clone(), cli_agent_port),
        TaktApp::update,
        TaktApp::view,
    )
    .title(|app: &TaktApp| {
        if app.dirty {
            format!("Anti-Logic — {} *", app.project.name)
        } else {
            format!("Anti-Logic — {}", app.project.name)
        }
    })
    .subscription(TaktApp::subscription)
    .window(win)
    .font(theme::FONT_FILES[0])
    .font(theme::FONT_FILES[1])
    .default_font(theme::FONT)
    .theme(|_: &TaktApp| theme::current())
    .run()
}

#[cfg(test)]
mod dropout_tests {
    use super::*;

    #[test]
    fn warns_about_several_dropouts_but_not_all_the_time() {
        let t0 = Instant::now();
        let at = |s| t0 + Duration::from_secs(s);
        let mut w = DropoutWatch::default();
        assert_eq!(w.check(50, false, at(0)), None); // nobody is listening
        assert_eq!(w.check(51, true, at(1)), None); // a single one
        assert_eq!(w.check(52, true, at(20)), None); // long after: still a single one
        assert_eq!(w.check(55, true, at(22)), Some(4));
        assert_eq!(w.check(65, true, at(30)), None); // said so just now
        assert_eq!(w.check(2, true, at(90)), None); // the audio device was opened again
        assert_eq!(w.check(6, true, at(95)), Some(4));
    }
}
