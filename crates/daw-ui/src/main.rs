//! Takt DAW — Phase 2: Full single-window Logic-Pro-inspired composition environment
//! (timeline with cached layers, piano roll + velocity/pitch-bend, MIDI recording, undo/redo,
//! atomic project folder save/load + autosave recovery).

mod audio_files;
mod automation_view;
mod keyboard;
mod kits;
mod piano_roll;
mod project_io;
mod theme;
mod timeline;

use daw_audio::AudioHost;
use daw_core::{
    Asset, AssetId, AssetKind, AssetLocation, AutomationCurve, AutomationLane, AutomationPoint,
    Clip, ClipId, DRUM_BASE_NOTE, Device, DeviceId, DeviceKind, DrumPadParamId, EffectParams,
    IdGen, MidiNote, NoteId, ParamId, Project, SOUNDFONT_PARAMS, SYNTH_PARAMS, SYNTH_WAVEFORMS,
    SoundFontParamId, SynthParamId, SynthParams, TICKS_PER_QUARTER, TempoEvent, TempoMap, Tick,
    Track, TrackId, UndoStack,
};
use daw_engine::{
    ArrangementSnapshot, AudioBuffer, BuiltinEffectDsp, DrumSampler, ExternalAudioProcessor,
    LiveMidiMsg, LiveProcessorPayload, PadBuffer, SubtractiveSynth, TransportCmd,
};
use daw_plugins::{ClapHostedInstance, ClapParamInfo, ScannedPlugin};
use automation_view::{AutomationCanvas, AutomationMsg};
use iced::event::{self, Event};
use iced::keyboard::Event as KbEvent;
use iced::mouse;
use iced::widget::canvas::{self, Cache, Canvas, Frame, Geometry};
use iced::widget::{
    button, column, container, pick_list, row, scrollable, slider, space, text, text_input,
};
use iced::window::Event as WinEvent;
use iced::{Element, Length, Point, Rectangle, Renderer, Size, Subscription, Theme};
use keyboard::{KeyAction, TypingKeyboard};
use piano_roll::{PianoRollCanvas, PianoRollMsg};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use timeline::{TimelineCanvas, TimelineMsg, WaveformPeaks};

const DEFAULT_SR: u32 = 48_000;
const DEFAULT_BUFFER: u32 = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DrawerTab {
    PianoRoll,
    Automation,
    Instrument,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AutoTargetChoice {
    label: String,
    target: ParamId,
    min_bits: u32,
    max_bits: u32,
}

impl std::fmt::Display for AutoTargetChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ClapChoice {
    id: String,
    name: String,
}

impl std::fmt::Display for ClapChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.name)
    }
}

#[derive(Debug, Clone)]
enum Message {
    // Transport
    TogglePlay,
    Stop,
    ToggleRecord,
    ToggleLoop,
    Panic,
    BpmInputChanged(String),
    BpmCommit,
    // Project I/O & Undo
    NewProject,
    OpenProject,
    SaveProject,
    ImportAudio,
    BounceWav,
    Undo,
    Redo,
    // Tracks & channel strip
    AddSynthTrack,
    AddDrumTrack(bool), // true = electronic
    AddSoundFontTrack,
    LoadCustomSoundFont,
    SwitchDrumKit(bool),
    TriggerDrumPad(u8),
    DrumPadParamChanged(u8, u32, f32),
    DrumPadToggleMute(u8),
    SoundFontBankChanged(u16),
    SoundFontProgramChanged(u8),
    SoundFontParamChanged(u32, f32),
    AddBuiltinEffect(EffectParams),
    ToggleEffectBypass(DeviceId),
    RemoveEffect(DeviceId),
    EffectParamChanged(DeviceId, u32, f32),
    SelectTrack(TrackId),
    DeleteTrack(TrackId),
    TrackNameChanged(String),
    TrackNameCommit,
    TrackGainChanged(f32),
    TrackPanChanged(f32),
    ToggleMute(TrackId),
    ToggleSolo(TrackId),
    // Synth params
    SynthParamChanged(u32, f32),
    WaveformSelected(String),
    // Typing keyboard controls
    OctaveDown,
    OctaveUp,
    VelocityDown,
    VelocityUp,
    // CLAP plugins (Phase 4)
    ScanClapPlugins,
    AddClapInstrument(ClapChoice),
    AddClapEffect(ClapChoice),
    ToggleClapEditor(DeviceId),
    ClapParamChanged(DeviceId, u32, f32),
    SaveClapStates,
    // View & drawer
    ZoomIn,
    ZoomOut,
    ToggleDrawer,
    SelectDrawerTab(DrawerTab),
    ToggleSelectedNoteMute,
    DeleteSelectedNote,
    // Automation
    SelectAutoTarget(AutoTargetChoice),
    SelectAutoCurve(String),
    // Canvas messages
    Timeline(TimelineMsg),
    PianoRoll(PianoRollMsg),
    Automation(AutomationMsg),
    // Events & loop tick
    AppEvent(Event),
    FrameTick,
}

struct MeterProgram {
    peak_l: f32,
    peak_r: f32,
}

impl canvas::Program<Message> for MeterProgram {
    type State = ();
    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        frame.fill_rectangle(Point::ORIGIN, bounds.size(), theme::BG_WELL);
        let h = (bounds.height - 6.0) * 0.5;
        for (i, peak) in [self.peak_l, self.peak_r].iter().enumerate() {
            let y = 2.0 + i as f32 * (h + 2.0);
            let frac = peak.clamp(0.0, 1.0);
            let color = if *peak > 0.95 {
                theme::ACCENT_RED
            } else if *peak > 0.72 {
                theme::ACCENT_AMBER
            } else {
                theme::ACCENT_GREEN
            };
            frame.fill_rectangle(
                Point::new(2.0, y),
                Size::new((bounds.width - 4.0) * frac, h),
                color,
            );
        }
        vec![frame.into_geometry()]
    }
}

struct TaktApp {
    project: Project,
    project_folder: Option<PathBuf>,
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
    selected_note: Option<NoteId>,
    selected_drum_pad: u8,
    drawer_open: bool,
    drawer_tab: DrawerTab,
    scroll_x_beats: f32,
    px_per_beat: f32,
    grid_cache: Cache,
    clips_cache: Cache,
    peaks: HashMap<AssetId, WaveformPeaks>,
    audio_assets: HashMap<AssetId, AudioBuffer>,
    soundfonts: HashMap<AssetId, Arc<rustysynth::SoundFont>>,
    scanned_plugins: Vec<ScannedPlugin>,
    clap_instances: HashMap<DeviceId, ClapHostedInstance>,
    clap_params: HashMap<DeviceId, Vec<ClapParamInfo>>,
    device_latencies: HashMap<DeviceId, u32>,
    auto_target_idx: usize,
    auto_curve: AutomationCurve,
    tempo_map: TempoMap,
    bpm_draft: String,
    track_name_draft: String,
    recording_notes: HashMap<u8, (ClipId, Tick, u8)>, // pitch -> (clip, start_tick, vel)
    last_autosave: Instant,
    dirty: bool,
}

impl TaktApp {
    fn new() -> Self {
        Self::new_with_open(None)
    }

    fn new_with_open(open_folder: Option<PathBuf>) -> Self {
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

        let snap = Arc::new(ArrangementSnapshot::compile(
            &project,
            DEFAULT_SR,
            &HashMap::new(),
            &HashMap::new(),
        ));
        let (audio, status_line) = match AudioHost::start(DEFAULT_SR, DEFAULT_BUFFER, snap) {
            Ok(host) => {
                let info = host.info();
                let st = format!(
                    "{} {}Hz/{}f",
                    info.host_name, info.sample_rate, info.requested_buffer
                );
                (Some(host), st)
            }
            Err(e) => (None, format!("Audio offline: {e}")),
        };

        let mut app = Self {
            project,
            project_folder: None,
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
            selected_note: None,
            selected_drum_pad: 0,
            drawer_open: true,
            drawer_tab: DrawerTab::PianoRoll,
            scroll_x_beats: 0.0,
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
            recording_notes: HashMap::new(),
            last_autosave: Instant::now(),
            dirty: false,
        };
        if let Some(dir) = open_folder {
            app.load_folder(&dir);
        }
        app
    }

    fn load_folder(&mut self, dir: &std::path::Path) {
        match project_io::load_project_folder(dir) {
            Ok(loaded) => {
                self.project = loaded.project;
                self.project_folder = Some(loaded.folder);
                self.ids = self.project.next_id_gen();
                self.undo.clear();
                self.selected_track = self.project.tracks.first().map(|t| t.id);
                self.selected_clip = self
                    .project
                    .tracks
                    .first()
                    .and_then(|t| t.clips.first())
                    .map(|c| c.id());
                self.selected_note = None;
                self.sync_drafts();
                self.audio_assets.clear();
                self.peaks.clear();
                self.soundfonts.clear();
                let folder = self.project_folder.clone().unwrap();
                let mut load_warnings = loaded.missing_assets;
                for asset in self.project.assets.clone() {
                    if let Some(path) = project_io::resolve_asset_path(&folder, &asset.location) {
                        match asset.kind {
                            AssetKind::Audio { .. } => {
                                match audio_files::decode_audio_file(&path, DEFAULT_SR) {
                                    Ok(dec) => {
                                        self.peaks.insert(asset.id, dec.peaks);
                                        self.audio_assets.insert(asset.id, dec.buffer);
                                    }
                                    Err(e) => load_warnings.push(e),
                                }
                            }
                            AssetKind::SoundFont => match audio_files::load_soundfont(&path) {
                                Ok(sf) => {
                                    self.soundfonts.insert(asset.id, sf);
                                }
                                Err(e) => load_warnings.push(e),
                            },
                        }
                    }
                }
                self.hydrate_all_devices();
                self.push_snapshot();
                self.invalidate_timeline();
                self.dirty = false;
                self.notice = if load_warnings.is_empty() {
                    format!("Opened {}", dir.display())
                } else {
                    format!("Missing assets: {}", load_warnings.join(", "))
                };
            }
            Err(e) => self.notice = format!("Open error: {e}"),
        }
    }

    fn invalidate_timeline(&mut self) {
        self.grid_cache.clear();
        self.clips_cache.clear();
    }

    fn push_snapshot(&mut self) {
        self.tempo_map = self.project.build_tempo_map();
        let snap = Arc::new(ArrangementSnapshot::compile(
            &self.project,
            DEFAULT_SR,
            &self.audio_assets,
            &self.device_latencies,
        ));
        if let Some(a) = &mut self.audio {
            a.send_snapshot(snap);
        }
        self.clips_cache.clear();
        self.dirty = true;
    }

    fn commit_edit(&mut self, label: &str, before: Project) {
        self.undo.push(label, before, self.project.clone());
        self.push_snapshot();
    }

    fn current_tick(&self) -> Tick {
        self.project
            .build_tempo_map()
            .samples_to_tick(self.playhead_samples, DEFAULT_SR)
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
            let bar_ticks = self.project.time_sig.0 as i64 * TICKS_PER_QUARTER;
            let clip_start = Tick((tick.0 / bar_ticks) * bar_ticks);
            if let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid) {
                t.clips.push(Clip::Midi {
                    id: cid,
                    name: "Recorded".into(),
                    start: clip_start,
                    length: Tick(bar_ticks * 2),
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
        let before = self.project.clone();
        let nid = self.ids.note();
        if let Some(Clip::Midi {
            start: clip_start,
            length: clip_len,
            notes,
            ..
        }) = self.find_clip_mut(tid, cid)
        {
            let rel_start = Tick((start_abs.0 - clip_start.0).max(0));
            let dur = Tick((end_abs.0 - start_abs.0).max(180));
            if rel_start.0 + dur.0 > clip_len.0 {
                *clip_len = Tick(rel_start.0 + dur.0 + TICKS_PER_QUARTER);
            }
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
                                label: format!("CLAP: {}", p.name),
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

    fn hydrate_all_devices(&mut self) {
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
                                DEFAULT_SR as f32,
                                *p,
                            ))),
                        );
                    }
                    DeviceKind::DrumSampler { pads } => {
                        let mut ds = DrumSampler::new(DEFAULT_SR as f32);
                        ds.apply_pad_configs(pads);
                        for pad in pads {
                            if let Some(aid) = pad.asset
                                && let Some(buf) = self.audio_assets.get(&aid)
                            {
                                ds.swap_pad_buffer(
                                    pad.index as usize,
                                    Some(PadBuffer {
                                        left: buf.left.clone(),
                                        right: buf.right.clone(),
                                    }),
                                );
                            }
                        }
                        a.install_processor(inst.id, LiveProcessorPayload::Drums(Box::new(ds)));
                    }
                    DeviceKind::SoundFont { asset, bank, program, .. } => {
                        if let Some(sf) = self.soundfonts.get(asset)
                            && let Ok(synth) = audio_files::build_soundfont_synth(sf, DEFAULT_SR, *bank, *program)
                        {
                            a.install_processor(inst.id, LiveProcessorPayload::SoundFont(synth));
                        }
                    }
                    DeviceKind::Clap { plugin_id, state, param_values, .. } => {
                        if let Some(meta) = self.scanned_plugins.iter().find(|p| p.id == *plugin_id).cloned()
                            && let Ok(mut inst_clap) = ClapHostedInstance::load(
                                &meta.path,
                                &meta.id,
                                &meta.name,
                                meta.is_instrument,
                            )
                        {
                            let _ = inst_clap.load_state(state);
                            let params = inst_clap.params(32);
                            if let Ok(proc) = inst_clap.activate_processor(DEFAULT_SR) {
                                let lat = proc.latency_samples();
                                self.device_latencies.insert(inst.id, lat);
                                let mut p = proc;
                                for &(pid, val) in param_values {
                                    p.set_param(pid, val);
                                }
                                a.install_processor(inst.id, LiveProcessorPayload::External(Box::new(p)));
                                self.clap_params.insert(inst.id, params);
                                self.clap_instances.insert(inst.id, inst_clap);
                            }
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
                                DEFAULT_SR as f32,
                            ))),
                        );
                    }
                    DeviceKind::Clap { plugin_id, state, param_values, .. } => {
                        if let Some(meta) = self.scanned_plugins.iter().find(|p| p.id == *plugin_id).cloned()
                            && let Ok(mut inst_clap) = ClapHostedInstance::load(
                                &meta.path,
                                &meta.id,
                                &meta.name,
                                false,
                            )
                        {
                            let _ = inst_clap.load_state(state);
                            let params = inst_clap.params(32);
                            if let Ok(mut proc) = inst_clap.activate_processor(DEFAULT_SR) {
                                let lat = proc.latency_samples();
                                self.device_latencies.insert(fx.id, lat);
                                for &(pid, val) in param_values {
                                    proc.set_param(pid, val);
                                }
                                a.install_processor(fx.id, LiveProcessorPayload::External(Box::new(proc)));
                                self.clap_params.insert(fx.id, params);
                                self.clap_instances.insert(fx.id, inst_clap);
                            }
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
                        DEFAULT_SR as f32,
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
                self.recording = !self.recording;
                if self.recording && !self.playing {
                    self.playing = true;
                    if let Some(a) = &mut self.audio {
                        a.send_transport(TransportCmd::Play);
                    }
                }
            }
            Message::ToggleLoop => {
                let before = self.project.clone();
                self.project.loop_enabled = !self.project.loop_enabled;
                self.commit_edit("Toggle Loop", before);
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
                self.project = Project::new_starter();
                self.project_folder = None;
                self.ids = self.project.next_id_gen();
                self.undo.clear();
                self.selected_track = self.project.tracks.first().map(|t| t.id);
                self.selected_clip = self
                    .project
                    .tracks
                    .first()
                    .and_then(|t| t.clips.first())
                    .map(|c| c.id());
                self.selected_note = None;
                self.sync_drafts();
                // Pre-install synth processor off the audio thread before pushing snapshot.
                if let Some(t) = self.project.tracks.first()
                    && let Some(inst) = &t.instrument
                    && let DeviceKind::BuiltinSynth(p) = inst.kind
                    && let Some(a) = &mut self.audio
                {
                    a.install_processor(
                        inst.id,
                        LiveProcessorPayload::Synth(Box::new(SubtractiveSynth::new(
                            DEFAULT_SR as f32,
                            p,
                        ))),
                    );
                }
                self.push_snapshot();
                self.invalidate_timeline();
                self.dirty = false;
                self.notice = "New project created".into();
            }
            Message::SaveProject => {
                let target = if let Some(dir) = self.project_folder.clone() {
                    Some(dir)
                } else {
                    rfd::FileDialog::new()
                        .set_title("Choose Project Folder to Save")
                        .pick_folder()
                };
                if let Some(dir) = target {
                    self.capture_all_clap_states();
                    match project_io::save_project_folder(&dir, &self.project) {
                        Ok(()) => {
                            self.project_folder = Some(dir.clone());
                            self.dirty = false;
                            self.notice = format!("Saved to {}", dir.display());
                        }
                        Err(e) => self.notice = format!("Save error: {e}"),
                    }
                }
            }
            Message::OpenProject => {
                if let Some(dir) = rfd::FileDialog::new()
                    .set_title("Open Takt Project Folder")
                    .pick_folder()
                {
                    self.load_folder(&dir);
                }
            }
            Message::ImportAudio => {
                if let Some(src) = rfd::FileDialog::new()
                    .set_title("Import WAV or FLAC Audio")
                    .add_filter("Audio", &["wav", "flac", "WAV", "FLAC"])
                    .pick_file()
                {
                    match audio_files::decode_audio_file(&src, DEFAULT_SR) {
                        Ok(decoded) => {
                            let before = self.project.clone();
                            let aid = self.ids.asset();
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
                                    sample_rate: DEFAULT_SR,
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
                                DEFAULT_SR
                            );
                        }
                        Err(e) => self.notice = format!("Import failed: {e}"),
                    }
                }
            }
            Message::BounceWav => {
                if let Some(out) = rfd::FileDialog::new()
                    .set_title("Bounce Project to WAV")
                    .set_file_name("bounce.wav")
                    .add_filter("WAV Audio", &["wav"])
                    .save_file()
                {
                    match audio_files::bounce_project_to_wav(
                        &self.project,
                        &self.audio_assets,
                        &self.soundfonts,
                        &self.device_latencies,
                        &out,
                        DEFAULT_SR,
                        1.0,
                    ) {
                        Ok(rep) => {
                            self.notice = format!(
                                "Bounced {:.2}s to {} (peak {:.2}, rms {:.3})",
                                rep.frames as f64 / rep.sample_rate as f64,
                                out.display(),
                                rep.peak,
                                rep.rms
                            );
                        }
                        Err(e) => self.notice = format!("Bounce failed: {e}"),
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
                if let Some(lbl) = self.undo.undo(&mut self.project) {
                    self.sync_drafts();
                    self.push_snapshot();
                    self.invalidate_timeline();
                    self.notice = format!("Undo: {lbl}");
                }
            }
            Message::Redo => {
                if let Some(lbl) = self.undo.redo(&mut self.project) {
                    self.sync_drafts();
                    self.push_snapshot();
                    self.invalidate_timeline();
                    self.notice = format!("Redo: {lbl}");
                }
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
                            DEFAULT_SR as f32,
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
                    DEFAULT_SR,
                    electronic,
                );
                let tid = self.ids.track();
                let dev_id = self.ids.device();
                let idx = self.project.tracks.len();
                let mut ds = DrumSampler::new(DEFAULT_SR as f32);
                ds.apply_pad_configs(&pads);
                for pad in &pads {
                    if let Some(aid) = pad.asset
                        && let Some(buf) = self.audio_assets.get(&aid)
                    {
                        ds.swap_pad_buffer(
                            pad.index as usize,
                            Some(PadBuffer {
                                left: buf.left.clone(),
                                right: buf.right.clone(),
                            }),
                        );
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
                        kind: DeviceKind::DrumSampler { pads },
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
                            if let Ok(synth) = audio_files::build_soundfont_synth(&sf, DEFAULT_SR, 0, 0)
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
                            if let Ok(synth) = audio_files::build_soundfont_synth(&sf, DEFAULT_SR, 0, 0)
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
            Message::SwitchDrumKit(electronic) => {
                if let Some(tid) = self.selected_track {
                    let before = self.project.clone();
                    let (pads, _) = kits::load_drum_kit(
                        &mut self.project,
                        &mut self.ids,
                        &mut self.audio_assets,
                        &mut self.peaks,
                        DEFAULT_SR,
                        electronic,
                    );
                    if let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid)
                        && let Some(inst) = &mut t.instrument
                        && matches!(inst.kind, DeviceKind::DrumSampler { .. })
                    {
                        if let Some(a) = &mut self.audio {
                            for pad in &pads {
                                let buffer = pad.asset.and_then(|aid| self.audio_assets.get(&aid)).map(|b| PadBuffer {
                                    left: b.left.clone(),
                                    right: b.right.clone(),
                                });
                                a.install_processor(
                                    inst.id,
                                    LiveProcessorPayload::DrumPad {
                                        pad_index: pad.index as usize,
                                        buffer,
                                    },
                                );
                            }
                        }
                        inst.kind = DeviceKind::DrumSampler { pads };
                    }
                    self.commit_edit("Switch Drum Kit", before);
                }
            }
            Message::TriggerDrumPad(idx) => {
                self.selected_drum_pad = idx.min(15);
                if let Some(tid) = self.selected_track
                    && let Some(a) = &mut self.audio
                {
                    a.send_live_midi(
                        tid,
                        LiveMidiMsg::NoteOn {
                            pitch: DRUM_BASE_NOTE + idx.min(15),
                            velocity: self.kb.velocity,
                        },
                    );
                }
            }
            Message::DrumPadParamChanged(pad_idx, param_id, val) => {
                if let Some(tid) = self.selected_track
                    && let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid)
                    && let Some(inst) = &mut t.instrument
                    && let DeviceKind::DrumSampler { ref mut pads } = inst.kind
                    && let Some(p) = pads.iter_mut().find(|p| p.index == pad_idx)
                {
                    match param_id {
                        x if x == DrumPadParamId::GainDb as u32 => p.gain_db = val,
                        x if x == DrumPadParamId::Pan as u32 => p.pan = val,
                        x if x == DrumPadParamId::TuneSemitones as u32 => p.tune_semitones = val,
                        _ => {}
                    }
                    if let Some(a) = &mut self.audio {
                        a.send_param(ParamId::DrumPad { device: inst.id, pad: pad_idx, param: param_id }, val);
                    }
                    self.dirty = true;
                }
            }
            Message::DrumPadToggleMute(pad_idx) => {
                let before = self.project.clone();
                if let Some(tid) = self.selected_track
                    && let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid)
                    && let Some(inst) = &mut t.instrument
                    && let DeviceKind::DrumSampler { ref mut pads } = inst.kind
                    && let Some(p) = pads.iter_mut().find(|p| p.index == pad_idx)
                {
                    p.muted = !p.muted;
                }
                self.commit_edit("Toggle Drum Pad Mute", before);
            }
            Message::SoundFontBankChanged(bank) => {
                let before = self.project.clone();
                if let Some(tid) = self.selected_track
                    && let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid)
                    && let Some(inst) = &mut t.instrument
                    && let DeviceKind::SoundFont { bank: ref mut b, .. } = inst.kind
                {
                    *b = bank;
                }
                self.commit_edit("Change SF2 Bank", before);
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
                                DEFAULT_SR as f32,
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
                self.selected_note = None;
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
            }
            Message::ToggleSolo(tid) => {
                let before = self.project.clone();
                if let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid) {
                    t.solo = !t.solo;
                }
                self.commit_edit("Toggle Solo", before);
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
                    let (plugins, failures) = daw_plugins::scan_all_out_of_process(&bin);
                    self.notice = if failures.is_empty() {
                        format!("Scanned {} CLAP plugin(s)", plugins.len())
                    } else {
                        format!("Found {} CLAP ({} skipped)", plugins.len(), failures.len())
                    };
                    self.scanned_plugins = plugins;
                } else {
                    self.notice = "daw-scan binary not found next to takt executable.".into();
                }
            }
            Message::AddClapInstrument(choice) => {
                let Some(meta) = self.scanned_plugins.iter().find(|p| p.id == choice.id).cloned() else {
                    return iced::Task::none();
                };
                match ClapHostedInstance::load(&meta.path, &meta.id, &meta.name, true) {
                    Ok(mut inst_clap) => {
                        let params = inst_clap.params(32);
                        match inst_clap.activate_processor(DEFAULT_SR) {
                            Ok(proc) => {
                                let before = self.project.clone();
                                let tid = self.ids.track();
                                let dev_id = self.ids.device();
                                let lat = proc.latency_samples();
                                self.device_latencies.insert(dev_id, lat);
                                if let Some(a) = &mut self.audio {
                                    a.install_processor(
                                        dev_id,
                                        LiveProcessorPayload::External(Box::new(proc)),
                                    );
                                }
                                let pvals: Vec<(u32, f64)> = params.iter().map(|p| (p.id, p.current)).collect();
                                self.clap_params.insert(dev_id, params);
                                self.clap_instances.insert(dev_id, inst_clap);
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
                                self.commit_edit("Add CLAP Instrument", before);
                                self.invalidate_timeline();
                            }
                            Err(e) => self.notice = e,
                        }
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
                match ClapHostedInstance::load(&meta.path, &meta.id, &meta.name, false) {
                    Ok(mut inst_clap) => {
                        let params = inst_clap.params(32);
                        match inst_clap.activate_processor(DEFAULT_SR) {
                            Ok(proc) => {
                                let before = self.project.clone();
                                let dev_id = self.ids.device();
                                let lat = proc.latency_samples();
                                self.device_latencies.insert(dev_id, lat);
                                if let Some(a) = &mut self.audio {
                                    a.install_processor(
                                        dev_id,
                                        LiveProcessorPayload::External(Box::new(proc)),
                                    );
                                }
                                let pvals: Vec<(u32, f64)> = params.iter().map(|p| (p.id, p.current)).collect();
                                self.clap_params.insert(dev_id, params);
                                self.clap_instances.insert(dev_id, inst_clap);
                                if let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid) {
                                    t.strip.effects.push(Device {
                                        id: dev_id,
                                        bypassed: false,
                                        kind: DeviceKind::Clap {
                                            plugin_id: meta.id,
                                            plugin_name: meta.name,
                                            state: Vec::new(),
                                            param_values: pvals,
                                        },
                                    });
                                }
                                self.drawer_open = true;
                                self.drawer_tab = DrawerTab::Instrument;
                                self.commit_edit("Add CLAP Effect", before);
                            }
                            Err(e) => self.notice = e,
                        }
                    }
                    Err(e) => self.notice = e,
                }
            }
            Message::ToggleClapEditor(dev_id) => {
                if let Some(inst) = self.clap_instances.get_mut(&dev_id) {
                    if inst.is_editor_open() {
                        inst.close_editor();
                    } else if let Err(e) = inst.open_editor() {
                        self.notice = format!("Editor error: {e}");
                    }
                } else {
                    self.notice = "CLAP plugin not loaded (missing or run Scan CLAP first)".into();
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
                self.notice = "Captured CLAP plugin states".into();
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
                self.px_per_beat = (self.px_per_beat / 1.25).max(16.0);
                self.invalidate_timeline();
            }
            Message::ToggleDrawer => self.drawer_open = !self.drawer_open,
            Message::SelectDrawerTab(tab) => {
                self.drawer_open = true;
                self.drawer_tab = tab;
            }
            Message::ToggleSelectedNoteMute => {
                if let (Some(tid), Some(cid), Some(nid)) =
                    (self.selected_track, self.selected_clip, self.selected_note)
                {
                    let before = self.project.clone();
                    if let Some(Clip::Midi { notes, .. }) = self.find_clip_mut(tid, cid)
                        && let Some(n) = notes.iter_mut().find(|n| n.id == nid)
                    {
                        n.muted = !n.muted;
                    }
                    self.commit_edit("Toggle Note Mute", before);
                }
            }
            Message::DeleteSelectedNote => {
                if let (Some(tid), Some(cid), Some(nid)) =
                    (self.selected_track, self.selected_clip, self.selected_note)
                {
                    let before = self.project.clone();
                    if let Some(Clip::Midi { notes, .. }) = self.find_clip_mut(tid, cid) {
                        notes.retain(|n| n.id != nid);
                    }
                    self.selected_note = None;
                    self.commit_edit("Delete Note", before);
                }
            }
            Message::Timeline(tmsg) => match tmsg {
                TimelineMsg::Seek(tick) => {
                    let s = self
                        .project
                        .build_tempo_map()
                        .tick_to_samples(tick, DEFAULT_SR);
                    self.playhead_samples = s;
                    if let Some(a) = &mut self.audio {
                        a.send_transport(TransportCmd::Seek(s));
                    }
                }
                TimelineMsg::SelectTrack(tid) => return self.update(Message::SelectTrack(tid)),
                TimelineMsg::SelectClip(tid, cid) => {
                    self.selected_track = Some(tid);
                    self.selected_clip = Some(cid);
                    self.selected_note = None;
                    self.drawer_open = true;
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
                            notes: Vec::new(),
                            pitch_bend: Vec::new(),
                        });
                    }
                    self.selected_track = Some(track);
                    self.selected_clip = Some(cid);
                    self.drawer_open = true;
                    self.drawer_tab = DrawerTab::PianoRoll;
                    self.commit_edit("Create MIDI Clip", before);
                }
                TimelineMsg::ScrollX(x) => {
                    self.scroll_x_beats = x;
                    self.invalidate_timeline();
                }
            },
            Message::PianoRoll(pmsg) => match pmsg {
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
                    self.selected_note = Some(nid);
                    self.commit_edit("Add Note", before);
                }
                PianoRollMsg::DeleteNote { track, clip, note } => {
                    let before = self.project.clone();
                    if let Some(Clip::Midi { notes, .. }) = self.find_clip_mut(track, clip) {
                        notes.retain(|n| n.id != note);
                    }
                    if self.selected_note == Some(note) {
                        self.selected_note = None;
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
                PianoRollMsg::SelectNote(n) => self.selected_note = n,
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
                PianoRollMsg::EndEdit => self.undo.commit_group(&self.project),
            },
            Message::AppEvent(ev) => match ev {
                Event::Keyboard(KbEvent::KeyPressed { physical_key, repeat, .. }) => {
                    if let KeyAction::NoteOn { pitch, velocity } =
                        self.kb.handle_press(physical_key, repeat)
                    {
                        if let Some(tid) = self.selected_track
                            && let Some(a) = &mut self.audio
                        {
                            a.send_live_midi(tid, LiveMidiMsg::NoteOn { pitch, velocity });
                        }
                        if self.recording && self.playing {
                            self.record_note_on(pitch, velocity);
                        }
                    }
                }
                Event::Keyboard(KbEvent::KeyReleased { physical_key, .. }) => {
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
                        "{} {}Hz/{}f {} p{}",
                        info.host_name,
                        info.sample_rate,
                        info.requested_buffer,
                        info.rt_policy,
                        info.rt_priority
                    );
                }
                // Pump main-thread callbacks, timers, throttled POSIX FDs, and X11 editor windows.
                for host in self.clap_instances.values_mut() {
                    host.poll_editor();
                }
                // Periodic autosave to separate recovery file every 20 seconds when dirty.
                if self.dirty && self.last_autosave.elapsed() >= Duration::from_secs(20) {
                    let dir = self
                        .project_folder
                        .clone()
                        .unwrap_or_else(project_io::default_autosave_dir);
                    let _ = project_io::autosave_recovery(&dir, &self.project);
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
        ])
    }

    fn view(&self) -> Element<'_, Message> {
        let playhead_tick = self.tempo_map.samples_to_tick(self.playhead_samples, DEFAULT_SR);
        let bbt = playhead_tick.format_bbt(self.project.time_sig);

        let topbar = container(
            row![
                text("TAKT").size(16).color(theme::ACCENT_BLUE),
                button(text(if self.playing { "Pause" } else { "Play" }).size(12))
                    .style(if self.playing { theme::btn_green } else { theme::btn_neutral })
                    .padding([5, 9])
                    .on_press(Message::TogglePlay),
                button(text("Stop").size(12)).style(theme::btn_neutral).padding([5, 8]).on_press(Message::Stop),
                button(text(if self.recording { "REC" } else { "Rec" }).size(12))
                    .style(if self.recording { theme::btn_red } else { theme::btn_neutral })
                    .padding([5, 8])
                    .on_press(Message::ToggleRecord),
                button(text("Loop").size(12))
                    .style(if self.project.loop_enabled { theme::btn_amber } else { theme::btn_neutral })
                    .padding([5, 8])
                    .on_press(Message::ToggleLoop),
                container(text(bbt).size(15).color(theme::ACCENT_GREEN))
                    .padding([3, 8])
                    .style(theme::well_style),
                text_input("BPM", &self.bpm_draft)
                    .on_input(Message::BpmInputChanged)
                    .on_submit(Message::BpmCommit)
                    .width(Length::Fixed(48.0)),
                text(format!("{}/{}", self.project.time_sig.0, self.project.time_sig.1)).size(11).color(theme::TEXT_MUTED),
                button(text("Undo").size(12)).style(theme::btn_neutral).padding([5, 7]).on_press(Message::Undo),
                button(text("Redo").size(12)).style(theme::btn_neutral).padding([5, 7]).on_press(Message::Redo),
                button(text("New").size(12)).style(theme::btn_neutral).padding([5, 7]).on_press(Message::NewProject),
                button(text("Open").size(12)).style(theme::btn_neutral).padding([5, 7]).on_press(Message::OpenProject),
                button(text("Save").size(12)).style(theme::btn_neutral).padding([5, 7]).on_press(Message::SaveProject),
                button(text("Import").size(12)).style(theme::btn_neutral).padding([5, 7]).on_press(Message::ImportAudio),
                button(text("Bounce").size(12)).style(theme::btn_neutral).padding([5, 7]).on_press(Message::BounceWav),
                button(text("CLAP").size(12)).style(theme::btn_neutral).padding([5, 7]).on_press(Message::ScanClapPlugins),
                button(text("Panic").size(12)).style(theme::btn_neutral).padding([5, 7]).on_press(Message::Panic),
                space::horizontal(),
                text(format!("O{}", self.kb.octave)).size(11).color(theme::TEXT_MUTED),
                button(text("-").size(11)).style(theme::btn_neutral).padding([3, 6]).on_press(Message::OctaveDown),
                button(text("+").size(11)).style(theme::btn_neutral).padding([3, 6]).on_press(Message::OctaveUp),
                text(format!("V{}", self.kb.velocity)).size(11).color(theme::TEXT_MUTED),
                button(text("-").size(11)).style(theme::btn_neutral).padding([3, 6]).on_press(Message::VelocityDown),
                button(text("+").size(11)).style(theme::btn_neutral).padding([3, 6]).on_press(Message::VelocityUp),
                container(
                    text(format!("{:.1}% | XR {}", self.cpu_load * 100.0, self.xruns))
                        .size(11)
                        .color(if self.xruns > 0 { theme::ACCENT_RED } else { theme::TEXT_MUTED }),
                )
                .padding([3, 6])
                .style(theme::well_style),
            ]
            .spacing(5)
            .align_y(iced::Alignment::Center),
        )
        .padding([6, 10])
        .width(Length::Fill)
        .style(theme::topbar_style);

        // Left Inspector Channel Strip
        let sel_track = self
            .selected_track
            .and_then(|id| self.project.tracks.iter().find(|t| t.id == id))
            .or_else(|| self.project.tracks.first());

        let mut track_list = column![].spacing(4);
        for t in &self.project.tracks {
            let active = self.selected_track == Some(t.id);
            let col = theme::track_color(t.color_index);
            track_list = track_list.push(
                button(text(&t.name).size(12))
                    .style(theme::btn_track(active, col))
                    .padding([5, 8])
                    .on_press(Message::SelectTrack(t.id))
                    .width(Length::Fill),
            );
        }

        let mut inspector_col = column![
            text("TRACKS").size(11).color(theme::TEXT_MUTED),
            row![
                button(text("+Syn").size(11)).style(theme::btn_neutral).padding([4, 8]).on_press(Message::AddSynthTrack),
                button(text("+Drm").size(11)).style(theme::btn_neutral).padding([4, 8]).on_press(Message::AddDrumTrack(false)),
                button(text("+SF2").size(11)).style(theme::btn_neutral).padding([4, 8]).on_press(Message::AddSoundFontTrack),
            ]
            .spacing(4),
            scrollable(track_list).height(Length::Fixed(128.0)),
            text("CHANNEL STRIP").size(11).color(theme::TEXT_MUTED),
        ]
        .spacing(5);

        if let Some(t) = sel_track {
            let tid = t.id;
            inspector_col = inspector_col
                .push(
                    text_input("Track name", &self.track_name_draft)
                        .on_input(Message::TrackNameChanged)
                        .on_submit(Message::TrackNameCommit),
                )
                .push(
                    row![
                        button(text("M").size(12))
                            .style(if t.strip.muted { theme::btn_amber } else { theme::btn_neutral })
                            .padding([4, 10])
                            .on_press(Message::ToggleMute(tid)),
                        button(text("S").size(12))
                            .style(if t.solo { theme::btn_green } else { theme::btn_neutral })
                            .padding([4, 10])
                            .on_press(Message::ToggleSolo(tid)),
                        button(text("Del").size(12))
                            .style(theme::btn_neutral)
                            .padding([4, 10])
                            .on_press(Message::DeleteTrack(tid)),
                    ]
                    .spacing(4),
                )
                .push(text(format!("Gain: {:.1} dB", t.strip.gain_db)).size(12))
                .push(slider(-48.0..=6.0, t.strip.gain_db, Message::TrackGainChanged).step(0.5_f32))
                .push(text(format!("Pan: {:+.2}", t.strip.pan)).size(12))
                .push(slider(-1.0..=1.0, t.strip.pan, Message::TrackPanChanged).step(0.01_f32));
        }
        inspector_col = inspector_col
            .push(space::vertical())
            .push(text("MASTER").size(11).color(theme::TEXT_MUTED))
            .push(
                Canvas::new(MeterProgram {
                    peak_l: self.peak_l,
                    peak_r: self.peak_r,
                })
                .width(Length::Fill)
                .height(Length::Fixed(28.0)),
            )
            .push(text(&self.status_line).size(10).color(theme::TEXT_MUTED));

        let inspector = container(inspector_col)
            .padding(10)
            .width(Length::Fixed(215.0))
            .height(Length::Fill)
            .style(theme::panel_style);

        // Center Timeline Canvas
        let timeline_canvas = Canvas::new(TimelineCanvas {
            project: &self.project,
            tempo_map: &self.tempo_map,
            sample_rate: DEFAULT_SR,
            playhead_tick,
            selected_track: self.selected_track,
            selected_clip: self.selected_clip,
            scroll_x_beats: self.scroll_x_beats,
            px_per_beat: self.px_per_beat,
            grid_cache: &self.grid_cache,
            clips_cache: &self.clips_cache,
            peaks: &self.peaks,
        })
        .width(Length::Fill)
        .height(Length::Fill);

        let timeline_box = container(
            column![
                row![
                    text("TIMELINE").size(11).color(theme::TEXT_MUTED),
                    text("click lane = new clip | drag clip = move | click ruler = seek")
                        .size(10)
                        .color(theme::TEXT_MUTED),
                    space::horizontal(),
                    button(text("Z-").size(11)).style(theme::btn_neutral).padding([3, 7]).on_press(Message::ZoomOut),
                    button(text("Z+").size(11)).style(theme::btn_neutral).padding([3, 7]).on_press(Message::ZoomIn),
                    button(text(if self.drawer_open { "Hide Drawer" } else { "Show Drawer" }).size(11))
                        .style(theme::btn_neutral)
                        .padding([3, 9])
                        .on_press(Message::ToggleDrawer),
                ]
                .spacing(6)
                .align_y(iced::Alignment::Center),
                Element::from(timeline_canvas).map(Message::Timeline),
            ]
            .spacing(4),
        )
        .padding(8)
        .width(Length::Fill)
        .height(Length::FillPortion(3))
        .style(theme::panel_style);

        // Collapsible Bottom Drawer
        let mut center_col = column![timeline_box].spacing(8).height(Length::Fill);
        if self.drawer_open {
            let mut tab_bar = row![
                button(text("Piano Roll").size(12))
                    .style(if self.drawer_tab == DrawerTab::PianoRoll { theme::btn_blue } else { theme::btn_neutral })
                    .padding([4, 10])
                    .on_press(Message::SelectDrawerTab(DrawerTab::PianoRoll)),
                button(text("Automation").size(12))
                    .style(if self.drawer_tab == DrawerTab::Automation { theme::btn_blue } else { theme::btn_neutral })
                    .padding([4, 10])
                    .on_press(Message::SelectDrawerTab(DrawerTab::Automation)),
                button(text("Instrument & FX").size(12))
                    .style(if self.drawer_tab == DrawerTab::Instrument { theme::btn_blue } else { theme::btn_neutral })
                    .padding([4, 10])
                    .on_press(Message::SelectDrawerTab(DrawerTab::Instrument)),
                space::horizontal(),
            ]
            .spacing(6)
            .align_y(iced::Alignment::Center);
            if self.drawer_tab == DrawerTab::PianoRoll {
                tab_bar = tab_bar
                    .push(button(text("Mute Note").size(11)).style(theme::btn_neutral).padding([4, 8]).on_press(Message::ToggleSelectedNoteMute))
                    .push(button(text("Del Note").size(11)).style(theme::btn_neutral).padding([4, 8]).on_press(Message::DeleteSelectedNote));
            }
            tab_bar = tab_bar.push(text(&self.notice).size(11).color(theme::ACCENT_AMBER));

            let drawer_body: Element<'_, Message> = match self.drawer_tab {
                DrawerTab::PianoRoll => {
                    if let Some(tid) = self.selected_track
                        && let Some(cid) = self.selected_clip
                        && let Some(clip) = self
                            .project
                            .tracks
                            .iter()
                            .find(|t| t.id == tid)
                            .and_then(|t| t.clips.iter().find(|c| c.id() == cid))
                        && matches!(clip, Clip::Midi { .. })
                    {
                        Element::from(
                            Canvas::new(PianoRollCanvas {
                                track_id: tid,
                                clip,
                                selected_note: self.selected_note,
                                px_per_beat: 78.0,
                            })
                            .width(Length::Fill)
                            .height(Length::Fill),
                        )
                        .map(Message::PianoRoll)
                    } else {
                        container(text("Select or create a MIDI clip on the timeline.").color(theme::TEXT_MUTED))
                            .padding(16)
                            .into()
                    }
                }
                DrawerTab::Automation => {
                    let choices = self.automation_choices();
                    if let (Some(tid), false) = (self.selected_track, choices.is_empty()) {
                        let sel_idx = self.auto_target_idx.min(choices.len() - 1);
                        let sel = choices[sel_idx].clone();
                        let lane = self
                            .project
                            .tracks
                            .iter()
                            .find(|t| t.id == tid)
                            .and_then(|t| t.automation.iter().find(|l| l.target == sel.target));
                        let curve_opts = vec![
                            "Linear".to_string(),
                            "Step".to_string(),
                            "EaseIn".to_string(),
                            "EaseOut".to_string(),
                        ];
                        let cur_curve = format!("{:?}", self.auto_curve);
                        let controls = row![
                            text("Target").size(12).color(theme::TEXT_MUTED),
                            pick_list(choices, Some(sel.clone()), Message::SelectAutoTarget),
                            text("Curve").size(12).color(theme::TEXT_MUTED),
                            pick_list(curve_opts, Some(cur_curve), Message::SelectAutoCurve),
                        ]
                        .spacing(8)
                        .align_y(iced::Alignment::Center);
                        let canvas = Element::from(
                            Canvas::new(AutomationCanvas {
                                track_id: tid,
                                target: sel.target,
                                lane,
                                min_val: f32::from_bits(sel.min_bits),
                                max_val: f32::from_bits(sel.max_bits),
                                total_beats: 16.0,
                                px_per_beat: 64.0,
                                default_curve: self.auto_curve,
                            })
                            .width(Length::Fill)
                            .height(Length::Fill),
                        )
                        .map(Message::Automation);
                        column![controls, canvas].spacing(6).height(Length::Fill).into()
                    } else {
                        container(text("Select a track to edit automation.").color(theme::TEXT_MUTED))
                            .padding(16)
                            .into()
                    }
                }
                DrawerTab::Instrument => {
                    let mut left_col = column![].spacing(6).width(Length::FillPortion(3));
                    if let Some(t) = sel_track
                        && let Some(inst) = &t.instrument
                    {
                        match &inst.kind {
                            DeviceKind::BuiltinSynth(p) => {
                                let wf_label = SYNTH_WAVEFORMS[p.waveform as usize % SYNTH_WAVEFORMS.len()].to_string();
                                let opts: Vec<String> = SYNTH_WAVEFORMS.iter().map(|s| s.to_string()).collect();
                                left_col = left_col.push(text("SUBTRACTIVE SYNTH").size(12).color(theme::ACCENT_BLUE));
                                left_col = left_col.push(
                                    row![
                                        text("Waveform").width(Length::Fixed(90.0)).size(12),
                                        pick_list(opts, Some(wf_label), Message::WaveformSelected),
                                    ]
                                    .spacing(8),
                                );
                                for desc in SYNTH_PARAMS.iter().skip(1) {
                                    let val = p.get(desc.id).unwrap_or(desc.default);
                                    let id = desc.id;
                                    left_col = left_col.push(
                                        row![
                                            text(desc.name).width(Length::Fixed(90.0)).size(12),
                                            slider(desc.min..=desc.max, val, move |v| Message::SynthParamChanged(id, v))
                                                .width(Length::Fill),
                                            text(format!("{val:.1} {}", desc.unit))
                                                .width(Length::Fixed(72.0))
                                                .size(11)
                                                .color(theme::TEXT_MUTED),
                                        ]
                                        .spacing(8)
                                        .align_y(iced::Alignment::Center),
                                    );
                                }
                            }
                            DeviceKind::DrumSampler { pads } => {
                                left_col = left_col.push(
                                    row![
                                        text("16-PAD DRUM SAMPLER").size(12).color(theme::ACCENT_AMBER),
                                        space::horizontal(),
                                        button(text("Acoustic Kit").size(11)).style(theme::btn_neutral).padding([4, 8]).on_press(Message::SwitchDrumKit(false)),
                                        button(text("Electronic Kit").size(11)).style(theme::btn_neutral).padding([4, 8]).on_press(Message::SwitchDrumKit(true)),
                                    ]
                                    .spacing(6)
                                    .align_y(iced::Alignment::Center),
                                );
                                for r in 0..4u8 {
                                    let mut prow = row![].spacing(4);
                                    for c in 0..4u8 {
                                        let pi = r * 4 + c;
                                        let label = pads
                                            .iter()
                                            .find(|p| p.index == pi)
                                            .map(|p| format!("{}: {}", pi + 1, p.name))
                                            .unwrap_or_else(|| format!("Pad {}", pi + 1));
                                        let sel = self.selected_drum_pad == pi;
                                        prow = prow.push(
                                            button(text(label).size(11))
                                                .style(if sel { theme::btn_amber } else { theme::btn_neutral })
                                                .padding([5, 6])
                                                .on_press(Message::TriggerDrumPad(pi))
                                                .width(Length::Fill),
                                        );
                                    }
                                    left_col = left_col.push(prow);
                                }
                                if let Some(pad) = pads.iter().find(|p| p.index == self.selected_drum_pad) {
                                    let pi = pad.index;
                                    left_col = left_col.push(
                                        row![
                                            text(format!("Pad {} ({}) choke={:?}", pi + 1, pad.name, pad.choke_group)).size(11).color(theme::TEXT_MUTED),
                                            space::horizontal(),
                                            button(text(if pad.muted { "Unmute" } else { "Mute" }).size(11))
                                                .style(if pad.muted { theme::btn_amber } else { theme::btn_neutral })
                                                .padding([3, 8])
                                                .on_press(Message::DrumPadToggleMute(pi)),
                                        ]
                                        .spacing(6)
                                        .align_y(iced::Alignment::Center),
                                    );
                                    left_col = left_col.push(
                                        row![
                                            text(format!("Gain {:.1}dB", pad.gain_db)).width(Length::Fixed(72.0)).size(10).color(theme::TEXT_MUTED),
                                            slider(-48.0..=12.0, pad.gain_db, move |v| Message::DrumPadParamChanged(pi, DrumPadParamId::GainDb as u32, v)),
                                            text(format!("Pan {:+.2}", pad.pan)).width(Length::Fixed(60.0)).size(10).color(theme::TEXT_MUTED),
                                            slider(-1.0..=1.0, pad.pan, move |v| Message::DrumPadParamChanged(pi, DrumPadParamId::Pan as u32, v)),
                                            text(format!("Tune {:+.0}st", pad.tune_semitones)).width(Length::Fixed(64.0)).size(10).color(theme::TEXT_MUTED),
                                            slider(-24.0..=24.0, pad.tune_semitones, move |v| Message::DrumPadParamChanged(pi, DrumPadParamId::TuneSemitones as u32, v)),
                                        ]
                                        .spacing(6)
                                        .align_y(iced::Alignment::Center),
                                    );
                                }
                            }
                            DeviceKind::SoundFont {
                                bank,
                                program,
                                volume,
                                pan,
                                expression,
                                reverb_send,
                                chorus_send,
                                gain_db,
                                ..
                            } => {
                                left_col = left_col.push(
                                    row![
                                        text("SOUNDFONT PLAYER (SF2)").size(12).color(theme::ACCENT_GREEN),
                                        space::horizontal(),
                                        button(text("Load .sf2").size(11)).style(theme::btn_neutral).padding([4, 8]).on_press(Message::LoadCustomSoundFont),
                                    ]
                                    .align_y(iced::Alignment::Center),
                                );
                                left_col = left_col.push(
                                    row![
                                        text(format!("Bank {bank}")).size(12),
                                        button(text("-").size(11)).style(theme::btn_neutral).padding([3, 7]).on_press(Message::SoundFontBankChanged(bank.saturating_sub(1))),
                                        button(text("+").size(11)).style(theme::btn_neutral).padding([3, 7]).on_press(Message::SoundFontBankChanged(bank.saturating_add(1))),
                                        text(format!("Program {program}")).size(12),
                                        button(text("-").size(11)).style(theme::btn_neutral).padding([3, 7]).on_press(Message::SoundFontProgramChanged(program.saturating_sub(1))),
                                        button(text("+").size(11)).style(theme::btn_neutral).padding([3, 7]).on_press(Message::SoundFontProgramChanged(program.saturating_add(1).min(127))),
                                    ]
                                    .spacing(6)
                                    .align_y(iced::Alignment::Center),
                                );
                                let vals = [
                                    (SoundFontParamId::Volume as u32, *volume as f32),
                                    (SoundFontParamId::Pan as u32, *pan as f32),
                                    (SoundFontParamId::Expression as u32, *expression as f32),
                                    (SoundFontParamId::ReverbSend as u32, *reverb_send as f32),
                                    (SoundFontParamId::ChorusSend as u32, *chorus_send as f32),
                                    (SoundFontParamId::GainDb as u32, *gain_db),
                                ];
                                for (desc, (_, val)) in SOUNDFONT_PARAMS.iter().zip(vals.iter()) {
                                    let id = desc.id;
                                    left_col = left_col.push(
                                        row![
                                            text(desc.name).width(Length::Fixed(105.0)).size(11),
                                            slider(desc.min..=desc.max, *val, move |v| Message::SoundFontParamChanged(id, v)),
                                            text(format!("{val:.1}")).width(Length::Fixed(46.0)).size(11).color(theme::TEXT_MUTED),
                                        ]
                                        .spacing(6)
                                        .align_y(iced::Alignment::Center),
                                    );
                                }
                            }
                            DeviceKind::Clap { plugin_name, .. } => {
                                let dev_id = inst.id;
                                let ed_open = self.clap_instances.get(&dev_id).is_some_and(|c| c.is_editor_open());
                                let loaded = self.clap_instances.contains_key(&dev_id);
                                left_col = left_col.push(
                                    row![
                                        text(format!("CLAP: {plugin_name}")).size(12).color(if loaded {
                                            theme::ACCENT_BLUE
                                        } else {
                                            theme::ACCENT_RED
                                        }),
                                        space::horizontal(),
                                        button(text(if ed_open { "Close UI" } else { "Open UI" }).size(11))
                                            .style(if ed_open { theme::btn_blue } else { theme::btn_neutral })
                                            .padding([4, 9])
                                            .on_press(Message::ToggleClapEditor(dev_id)),
                                        button(text("Save").size(11))
                                            .style(theme::btn_neutral)
                                            .padding([4, 9])
                                            .on_press(Message::SaveClapStates),
                                    ]
                                    .spacing(6)
                                    .align_y(iced::Alignment::Center),
                                );
                                if !loaded {
                                    left_col = left_col.push(
                                        text("Plugin missing — saved state preserved safely.").size(11).color(theme::ACCENT_AMBER),
                                    );
                                } else if let Some(params) = self.clap_params.get(&dev_id) {
                                    for p in params.iter().take(12) {
                                        let pid = p.id;
                                        left_col = left_col.push(
                                            row![
                                                text(&p.name).width(Length::Fixed(110.0)).size(11),
                                                slider(p.min as f32..=p.max as f32, p.current as f32, move |v| Message::ClapParamChanged(dev_id, pid, v)),
                                                text(format!("{:.2}", p.current)).width(Length::Fixed(48.0)).size(10).color(theme::TEXT_MUTED),
                                            ]
                                            .spacing(6)
                                            .align_y(iced::Alignment::Center),
                                        );
                                    }
                                }
                            }
                            _ => {
                                left_col = left_col.push(text(inst.display_name()).size(12));
                            }
                        }
                    } else {
                        left_col = left_col.push(text("Audio Track (no instrument)").size(12).color(theme::TEXT_MUTED));
                    }

                    // Right column: Insert FX Rack (Filter, EQ, Compressor, Delay, Reverb, Drive)
                    let mut fx_col = column![
                        text("INSERT EFFECTS").size(12).color(theme::ACCENT_BLUE),
                        row![
                            button(text("+Filt").size(11)).style(theme::btn_neutral).padding([4, 7]).on_press(Message::AddBuiltinEffect(EffectParams::default_filter())),
                            button(text("+EQ").size(11)).style(theme::btn_neutral).padding([4, 7]).on_press(Message::AddBuiltinEffect(EffectParams::default_eq())),
                            button(text("+Cmp").size(11)).style(theme::btn_neutral).padding([4, 7]).on_press(Message::AddBuiltinEffect(EffectParams::default_compressor())),
                            button(text("+Dly").size(11)).style(theme::btn_neutral).padding([4, 7]).on_press(Message::AddBuiltinEffect(EffectParams::default_delay())),
                            button(text("+Rev").size(11)).style(theme::btn_neutral).padding([4, 7]).on_press(Message::AddBuiltinEffect(EffectParams::default_reverb())),
                            button(text("+Drv").size(11)).style(theme::btn_neutral).padding([4, 7]).on_press(Message::AddBuiltinEffect(EffectParams::default_drive())),
                        ]
                        .spacing(3),
                    ]
                    .spacing(6)
                    .width(Length::FillPortion(2));

                    if let Some(t) = sel_track {
                        for fx in &t.strip.effects {
                            let fx_id = fx.id;
                            match &fx.kind {
                                DeviceKind::BuiltinEffect(params) => {
                                    let mut card = column![
                                        row![
                                            text(params.kind_name()).size(12).color(if fx.bypassed {
                                                theme::TEXT_MUTED
                                            } else {
                                                theme::TEXT_PRIMARY
                                            }),
                                            space::horizontal(),
                                            button(text(if fx.bypassed { "Off" } else { "On" }).size(10))
                                                .style(if fx.bypassed { theme::btn_neutral } else { theme::btn_green })
                                                .padding([2, 7])
                                                .on_press(Message::ToggleEffectBypass(fx_id)),
                                            button(text("X").size(10))
                                                .style(theme::btn_neutral)
                                                .padding([2, 6])
                                                .on_press(Message::RemoveEffect(fx_id)),
                                        ]
                                        .spacing(4)
                                        .align_y(iced::Alignment::Center),
                                    ]
                                    .spacing(3);
                                    for d in params.descriptors() {
                                        let val = params.get(d.id).unwrap_or(d.default);
                                        let pid = d.id;
                                        card = card.push(
                                            row![
                                                text(d.name).width(Length::Fixed(78.0)).size(10),
                                                slider(d.min..=d.max, val, move |v| Message::EffectParamChanged(fx_id, pid, v)),
                                                text(format!("{val:.1}")).width(Length::Fixed(42.0)).size(10).color(theme::TEXT_MUTED),
                                            ]
                                            .spacing(4)
                                            .align_y(iced::Alignment::Center),
                                        );
                                    }
                                    fx_col = fx_col.push(container(card).padding(6).style(theme::well_style));
                                }
                                DeviceKind::Clap { plugin_name, .. } => {
                                    let ed_open = self.clap_instances.get(&fx_id).is_some_and(|c| c.is_editor_open());
                                    let loaded = self.clap_instances.contains_key(&fx_id);
                                    let mut card = column![
                                        row![
                                            text(format!("CLAP: {plugin_name}")).size(11).color(if loaded {
                                                theme::ACCENT_BLUE
                                            } else {
                                                theme::ACCENT_RED
                                            }),
                                            space::horizontal(),
                                            button(if ed_open { "Hide" } else { "UI" })
                                                .on_press(Message::ToggleClapEditor(fx_id)),
                                            button(text(if fx.bypassed { "Off" } else { "On" }).size(10))
                                                .style(if fx.bypassed { theme::btn_neutral } else { theme::btn_green })
                                                .padding([2, 7])
                                                .on_press(Message::ToggleEffectBypass(fx_id)),
                                            button(text("X").size(10))
                                                .style(theme::btn_neutral)
                                                .padding([2, 6])
                                                .on_press(Message::RemoveEffect(fx_id)),
                                        ]
                                        .spacing(3)
                                        .align_y(iced::Alignment::Center),
                                    ]
                                    .spacing(3);
                                    if !loaded {
                                        card = card.push(text("Missing — state preserved").size(10).color(theme::ACCENT_AMBER));
                                    } else if let Some(params) = self.clap_params.get(&fx_id) {
                                        for p in params.iter().take(6) {
                                            let pid = p.id;
                                            card = card.push(
                                                row![
                                                    text(&p.name).width(Length::Fixed(86.0)).size(10),
                                                    slider(p.min as f32..=p.max as f32, p.current as f32, move |v| Message::ClapParamChanged(fx_id, pid, v)),
                                                    text(format!("{:.2}", p.current)).width(Length::Fixed(40.0)).size(10).color(theme::TEXT_MUTED),
                                                ]
                                                .spacing(4)
                                                .align_y(iced::Alignment::Center),
                                            );
                                        }
                                    }
                                    fx_col = fx_col.push(container(card).padding(6).style(theme::well_style));
                                }
                                _ => {}
                            }
                        }
                    }
                    if !self.scanned_plugins.is_empty() {
                        let clap_insts: Vec<ClapChoice> = self
                            .scanned_plugins
                            .iter()
                            .filter(|p| p.is_instrument)
                            .map(|p| ClapChoice { id: p.id.clone(), name: p.name.clone() })
                            .collect();
                        let clap_fxs: Vec<ClapChoice> = self
                            .scanned_plugins
                            .iter()
                            .filter(|p| !p.is_instrument)
                            .map(|p| ClapChoice { id: p.id.clone(), name: p.name.clone() })
                            .collect();
                        if !clap_insts.is_empty() {
                            fx_col = fx_col.push(
                                pick_list(clap_insts, None::<ClapChoice>, Message::AddClapInstrument)
                                    .placeholder("+ CLAP Inst"),
                            );
                        }
                        if !clap_fxs.is_empty() {
                            fx_col = fx_col.push(
                                pick_list(clap_fxs, None::<ClapChoice>, Message::AddClapEffect)
                                    .placeholder("+ CLAP FX"),
                            );
                        }
                    }

                    row![
                        scrollable(container(left_col).padding([0, 12])).height(Length::Fill).width(Length::FillPortion(3)),
                        scrollable(container(fx_col).padding([0, 10])).height(Length::Fill).width(Length::FillPortion(2)),
                    ]
                    .spacing(12)
                    .height(Length::Fill)
                    .into()
                }
            };

            center_col = center_col.push(
                container(column![tab_bar, drawer_body].spacing(6))
                    .padding(8)
                    .width(Length::Fill)
                    .height(Length::FillPortion(2))
                    .style(theme::panel_style),
            );
        }

        container(
            column![
                topbar,
                row![inspector, center_col].spacing(8).padding(8).height(Length::Fill),
            ]
            .height(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .style(|_| container::Style {
            background: Some(iced::Background::Color(theme::BG_ROOT)),
            text_color: Some(theme::TEXT_PRIMARY),
            ..Default::default()
        })
        .into()
    }
}

fn run_headless_soak(seconds: u64) -> Result<(), String> {
    let project = Project::new_starter();
    let tid = project.tracks[0].id;
    let snap = Arc::new(ArrangementSnapshot::compile(
        &project,
        DEFAULT_SR,
        &HashMap::new(),
        &HashMap::new(),
    ));
    let mut audio = AudioHost::start(DEFAULT_SR, DEFAULT_BUFFER, snap.clone())?;
    audio.send_transport(TransportCmd::Play);
    let start = Instant::now();
    let mut iter = 0u64;
    let mut max_peak = 0.0f32;
    let mut retired = 0usize;
    while start.elapsed() < Duration::from_secs(seconds) {
        if iter % 5 == 0 {
            audio.send_live_midi(
                tid,
                LiveMidiMsg::NoteOn {
                    pitch: 48 + ((iter / 5) % 24) as u8,
                    velocity: 90,
                },
            );
        } else if iter % 5 == 3 {
            audio.send_live_midi(
                tid,
                LiveMidiMsg::NoteOff {
                    pitch: 48 + (((iter - 3) / 5) % 24) as u8,
                },
            );
        }
        if iter % 25 == 0 {
            audio.send_snapshot(snap.clone());
        }
        if let Some(t) = audio.poll_telemetry() {
            max_peak = max_peak.max(t.master_peak_l).max(t.master_peak_r);
        }
        retired += audio.reclaim_retired();
        iter += 1;
        std::thread::sleep(Duration::from_millis(20));
    }
    audio.all_notes_off();
    std::thread::sleep(Duration::from_millis(40));
    retired += audio.reclaim_retired();
    println!(
        "soak ({seconds}s): xruns={} max_peak={max_peak:.3} retired={retired}",
        audio.xruns()
    );
    if audio.xruns() > 0 {
        return Err(format!("xruns detected: {}", audio.xruns()));
    }
    Ok(())
}

fn main() -> iced::Result {
    let args: Vec<String> = std::env::args().collect();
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
    iced::application(
        move || TaktApp::new_with_open(open_folder.clone()),
        TaktApp::update,
        TaktApp::view,
    )
        .title("Takt DAW")
        .subscription(TaktApp::subscription)
        .window_size(Size::new(1360.0, 820.0))
        .theme(Theme::Dark)
        .run()
}
