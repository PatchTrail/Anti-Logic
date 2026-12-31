//! Anti-Logic — Cohesive Logic Pro-inspired dark studio composition environment
//! (timeline with cached layers & inline M/S, auto-framed piano roll + drum lanes,
//! automation curves, instrument & FX smart controls, CLAP & VST3 hosting, atomic project I/O).

mod audio_files;
mod clip_ops;
mod headless;
mod automation_view;
mod chords;
mod clap_browser;
mod config;
mod icons;
mod keyboard;
mod keymap;
mod keys_strip;
mod kit_library;
mod kits;
mod looper;
mod manual;
mod midi_io;
mod neural_models;
mod piano_roll;
mod project_io;
mod settings;
mod theme;
mod timeline;
mod types;
mod v2_actions;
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
    ClapHostedInstance, ClapParamInfo, EditorAction, HostedPlugin, ScannedPlugin,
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


fn load_external_plugin(
    meta: &ScannedPlugin,
    is_instrument: bool,
    sample_rate: u32,
    saved_state: &[u8],
    param_values: &[(u32, f64)],
) -> Result<(HostedPlugin, Vec<ClapParamInfo>, Box<dyn ExternalAudioProcessor>), String> {
    match meta.format {
        PluginFormat::Clap => {
            let mut inst = ClapHostedInstance::load(&meta.path, &meta.id, &meta.name, is_instrument)?;
            let _ = inst.load_state(saved_state);
            let params = inst.params(usize::MAX);
            let mut proc = inst.activate_processor(sample_rate)?;
            for &(pid, val) in param_values {
                proc.set_param(pid, val);
            }
            Ok((HostedPlugin::Clap(inst), params, Box::new(proc)))
        }
        PluginFormat::Vst3 => {
            let (mut inst, mut proc) = Vst3HostedInstance::load_split(
                &meta.path,
                &meta.id,
                &meta.name,
                is_instrument,
                sample_rate,
                saved_state,
            )?;
            let params = inst.params(usize::MAX);
            for &(pid, val) in param_values {
                proc.set_param(pid, val);
            }
            Ok((HostedPlugin::Vst3(inst), params, Box::new(proc)))
        }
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
    cpu_load: f32,
    xruns: u64,
    status_line: String,
    notice: String,
    selected_track: Option<TrackId>,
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
    manual_section: manual::ManualSection,
    settings_open: bool,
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
    metronome_on: bool,
    quantize_idx: usize,
    prev_melodic_oct: Option<i8>,
    last_note_label: String,
    clap_browser_open: bool,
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
    clap_instances: HashMap<DeviceId, HostedPlugin>,
    clap_params: HashMap<DeviceId, Vec<ClapParamInfo>>,
    device_latencies: HashMap<DeviceId, u32>,
    auto_target_idx: usize,
    auto_curve: AutomationCurve,
    tempo_map: TempoMap,
    bpm_draft: String,
    track_name_draft: String,
    logo_handle: image::Handle,
    recording_notes: HashMap<u8, (ClipId, Tick, u8)>, // pitch -> (clip, start_tick, vel)
    sample_rate: u32,
    pending_recovery: Option<PathBuf>,
    close_confirm_open: bool,
    pending_action: Option<PendingDiscardAction>,
    last_autosave: Instant,
    dirty: bool,
}

impl TaktApp {
    fn new() -> Self {
        Self::new_with_open(None)
    }

    fn new_with_open(open_folder: Option<PathBuf>) -> Self {
        let app_config = config::load_config();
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
        let bpm_draft = format!("{:.0}", tempo_map.initial_bpm());

        let req_sr = app_config.sample_rate.max(8_000);
        let snap = Arc::new(ArrangementSnapshot::compile(
            &project,
            req_sr,
            &HashMap::new(),
            &HashMap::new(),
        ));
        let (audio, status_line, sample_rate) = match AudioHost::start(req_sr, app_config.buffer_size, snap) {
            Ok(mut host) => {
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
        let pending_recovery = if open_folder.is_none() {
            project_io::find_recovery_file(&project_io::default_autosave_dir())
        } else {
            None
        };

        let installed_models = app_config
            .neural_models_dir
            .as_deref()
            .map(neural_models::scan_models_dir)
            .unwrap_or_default();
        let mut app = Self {
            project,
            project_folder: None,
            project_file: None,
            ids,
            undo: UndoStack::new(),
            audio,
            kb: TypingKeyboard::default(),
            playing: false,
            recording: false,
            playhead_samples: 0,
            peak_l: 0.0,
            peak_r: 0.0,
            cpu_load: 0.0,
            xruns: 0,
            status_line,
            notice: String::new(),
            selected_track,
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
            manual_section: manual::ManualSection::Layout,
            settings_open: false,
            recent_menu_open: false,
            clip_menu: None,
            keys_strip_open: app_config.keys_strip_open,
            looper_open: app_config.looper_open,
            looper_bars: app_config.default_looper_bars.clamp(1, 16),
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
            scanned_plugins: Vec::new(),
            clap_instances: HashMap::new(),
            clap_params: HashMap::new(),
            device_latencies: HashMap::new(),
            auto_target_idx: 0,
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
            sample_rate,
            pending_recovery,
            close_confirm_open: false,
            pending_action: None,
            last_autosave: Instant::now(),
            dirty: false,
        };
        if let Some(target) = open_folder {
            app.load_folder(&target);
        }
        app.auto_frame_piano_roll();
        app
    }

    fn auto_frame_piano_roll(&mut self) {
        let Some(tid) = self.selected_track else {
            return;
        };
        let Some(track) = self.project.tracks.iter().find(|t| t.id == tid) else {
            return;
        };
        if matches!(
            track.instrument.as_ref().map(|d| &d.kind),
            Some(DeviceKind::DrumSampler { .. })
        ) {
            self.piano_low_pitch = 36;
            // Auto-map typing keyboard to Oct 2 (MIDI 36..51 = Pads 1..16!)
            if self.prev_melodic_oct.is_none() {
                self.prev_melodic_oct = Some(self.kb.octave);
            }
            self.kb.octave = 2;
            return;
        }
        if let Some(prev) = self.prev_melodic_oct.take() {
            self.kb.octave = prev;
        }
        let clip_opt = self
            .selected_clip
            .and_then(|cid| track.clips.iter().find(|c| c.id() == cid));
        if let Some(Clip::Midi { notes, .. }) = clip_opt
            && !notes.is_empty()
        {
            let mut sum = 0i32;
            for n in notes {
                sum += n.pitch as i32;
            }
            let avg = sum / notes.len() as i32;
            self.piano_low_pitch = (avg - 13).clamp(12, 84);
        }
    }

    fn load_folder(&mut self, dir: &std::path::Path) {
        match project_io::load_project_any(dir) {
            Ok(loaded) => {
                self.project = loaded.project;
                self.project_folder = Some(loaded.folder.clone());
                self.project_file = loaded.alo_file.clone();
                let recent_entry = loaded.alo_file.clone().unwrap_or_else(|| loaded.folder.clone());
                self.app_config.push_recent(recent_entry);
                let _ = config::save_config(&self.app_config);
                self.piano_scroll_x_beats = 0.0;
                self.scroll_x_beats = 0.0;
                self.recent_menu_open = false;
                self.ids = self.project.next_id_gen();
                self.undo.clear();
                self.selected_track = self.project.tracks.first().map(|t| t.id);
                self.selected_clip = self
                    .project
                    .tracks
                    .first()
                    .and_then(|t| t.clips.first())
                    .map(|c| c.id());
                self.selected_notes.clear();
                self.piano_isolate_notes = false;
                self.sync_drafts();
                self.audio_assets.clear();
                self.peaks.clear();
                self.soundfonts.clear();
                let folder = self.project_folder.clone().unwrap();
                let mut load_warnings = loaded.missing_assets;
                self.reload_assets_from_folder(&folder, &mut load_warnings);
                self.hydrate_all_devices();
                self.auto_frame_piano_roll();
                self.push_snapshot();
                self.invalidate_timeline();
                self.dirty = false;
                self.missing_assets = load_warnings.clone();
                self.notice = if load_warnings.is_empty() {
                    format!("Opened {}", dir.display())
                } else {
                    format!("Missing assets: {}", load_warnings.join(", "))
                };
            }
            Err(e) => self.notice = format!("Open error: {e}"),
        }
    }

    fn reload_assets_from_folder(&mut self, folder: &std::path::Path, warnings: &mut Vec<String>) {
        for asset in self.project.assets.clone() {
            if let Some(path) = project_io::resolve_asset_path(folder, &asset.location) {
                match asset.kind {
                    AssetKind::Audio { .. } => {
                        match audio_files::decode_audio_file(&path, self.sample_rate) {
                            Ok(dec) => {
                                self.peaks.insert(asset.id, dec.peaks);
                                self.audio_assets.insert(asset.id, dec.buffer);
                            }
                            Err(e) => warnings.push(e),
                        }
                    }
                    AssetKind::SoundFont => match audio_files::load_soundfont(&path) {
                        Ok(sf) => {
                            self.soundfonts.insert(asset.id, sf);
                        }
                        Err(e) => warnings.push(e),
                    },
                }
            } else if let AssetLocation::Project { path } = &asset.location {
                warnings.push(path.clone());
            }
        }
    }

    fn force_new_project(&mut self) {
        self.project = Project::new_starter();
        self.project_folder = None;
        self.project_file = None;
        self.missing_assets.clear();
        self.audio_assets.clear();
        self.peaks.clear();
        self.soundfonts.clear();
        self.ids = self.project.next_id_gen();
        self.undo.clear();
        self.selected_track = self.project.tracks.first().map(|t| t.id);
        self.selected_clip = self
            .project
            .tracks
            .first()
            .and_then(|t| t.clips.first())
            .map(|c| c.id());
        self.selected_notes.clear();
        self.piano_isolate_notes = false;
        self.sync_drafts();
        self.hydrate_all_devices();
        self.push_snapshot();
        self.invalidate_timeline();
        self.dirty = false;
        self.notice = "New project created".into();
    }

    fn open_project_dialog(&mut self) {
        let mut dlg = rfd::FileDialog::new()
            .set_title("Open Anti-Logic Project (.alo or project.json)")
            .add_filter("Anti-Logic Projects", &["alo", "json"]);
        if let Some(dir) = self
            .project_file
            .as_ref()
            .and_then(|p| p.parent())
            .or(self.project_folder.as_deref())
        {
            dlg = dlg.set_directory(dir);
        }
        if let Some(file) = dlg.pick_file() {
            self.load_folder(&file);
        }
    }

    fn finish_pending_action(&mut self) -> iced::Task<Message> {
        match self.pending_action.take() {
            Some(PendingDiscardAction::Quit) => iced::exit(),
            Some(PendingDiscardAction::NewProject) => {
                self.force_new_project();
                iced::Task::none()
            }
            Some(PendingDiscardAction::OpenDialog) => {
                self.open_project_dialog();
                iced::Task::none()
            }
            Some(PendingDiscardAction::OpenRecent(path)) => {
                if path.exists() {
                    self.load_folder(&path);
                } else {
                    self.notice = format!("Project not found: {}", path.display());
                }
                iced::Task::none()
            }
            None => iced::Task::none(),
        }
    }

    fn device_kind_tag(kind: &DeviceKind) -> u8 {
        match kind {
            DeviceKind::BuiltinSynth(_) => 0,
            DeviceKind::DrumSampler { .. } => 1,
            DeviceKind::SoundFont { .. } => 2,
            DeviceKind::BuiltinEffect(_) => 3,
            DeviceKind::Clap { .. } => 4,
        }
    }

    fn project_device_kinds(project: &Project) -> HashMap<DeviceId, u8> {
        let mut map = HashMap::new();
        for t in &project.tracks {
            if let Some(inst) = &t.instrument {
                map.insert(inst.id, Self::device_kind_tag(&inst.kind));
            }
            for fx in &t.strip.effects {
                map.insert(fx.id, Self::device_kind_tag(&fx.kind));
            }
        }
        for fx in &project.master.effects {
            map.insert(fx.id, Self::device_kind_tag(&fx.kind));
        }
        map
    }

    /// Reinstall live DSP processors ONLY for devices restored by Undo/Redo (or switched kind),
    /// keeping every untouched track's live voices, delays, and plugin tails completely intact.
    fn hydrate_missing_devices(&mut self, prev_kinds: &HashMap<DeviceId, u8>) {
        let needs_rebuild = |dev: &Device| -> bool {
            prev_kinds.get(&dev.id) != Some(&Self::device_kind_tag(&dev.kind))
        };
        let Some(a) = &mut self.audio else {
            return;
        };
        for t in &self.project.tracks {
            if let Some(inst) = &t.instrument
                && needs_rebuild(inst)
            {
                match &inst.kind {
                    DeviceKind::BuiltinSynth(p) => {
                        a.install_processor(
                            inst.id,
                            LiveProcessorPayload::Synth(Box::new(SubtractiveSynth::new(
                                self.sample_rate as f32,
                                *p,
                            ))),
                        );
                    }
                    DeviceKind::DrumSampler { pads, pads_b, .. } => {
                        let mut ds = DrumSampler::new(self.sample_rate as f32);
                        ds.apply_pad_configs_bank(0, pads);
                        ds.apply_pad_configs_bank(1, pads_b);
                        for (bank_offset, bank_pads) in [(0usize, pads), (DRUM_PAD_COUNT, pads_b)] {
                            for pad in bank_pads {
                                if let Some(aid) = pad.asset
                                    && let Some(buf) = self.audio_assets.get(&aid)
                                {
                                    ds.swap_pad_buffer(
                                        bank_offset + pad.index as usize,
                                        Some(PadBuffer {
                                            left: buf.left.clone(),
                                            right: buf.right.clone(),
                                        }),
                                    );
                                }
                            }
                        }
                        a.install_processor(inst.id, LiveProcessorPayload::Drums(Box::new(ds)));
                    }
                    DeviceKind::SoundFont { asset, bank, program, .. } => {
                        if let Some(sf) = self.soundfonts.get(asset)
                            && let Ok(synth) = audio_files::build_soundfont_synth(sf, self.sample_rate, *bank, *program)
                        {
                            a.install_processor(inst.id, LiveProcessorPayload::SoundFont(synth));
                        }
                    }
                    DeviceKind::Clap { plugin_id, state, param_values, .. } => {
                        if let Some(meta) = self.scanned_plugins.iter().find(|p| p.id == *plugin_id).cloned()
                            && let Ok((hosted, params, proc)) =
                                load_external_plugin(&meta, meta.is_instrument, self.sample_rate, state, param_values)
                        {
                            self.device_latencies.insert(inst.id, proc.latency_samples());
                            a.install_processor(inst.id, LiveProcessorPayload::External(proc));
                            self.clap_params.insert(inst.id, params);
                            self.clap_instances.insert(inst.id, hosted);
                        }
                    }
                    _ => {}
                }
            }
            for fx in &t.strip.effects {
                if !needs_rebuild(fx) {
                    continue;
                }
                match &fx.kind {
                    DeviceKind::BuiltinEffect(p) => {
                        a.install_processor(
                            fx.id,
                            LiveProcessorPayload::Effect(Box::new(BuiltinEffectDsp::from_params(
                                *p,
                                self.sample_rate as f32,
                            ))),
                        );
                    }
                    DeviceKind::Clap { plugin_id, state, param_values, .. } => {
                        if let Some(meta) = self.scanned_plugins.iter().find(|p| p.id == *plugin_id).cloned()
                            && let Ok((hosted, params, proc)) =
                                load_external_plugin(&meta, false, self.sample_rate, state, param_values)
                        {
                            self.device_latencies.insert(fx.id, proc.latency_samples());
                            a.install_processor(fx.id, LiveProcessorPayload::External(proc));
                            self.clap_params.insert(fx.id, params);
                            self.clap_instances.insert(fx.id, hosted);
                        }
                    }
                    _ => {}
                }
            }
        }
        for fx in &self.project.master.effects {
            if needs_rebuild(fx)
                && let DeviceKind::BuiltinEffect(p) = fx.kind
            {
                a.install_processor(
                    fx.id,
                    LiveProcessorPayload::Effect(Box::new(BuiltinEffectDsp::from_params(
                        p,
                        self.sample_rate as f32,
                    ))),
                );
            }
        }
    }

    fn invalidate_timeline(&mut self) {
        self.grid_cache.clear();
        self.clips_cache.clear();
    }

    fn compile_and_send_snapshot(&mut self) {
        self.tempo_map = self.project.build_tempo_map();
        let preview_proj;
        let proj_ref = if self.piano_isolate_notes
            && !self.selected_notes.is_empty()
            && let (Some(tid), Some(cid)) = (self.selected_track, self.selected_clip)
        {
            let mut p = self.project.clone();
            if let Some(t) = p.tracks.iter_mut().find(|t| t.id == tid)
                && let Some(Clip::Midi { notes, .. }) = t.clips.iter_mut().find(|c| c.id() == cid)
            {
                notes.retain(|n| self.selected_notes.contains(&n.id));
            }
            preview_proj = p;
            &preview_proj
        } else {
            &self.project
        };
        let snap = Arc::new(ArrangementSnapshot::compile(
            proj_ref,
            self.sample_rate,
            &self.audio_assets,
            &self.device_latencies,
        ));
        if let Some(a) = &mut self.audio {
            a.send_snapshot(snap);
        }
        self.clips_cache.clear();
    }

    fn push_snapshot(&mut self) {
        self.compile_and_send_snapshot();
        self.dirty = true;
    }

    fn clear_note_selection(&mut self) {
        let was_iso = self.piano_isolate_notes;
        self.selected_notes.clear();
        self.piano_isolate_notes = false;
        if was_iso {
            self.compile_and_send_snapshot();
        }
    }

    fn commit_edit(&mut self, label: &str, before: Project) {
        self.undo.push(label, before, self.project.clone());
        self.push_snapshot();
    }

    fn current_tick(&self) -> Tick {
        self.project
            .build_tempo_map()
            .samples_to_tick(self.playhead_samples, self.sample_rate)
    }

    fn find_clip_mut(&mut self, track_id: TrackId, clip_id: ClipId) -> Option<&mut Clip> {
        self.project
            .tracks
            .iter_mut()
            .find(|t| t.id == track_id)?
            .clips
            .iter_mut()
            .find(|c| c.id() == clip_id)
    }

    fn record_note_on(&mut self, pitch: u8, velocity: u8) {
        let Some(tid) = self.selected_track else {
            return;
        };
        let tick = self.current_tick();
        let clip_id = if let Some(cid) = self.selected_clip
            && self
                .project
                .tracks
                .iter()
                .find(|t| t.id == tid)
                .is_some_and(|t| t.clips.iter().any(|c| c.id() == cid && matches!(c, Clip::Midi { .. })))
        {
            cid
        } else {
            let cid = self.ids.clip();
            let bar_ticks = ticks_per_bar(self.project.time_sig);
            let clip_start = Tick((tick.0 / bar_ticks) * bar_ticks);
            if let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid) {
                t.clips.push(Clip::Midi {
                    id: cid,
                    name: "Recorded".into(),
                    start: clip_start,
                    length: Tick(bar_ticks * 2),
                    content_offset_ticks: Tick::ZERO,
                    fade_in_ticks: Tick::ZERO,
                    fade_out_ticks: Tick::ZERO,
                    fade_in_curve: AutomationCurve::Linear,
                    fade_out_curve: AutomationCurve::Linear,
                    notes: Vec::new(),
                    pitch_bend: Vec::new(),
                });
            }
            self.selected_clip = Some(cid);
            cid
        };
        self.recording_notes.insert(pitch, (clip_id, tick, velocity));
    }

    fn record_note_off(&mut self, pitch: u8) {
        let Some((cid, start_abs, velocity)) = self.recording_notes.remove(&pitch) else {
            return;
        };
        let Some(tid) = self.selected_track else {
            return;
        };
        let end_abs = self.current_tick();
        let loop_len_opt = if self.project.loop_enabled
            && self.project.loop_end.0 > self.project.loop_start.0
        {
            Some(Tick(self.project.loop_end.0 - self.project.loop_start.0))
        } else {
            None
        };
        let before = self.project.clone();
        let nid = self.ids.note();
        if let Some(Clip::Midi {
            start: clip_start,
            length: clip_len,
            notes,
            ..
        }) = self.find_clip_mut(tid, cid)
        {
            let (rel_start, dur) = if let Some(loop_len) = loop_len_opt {
                looper::wrap_note_into_loop(*clip_start, loop_len, start_abs, end_abs)
            } else {
                let rs = Tick((start_abs.0 - clip_start.0).max(0));
                let d = Tick((end_abs.0 - start_abs.0).max(180));
                if rs.0 + d.0 > clip_len.0 {
                    *clip_len = Tick(rs.0 + d.0 + TICKS_PER_QUARTER);
                }
                (rs, d)
            };
            notes.push(MidiNote {
                id: nid,
                pitch,
                start: rel_start,
                length: dur,
                velocity,
                muted: false,
            });
            self.commit_edit("Record MIDI Note", before);
        }
    }

    fn flush_recording_notes(&mut self) {
        let held: Vec<u8> = self.recording_notes.keys().copied().collect();
        for pitch in held {
            self.record_note_off(pitch);
        }
    }

    fn automation_choices(&self) -> Vec<AutoTargetChoice> {
        let Some(track) = self
            .selected_track
            .and_then(|id| self.project.tracks.iter().find(|t| t.id == id))
            .or_else(|| self.project.tracks.first())
        else {
            return Vec::new();
        };
        let mut out = vec![
            AutoTargetChoice {
                label: "Track Gain (dB)".into(),
                target: ParamId::TrackGain(track.id),
                min_bits: (-48.0f32).to_bits(),
                max_bits: (6.0f32).to_bits(),
            },
            AutoTargetChoice {
                label: "Track Pan".into(),
                target: ParamId::TrackPan(track.id),
                min_bits: (-1.0f32).to_bits(),
                max_bits: (1.0f32).to_bits(),
            },
        ];
        if let Some(inst) = &track.instrument {
            match &inst.kind {
                DeviceKind::BuiltinSynth(_) => {
                    for d in SYNTH_PARAMS {
                        out.push(AutoTargetChoice {
                            label: format!("Synth: {}", d.name),
                            target: ParamId::Device { device: inst.id, param: d.id },
                            min_bits: d.min.to_bits(),
                            max_bits: d.max.to_bits(),
                        });
                    }
                }
                DeviceKind::SoundFont { .. } => {
                    for d in daw_core::SOUNDFONT_PARAMS {
                        out.push(AutoTargetChoice {
                            label: format!("SF2: {}", d.name),
                            target: ParamId::Device { device: inst.id, param: d.id },
                            min_bits: d.min.to_bits(),
                            max_bits: d.max.to_bits(),
                        });
                    }
                }
                DeviceKind::Clap { .. } => {
                    if let Some(params) = self.clap_params.get(&inst.id) {
                        for p in params.iter().take(24) {
                            out.push(AutoTargetChoice {
                                label: format!("FX: {}", p.name),
                                target: ParamId::Device { device: inst.id, param: p.id },
                                min_bits: (p.min as f32).to_bits(),
                                max_bits: (p.max as f32).to_bits(),
                            });
                        }
                    }
                }
                _ => {}
            }
        }
        for fx in &track.strip.effects {
            match &fx.kind {
                DeviceKind::BuiltinEffect(p) => {
                    for d in p.descriptors() {
                        out.push(AutoTargetChoice {
                            label: format!("{}: {}", p.kind_name(), d.name),
                            target: ParamId::Device { device: fx.id, param: d.id },
                            min_bits: d.min.to_bits(),
                            max_bits: d.max.to_bits(),
                        });
                    }
                }
                DeviceKind::Clap { plugin_name, .. } => {
                    if let Some(params) = self.clap_params.get(&fx.id) {
                        for p in params.iter().take(24) {
                            out.push(AutoTargetChoice {
                                label: format!("{plugin_name}: {}", p.name),
                                target: ParamId::Device { device: fx.id, param: p.id },
                                min_bits: (p.min as f32).to_bits(),
                                max_bits: (p.max as f32).to_bits(),
                            });
                        }
                    }
                }
                _ => {}
            }
        }
        out
    }

    fn effective_drum_bank_b(&self) -> bool {
        if self.drawer_open && self.drawer_tab == DrawerTab::Instrument {
            self.drum_active_bank_b ^ self.kb_modifiers.shift()
        } else {
            self.drum_active_bank_b
        }
    }

    fn default_companion_kit(kit_a: &str) -> &'static str {
        if kit_a == "electronic" { "acoustic" } else { "electronic" }
    }

    fn install_drum_bank_buffers(
        audio: Option<&mut AudioHost>,
        device_id: DeviceId,
        bank_b: bool,
        pads: &[daw_core::DrumPad],
        audio_assets: &HashMap<AssetId, AudioBuffer>,
    ) {
        let Some(a) = audio else { return };
        let offset = if bank_b { DRUM_PAD_COUNT } else { 0 };
        for pad in pads {
            let buffer = pad.asset.and_then(|aid| audio_assets.get(&aid)).map(|b| PadBuffer {
                left: b.left.clone(),
                right: b.right.clone(),
            });
            a.install_processor(
                device_id,
                LiveProcessorPayload::DrumPad {
                    pad_index: offset + pad.index as usize,
                    buffer,
                },
            );
        }
    }

    fn hydrate_all_devices(&mut self) {
        // Pre-populate legacy single-bank drum tracks before borrowing `self.audio` so both
        // Bank A (`36..=51`) and Bank B (`52..=67`) stay simultaneously hot in RAM.
        let drum_prep: Vec<(TrackId, String, String, bool, bool)> = self
            .project
            .tracks
            .iter()
            .filter_map(|t| {
                let DeviceKind::DrumSampler { kit_id, pads, kit_b_id, pads_b } = &t.instrument.as_ref()?.kind else {
                    return None;
                };
                let ka = if kit_id.is_empty() { "acoustic".to_string() } else { kit_id.clone() };
                let kb = if kit_b_id.is_empty() {
                    Self::default_companion_kit(&ka).to_string()
                } else {
                    kit_b_id.clone()
                };
                let need_a = pads.iter().all(|p| p.asset.is_none());
                let need_b = pads_b.is_empty();
                (need_a || need_b).then_some((t.id, ka, kb, need_a, need_b))
            })
            .collect();
        for (tid, ka, kb, need_a, need_b) in drum_prep {
            let new_a = need_a.then(|| {
                kit_library::load_kit_by_id(
                    &mut self.project,
                    &mut self.ids,
                    &mut self.audio_assets,
                    &mut self.peaks,
                    self.sample_rate,
                    &ka,
                )
                .0
            });
            let new_b = need_b.then(|| {
                kit_library::load_kit_by_id(
                    &mut self.project,
                    &mut self.ids,
                    &mut self.audio_assets,
                    &mut self.peaks,
                    self.sample_rate,
                    &kb,
                )
                .0
            });
            if let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid)
                && let Some(inst) = &mut t.instrument
                && let DeviceKind::DrumSampler { kit_id, pads, kit_b_id, pads_b } = &mut inst.kind
            {
                if let Some(pa) = new_a {
                    *kit_id = ka;
                    *pads = pa;
                }
                if let Some(pb) = new_b {
                    *kit_b_id = kb;
                    *pads_b = pb;
                }
            }
        }

        let Some(a) = &mut self.audio else {
            return;
        };
        for t in &self.project.tracks {
            if let Some(inst) = &t.instrument {
                match &inst.kind {
                    DeviceKind::BuiltinSynth(p) => {
                        a.install_processor(
                            inst.id,
                            LiveProcessorPayload::Synth(Box::new(SubtractiveSynth::new(
                                self.sample_rate as f32,
                                *p,
                            ))),
                        );
                    }
                    DeviceKind::DrumSampler { pads, pads_b, .. } => {
                        let mut ds = DrumSampler::new(self.sample_rate as f32);
                        ds.apply_pad_configs_bank(0, pads);
                        ds.apply_pad_configs_bank(1, pads_b);
                        for (bank_offset, bank_pads) in [(0usize, pads), (DRUM_PAD_COUNT, pads_b)] {
                            for pad in bank_pads {
                                if let Some(aid) = pad.asset
                                    && let Some(buf) = self.audio_assets.get(&aid)
                                {
                                    ds.swap_pad_buffer(
                                        bank_offset + pad.index as usize,
                                        Some(PadBuffer {
                                            left: buf.left.clone(),
                                            right: buf.right.clone(),
                                        }),
                                    );
                                }
                            }
                        }
                        a.install_processor(inst.id, LiveProcessorPayload::Drums(Box::new(ds)));
                    }
                    DeviceKind::SoundFont { asset, bank, program, .. } => {
                        if let Some(sf) = self.soundfonts.get(asset)
                            && let Ok(synth) = audio_files::build_soundfont_synth(sf, self.sample_rate, *bank, *program)
                        {
                            a.install_processor(inst.id, LiveProcessorPayload::SoundFont(synth));
                        }
                    }
                    DeviceKind::Clap { plugin_id, state, param_values, .. } => {
                        if let Some(meta) = self.scanned_plugins.iter().find(|p| p.id == *plugin_id).cloned()
                            && let Ok((hosted, params, proc)) =
                                load_external_plugin(&meta, meta.is_instrument, self.sample_rate, state, param_values)
                        {
                            self.device_latencies.insert(inst.id, proc.latency_samples());
                            a.install_processor(inst.id, LiveProcessorPayload::External(proc));
                            self.clap_params.insert(inst.id, params);
                            self.clap_instances.insert(inst.id, hosted);
                        }
                    }
                    _ => {}
                }
            }
            for fx in &t.strip.effects {
                match &fx.kind {
                    DeviceKind::BuiltinEffect(p) => {
                        a.install_processor(
                            fx.id,
                            LiveProcessorPayload::Effect(Box::new(BuiltinEffectDsp::from_params(
                                *p,
                                self.sample_rate as f32,
                            ))),
                        );
                    }
                    DeviceKind::Clap { plugin_id, state, param_values, .. } => {
                        if let Some(meta) = self.scanned_plugins.iter().find(|p| p.id == *plugin_id).cloned()
                            && let Ok((hosted, params, proc)) =
                                load_external_plugin(&meta, false, self.sample_rate, state, param_values)
                        {
                            self.device_latencies.insert(fx.id, proc.latency_samples());
                            a.install_processor(fx.id, LiveProcessorPayload::External(proc));
                            self.clap_params.insert(fx.id, params);
                            self.clap_instances.insert(fx.id, hosted);
                        }
                    }
                    _ => {}
                }
            }
        }
        for fx in &self.project.master.effects {
            if let DeviceKind::BuiltinEffect(p) = fx.kind {
                a.install_processor(
                    fx.id,
                    LiveProcessorPayload::Effect(Box::new(BuiltinEffectDsp::from_params(
                        p,
                        self.sample_rate as f32,
                    ))),
                );
            }
        }
    }

    fn capture_all_clap_states(&mut self) {
        for t in &mut self.project.tracks {
            if let Some(inst) = &mut t.instrument
                && let DeviceKind::Clap { ref mut state, .. } = inst.kind
                && let Some(host) = self.clap_instances.get_mut(&inst.id)
                && let Ok(bytes) = host.save_state()
            {
                *state = bytes;
            }
            for fx in &mut t.strip.effects {
                if let DeviceKind::Clap { ref mut state, .. } = fx.kind
                    && let Some(host) = self.clap_instances.get_mut(&fx.id)
                    && let Ok(bytes) = host.save_state()
                {
                    *state = bytes;
                }
            }
        }
    }

    fn sync_drafts(&mut self) {
        self.tempo_map = self.project.build_tempo_map();
        self.bpm_draft = format!("{:.0}", self.tempo_map.initial_bpm());
        self.track_name_draft = self
            .selected_track
            .and_then(|id| self.project.tracks.iter().find(|t| t.id == id))
            .map(|t| t.name.clone())
            .unwrap_or_default();
    }

    fn update(&mut self, msg: Message) -> iced::Task<Message> {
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
            }
            Message::Stop => {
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
                    self.flush_recording_notes();
                    self.recording = false;
                } else {
                    self.recording = true;
                    if !self.playing {
                        self.playing = true;
                        if let Some(a) = &mut self.audio {
                            a.send_transport(TransportCmd::Play);
                        }
                    }
                }
            }
            Message::ToggleLoopRecord => {
                self.looper_open = true;
                if self.recording {
                    self.flush_recording_notes();
                    self.recording = false;
                    self.notice = "Loop overdub stopped — playback continuing".into();
                } else {
                    let bar_ticks = ticks_per_bar(self.project.time_sig);
                    let loop_len = Tick(bar_ticks * self.looper_bars.max(1) as i64);
                    let before = self.project.clone();
                    self.project.loop_enabled = true;
                    self.project.loop_start = Tick::ZERO;
                    self.project.loop_end = loop_len;
                    if let Some(tid) = self.selected_track
                        && let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid)
                    {
                        let existing = self.selected_clip.filter(|cid| {
                            t.clips.iter().any(|c| c.id() == *cid && matches!(c, Clip::Midi { .. }))
                        });
                        if let Some(cid) = existing {
                            if let Some(Clip::Midi { start, length, .. }) =
                                t.clips.iter_mut().find(|c| c.id() == cid)
                            {
                                if *start == Tick::ZERO && length.0 < loop_len.0 {
                                    *length = loop_len;
                                }
                            }
                        } else if let Some(c) = t
                            .clips
                            .iter()
                            .find(|c| matches!(c, Clip::Midi { start, .. } if *start == Tick::ZERO))
                        {
                            self.selected_clip = Some(c.id());
                        } else {
                            let cid = self.ids.clip();
                            t.clips.push(Clip::Midi {
                                id: cid,
                                name: format!("Loop {}b", self.looper_bars),
                                start: Tick::ZERO,
                                length: loop_len,
                                content_offset_ticks: Tick::ZERO,
                                fade_in_ticks: Tick::ZERO,
                                fade_out_ticks: Tick::ZERO,
                                fade_in_curve: AutomationCurve::Linear,
                                fade_out_curve: AutomationCurve::Linear,
                                notes: Vec::new(),
                                pitch_bend: Vec::new(),
                            });
                            self.selected_clip = Some(cid);
                        }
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
                        "Loop overdubbing {} bar(s) — press R to layer/play, F1-F9 to mute",
                        self.looper_bars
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
                self.kb.enabled = !self.settings_open;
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
            Message::AddCustomPluginDir => {
                let raw = self.plugin_path_draft.trim().to_string();
                if !raw.is_empty() {
                    let p = PathBuf::from(&raw);
                    if !self.app_config.custom_clap_paths.contains(&p) {
                        self.app_config.custom_clap_paths.push(p.clone());
                    }
                    if !self.app_config.custom_vst3_paths.contains(&p) {
                        self.app_config.custom_vst3_paths.push(p);
                    }
                    self.plugin_path_draft.clear();
                    let _ = config::save_config(&self.app_config);
                    self.notice = format!("Added custom plugin folder: {raw}");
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
                    self.keys_strip_open = lay.keys_strip_open;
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
                    let before = self.project.clone();
                    let loop_len = if self.project.loop_enabled
                        && self.project.loop_end.0 > self.project.loop_start.0
                    {
                        Tick(self.project.loop_end.0 - self.project.loop_start.0)
                    } else {
                        Tick(i64::MAX / 4)
                    };
                    if let Some(Clip::Midi { notes, .. }) = self.find_clip_mut(tid, cid) {
                        looper::quantize_clip_notes(notes, grid, loop_len);
                        let count = notes.len();
                        self.commit_edit("Quantize Loop Clip", before);
                        self.notice = format!("Quantized {count} note(s) to {label}");
                    }
                }
            }
            Message::ClearActiveLoopClip => {
                if let (Some(tid), Some(cid)) = (self.selected_track, self.selected_clip) {
                    let before = self.project.clone();
                    if let Some(Clip::Midi { notes, .. }) = self.find_clip_mut(tid, cid) {
                        notes.clear();
                        self.recording_notes.clear();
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
                self.kb.enabled = false;
                self.bpm_draft = s;
            }
            Message::BpmCommit => {
                self.kb.enabled = true;
                if let Ok(bpm) = self.bpm_draft.trim().parse::<f64>() {
                    let clamped = bpm.clamp(20.0, 400.0);
                    let before = self.project.clone();
                    if self.project.tempo_map.is_empty() {
                        self.project.tempo_map.push(TempoEvent::new(Tick::ZERO, clamped));
                    } else {
                        self.project.tempo_map[0].bpm = clamped;
                    }
                    self.commit_edit("Change Tempo", before);
                }
                self.bpm_draft = format!("{:.0}", self.project.build_tempo_map().initial_bpm());
            }
            Message::NewProject => {
                if self.dirty {
                    self.pending_action = Some(PendingDiscardAction::NewProject);
                    self.close_confirm_open = true;
                } else {
                    self.force_new_project();
                }
            }
            Message::SaveProject => {
                self.capture_all_clap_states();
                if let Some(alo_path) = self.project_file.clone() {
                    match project_io::save_alo_file(&alo_path, &self.project, self.project_folder.as_deref()) {
                        Ok(saved) => {
                            // Keep `self.project_folder` as the private session dir so future imports
                            // and neural cache files never scatter stray folders beside the `.alo`.
                            if self.project_folder.is_none() {
                                self.project_folder = project_io::create_session_dir(&saved.display().to_string()).ok();
                            }
                            self.project_file = Some(saved.clone());
                            self.app_config.push_recent(saved.clone());
                            let _ = config::save_config(&self.app_config);
                            if let Some(rec) = project_io::find_recovery_file(&project_io::default_autosave_dir()) {
                                project_io::clear_recovery(&rec);
                            }
                            self.dirty = false;
                            self.notice = format!("Saved self-contained {}", saved.display());
                            if self.pending_action.is_some() {
                                return self.finish_pending_action();
                            }
                        }
                        Err(e) => {
                            self.pending_action = None;
                            self.notice = format!("Save error: {e}");
                        }
                    }
                } else if let Some(dir) = self.project_folder.clone() {
                    match project_io::save_project_folder(&dir, &self.project) {
                        Ok(()) => {
                            self.app_config.push_recent(dir.clone());
                            let _ = config::save_config(&self.app_config);
                            if let Some(rec) = project_io::find_recovery_file(&project_io::default_autosave_dir()) {
                                project_io::clear_recovery(&rec);
                            }
                            self.dirty = false;
                            self.notice = format!("Saved legacy project {} (click .alo to pack self-contained .alo)", dir.display());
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
                let default_name = format!(
                    "{}.alo",
                    self.project
                        .name
                        .chars()
                        .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '-' })
                        .collect::<String>()
                        .trim_matches('-')
                );
                let mut dlg = rfd::FileDialog::new()
                    .set_title("Save Self-Contained Project (.alo)")
                    .add_filter("Anti-Logic Project (.alo)", &["alo"])
                    .set_file_name(if default_name == ".alo" { "Untitled.alo".to_string() } else { default_name });
                if let Some(dir) = self
                    .project_file
                    .as_ref()
                    .and_then(|p| p.parent())
                    .or(self.project_folder.as_deref())
                {
                    dlg = dlg.set_directory(dir);
                }
                if let Some(path) = dlg.save_file() {
                    self.capture_all_clap_states();
                    match project_io::save_alo_file(&path, &self.project, self.project_folder.as_deref()) {
                        Ok(saved) => {
                            if self.project_folder.is_none() {
                                self.project_folder = project_io::create_session_dir(&saved.display().to_string()).ok();
                            }
                            self.project_file = Some(saved.clone());
                            self.app_config.push_recent(saved.clone());
                            let _ = config::save_config(&self.app_config);
                            if let Some(rec) = project_io::find_recovery_file(&project_io::default_autosave_dir()) {
                                project_io::clear_recovery(&rec);
                            }
                            self.dirty = false;
                            self.notice = format!("Saved self-contained {}", saved.display());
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
                    self.pending_action = None;
                }
            }
            Message::OpenProject => {
                if self.dirty {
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
                if self.dirty {
                    self.pending_action = Some(PendingDiscardAction::OpenRecent(path));
                    self.close_confirm_open = true;
                } else if path.exists() {
                    self.load_folder(&path);
                } else {
                    self.notice = format!("Project not found: {}", path.display());
                }
            }
            Message::RemoveRecentProject(path) => {
                self.app_config.recent_projects.retain(|p| p != &path);
                let _ = config::save_config(&self.app_config);
            }
            Message::ImportAudio => {
                if let Some(src) = rfd::FileDialog::new()
                    .set_title("Import WAV or FLAC Audio")
                    .add_filter("Audio", &["wav", "flac", "WAV", "FLAC"])
                    .pick_file()
                {
                    match audio_files::decode_audio_file(&src, self.sample_rate) {
                        Ok(decoded) => {
                            let before = self.project.clone();
                            let aid = self.ids.asset();
                            if self.project_folder.is_none() {
                                self.project_folder = project_io::create_session_dir("unsaved").ok();
                            }
                            let loc = if let Some(dir) = &self.project_folder {
                                match project_io::copy_asset_into_project(dir, &src) {
                                    Ok(rel) => AssetLocation::Project { path: rel },
                                    Err(e) => {
                                        self.notice = e;
                                        return iced::Task::none();
                                    }
                                }
                            } else {
                                AssetLocation::Project {
                                    path: format!("assets/{}", src.file_name().unwrap_or_default().to_string_lossy()),
                                }
                            };
                            let frame_len = decoded.buffer.len() as u64;
                            self.project.assets.push(Asset {
                                id: aid,
                                location: loc,
                                kind: AssetKind::Audio {
                                    sample_rate: self.sample_rate,
                                    frames: frame_len,
                                },
                            });
                            self.peaks.insert(aid, decoded.peaks);
                            self.audio_assets.insert(aid, decoded.buffer);

                            let tid = self.ids.track();
                            let cid = self.ids.clip();
                            let name = src
                                .file_stem()
                                .and_then(|s| s.to_str())
                                .unwrap_or("Audio")
                                .to_string();
                            let idx = self.project.tracks.len();
                            self.project.tracks.push(Track {
                                id: tid,
                                name: name.clone(),
                                strip: Default::default(),
                                solo: false,
                                instrument: None,
                                clips: vec![Clip::Audio {
                                    id: cid,
                                    name,
                                    start: self.current_tick(),
                                    asset: aid,
                                    source_offset: 0,
                                    source_length: frame_len,
                                    fade_in_ticks: Tick::ZERO,
                                    fade_out_ticks: Tick::ZERO,
                                    fade_in_curve: AutomationCurve::Linear,
                                    fade_out_curve: AutomationCurve::Linear,
                                }],
                                automation: Vec::new(),
                                color_index: (idx % 6) as u8,
                            });
                            self.selected_track = Some(tid);
                            self.selected_clip = Some(cid);
                            self.sync_drafts();
                            self.commit_edit("Import Audio", before);
                            self.invalidate_timeline();
                            self.notice = format!(
                                "Imported {} ({} Hz -> {} Hz)",
                                src.display(),
                                decoded.source_sample_rate,
                                self.sample_rate
                            );
                        }
                        Err(e) => self.notice = format!("Import failed: {e}"),
                    }
                }
            }
            Message::BounceWav => {
                let mut dlg = rfd::FileDialog::new()
                    .set_title("Export Audio (WAV / MP3 / AAC / FLAC)")
                    .set_file_name("bounce.wav")
                    .add_filter("WAV Audio (*.wav)", &["wav"])
                    .add_filter("MP3 Audio 320k (*.mp3)", &["mp3"])
                    .add_filter("AAC Audio M4A 256k (*.m4a)", &["m4a"])
                    .add_filter("AAC Raw ADTS (*.aac)", &["aac"])
                    .add_filter("FLAC Lossless (*.flac)", &["flac"]);
                if let Some(dir) = &self.app_config.export_dir
                    && dir.exists()
                {
                    dlg = dlg.set_directory(dir);
                }
                if let Some(out) = dlg.save_file() {
                    match audio_files::bounce_project_to_path(
                        &self.project,
                        &self.audio_assets,
                        &self.soundfonts,
                        &self.device_latencies,
                        &out,
                        self.sample_rate,
                        1.5,
                    ) {
                        Ok(rep) => {
                            self.notice = format!(
                                "Exported {:.2}s to {} (peak {:.2}, rms {:.3})",
                                rep.frames as f64 / rep.sample_rate as f64,
                                out.display(),
                                rep.peak,
                                rep.rms
                            );
                        }
                        Err(e) => self.notice = format!("Export failed: {e}"),
                    }
                }
            }
            Message::SelectAutoTarget(choice) => {
                let choices = self.automation_choices();
                if let Some(pos) = choices.iter().position(|c| c.target == choice.target) {
                    self.auto_target_idx = pos;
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
            Message::ApplyAutoPreset(preset) => {
                let choices = self.automation_choices();
                if let (Some(tid), false) = (self.selected_track, choices.is_empty()) {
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
            Message::Automation(amsg) => match amsg {
                AutomationMsg::AddOrMovePoint {
                    track,
                    target,
                    tick,
                    value,
                    index,
                } => {
                    if index.is_some() {
                        self.undo.begin_group("Edit Automation", &self.project);
                    }
                    let before = if index.is_none() {
                        Some(self.project.clone())
                    } else {
                        None
                    };
                    if let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == track) {
                        let lane = if let Some(l) = t.automation.iter_mut().find(|l| l.target == target) {
                            l
                        } else {
                            t.automation.push(AutomationLane {
                                target: target.clone(),
                                points: Vec::new(),
                            });
                            t.automation.last_mut().unwrap()
                        };
                        if let Some(i) = index
                            && let Some(pt) = lane.points.get_mut(i)
                        {
                            pt.tick = tick;
                            pt.value = value;
                        } else {
                            lane.points.push(AutomationPoint {
                                tick,
                                value,
                                curve: self.auto_curve,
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
                    target,
                    index,
                } => {
                    let before = self.project.clone();
                    if let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == track)
                        && let Some(l) = t.automation.iter_mut().find(|l| l.target == target)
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
                if let Some(lbl) = self.undo.undo(&mut self.project) {
                    self.hydrate_missing_devices(&prev);
                    self.sync_drafts();
                    self.push_snapshot();
                    self.invalidate_timeline();
                    self.notice = format!("Undo: {lbl}");
                }
            }
            Message::Redo => {
                let prev = Self::project_device_kinds(&self.project);
                if let Some(lbl) = self.undo.redo(&mut self.project) {
                    self.hydrate_missing_devices(&prev);
                    self.sync_drafts();
                    self.push_snapshot();
                    self.invalidate_timeline();
                    self.notice = format!("Redo: {lbl}");
                }
            }
            Message::AddTrackByChoice(choice) => match choice {
                TrackAddChoice::Synth => return self.update(Message::AddSynthTrack),
                TrackAddChoice::AcousticDrums => return self.update(Message::AddDrumTrack(false)),
                TrackAddChoice::ElectronicDrums => return self.update(Message::AddDrumTrack(true)),
                TrackAddChoice::SoundFont => return self.update(Message::AddSoundFontTrack),
                TrackAddChoice::AudioTrack => {
                    let before = self.project.clone();
                    let tid = self.ids.track();
                    let idx = self.project.tracks.len();
                    self.project.tracks.push(Track {
                        id: tid,
                        name: format!("Audio {}", idx + 1),
                        strip: Default::default(),
                        solo: false,
                        instrument: None,
                        clips: Vec::new(),
                        automation: Vec::new(),
                        color_index: (idx % 8) as u8,
                    });
                    self.selected_track = Some(tid);
                    self.selected_clip = None;
                    self.sync_drafts();
                    self.commit_edit("Add Audio Track", before);
                    self.invalidate_timeline();
                }
                TrackAddChoice::Clap(c) => return self.update(Message::AddClapInstrument(c)),
            },
            Message::SwitchTrackInstrument(choice) => {
                let Some(tid) = self.selected_track else {
                    return iced::Task::none();
                };
                let before = self.project.clone();
                let new_dev: Option<Device> = match choice {
                    InstrumentChoice::Synth => {
                        let params = SynthParams::default();
                        let dev_id = self.ids.device();
                        if let Some(a) = &mut self.audio {
                            a.install_processor(
                                dev_id,
                                LiveProcessorPayload::Synth(Box::new(SubtractiveSynth::new(
                                    self.sample_rate as f32,
                                    params,
                                ))),
                            );
                        }
                        Some(Device {
                            id: dev_id,
                            bypassed: false,
                            kind: DeviceKind::BuiltinSynth(params),
                        })
                    }
                    InstrumentChoice::AcousticDrums | InstrumentChoice::ElectronicDrums => {
                        let elec = matches!(choice, InstrumentChoice::ElectronicDrums);
                        let (pads, _) = kits::load_drum_kit(
                            &mut self.project,
                            &mut self.ids,
                            &mut self.audio_assets,
                            &mut self.peaks,
                            self.sample_rate,
                            elec,
                        );
                        let kit_a = if elec { "electronic" } else { "acoustic" };
                        let kit_b = Self::default_companion_kit(kit_a);
                        let (pads_b, _) = kit_library::load_kit_by_id(
                            &mut self.project,
                            &mut self.ids,
                            &mut self.audio_assets,
                            &mut self.peaks,
                            self.sample_rate,
                            kit_b,
                        );
                        let dev_id = self.ids.device();
                        let mut ds = DrumSampler::new(self.sample_rate as f32);
                        ds.apply_pad_configs_bank(0, &pads);
                        ds.apply_pad_configs_bank(1, &pads_b);
                        for (bank_offset, bank_pads) in [(0usize, &pads), (DRUM_PAD_COUNT, &pads_b)] {
                            for pad in bank_pads {
                                if let Some(aid) = pad.asset
                                    && let Some(buf) = self.audio_assets.get(&aid)
                                {
                                    ds.swap_pad_buffer(
                                        bank_offset + pad.index as usize,
                                        Some(PadBuffer {
                                            left: buf.left.clone(),
                                            right: buf.right.clone(),
                                        }),
                                    );
                                }
                            }
                        }
                        if let Some(a) = &mut self.audio {
                            a.install_processor(dev_id, LiveProcessorPayload::Drums(Box::new(ds)));
                        }
                        Some(Device {
                            id: dev_id,
                            bypassed: false,
                            kind: DeviceKind::DrumSampler {
                                kit_id: kit_a.into(),
                                pads,
                                kit_b_id: kit_b.into(),
                                pads_b,
                            },
                        })
                    }
                    InstrumentChoice::SoundFont => {
                        if let Some(path) = project_io::resolve_bundled_key("generaluser-gs") {
                            match audio_files::load_soundfont(&path) {
                                Ok(sf) => {
                                    let existing_aid = self.project.assets.iter().find_map(|a| {
                                        if matches!(&a.location, AssetLocation::Bundled { key } if key == "generaluser-gs") {
                                            Some(a.id)
                                        } else {
                                            None
                                        }
                                    });
                                    let aid = if let Some(id) = existing_aid {
                                        id
                                    } else {
                                        let id = self.ids.asset();
                                        self.project.assets.push(Asset {
                                            id,
                                            location: AssetLocation::Bundled { key: "generaluser-gs".into() },
                                            kind: AssetKind::SoundFont,
                                        });
                                        id
                                    };
                                    self.soundfonts.insert(aid, sf.clone());
                                    let dev = kits::make_soundfont_device(&mut self.ids, aid, 0, 0);
                                    if let Ok(synth) = audio_files::build_soundfont_synth(&sf, self.sample_rate, 0, 0)
                                        && let Some(a) = &mut self.audio
                                    {
                                        a.install_processor(dev.id, LiveProcessorPayload::SoundFont(synth));
                                    }
                                    Some(dev)
                                }
                                Err(e) => {
                                    self.notice = format!("SF2 load failed: {e}");
                                    return iced::Task::none();
                                }
                            }
                        } else {
                            self.notice = "GeneralUser GS not found. Run scripts/fetch-assets.sh.".into();
                            return iced::Task::none();
                        }
                    }
                    InstrumentChoice::AudioOnly => None,
                    InstrumentChoice::Clap(c) => {
                        let Some(meta) = self.scanned_plugins.iter().find(|p| p.id == c.id).cloned() else {
                            return iced::Task::none();
                        };
                        match load_external_plugin(&meta, true, self.sample_rate, &[], &[]) {
                            Ok((hosted, params, proc)) => {
                                let dev_id = self.ids.device();
                                self.device_latencies.insert(dev_id, proc.latency_samples());
                                if let Some(a) = &mut self.audio {
                                    a.install_processor(dev_id, LiveProcessorPayload::External(proc));
                                }
                                let pvals: Vec<(u32, f64)> = params.iter().map(|p| (p.id, p.current)).collect();
                                self.clap_params.insert(dev_id, params);
                                self.clap_instances.insert(dev_id, hosted);
                                Some(Device {
                                    id: dev_id,
                                    bypassed: false,
                                    kind: DeviceKind::Clap {
                                        plugin_id: meta.id,
                                        format: meta.format,
                                        plugin_name: meta.name,
                                        state: Vec::new(),
                                        param_values: pvals,
                                    },
                                })
                            }
                            Err(e) => {
                                self.notice = e;
                                return iced::Task::none();
                            }
                        }
                    }
                };
                if let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid) {
                    t.instrument = new_dev;
                }
                self.auto_frame_piano_roll();
                self.commit_edit("Switch Instrument", before);
                self.invalidate_timeline();
                self.notice = "Switched track instrument".into();
            }
            Message::SelectSoundFontPreset(preset) => {
                let before = self.project.clone();
                if let Some(tid) = self.selected_track
                    && let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid)
                    && let Some(inst) = &mut t.instrument
                    && let DeviceKind::SoundFont { bank: ref mut b, program: ref mut p, .. } = inst.kind
                {
                    *b = preset.bank;
                    *p = preset.program;
                }
                self.commit_edit("Change SoundFont Preset", before);
                self.notice = format!("Preset: {}", preset.name);
            }
            Message::AddSynthTrack => {
                let before = self.project.clone();
                let tid = self.ids.track();
                let dev_id = self.ids.device();
                let idx = self.project.tracks.len();
                let params = SynthParams::default();
                let track = Track {
                    id: tid,
                    name: format!("Synth {}", idx + 1),
                    strip: Default::default(),
                    solo: false,
                    instrument: Some(Device {
                        id: dev_id,
                        bypassed: false,
                        kind: DeviceKind::BuiltinSynth(params),
                    }),
                    clips: Vec::new(),
                    automation: Vec::new(),
                    color_index: (idx % 6) as u8,
                };
                if let Some(a) = &mut self.audio {
                    a.install_processor(
                        dev_id,
                        LiveProcessorPayload::Synth(Box::new(SubtractiveSynth::new(
                            self.sample_rate as f32,
                            params,
                        ))),
                    );
                }
                self.project.tracks.push(track);
                self.selected_track = Some(tid);
                self.selected_clip = None;
                self.sync_drafts();
                self.commit_edit("Add Synth Track", before);
                self.invalidate_timeline();
            }
            Message::AddDrumTrack(electronic) => {
                let before = self.project.clone();
                let (pads, missing) = kits::load_drum_kit(
                    &mut self.project,
                    &mut self.ids,
                    &mut self.audio_assets,
                    &mut self.peaks,
                    self.sample_rate,
                    electronic,
                );
                let kit_a = if electronic { "electronic" } else { "acoustic" };
                let kit_b = Self::default_companion_kit(kit_a);
                let (pads_b, _) = kit_library::load_kit_by_id(
                    &mut self.project,
                    &mut self.ids,
                    &mut self.audio_assets,
                    &mut self.peaks,
                    self.sample_rate,
                    kit_b,
                );
                let tid = self.ids.track();
                let dev_id = self.ids.device();
                let idx = self.project.tracks.len();
                let mut ds = DrumSampler::new(self.sample_rate as f32);
                ds.apply_pad_configs_bank(0, &pads);
                ds.apply_pad_configs_bank(1, &pads_b);
                for (bank_offset, bank_pads) in [(0usize, &pads), (DRUM_PAD_COUNT, &pads_b)] {
                    for pad in bank_pads {
                        if let Some(aid) = pad.asset
                            && let Some(buf) = self.audio_assets.get(&aid)
                        {
                            ds.swap_pad_buffer(
                                bank_offset + pad.index as usize,
                                Some(PadBuffer {
                                    left: buf.left.clone(),
                                    right: buf.right.clone(),
                                }),
                            );
                        }
                    }
                }
                if let Some(a) = &mut self.audio {
                    a.install_processor(dev_id, LiveProcessorPayload::Drums(Box::new(ds)));
                }
                self.project.tracks.push(Track {
                    id: tid,
                    name: if electronic { "Elec Drums" } else { "Acoustic Drums" }.into(),
                    strip: Default::default(),
                    solo: false,
                    instrument: Some(Device {
                        id: dev_id,
                        bypassed: false,
                        kind: DeviceKind::DrumSampler {
                            kit_id: kit_a.into(),
                            pads,
                            kit_b_id: kit_b.into(),
                            pads_b,
                        },
                    }),
                    clips: Vec::new(),
                    automation: Vec::new(),
                    color_index: (idx % 6) as u8,
                });
                self.selected_track = Some(tid);
                self.selected_clip = None;
                self.drawer_open = true;
                self.drawer_tab = DrawerTab::Instrument;
                self.sync_drafts();
                self.commit_edit("Add Drum Track", before);
                self.invalidate_timeline();
                if !missing.is_empty() {
                    self.notice = format!("Missing drum samples: {}", missing.join(", "));
                }
            }
            Message::AddSoundFontTrack => {
                if let Some(path) = project_io::resolve_bundled_key("generaluser-gs") {
                    match audio_files::load_soundfont(&path) {
                        Ok(sf) => {
                            let before = self.project.clone();
                            let aid = self.ids.asset();
                            self.project.assets.push(Asset {
                                id: aid,
                                location: AssetLocation::Bundled { key: "generaluser-gs".into() },
                                kind: AssetKind::SoundFont,
                            });
                            self.soundfonts.insert(aid, sf.clone());
                            let dev = kits::make_soundfont_device(&mut self.ids, aid, 0, 0);
                            if let Ok(synth) = audio_files::build_soundfont_synth(&sf, self.sample_rate, 0, 0)
                                && let Some(a) = &mut self.audio
                            {
                                a.install_processor(dev.id, LiveProcessorPayload::SoundFont(synth));
                            }
                            let tid = self.ids.track();
                            let idx = self.project.tracks.len();
                            self.project.tracks.push(Track {
                                id: tid,
                                name: "GeneralUser GS".into(),
                                strip: Default::default(),
                                solo: false,
                                instrument: Some(dev),
                                clips: Vec::new(),
                                automation: Vec::new(),
                                color_index: (idx % 6) as u8,
                            });
                            self.selected_track = Some(tid);
                            self.selected_clip = None;
                            self.drawer_open = true;
                            self.drawer_tab = DrawerTab::Instrument;
                            self.sync_drafts();
                            self.commit_edit("Add SoundFont Track", before);
                            self.invalidate_timeline();
                        }
                        Err(e) => self.notice = format!("SoundFont load failed: {e}"),
                    }
                } else {
                    self.notice = "GeneralUser GS not found. Run scripts/fetch-assets.sh or load a custom .sf2.".into();
                }
            }
            Message::LoadCustomSoundFont => {
                if let Some(src) = rfd::FileDialog::new()
                    .set_title("Load SoundFont (.sf2)")
                    .add_filter("SoundFont", &["sf2", "SF2"])
                    .pick_file()
                {
                    match audio_files::load_soundfont(&src) {
                        Ok(sf) => {
                            let before = self.project.clone();
                            let aid = self.ids.asset();
                            if self.project_folder.is_none() {
                                self.project_folder = project_io::create_session_dir("unsaved").ok();
                            }
                            let loc = if let Some(dir) = &self.project_folder {
                                match project_io::copy_asset_into_project(dir, &src) {
                                    Ok(rel) => AssetLocation::Project { path: rel },
                                    Err(e) => {
                                        self.notice = e;
                                        return iced::Task::none();
                                    }
                                }
                            } else {
                                AssetLocation::Project {
                                    path: format!("assets/{}", src.file_name().unwrap_or_default().to_string_lossy()),
                                }
                            };
                            self.project.assets.push(Asset { id: aid, location: loc, kind: AssetKind::SoundFont });
                            self.soundfonts.insert(aid, sf.clone());
                            let dev = kits::make_soundfont_device(&mut self.ids, aid, 0, 0);
                            if let Ok(synth) = audio_files::build_soundfont_synth(&sf, self.sample_rate, 0, 0)
                                && let Some(a) = &mut self.audio
                            {
                                a.install_processor(dev.id, LiveProcessorPayload::SoundFont(synth));
                            }
                            let tid = self.ids.track();
                            let idx = self.project.tracks.len();
                            let name = src.file_stem().and_then(|s| s.to_str()).unwrap_or("SF2").to_string();
                            self.project.tracks.push(Track {
                                id: tid,
                                name,
                                strip: Default::default(),
                                solo: false,
                                instrument: Some(dev),
                                clips: Vec::new(),
                                automation: Vec::new(),
                                color_index: (idx % 6) as u8,
                            });
                            self.selected_track = Some(tid);
                            self.selected_clip = None;
                            self.drawer_open = true;
                            self.drawer_tab = DrawerTab::Instrument;
                            self.sync_drafts();
                            self.commit_edit("Load SoundFont", before);
                            self.invalidate_timeline();
                        }
                        Err(e) => self.notice = format!("SF2 load failed: {e}"),
                    }
                }
            }
            Message::ToggleDrumBank => {
                self.drum_active_bank_b = !self.drum_active_bank_b;
                self.notice = format!(
                    "Active Drum Bank: {} (hold Shift on Instrument & FX to peek)",
                    if self.drum_active_bank_b { "B (MIDI 52–67)" } else { "A (MIDI 36–51)" }
                );
            }
            Message::SelectDrumBankKit { bank_b, kit_id } => {
                if let Some(tid) = self.selected_track {
                    let before = self.project.clone();
                    let (new_pads, _) = kit_library::load_kit_by_id(
                        &mut self.project,
                        &mut self.ids,
                        &mut self.audio_assets,
                        &mut self.peaks,
                        self.sample_rate,
                        &kit_id,
                    );
                    let kit_name = kit_library::find_kit(&kit_id).name;
                    if let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid)
                        && let Some(inst) = &mut t.instrument
                        && matches!(inst.kind, DeviceKind::DrumSampler { .. })
                    {
                        Self::install_drum_bank_buffers(
                            self.audio.as_mut(),
                            inst.id,
                            bank_b,
                            &new_pads,
                            &self.audio_assets,
                        );
                        if let DeviceKind::DrumSampler { kit_id: ka, pads: pa, kit_b_id: kb, pads_b: pb } = &mut inst.kind {
                            if bank_b {
                                *kb = kit_id.clone();
                                *pb = new_pads;
                            } else {
                                *ka = kit_id.clone();
                                *pa = new_pads;
                            }
                        }
                    }
                    self.commit_edit(if bank_b { "Set Drum Bank B Kit" } else { "Set Drum Bank A Kit" }, before);
                    self.notice = format!("Bank {} kit: {kit_name}", if bank_b { "B" } else { "A" });
                }
            }
            Message::TriggerDrumPad(idx) => {
                let bank_b = self.effective_drum_bank_b();
                self.selected_drum_pad = idx.min(15);
                if let Some(tid) = self.selected_track
                    && let Some(a) = &mut self.audio
                {
                    let base = if bank_b { DRUM_BANK_B_BASE_NOTE } else { DRUM_BASE_NOTE };
                    a.send_live_midi(
                        tid,
                        LiveMidiMsg::NoteOn {
                            pitch: base + idx.min(15),
                            velocity: self.kb.velocity,
                        },
                    );
                }
            }
            Message::DrumPadParamChanged(pad_idx, param_id, val) => {
                let bank_b = self.effective_drum_bank_b();
                if let Some(tid) = self.selected_track
                    && let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid)
                    && let Some(inst) = &mut t.instrument
                    && let DeviceKind::DrumSampler { ref mut pads, ref mut pads_b, .. } = inst.kind
                {
                    let target_pads = if bank_b { pads_b } else { pads };
                    if let Some(p) = target_pads.iter_mut().find(|p| p.index == pad_idx) {
                        match param_id {
                            x if x == DrumPadParamId::GainDb as u32 => p.gain_db = val,
                            x if x == DrumPadParamId::Pan as u32 => p.pan = val,
                            x if x == DrumPadParamId::TuneSemitones as u32 => p.tune_semitones = val,
                            _ => {}
                        }
                        if let Some(a) = &mut self.audio {
                            let slot = if bank_b { pad_idx + DRUM_PAD_COUNT as u8 } else { pad_idx };
                            a.send_param(ParamId::DrumPad { device: inst.id, pad: slot, param: param_id }, val);
                        }
                        self.dirty = true;
                    }
                }
            }
            Message::DrumPadToggleMute(pad_idx) => {
                let bank_b = self.effective_drum_bank_b();
                let before = self.project.clone();
                if let Some(tid) = self.selected_track
                    && let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid)
                    && let Some(inst) = &mut t.instrument
                    && let DeviceKind::DrumSampler { ref mut pads, ref mut pads_b, .. } = inst.kind
                {
                    let target_pads = if bank_b { pads_b } else { pads };
                    if let Some(p) = target_pads.iter_mut().find(|p| p.index == pad_idx) {
                        p.muted = !p.muted;
                    }
                }
                self.commit_edit("Toggle Drum Pad Mute", before);
            }
            Message::SoundFontProgramChanged(program) => {
                let before = self.project.clone();
                if let Some(tid) = self.selected_track
                    && let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid)
                    && let Some(inst) = &mut t.instrument
                    && let DeviceKind::SoundFont { program: ref mut p, .. } = inst.kind
                {
                    *p = program.min(127);
                }
                self.commit_edit("Change SF2 Program", before);
            }
            Message::SoundFontParamChanged(param_id, val) => {
                if let Some(tid) = self.selected_track
                    && let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid)
                    && let Some(inst) = &mut t.instrument
                    && let DeviceKind::SoundFont {
                        ref mut volume,
                        ref mut pan,
                        ref mut expression,
                        ref mut reverb_send,
                        ref mut chorus_send,
                        ref mut gain_db,
                        ..
                    } = inst.kind
                {
                    match param_id {
                        x if x == SoundFontParamId::Volume as u32 => *volume = val.round().clamp(0.0, 127.0) as u8,
                        x if x == SoundFontParamId::Pan as u32 => *pan = val.round().clamp(0.0, 127.0) as u8,
                        x if x == SoundFontParamId::Expression as u32 => *expression = val.round().clamp(0.0, 127.0) as u8,
                        x if x == SoundFontParamId::ReverbSend as u32 => *reverb_send = val.round().clamp(0.0, 127.0) as u8,
                        x if x == SoundFontParamId::ChorusSend as u32 => *chorus_send = val.round().clamp(0.0, 127.0) as u8,
                        x if x == SoundFontParamId::GainDb as u32 => *gain_db = val.clamp(-24.0, 12.0),
                        _ => {}
                    }
                    if let Some(a) = &mut self.audio {
                        a.send_param(ParamId::Device { device: inst.id, param: param_id }, val);
                    }
                    self.dirty = true;
                }
            }
            Message::AddBuiltinEffect(params) => {
                if let Some(tid) = self.selected_track {
                    let before = self.project.clone();
                    let dev_id = self.ids.device();
                    if let Some(a) = &mut self.audio {
                        a.install_processor(
                            dev_id,
                            LiveProcessorPayload::Effect(Box::new(BuiltinEffectDsp::from_params(
                                params,
                                self.sample_rate as f32,
                            ))),
                        );
                    }
                    if let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid) {
                        t.strip.effects.push(Device {
                            id: dev_id,
                            bypassed: false,
                            kind: DeviceKind::BuiltinEffect(params),
                        });
                    }
                    self.drawer_open = true;
                    self.drawer_tab = DrawerTab::Instrument;
                    self.commit_edit("Add Effect", before);
                }
            }
            Message::ToggleEffectBypass(fx_id) => {
                let before = self.project.clone();
                for t in &mut self.project.tracks {
                    if let Some(fx) = t.strip.effects.iter_mut().find(|d| d.id == fx_id) {
                        fx.bypassed = !fx.bypassed;
                    }
                }
                self.commit_edit("Toggle Effect Bypass", before);
            }
            Message::RemoveEffect(fx_id) => {
                let before = self.project.clone();
                for t in &mut self.project.tracks {
                    t.strip.effects.retain(|d| d.id != fx_id);
                }
                self.commit_edit("Remove Effect", before);
            }
            Message::EffectParamChanged(fx_id, param_id, val) => {
                for t in &mut self.project.tracks {
                    if let Some(fx) = t.strip.effects.iter_mut().find(|d| d.id == fx_id)
                        && let DeviceKind::BuiltinEffect(ref mut p) = fx.kind
                    {
                        p.set(param_id, val);
                    }
                }
                if let Some(a) = &mut self.audio {
                    a.send_param(ParamId::Device { device: fx_id, param: param_id }, val);
                }
                self.dirty = true;
            }
            Message::SelectTrack(tid) => {
                self.selected_track = Some(tid);
                self.selected_clip = self
                    .project
                    .tracks
                    .iter()
                    .find(|t| t.id == tid)
                    .and_then(|t| t.clips.first())
                    .map(|c| c.id());
                self.selected_notes.clear();
                self.piano_isolate_notes = false;
                self.auto_frame_piano_roll();
                // Auto-scroll timeline vertically so the newly selected track lane is visible
                if let Some(idx) = self.project.tracks.iter().position(|t| t.id == tid) {
                    let top = idx as f32 * timeline::TRACK_HEIGHT;
                    let body_h = (self.win_size.height - 90.0).max(240.0);
                    let tl_h = if self.drawer_open && matches!(self.editor_mode, PanelMode::Docked) {
                        body_h * self.drawer_ratio
                    } else {
                        body_h
                    };
                    let lanes_h = (tl_h - 108.0).max(timeline::TRACK_HEIGHT);
                    if top < self.scroll_y_px {
                        self.scroll_y_px = top;
                    } else if top + timeline::TRACK_HEIGHT > self.scroll_y_px + lanes_h {
                        self.scroll_y_px = (top + timeline::TRACK_HEIGHT - lanes_h + 12.0).max(0.0);
                    }
                }
                self.sync_drafts();
                self.grid_cache.clear();
                self.clips_cache.clear();
            }
            Message::DeleteTrack(tid) => {
                if self.project.tracks.len() > 1 {
                    let before = self.project.clone();
                    self.project.tracks.retain(|t| t.id != tid);
                    self.selected_track = self.project.tracks.first().map(|t| t.id);
                    self.selected_clip = self
                        .project
                        .tracks
                        .first()
                        .and_then(|t| t.clips.first())
                        .map(|c| c.id());
                    self.sync_drafts();
                    self.commit_edit("Delete Track", before);
                    self.invalidate_timeline();
                }
            }
            Message::TrackNameChanged(s) => {
                self.kb.enabled = false;
                self.track_name_draft = s;
            }
            Message::TrackNameCommit => {
                self.kb.enabled = true;
                if let Some(tid) = self.selected_track {
                    let before = self.project.clone();
                    if let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid) {
                        let name = self.track_name_draft.trim();
                        if !name.is_empty() {
                            t.name = name.to_string();
                        }
                    }
                    self.commit_edit("Rename Track", before);
                    self.grid_cache.clear();
                }
            }
            Message::TrackGainChanged(v) => {
                if let Some(tid) = self.selected_track {
                    if let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid) {
                        t.strip.gain_db = v;
                    }
                    if let Some(a) = &mut self.audio {
                        a.send_param(ParamId::TrackGain(tid), v);
                    }
                    self.push_snapshot();
                    self.grid_cache.clear();
                }
            }
            Message::TrackPanChanged(v) => {
                if let Some(tid) = self.selected_track {
                    if let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid) {
                        t.strip.pan = v;
                    }
                    if let Some(a) = &mut self.audio {
                        a.send_param(ParamId::TrackPan(tid), v);
                    }
                    self.push_snapshot();
                }
            }
            Message::ToggleMute(tid) => {
                let before = self.project.clone();
                if let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid) {
                    t.strip.muted = !t.strip.muted;
                }
                self.commit_edit("Toggle Mute", before);
                self.invalidate_timeline();
            }
            Message::ToggleSolo(tid) => {
                let before = self.project.clone();
                if let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid) {
                    t.solo = !t.solo;
                }
                self.commit_edit("Toggle Solo", before);
                self.invalidate_timeline();
            }
            Message::SynthParamChanged(param_id, val) => {
                if let Some(tid) = self.selected_track
                    && let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid)
                    && let Some(inst) = &mut t.instrument
                    && let DeviceKind::BuiltinSynth(ref mut p) = inst.kind
                {
                    p.set(param_id, val);
                    if let Some(a) = &mut self.audio {
                        a.send_param(
                            ParamId::Device {
                                device: inst.id,
                                param: param_id,
                            },
                            val,
                        );
                    }
                    self.dirty = true;
                }
            }
            Message::WaveformSelected(name) => {
                if let Some(idx) = SYNTH_WAVEFORMS.iter().position(|w| *w == name) {
                    return self.update(Message::SynthParamChanged(
                        SynthParamId::Waveform as u32,
                        idx as f32,
                    ));
                }
            }
            Message::ScanClapPlugins => {
                if let Some(bin) = daw_plugins::locate_scanner_binary() {
                    let (plugins, failures) = daw_plugins::scan_all_out_of_process_with_paths(
                        &bin,
                        &self.app_config.custom_clap_paths,
                        &self.app_config.custom_vst3_paths,
                    );
                    self.notice = if failures.is_empty() {
                        format!("Scanned {} plugin(s) (CLAP & VST3)", plugins.len())
                    } else {
                        format!("Found {} plugin(s) ({} skipped)", plugins.len(), failures.len())
                    };
                    self.scanned_plugins = plugins;
                } else {
                    self.notice = "daw-scan binary not found next to anti-logic executable.".into();
                }
            }
            Message::ToggleClapBrowser => {
                if self.clap_browser_open {
                    self.clap_browser_open = false;
                } else {
                    if self.scanned_plugins.is_empty()
                        && let Some(bin) = daw_plugins::locate_scanner_binary()
                    {
                        let (plugins, failures) = daw_plugins::scan_all_out_of_process_with_paths(
                            &bin,
                            &self.app_config.custom_clap_paths,
                            &self.app_config.custom_vst3_paths,
                        );
                        self.notice = if failures.is_empty() {
                            format!("Scanned {} plugin(s) (CLAP & VST3)", plugins.len())
                        } else {
                            format!("Found {} plugin(s) ({} skipped)", plugins.len(), failures.len())
                        };
                        self.scanned_plugins = plugins;
                    }
                    self.clap_browser_open = true;
                }
            }
            Message::ClapFilterChanged(s) => {
                self.kb.enabled = s.is_empty();
                self.clap_param_filter = s;
            }
            Message::ClearClapFilter => {
                self.clap_param_filter.clear();
                self.kb.enabled = true;
            }
            Message::ClapFilterSubmit => {
                self.kb.enabled = true;
            }
            Message::ToggleClapShowAll => {
                self.clap_show_all_params = !self.clap_show_all_params;
            }
            Message::SetFxScopeMaster(is_master) => {
                self.fx_scope_master = is_master;
            }
            Message::MasterGainChanged(v) => {
                self.project.master.gain_db = v;
                if let Some(a) = &mut self.audio {
                    a.send_snapshot(Arc::new(ArrangementSnapshot::compile(
                        &self.project,
                        self.sample_rate,
                        &self.audio_assets,
                        &self.device_latencies,
                    )));
                }
                self.dirty = true;
            }
            Message::MasterPanChanged(v) => {
                self.project.master.pan = v;
                self.push_snapshot();
            }
            Message::AddMasterEffect(params) => {
                let before = self.project.clone();
                let dev_id = self.ids.device();
                if let Some(a) = &mut self.audio {
                    a.install_processor(
                        dev_id,
                        LiveProcessorPayload::Effect(Box::new(BuiltinEffectDsp::from_params(
                            params,
                            self.sample_rate as f32,
                        ))),
                    );
                }
                self.project.master.effects.push(Device {
                    id: dev_id,
                    bypassed: false,
                    kind: DeviceKind::BuiltinEffect(params),
                });
                self.fx_scope_master = true;
                self.drawer_open = true;
                self.drawer_tab = DrawerTab::Instrument;
                self.commit_edit("Add Master Effect", before);
            }
            Message::ToggleMasterEffectBypass(fx_id) => {
                let before = self.project.clone();
                if let Some(fx) = self.project.master.effects.iter_mut().find(|d| d.id == fx_id) {
                    fx.bypassed = !fx.bypassed;
                }
                self.commit_edit("Toggle Master Effect Bypass", before);
            }
            Message::RemoveMasterEffect(fx_id) => {
                let before = self.project.clone();
                self.project.master.effects.retain(|d| d.id != fx_id);
                self.commit_edit("Remove Master Effect", before);
            }
            Message::MasterEffectParamChanged(fx_id, param_id, val) => {
                if let Some(fx) = self.project.master.effects.iter_mut().find(|d| d.id == fx_id)
                    && let DeviceKind::BuiltinEffect(ref mut p) = fx.kind
                {
                    p.set(param_id, val);
                }
                if let Some(a) = &mut self.audio {
                    a.send_param(ParamId::Device { device: fx_id, param: param_id }, val);
                }
                self.dirty = true;
            }
            Message::AddClapMasterEffect(choice) => {
                let Some(meta) = self.scanned_plugins.iter().find(|p| p.id == choice.id).cloned() else {
                    return iced::Task::none();
                };
                match load_external_plugin(&meta, false, self.sample_rate, &[], &[]) {
                    Ok((hosted, params, proc)) => {
                        let before = self.project.clone();
                        let dev_id = self.ids.device();
                        self.device_latencies.insert(dev_id, proc.latency_samples());
                        if let Some(a) = &mut self.audio {
                            a.install_processor(dev_id, LiveProcessorPayload::External(proc));
                        }
                        let pvals: Vec<(u32, f64)> = params.iter().map(|p| (p.id, p.current)).collect();
                        self.clap_params.insert(dev_id, params);
                        self.clap_instances.insert(dev_id, hosted);
                        self.project.master.effects.push(Device {
                            id: dev_id,
                            bypassed: false,
                            kind: DeviceKind::Clap {
                                plugin_id: meta.id,
                                format: meta.format,
                                plugin_name: meta.name,
                                state: Vec::new(),
                                param_values: pvals,
                            },
                        });
                        self.fx_scope_master = true;
                        self.drawer_open = true;
                        self.drawer_tab = DrawerTab::Instrument;
                        self.clap_browser_open = false;
                        self.commit_edit("Add Master Plugin Effect", before);
                    }
                    Err(e) => self.notice = e,
                }
            }
            Message::ToggleKeysStrip => self.keys_strip_open = !self.keys_strip_open,
            Message::KeysStrip(kmsg) => match kmsg {
                KeysStripMsg::Press(pitch) => {
                    self.last_note_label = format!("{} v{}", TypingKeyboard::note_name(pitch), self.kb.velocity);
                    if let Some(tid) = self.selected_track
                        && let Some(a) = &mut self.audio
                    {
                        a.send_live_midi(tid, LiveMidiMsg::NoteOn { pitch, velocity: self.kb.velocity });
                    }
                    if self.recording && self.playing {
                        self.record_note_on(pitch, self.kb.velocity);
                    }
                }
                KeysStripMsg::Release(pitch) => {
                    if let Some(tid) = self.selected_track
                        && let Some(a) = &mut self.audio
                    {
                        a.send_live_midi(tid, LiveMidiMsg::NoteOff { pitch });
                    }
                    if self.recording_notes.contains_key(&pitch) {
                        self.record_note_off(pitch);
                    }
                }
            },
            Message::AddClapInstrument(choice) => {
                let Some(meta) = self.scanned_plugins.iter().find(|p| p.id == choice.id).cloned() else {
                    return iced::Task::none();
                };
                match load_external_plugin(&meta, true, self.sample_rate, &[], &[]) {
                    Ok((hosted, params, proc)) => {
                        let before = self.project.clone();
                        let tid = self.ids.track();
                        let dev_id = self.ids.device();
                        self.device_latencies.insert(dev_id, proc.latency_samples());
                        if let Some(a) = &mut self.audio {
                            a.install_processor(dev_id, LiveProcessorPayload::External(proc));
                        }
                        let pvals: Vec<(u32, f64)> = params.iter().map(|p| (p.id, p.current)).collect();
                        self.clap_params.insert(dev_id, params);
                        self.clap_instances.insert(dev_id, hosted);
                        let idx = self.project.tracks.len();
                        self.project.tracks.push(Track {
                            id: tid,
                            name: meta.name.clone(),
                            strip: Default::default(),
                            solo: false,
                            instrument: Some(Device {
                                id: dev_id,
                                bypassed: false,
                                kind: DeviceKind::Clap {
                                    plugin_id: meta.id,
                                    format: meta.format,
                                    plugin_name: meta.name,
                                    state: Vec::new(),
                                    param_values: pvals,
                                },
                            }),
                            clips: Vec::new(),
                            automation: Vec::new(),
                            color_index: (idx % 6) as u8,
                        });
                        self.selected_track = Some(tid);
                        self.selected_clip = None;
                        self.drawer_open = true;
                        self.drawer_tab = DrawerTab::Instrument;
                        self.sync_drafts();
                        self.commit_edit("Add Plugin Instrument", before);
                        self.invalidate_timeline();
                    }
                    Err(e) => self.notice = e,
                }
            }
            Message::AddClapEffect(choice) => {
                let Some(tid) = self.selected_track else {
                    return iced::Task::none();
                };
                let Some(meta) = self.scanned_plugins.iter().find(|p| p.id == choice.id).cloned() else {
                    return iced::Task::none();
                };
                match load_external_plugin(&meta, false, self.sample_rate, &[], &[]) {
                    Ok((hosted, params, proc)) => {
                        let before = self.project.clone();
                        let dev_id = self.ids.device();
                        self.device_latencies.insert(dev_id, proc.latency_samples());
                        if let Some(a) = &mut self.audio {
                            a.install_processor(dev_id, LiveProcessorPayload::External(proc));
                        }
                        let pvals: Vec<(u32, f64)> = params.iter().map(|p| (p.id, p.current)).collect();
                        self.clap_params.insert(dev_id, params);
                        self.clap_instances.insert(dev_id, hosted);
                        if let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid) {
                            t.strip.effects.push(Device {
                                id: dev_id,
                                bypassed: false,
                                kind: DeviceKind::Clap {
                                    plugin_id: meta.id,
                                    format: meta.format,
                                    plugin_name: meta.name,
                                    state: Vec::new(),
                                    param_values: pvals,
                                },
                            });
                        }
                        self.drawer_open = true;
                        self.drawer_tab = DrawerTab::Instrument;
                        self.commit_edit("Add Plugin Effect", before);
                    }
                    Err(e) => self.notice = e,
                }
            }
            Message::ToggleClapEditor(dev_id) => {
                // Find owning track name & Logic accent color for cohesive floating window chrome.
                let mut meta = ("Master Bus".to_string(), 0x58DAC6u32);
                for t in &self.project.tracks {
                    let on_inst = t.instrument.as_ref().is_some_and(|d| d.id == dev_id);
                    let on_fx = t.strip.effects.iter().any(|d| d.id == dev_id);
                    if on_inst || on_fx {
                        let c = theme::track_color(t.color_index);
                        let rgb = (((c.r * 255.0) as u32) << 16)
                            | (((c.g * 255.0) as u32) << 8)
                            | ((c.b * 255.0) as u32);
                        meta = (t.name.clone(), rgb);
                        break;
                    }
                }
                if let Some(inst) = self.clap_instances.get_mut(&dev_id) {
                    if inst.is_editor_open() {
                        inst.close_editor();
                    } else if let Err(e) = inst.open_editor_with_meta(&meta.0, meta.1) {
                        self.notice = format!("Editor error: {e}");
                    }
                } else {
                    self.notice = "Plugin not loaded (missing or open Plugins browser first)".into();
                }
            }
            Message::ClapParamChanged(dev_id, pid, val) => {
                if let Some(list) = self.clap_params.get_mut(&dev_id)
                    && let Some(p) = list.iter_mut().find(|p| p.id == pid)
                {
                    p.current = val as f64;
                }
                for t in &mut self.project.tracks {
                    if let Some(inst) = &mut t.instrument
                        && inst.id == dev_id
                        && let DeviceKind::Clap { ref mut param_values, .. } = inst.kind
                    {
                        if let Some(e) = param_values.iter_mut().find(|(id, _)| *id == pid) {
                            e.1 = val as f64;
                        } else {
                            param_values.push((pid, val as f64));
                        }
                    }
                    for fx in &mut t.strip.effects {
                        if fx.id == dev_id
                            && let DeviceKind::Clap { ref mut param_values, .. } = fx.kind
                        {
                            if let Some(e) = param_values.iter_mut().find(|(id, _)| *id == pid) {
                                e.1 = val as f64;
                            } else {
                                param_values.push((pid, val as f64));
                            }
                        }
                    }
                }
                if let Some(a) = &mut self.audio {
                    a.send_param(ParamId::Device { device: dev_id, param: pid }, val);
                }
                self.dirty = true;
            }
            Message::SaveClapStates => {
                self.capture_all_clap_states();
                self.dirty = true;
                self.notice = "Captured plugin states".into();
            }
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
            Message::ApplyClipFadeIn(tid, cid, fade_ticks) => {
                self.clip_menu = None;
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
                            if let Some(folder) = self.project_folder.clone() {
                                self.reload_assets_from_folder(&folder, &mut warnings);
                            } else if !self.project.assets.is_empty() {
                                warnings.push("Original asset folder unknown".into());
                            }
                            self.missing_assets = warnings.clone();
                            self.hydrate_all_devices();
                            self.auto_frame_piano_roll();
                            self.sync_drafts();
                            self.compile_and_send_snapshot();
                            self.invalidate_timeline();
                            self.dirty = true;
                            project_io::clear_recovery(&rec);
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
            Message::WindowCloseRequested => {
                if self.dirty {
                    self.pending_action = Some(PendingDiscardAction::Quit);
                    self.close_confirm_open = true;
                } else {
                    return iced::exit();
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
                if let Some(rec) = project_io::find_recovery_file(&project_io::default_autosave_dir()) {
                    project_io::clear_recovery(&rec);
                }
                return self.finish_pending_action();
            }
            Message::CancelQuit => {
                self.close_confirm_open = false;
                self.pending_action = None;
            }
            Message::SetThemePreset(preset) => self.set_theme_preset(preset),
            Message::ImportMidiFile => self.import_midi_dialog(),
            Message::ExportMidiFile => self.export_midi_dialog(),
            Message::BounceStems => self.bounce_stems_dialog(),
            Message::DismissMissingAssets => self.missing_assets.clear(),
            Message::ResetKeyMap => self.reset_keymap(),
            Message::UpdateKeyBinding(act, spec) => self.update_key_binding(act, spec),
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
            Message::CycleChordMood => {
                let all = chords::ChordMoodPreset::ALL;
                let idx = all.iter().position(|&m| m == self.chord_mood).unwrap_or(0);
                self.chord_mood = all[(idx + 1) % all.len()];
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
                    self.commit_edit("Duplicate Clip", before);
                    self.invalidate_timeline();
                    self.notice = "Duplicated clip (Undo to revert)".into();
                }
            }
            Message::SplitClipAtPlayhead(tid, cid) => {
                self.clip_menu = None;
                let ph = self.current_tick();
                let tm = self.tempo_map.clone();
                let before = self.project.clone();
                let mut did_split = false;
                if let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid)
                    && let Some(pos) = t.clips.iter().position(|c| c.id() == cid)
                    && let Some((left, right)) = clip_ops::split_clip_at_tick(&t.clips[pos], ph, &mut self.ids, &tm, self.sample_rate)
                {
                    let rid = right.id();
                    t.clips[pos] = left;
                    t.clips.insert(pos + 1, right);
                    self.selected_track = Some(tid);
                    self.selected_clip = Some(rid);
                    did_split = true;
                }
                if did_split {
                    self.commit_edit("Split Clip", before);
                    self.invalidate_timeline();
                    self.notice = "Split clip at playhead (Undo to revert)".into();
                } else {
                    self.notice = "Move playhead inside the clip to split it".into();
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
                        Clip::Audio { name, start, asset, source_offset, source_length, .. } => {
                            Some((name.clone(), *start, *asset, *source_offset, *source_length))
                        }
                        _ => None,
                    });
                let Some((cname, cstart, aid, off, len)) = found else {
                    self.notice = "Select an audio clip to extract melody MIDI".into();
                    return iced::Task::none();
                };
                let Some(buf) = self.audio_assets.get(&aid).cloned() else {
                    self.notice = "Audio asset not loaded for melody extraction".into();
                    return iced::Task::none();
                };
                let before = self.project.clone();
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
                let new_cid = midi_clip.id();
                let new_tid = self.ids.track();
                let dev_id = self.ids.device();
                let synth_params = daw_core::SynthParams::default();
                if let Some(a) = &mut self.audio {
                    a.install_processor(
                        dev_id,
                        LiveProcessorPayload::Synth(Box::new(SubtractiveSynth::new(self.sample_rate as f32, synth_params))),
                    );
                }
                let color_idx = (self.project.tracks.len() % 6) as u8;
                self.project.tracks.push(Track {
                    id: new_tid,
                    name: format!("{cname} MIDI"),
                    strip: Default::default(),
                    solo: false,
                    instrument: Some(Device {
                        id: dev_id,
                        bypassed: false,
                        kind: DeviceKind::BuiltinSynth(synth_params),
                    }),
                    clips: vec![midi_clip],
                    automation: Vec::new(),
                    color_index: color_idx,
                });
                self.selected_track = Some(new_tid);
                self.selected_clip = Some(new_cid);
                self.drawer_open = true;
                self.drawer_tab = DrawerTab::PianoRoll;
                self.auto_frame_piano_roll();
                self.sync_drafts();
                self.commit_edit("Convert Melody to MIDI", before);
                self.invalidate_timeline();
                self.notice = format!("Extracted {note_count} note(s) into new Synth track '{cname} MIDI'");
            }
            Message::Timeline(tmsg) => match tmsg {
                TimelineMsg::OpenClipMenu { track, clip, x, y } => {
                    self.selected_track = Some(track);
                    self.selected_clip = Some(clip);
                    self.clip_menu = Some((track, clip, x, y));
                }
                TimelineMsg::DeleteClip(tid, cid) => {
                    self.clip_menu = None;
                    let before = self.project.clone();
                    let mut removed = false;
                    if let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid) {
                        let prev = t.clips.len();
                        t.clips.retain(|c| c.id() != cid);
                        removed = t.clips.len() < prev;
                    }
                    if removed {
                        if self.selected_clip == Some(cid) {
                            self.selected_clip = None;
                            self.selected_notes.clear();
                            self.piano_isolate_notes = false;
                        }
                        self.commit_edit("Delete Clip", before);
                        self.invalidate_timeline();
                        self.notice = "Deleted clip (Undo to restore)".into();
                    }
                }
                TimelineMsg::SetLoopRange { start, end } => {
                    self.undo.begin_group("Edit Loop Range", &self.project);
                    self.project.loop_enabled = true;
                    self.project.loop_start = start;
                    self.project.loop_end = end;
                    self.push_snapshot();
                    self.invalidate_timeline();
                }
                TimelineMsg::ClearLoop => return self.update(Message::ClearLoop),
                TimelineMsg::Seek(tick) => {
                    let s = self
                        .project
                        .build_tempo_map()
                        .tick_to_samples(tick, self.sample_rate);
                    self.playhead_samples = s;
                    if let Some(a) = &mut self.audio {
                        a.send_transport(TransportCmd::Seek(s));
                    }
                }
                TimelineMsg::SelectTrack(tid) => return self.update(Message::SelectTrack(tid)),
                TimelineMsg::ToggleMute(tid) => return self.update(Message::ToggleMute(tid)),
                TimelineMsg::ToggleSolo(tid) => return self.update(Message::ToggleSolo(tid)),
                TimelineMsg::SelectClip(tid, cid) => {
                    self.selected_track = Some(tid);
                    self.selected_clip = Some(cid);
                    self.clear_note_selection();
                    self.piano_scroll_x_beats = 0.0;
                    self.drawer_open = true;
                    self.auto_frame_piano_roll();
                    self.sync_drafts();
                    self.invalidate_timeline();
                }
                TimelineMsg::DragClipTo { track, clip, start } => {
                    self.undo.begin_group("Move Clip", &self.project);
                    if let Some(c) = self.find_clip_mut(track, clip) {
                        c.set_start(start);
                    }
                    self.push_snapshot();
                }
                TimelineMsg::ResizeClipLeft { track, clip, target_tick } => {
                    self.undo.begin_group("Trim Clip Left", &self.project);
                    let tm = self.tempo_map.clone();
                    let sr = self.sample_rate;
                    let total_frames_opt = self
                        .project
                        .tracks
                        .iter()
                        .find(|t| t.id == track)
                        .and_then(|t| t.clips.iter().find(|c| c.id() == clip))
                        .and_then(|c| match c {
                            Clip::Audio { asset, .. } => {
                                self.audio_assets.get(asset).map(|b| b.len() as u64)
                            }
                            _ => None,
                        });
                    if let Some(c) = self.find_clip_mut(track, clip) {
                        match c {
                            Clip::Midi {
                                start,
                                length,
                                content_offset_ticks,
                                fade_in_ticks,
                                fade_out_ticks,
                                ..
                            } => {
                                let (ns, nl, no) = timeline::trim_midi_clip(
                                    *start,
                                    *length,
                                    *content_offset_ticks,
                                    target_tick,
                                    true,
                                );
                                *start = ns;
                                *length = nl;
                                *content_offset_ticks = no;
                                let (fi, fo) = (fade_in_ticks.0, fade_out_ticks.0);
                                if fi + fo > nl.0 {
                                    let scale = nl.0 as f64 / (fi + fo).max(1) as f64;
                                    *fade_in_ticks = Tick((fi as f64 * scale).round() as i64);
                                    *fade_out_ticks = Tick(nl.0 - fade_in_ticks.0);
                                }
                            }
                            Clip::Audio {
                                start,
                                source_offset,
                                source_length,
                                ..
                            } => {
                                if let Some(total) = total_frames_opt {
                                    let (ns, no, nl) = timeline::trim_audio_clip(
                                        *start,
                                        *source_offset,
                                        *source_length,
                                        total,
                                        target_tick,
                                        &tm,
                                        sr,
                                        true,
                                    );
                                    *start = ns;
                                    *source_offset = no;
                                    *source_length = nl;
                                    let s0 = tm.tick_to_samples(ns, sr);
                                    let len_t = Tick((tm.samples_to_tick(s0 + nl, sr).0 - ns.0).max(240));
                                    let fi = c.fade_in_ticks();
                                    let fo = c.fade_out_ticks();
                                    c.set_fades(fi, fo, len_t);
                                }
                            }
                        }
                    }
                    self.push_snapshot();
                    self.invalidate_timeline();
                }
                TimelineMsg::ResizeClipRight { track, clip, target_tick } => {
                    self.undo.begin_group("Trim Clip Right", &self.project);
                    let tm = self.tempo_map.clone();
                    let sr = self.sample_rate;
                    let total_frames_opt = self
                        .project
                        .tracks
                        .iter()
                        .find(|t| t.id == track)
                        .and_then(|t| t.clips.iter().find(|c| c.id() == clip))
                        .and_then(|c| match c {
                            Clip::Audio { asset, .. } => {
                                self.audio_assets.get(asset).map(|b| b.len() as u64)
                            }
                            _ => None,
                        });
                    if let Some(c) = self.find_clip_mut(track, clip) {
                        match c {
                            Clip::Midi {
                                start,
                                length,
                                content_offset_ticks,
                                fade_in_ticks,
                                fade_out_ticks,
                                ..
                            } => {
                                let (ns, nl, no) = timeline::trim_midi_clip(
                                    *start,
                                    *length,
                                    *content_offset_ticks,
                                    target_tick,
                                    false,
                                );
                                *start = ns;
                                *length = nl;
                                *content_offset_ticks = no;
                                let (fi, fo) = (fade_in_ticks.0, fade_out_ticks.0);
                                if fi + fo > nl.0 {
                                    let scale = nl.0 as f64 / (fi + fo).max(1) as f64;
                                    *fade_in_ticks = Tick((fi as f64 * scale).round() as i64);
                                    *fade_out_ticks = Tick(nl.0 - fade_in_ticks.0);
                                }
                            }
                            Clip::Audio {
                                start,
                                source_offset,
                                source_length,
                                ..
                            } => {
                                if let Some(total) = total_frames_opt {
                                    let (ns, no, nl) = timeline::trim_audio_clip(
                                        *start,
                                        *source_offset,
                                        *source_length,
                                        total,
                                        target_tick,
                                        &tm,
                                        sr,
                                        false,
                                    );
                                    *start = ns;
                                    *source_offset = no;
                                    *source_length = nl;
                                    let s0 = tm.tick_to_samples(ns, sr);
                                    let len_t = Tick((tm.samples_to_tick(s0 + nl, sr).0 - ns.0).max(240));
                                    let fi = c.fade_in_ticks();
                                    let fo = c.fade_out_ticks();
                                    c.set_fades(fi, fo, len_t);
                                }
                            }
                        }
                    }
                    self.push_snapshot();
                    self.invalidate_timeline();
                }
                TimelineMsg::SetClipFade { track, clip, fade_in, fade_out } => {
                    self.undo.begin_group("Edit Clip Fade", &self.project);
                    let tm = self.tempo_map.clone();
                    let sr = self.sample_rate;
                    if let Some(c) = self.find_clip_mut(track, clip) {
                        let len_t = match c {
                            Clip::Midi { length, .. } => *length,
                            Clip::Audio { start, source_length, .. } => {
                                let s0 = tm.tick_to_samples(*start, sr);
                                Tick((tm.samples_to_tick(s0 + *source_length, sr).0 - start.0).max(240))
                            }
                        };
                        c.set_fades(fade_in, fade_out, len_t);
                    }
                    self.push_snapshot();
                    self.invalidate_timeline();
                }
                TimelineMsg::EndClipDrag => {
                    self.undo.commit_group(&self.project);
                }
                TimelineMsg::CreateMidiClip { track, start } => {
                    let before = self.project.clone();
                    let cid = self.ids.clip();
                    let len = Tick::from_bars(1, self.project.time_sig.0);
                    if let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == track) {
                        t.clips.push(Clip::Midi {
                            id: cid,
                            name: "Clip".into(),
                            start,
                            length: len,
                            content_offset_ticks: Tick::ZERO,
                            fade_in_ticks: Tick::ZERO,
                            fade_out_ticks: Tick::ZERO,
                            fade_in_curve: AutomationCurve::Linear,
                            fade_out_curve: AutomationCurve::Linear,
                            notes: Vec::new(),
                            pitch_bend: Vec::new(),
                        });
                    }
                    self.selected_track = Some(track);
                    self.selected_clip = Some(cid);
                    self.drawer_open = true;
                    self.drawer_tab = DrawerTab::PianoRoll;
                    self.sync_drafts();
                    self.commit_edit("Create MIDI Clip", before);
                    self.invalidate_timeline();
                }
                TimelineMsg::ScrollX(x) => {
                    self.scroll_x_beats = x;
                    self.invalidate_timeline();
                }
                TimelineMsg::ScrollY(y) => {
                    self.scroll_y_px = y;
                    self.invalidate_timeline();
                }
                TimelineMsg::OverviewJump { center_beats } => {
                    let vis = self.timeline_visible_beats();
                    let total = self
                        .project
                        .end_tick(&self.tempo_map, self.sample_rate)
                        .as_beats_f64()
                        .max(8.0) as f32;
                    let max_scroll = (total - vis * 0.5).max(0.0);
                    self.scroll_x_beats = (center_beats - vis * 0.5).clamp(0.0, max_scroll);
                    self.invalidate_timeline();
                }
                TimelineMsg::OverviewSeek(tick) => return self.update(Message::Timeline(TimelineMsg::Seek(tick))),
            },
            Message::PianoRoll(pmsg) => match pmsg {
                PianoRollMsg::Seek(tick) => return self.update(Message::Timeline(TimelineMsg::Seek(tick))),
                PianoRollMsg::AddNote { track, clip, pitch, start, length } => {
                    let before = self.project.clone();
                    let nid = self.ids.note();
                    let vel = self.kb.velocity;
                    if let Some(Clip::Midi { notes, .. }) = self.find_clip_mut(track, clip) {
                        notes.push(MidiNote {
                            id: nid,
                            pitch,
                            start,
                            length,
                            velocity: vel,
                            muted: false,
                        });
                    }
                    self.piano_isolate_notes = false;
                    self.selected_notes.clear();
                    self.selected_notes.insert(nid);
                    self.commit_edit("Add Note", before);
                }
                PianoRollMsg::DeleteNote { track, clip, note } => {
                    let before = self.project.clone();
                    if let Some(Clip::Midi { notes, .. }) = self.find_clip_mut(track, clip) {
                        notes.retain(|n| n.id != note);
                    }
                    self.selected_notes.remove(&note);
                    if self.selected_notes.is_empty() {
                        self.piano_isolate_notes = false;
                    }
                    self.commit_edit("Delete Note", before);
                }
                PianoRollMsg::ToggleMuteNote { track, clip, note } => {
                    let before = self.project.clone();
                    if let Some(Clip::Midi { notes, .. }) = self.find_clip_mut(track, clip)
                        && let Some(n) = notes.iter_mut().find(|n| n.id == note)
                    {
                        n.muted = !n.muted;
                    }
                    self.commit_edit("Toggle Note Mute", before);
                }
                PianoRollMsg::MuteNotesSmart { track, clip, notes: ids } => {
                    let id_set: HashSet<NoteId> = ids.into_iter().collect();
                    let count = id_set.len();
                    let before = self.project.clone();
                    let mut muted_now = false;
                    if let Some(Clip::Midi { notes, .. }) = self.find_clip_mut(track, clip) {
                        let any_unmuted = notes.iter().any(|n| id_set.contains(&n.id) && !n.muted);
                        muted_now = any_unmuted;
                        for n in notes.iter_mut() {
                            if id_set.contains(&n.id) {
                                n.muted = any_unmuted;
                            }
                        }
                    }
                    self.commit_edit("Quick Mute Notes", before);
                    self.notice = format!(
                        "{} {count} note(s) via Alt+drag",
                        if muted_now { "Muted" } else { "Unmuted" }
                    );
                }
                PianoRollMsg::SelectNote(n) => {
                    self.selected_notes.clear();
                    if let Some(id) = n {
                        self.selected_notes.insert(id);
                    } else {
                        self.piano_isolate_notes = false;
                    }
                    if self.piano_isolate_notes {
                        self.compile_and_send_snapshot();
                    }
                }
                PianoRollMsg::SetSelectedNotes(ids) => {
                    self.selected_notes = ids.into_iter().collect();
                    let count = self.selected_notes.len();
                    if count == 0 {
                        self.piano_isolate_notes = false;
                    }
                    if self.piano_isolate_notes || count == 0 {
                        self.compile_and_send_snapshot();
                    }
                    self.notice = if count == 0 {
                        "Cleared note selection".into()
                    } else {
                        format!("Selected {count} note(s) — Del/Mute/Solo Sel or drag to move")
                    };
                }
                PianoRollMsg::ToggleSelectNote(id) => {
                    if !self.selected_notes.remove(&id) {
                        self.selected_notes.insert(id);
                    }
                    if self.selected_notes.is_empty() {
                        self.piano_isolate_notes = false;
                    }
                    if self.piano_isolate_notes {
                        self.compile_and_send_snapshot();
                    }
                }
                PianoRollMsg::MoveNote { track, clip, note, pitch, start } => {
                    self.undo.begin_group("Move Note", &self.project);
                    if let Some(Clip::Midi { notes, .. }) = self.find_clip_mut(track, clip)
                        && let Some(n) = notes.iter_mut().find(|n| n.id == note)
                    {
                        n.pitch = pitch;
                        n.start = start;
                    }
                    self.push_snapshot();
                }
                PianoRollMsg::MoveNotes { track, clip, moves } => {
                    self.undo.begin_group("Move Notes", &self.project);
                    if let Some(Clip::Midi { notes, .. }) = self.find_clip_mut(track, clip) {
                        for (id, pitch, start) in moves {
                            if let Some(n) = notes.iter_mut().find(|n| n.id == id) {
                                n.pitch = pitch;
                                n.start = start;
                            }
                        }
                    }
                    self.push_snapshot();
                }
                PianoRollMsg::ResizeNote { track, clip, note, length } => {
                    self.undo.begin_group("Resize Note", &self.project);
                    if let Some(Clip::Midi { notes, .. }) = self.find_clip_mut(track, clip)
                        && let Some(n) = notes.iter_mut().find(|n| n.id == note)
                    {
                        n.length = length;
                    }
                    self.push_snapshot();
                }
                PianoRollMsg::SetVelocity { track, clip, note, velocity } => {
                    self.undo.begin_group("Edit Velocity", &self.project);
                    if let Some(Clip::Midi { notes, .. }) = self.find_clip_mut(track, clip)
                        && let Some(n) = notes.iter_mut().find(|n| n.id == note)
                    {
                        n.velocity = velocity;
                    }
                    self.push_snapshot();
                }
                PianoRollMsg::SetPitchBend { track, clip, rel_tick, value } => {
                    self.undo.begin_group("Edit Pitch Bend", &self.project);
                    if let Some(Clip::Midi { pitch_bend, .. }) = self.find_clip_mut(track, clip) {
                        if let Some(p) = pitch_bend.iter_mut().find(|(t, _)| (t.0 - rel_tick.0).abs() < 120) {
                            p.1 = value;
                        } else {
                            pitch_bend.push((rel_tick, value));
                        }
                        pitch_bend.sort_by_key(|p| p.0);
                    }
                    self.push_snapshot();
                }
                PianoRollMsg::ScrollPitch(delta) => {
                    let max_low = (108 - self.piano_pitch_span).clamp(12, 96);
                    self.piano_low_pitch = (self.piano_low_pitch + delta).clamp(12, max_low);
                }
                PianoRollMsg::ScrollX(beats) => {
                    self.piano_scroll_x_beats = beats.max(0.0);
                }
                PianoRollMsg::ZoomX(factor) => {
                    self.piano_px_per_beat = (self.piano_px_per_beat * factor).clamp(24.0, 260.0);
                }
                PianoRollMsg::ZoomRows(delta) => {
                    self.piano_pitch_span = (self.piano_pitch_span + delta).clamp(12, 60);
                    let max_low = (108 - self.piano_pitch_span).clamp(12, 96);
                    self.piano_low_pitch = self.piano_low_pitch.clamp(12, max_low);
                }
                PianoRollMsg::EndEdit => self.undo.commit_group(&self.project),
            },
            Message::AppEvent(ev) => match ev {
                Event::Window(WinEvent::Resized(size)) => {
                    self.win_size = size;
                    self.invalidate_timeline();
                }
                Event::Mouse(mouse::Event::CursorMoved { position }) => {
                    self.cursor_pos = position;
                    let dx = position.x - self.drag_start_pos.x;
                    let dy = position.y - self.drag_start_pos.y;
                    match self.drag_handle {
                        DragHandle::None => {}
                        DragHandle::InspectorSplit => {
                            self.inspector_w = (self.drag_start_val.0 + dx).clamp(205.0, 420.0);
                            self.invalidate_timeline();
                        }
                        DragHandle::EditorSplit => {
                            let body_h = (self.win_size.height - 86.0).max(240.0);
                            self.drawer_ratio = (self.drag_start_val.0 + dy / body_h).clamp(0.28, 0.80);
                            self.invalidate_timeline();
                        }
                        DragHandle::FloatMove(PanelId::Inspector) => {
                            let (_, _, w, h) = self.drag_start_val;
                            let nx = (self.drag_start_val.0 + dx).clamp(0.0, (self.win_size.width - 120.0).max(0.0));
                            let ny = (self.drag_start_val.1 + dy).clamp(52.0, (self.win_size.height - 100.0).max(52.0));
                            self.inspector_mode = PanelMode::Undocked { x: nx, y: ny, w, h };
                        }
                        DragHandle::FloatResize(PanelId::Inspector) => {
                            let (x, y, _, _) = self.drag_start_val;
                            let nw = (self.drag_start_val.2 + dx).clamp(220.0, (self.win_size.width - 40.0).max(220.0));
                            let nh = (self.drag_start_val.3 + dy).clamp(280.0, (self.win_size.height - 80.0).max(280.0));
                            self.inspector_mode = PanelMode::Undocked { x, y, w: nw, h: nh };
                        }
                        DragHandle::FloatMove(PanelId::Editor) => {
                            let (_, _, w, h) = self.drag_start_val;
                            let nx = (self.drag_start_val.0 + dx).clamp(0.0, (self.win_size.width - 200.0).max(0.0));
                            let ny = (self.drag_start_val.1 + dy).clamp(52.0, (self.win_size.height - 120.0).max(52.0));
                            self.editor_mode = PanelMode::Undocked { x: nx, y: ny, w, h };
                        }
                        DragHandle::FloatResize(PanelId::Editor) => {
                            let (x, y, _, _) = self.drag_start_val;
                            let nw = (self.drag_start_val.2 + dx).clamp(420.0, (self.win_size.width - 40.0).max(420.0));
                            let nh = (self.drag_start_val.3 + dy).clamp(220.0, (self.win_size.height - 90.0).max(220.0));
                            self.editor_mode = PanelMode::Undocked { x, y, w: nw, h: nh };
                        }
                    }
                }
                Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                    self.drag_handle = DragHandle::None;
                }
                Event::Keyboard(KbEvent::ModifiersChanged(m)) => {
                    self.kb_modifiers = m;
                }
                Event::Keyboard(KbEvent::KeyPressed { key, physical_key, repeat, modifiers, .. }) => {
                    self.kb_modifiers = modifiers;
                    if self.kb.enabled && !repeat {
                        if let Some(m) = self.match_keymap_message(&key, modifiers) {
                            return self.update(m);
                        }
                    }
                    if self.kb.enabled && !repeat && modifiers.control() && !modifiers.alt() {
                        if let iced::keyboard::key::Physical::Code(iced::keyboard::key::Code::KeyI) = physical_key
                            && self.drawer_open
                            && self.drawer_tab == DrawerTab::PianoRoll
                        {
                            return self.update(Message::ToggleIsolateNotes);
                        }
                    }
                    if self.kb.enabled && !repeat && !modifiers.control() && !modifiers.alt() {
                        if let Some(idx) = looper::track_hotkey_index(physical_key)
                            && let Some(tid) = self.project.tracks.get(idx).map(|t| t.id)
                        {
                            return self.update(Message::ToggleMute(tid));
                        }
                        if let iced::keyboard::key::Physical::Code(code) = physical_key {
                            use iced::keyboard::key::Code;
                            match code {
                                Code::Space => return self.update(Message::TogglePlay),
                                Code::Escape => {
                                    if self.clip_menu.take().is_some() {
                                        return iced::Task::none();
                                    }
                                    if !self.selected_notes.is_empty() || self.piano_isolate_notes {
                                        self.clear_note_selection();
                                        self.notice = "Cleared note selection".into();
                                    }
                                    return iced::Task::none();
                                }
                                Code::KeyR if modifiers.shift() => {
                                    return self.update(Message::ClearActiveLoopClip);
                                }
                                Code::KeyR => return self.update(Message::ToggleLoopRecord),
                                Code::KeyQ => return self.update(Message::QuantizeActiveClip),
                                Code::Delete | Code::Backspace => {
                                    if self.drawer_open
                                        && self.drawer_tab == DrawerTab::PianoRoll
                                        && !self.selected_notes.is_empty()
                                    {
                                        return self.update(Message::DeleteSelectedNote);
                                    }
                                    if self.selected_clip.is_some() {
                                        return self.update(Message::DeleteSelectedClip);
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    if self.kb.track_drum_modifier(physical_key, true) {
                        return iced::Task::none();
                    }
                    let is_drum_track = self.selected_track.is_some_and(|tid| {
                        self.project
                            .tracks
                            .iter()
                            .find(|t| t.id == tid)
                            .is_some_and(|t| matches!(t.instrument.as_ref().map(|d| &d.kind), Some(DeviceKind::DrumSampler { .. })))
                    });
                    if is_drum_track {
                        // On Instrument & FX, Shift peeks the companion bank so Shift doesn't also remap 1-8 to 9-16
                        // (Numpad . + 1-8 handles Pads 9-16 of whichever bank is exposed!).
                        let shift_for_pads = if self.drawer_open && self.drawer_tab == DrawerTab::Instrument {
                            false
                        } else {
                            modifiers.shift()
                        };
                        match self.kb.handle_drum_press(physical_key, shift_for_pads, repeat) {
                            DrumKeyAction::ToggleKit => {
                                return self.update(Message::ToggleDrumBank);
                            }
                            DrumKeyAction::TriggerPad(idx) => {
                                let bank_b = self.effective_drum_bank_b();
                                let pitch = (if bank_b { DRUM_BANK_B_BASE_NOTE } else { DRUM_BASE_NOTE }) + idx;
                                let pad_name = self.selected_track.and_then(|tid| {
                                    self.project.tracks.iter().find(|t| t.id == tid).and_then(|t| match t.instrument.as_ref().map(|d| &d.kind) {
                                        Some(DeviceKind::DrumSampler { pads, pads_b, .. }) => {
                                            let bp = if bank_b { pads_b } else { pads };
                                            bp.iter().find(|p| p.index == idx).map(|p| p.name.clone())
                                        }
                                        _ => None,
                                    })
                                }).unwrap_or_else(|| format!("Pad {}", idx + 1));
                                self.selected_drum_pad = idx;
                                self.last_note_label = format!("{} {pad_name}", if bank_b { "B" } else { "A" });
                                if let Some(tid) = self.selected_track
                                    && let Some(a) = &mut self.audio
                                {
                                    a.send_live_midi(tid, LiveMidiMsg::NoteOn { pitch, velocity: self.kb.velocity });
                                }
                                if self.recording && self.playing {
                                    self.record_note_on(pitch, self.kb.velocity);
                                    // One-shot drum hits have no KeyReleased match in TypingKeyboard,
                                    // so commit the note immediately to avoid stranding it in recording_notes.
                                    self.record_note_off(pitch);
                                }
                                return iced::Task::none();
                            }
                            DrumKeyAction::None => {}
                        }
                    }
                    match self.kb.handle_press(physical_key, repeat) {
                        KeyAction::NoteOn { pitch, velocity } => {
                            let label = if is_drum_track && (36..=51).contains(&pitch) {
                                self.selected_track.and_then(|tid| {
                                    self.project.tracks.iter().find(|t| t.id == tid).and_then(|t| match t.instrument.as_ref().map(|d| &d.kind) {
                                        Some(DeviceKind::DrumSampler { pads, .. }) => pads.iter().find(|p| p.index == pitch - 36).map(|p| p.name.clone()),
                                        _ => None,
                                    })
                                }).unwrap_or_else(|| TypingKeyboard::note_name(pitch))
                            } else {
                                TypingKeyboard::note_name(pitch)
                            };
                            self.last_note_label = format!("{label} v{velocity}");
                            if let Some(tid) = self.selected_track
                                && let Some(a) = &mut self.audio
                            {
                                a.send_live_midi(tid, LiveMidiMsg::NoteOn { pitch, velocity });
                            }
                            if self.recording && self.playing {
                                self.record_note_on(pitch, velocity);
                            }
                        }
                        KeyAction::OctaveChanged(o) => self.notice = format!("Octave: {o}"),
                        KeyAction::VelocityChanged(v) => self.notice = format!("Velocity: {v}"),
                        _ => {}
                    }
                }
                Event::Keyboard(KbEvent::KeyReleased { physical_key, modifiers, .. }) => {
                    self.kb_modifiers = modifiers;
                    if self.kb.track_drum_modifier(physical_key, false) {
                        return iced::Task::none();
                    }
                    if let KeyAction::NoteOff { pitch } = self.kb.handle_release(physical_key) {
                        if let Some(tid) = self.selected_track
                            && let Some(a) = &mut self.audio
                        {
                            a.send_live_midi(tid, LiveMidiMsg::NoteOff { pitch });
                        }
                        if self.recording_notes.contains_key(&pitch) {
                            self.record_note_off(pitch);
                        }
                    }
                }
                Event::Window(WinEvent::Unfocused) => {
                    self.kb_modifiers = iced::keyboard::Modifiers::empty();
                    self.kb.release_all();
                    self.recording_notes.clear();
                    if let Some(a) = &mut self.audio {
                        a.all_notes_off();
                    }
                }
                _ => {}
            },
            Message::FrameTick => {
                if let Some(a) = &mut self.audio {
                    a.reclaim_retired();
                    if let Some(t) = a.poll_telemetry() {
                        self.playhead_samples = t.playhead_samples;
                        self.peak_l = t.master_peak_l.max(self.peak_l * 0.85);
                        self.peak_r = t.master_peak_r.max(self.peak_r * 0.85);
                        self.cpu_load = t.cpu_load;
                        self.xruns = t.xruns;
                    } else {
                        self.peak_l *= 0.85;
                        self.peak_r *= 0.85;
                    }
                    let info = a.info();
                    self.status_line = format!(
                        "{} {}kHz/{}f · {} p{}",
                        info.host_name,
                        info.sample_rate / 1000,
                        info.requested_buffer,
                        info.rt_policy,
                        info.rt_priority
                    );
                }
                // Pump main-thread callbacks, timers, throttled POSIX FDs, and X11 wrapper chrome.
                let mut need_save = false;
                let mut show_controls = false;
                for host in self.clap_instances.values_mut() {
                    for act in host.poll_editor() {
                        match act {
                            EditorAction::SaveState => need_save = true,
                            EditorAction::ShowControls => show_controls = true,
                            EditorAction::Closed => {}
                        }
                    }
                }
                if need_save {
                    self.capture_all_clap_states();
                    self.dirty = true;
                    self.notice = "Captured plugin state".into();
                }
                if show_controls {
                    self.drawer_open = true;
                    if matches!(self.editor_mode, PanelMode::Minimized) {
                        self.editor_mode = PanelMode::Docked;
                    }
                    self.drawer_tab = DrawerTab::Instrument;
                }
                // Auto-follow playhead in Timeline and/or Piano Roll during playback (page-turn catch)
                if self.playing {
                    let ph_tick = self.tempo_map.samples_to_tick(self.playhead_samples, self.sample_rate);
                    let ph_beats = ph_tick.as_beats_f64() as f32;
                    if self.timeline_follow_playhead {
                        let vis_tl = self.timeline_visible_beats();
                        if ph_beats < self.scroll_x_beats {
                            self.scroll_x_beats = (ph_beats - 0.5).max(0.0);
                            self.invalidate_timeline();
                        } else if ph_beats > self.scroll_x_beats + vis_tl * 0.94 {
                            self.scroll_x_beats = (ph_beats - vis_tl * 0.1).max(0.0);
                            self.invalidate_timeline();
                        }
                    }
                    if self.piano_follow_playhead
                        && self.drawer_open
                        && self.drawer_tab == DrawerTab::PianoRoll
                        && let (Some(tid), Some(cid)) = (self.selected_track, self.selected_clip)
                        && let Some(track) = self.project.tracks.iter().find(|t| t.id == tid)
                        && let Some(Clip::Midi { start, length, content_offset_ticks, .. }) = track.clips.iter().find(|c| c.id() == cid)
                    {
                        let rel_b = (ph_tick.0 - start.0 + content_offset_ticks.0) as f32 / daw_core::TICKS_PER_QUARTER as f32;
                        let clip_b = (content_offset_ticks.0 + length.0) as f32 / daw_core::TICKS_PER_QUARTER as f32;
                        if rel_b >= 0.0 && rel_b <= clip_b + 0.5 {
                            let insp = if self.inspector_open && matches!(self.inspector_mode, PanelMode::Docked) {
                                self.inspector_w + 14.0
                            } else {
                                0.0
                            };
                            let avail_w = (self.win_size.width - insp - 104.0).max(200.0);
                            let vis_pr = avail_w / self.piano_px_per_beat.max(1.0);
                            if rel_b < self.piano_scroll_x_beats {
                                self.piano_scroll_x_beats = (rel_b - 0.5).max(0.0);
                            } else if rel_b > self.piano_scroll_x_beats + vis_pr * 0.94 {
                                self.piano_scroll_x_beats = (rel_b - vis_pr * 0.1).max(0.0);
                            }
                        }
                    }
                }
                // Always autosave into internal app data dir (with folder/file context) so startup
                // always detects unsaved work — including legacy folder projects — with zero stray files.
                if self.dirty && self.last_autosave.elapsed() >= Duration::from_secs(20) {
                    let dir = project_io::default_autosave_dir();
                    let _ = project_io::autosave_recovery_with_context(
                        &dir,
                        &self.project,
                        self.project_folder.as_deref(),
                        self.project_file.as_deref(),
                    );
                    self.last_autosave = Instant::now();
                }
            }
        }
        iced::Task::none()
    }

    fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([
            event::listen().map(Message::AppEvent),
            iced::window::frames().map(|_| Message::FrameTick),
            iced::window::close_requests().map(|_| Message::WindowCloseRequested),
        ])
    }

    fn timeline_visible_beats(&self) -> f32 {
        let insp = if self.inspector_open && matches!(self.inspector_mode, PanelMode::Docked) {
            self.inspector_w + 14.0
        } else {
            0.0
        };
        let avail = (self.win_size.width - insp - timeline::HEADER_WIDTH - 36.0).max(160.0);
        avail / self.px_per_beat.max(1.0)
    }

    fn current_instrument_choice(&self, track: &Track) -> InstrumentChoice {
        match track.instrument.as_ref().map(|d| &d.kind) {
            Some(DeviceKind::BuiltinSynth(_)) => InstrumentChoice::Synth,
            Some(DeviceKind::DrumSampler { kit_id, .. }) => {
                if kit_id == "electronic" {
                    InstrumentChoice::ElectronicDrums
                } else {
                    InstrumentChoice::AcousticDrums
                }
            }
            Some(DeviceKind::SoundFont { .. }) => InstrumentChoice::SoundFont,
            Some(DeviceKind::Clap { plugin_id, plugin_name, .. }) => InstrumentChoice::Clap(ClapChoice {
                id: plugin_id.clone(),
                name: plugin_name.clone(),
            }),
            _ => InstrumentChoice::AudioOnly,
        }
    }

}

fn main() -> iced::Result {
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
    let open_folder = args
        .iter()
        .position(|a| a == "--open")
        .and_then(|pos| args.get(pos + 1))
        .map(PathBuf::from);
    let _ = TaktApp::new;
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
        move || TaktApp::new_with_open(open_folder.clone()),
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
    .theme(|app: &TaktApp| theme::takt_theme_for(app.app_config.theme_preset))
    .run()
}
