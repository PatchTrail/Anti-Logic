//! Anti-Logic — Cohesive Logic Pro-inspired dark studio composition environment
//! (timeline with cached layers & inline M/S, auto-framed piano roll + drum lanes,
//! automation curves, instrument & FX smart controls, CLAP hosting, atomic project I/O).

mod audio_files;
mod automation_view;
mod clap_browser;
mod icons;
mod keyboard;
mod keys_strip;
mod kits;
mod manual;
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
use daw_plugins::{ClapHostedInstance, ClapParamInfo, EditorAction, ScannedPlugin};
use automation_view::{AutomationCanvas, AutomationMsg};
use icons::{IconKind, icon};
use iced::event::{self, Event};
use iced::keyboard::Event as KbEvent;
use iced::mouse;
use iced::widget::canvas::{self, Cache, Canvas, Frame, Geometry};
use iced::widget::{
    Stack, button, column, container, image, mouse_area, pick_list, row, scrollable, slider, space,
    text, text_input,
};
use iced::window::Event as WinEvent;
use iced::{Element, Length, Point, Rectangle, Renderer, Size, Subscription, Theme};
use keyboard::{KeyAction, TypingKeyboard};
use keys_strip::{KeysStripCanvas, KeysStripMsg};
use piano_roll::{PianoRollCanvas, PianoRollMsg};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use timeline::{TimelineCanvas, TimelineMsg, TimelineOverviewCanvas, WaveformPeaks};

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PanelId {
    Inspector,
    Editor,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum PanelMode {
    Docked,
    Undocked { x: f32, y: f32, w: f32, h: f32 },
    Minimized,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DragHandle {
    None,
    InspectorSplit,
    EditorSplit,
    FloatMove(PanelId),
    FloatResize(PanelId),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum TrackAddChoice {
    Synth,
    AcousticDrums,
    ElectronicDrums,
    SoundFont,
    AudioTrack,
    Clap(ClapChoice),
}

impl std::fmt::Display for TrackAddChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Synth => f.write_str("Subtractive Synth"),
            Self::AcousticDrums => f.write_str("Acoustic Drums (16-Pad)"),
            Self::ElectronicDrums => f.write_str("Electronic Drums (16-Pad)"),
            Self::SoundFont => f.write_str("SoundFont Player (GS)"),
            Self::AudioTrack => f.write_str("Audio Track (empty)"),
            Self::Clap(c) => write!(f, "CLAP: {}", c.name),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum InstrumentChoice {
    Synth,
    AcousticDrums,
    ElectronicDrums,
    SoundFont,
    AudioOnly,
    Clap(ClapChoice),
}

impl std::fmt::Display for InstrumentChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Synth => f.write_str("Subtractive Synth"),
            Self::AcousticDrums => f.write_str("Acoustic Drums"),
            Self::ElectronicDrums => f.write_str("Electronic Drums"),
            Self::SoundFont => f.write_str("SoundFont (GS)"),
            Self::AudioOnly => f.write_str("Audio (No Instrument)"),
            Self::Clap(c) => write!(f, "CLAP: {}", c.name),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SfPresetChoice {
    name: String,
    bank: u16,
    program: u8,
}

impl std::fmt::Display for SfPresetChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.name)
    }
}

#[derive(Debug, Clone)]
enum Message {
    // Transport
    Rewind,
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
    AddTrackByChoice(TrackAddChoice),
    SwitchTrackInstrument(InstrumentChoice),
    SelectSoundFontPreset(SfPresetChoice),
    AddSynthTrack,
    AddDrumTrack(bool), // true = electronic
    AddSoundFontTrack,
    LoadCustomSoundFont,
    SwitchDrumKit(bool),
    TriggerDrumPad(u8),
    DrumPadParamChanged(u8, u32, f32),
    DrumPadToggleMute(u8),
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
    ToggleKeysStrip,
    KeysStrip(KeysStripMsg),
    // CLAP plugins & browser
    ScanClapPlugins,
    ToggleClapBrowser,
    AddClapInstrument(ClapChoice),
    AddClapEffect(ClapChoice),
    AddClapMasterEffect(ClapChoice),
    ToggleClapEditor(DeviceId),
    ClapParamChanged(DeviceId, u32, f32),
    ClapFilterChanged(String),
    ClearClapFilter,
    ClapFilterSubmit,
    ToggleClapShowAll,
    SaveClapStates,
    // Master Bus FX
    SetFxScopeMaster(bool),
    MasterGainChanged(f32),
    MasterPanChanged(f32),
    AddMasterEffect(EffectParams),
    ToggleMasterEffectBypass(DeviceId),
    RemoveMasterEffect(DeviceId),
    MasterEffectParamChanged(DeviceId, u32, f32),
    // View & drawer / docking / manual
    ZoomIn,
    ZoomOut,
    FitTimeline,
    ToggleInspector,
    ToggleDrawer,
    SelectDrawerTab(DrawerTab),
    SetPanelMode(PanelId, PanelMode),
    RedockPanel(PanelId),
    BeginDrag(DragHandle),
    ToggleManual,
    SelectManualSection(manual::ManualSection),
    PianoOctDown,
    PianoOctUp,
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
        frame.fill_rectangle(Point::ORIGIN, bounds.size(), theme::BG_LCD);
        let segs = 16usize;
        let gap = 2.0f32;
        let inner_w = (bounds.width - 10.0).max(8.0);
        let seg_w = ((inner_w - gap * (segs as f32 - 1.0)) / segs as f32).max(2.0);
        let bar_h = ((bounds.height - 8.0) * 0.5).max(3.0);

        for (row_i, peak) in [self.peak_l, self.peak_r].iter().enumerate() {
            let y = 3.0 + row_i as f32 * (bar_h + 2.0);
            let frac = peak.clamp(0.0, 1.0);
            for s in 0..segs {
                let x = 5.0 + s as f32 * (seg_w + gap);
                let threshold = (s as f32 + 0.5) / segs as f32;
                let lit = frac >= threshold;
                let base = if s >= 14 {
                    theme::ACCENT_RED
                } else if s >= 11 {
                    theme::ACCENT_YELLOW
                } else {
                    theme::ACCENT_GREEN
                };
                let color = if lit {
                    base
                } else {
                    iced::Color { a: 0.14, ..base }
                };
                frame.fill_rectangle(Point::new(x, y), Size::new(seg_w, bar_h), color);
            }
        }
        vec![frame.into_geometry()]
    }
}

fn peak_db_label(peak: f32) -> String {
    if peak <= 0.0005 {
        "-inf dB".into()
    } else {
        format!("{:+.1} dB", 20.0 * peak.log10())
    }
}

fn track_icon_kind(track: &Track) -> IconKind {
    match track.instrument.as_ref().map(|d| &d.kind) {
        Some(DeviceKind::BuiltinSynth(_)) => IconKind::SynthWave,
        Some(DeviceKind::DrumSampler { .. }) => IconKind::DrumPads,
        Some(DeviceKind::SoundFont { .. }) => IconKind::SoundFontKeys,
        Some(DeviceKind::Clap { .. }) => IconKind::ClapPlug,
        _ => IconKind::AudioWave,
    }
}

fn icon_btn<'a>(
    kind: IconKind,
    color: iced::Color,
    msg: Message,
    style: impl Fn(&Theme, button::Status) -> button::Style + 'a,
    pad: [u16; 2],
) -> Element<'a, Message> {
    button(icon(kind, 14.0, color))
        .style(style)
        .padding(pad)
        .on_press(msg)
        .into()
}

fn icon_label_btn<'a>(
    kind: IconKind,
    label: &'a str,
    color: iced::Color,
    msg: Message,
    style: impl Fn(&Theme, button::Status) -> button::Style + 'a,
) -> Element<'a, Message> {
    button(
        row![icon(kind, 12.0, color), text(label).size(11)]
            .spacing(4)
            .align_y(iced::Alignment::Center),
    )
    .style(style)
    .padding([5, 8])
    .on_press(msg)
    .into()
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
    keys_strip_open: bool,
    numpad_dot_held: bool,
    prev_melodic_oct: Option<i8>,
    last_note_label: String,
    clap_browser_open: bool,
    clap_param_filter: String,
    clap_show_all_params: bool,
    fx_scope_master: bool,
    drawer_tab: DrawerTab,
    piano_low_pitch: i32,
    scroll_x_beats: f32,
    scroll_y_px: f32,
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
    logo_handle: image::Handle,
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
            keys_strip_open: true,
            numpad_dot_held: false,
            prev_melodic_oct: None,
            last_note_label: "--".into(),
            clap_browser_open: false,
            clap_param_filter: String::new(),
            clap_show_all_params: false,
            fx_scope_master: false,
            drawer_tab: DrawerTab::PianoRoll,
            piano_low_pitch: 48,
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
            last_autosave: Instant::now(),
            dirty: false,
        };
        if let Some(dir) = open_folder {
            app.load_folder(&dir);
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
                self.auto_frame_piano_roll();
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
                            let params = inst_clap.params(512);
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
                            let params = inst_clap.params(512);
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
                    .set_title("Open Anti-Logic Project Folder")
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
                                    DEFAULT_SR as f32,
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
                            DEFAULT_SR,
                            elec,
                        );
                        let dev_id = self.ids.device();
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
                        Some(Device {
                            id: dev_id,
                            bypassed: false,
                            kind: DeviceKind::DrumSampler { pads },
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
                                    if let Ok(synth) = audio_files::build_soundfont_synth(&sf, DEFAULT_SR, 0, 0)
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
                        match ClapHostedInstance::load(&meta.path, &meta.id, &meta.name, true) {
                            Ok(mut inst_clap) => {
                                let params = inst_clap.params(512);
                                match inst_clap.activate_processor(DEFAULT_SR) {
                                    Ok(proc) => {
                                        let dev_id = self.ids.device();
                                        self.device_latencies.insert(dev_id, proc.latency_samples());
                                        if let Some(a) = &mut self.audio {
                                            a.install_processor(dev_id, LiveProcessorPayload::External(Box::new(proc)));
                                        }
                                        let pvals: Vec<(u32, f64)> = params.iter().map(|p| (p.id, p.current)).collect();
                                        self.clap_params.insert(dev_id, params);
                                        self.clap_instances.insert(dev_id, inst_clap);
                                        Some(Device {
                                            id: dev_id,
                                            bypassed: false,
                                            kind: DeviceKind::Clap {
                                                plugin_id: meta.id,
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
                    let (plugins, failures) = daw_plugins::scan_all_out_of_process(&bin);
                    self.notice = if failures.is_empty() {
                        format!("Scanned {} CLAP plugin(s)", plugins.len())
                    } else {
                        format!("Found {} CLAP ({} skipped)", plugins.len(), failures.len())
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
                        let (plugins, failures) = daw_plugins::scan_all_out_of_process(&bin);
                        self.notice = if failures.is_empty() {
                            format!("Scanned {} CLAP plugin(s)", plugins.len())
                        } else {
                            format!("Found {} CLAP ({} skipped)", plugins.len(), failures.len())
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
                        DEFAULT_SR,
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
                            DEFAULT_SR as f32,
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
                match ClapHostedInstance::load(&meta.path, &meta.id, &meta.name, false) {
                    Ok(mut inst_clap) => {
                        let params = inst_clap.params(512);
                        match inst_clap.activate_processor(DEFAULT_SR) {
                            Ok(proc) => {
                                let before = self.project.clone();
                                let dev_id = self.ids.device();
                                self.device_latencies.insert(dev_id, proc.latency_samples());
                                if let Some(a) = &mut self.audio {
                                    a.install_processor(dev_id, LiveProcessorPayload::External(Box::new(proc)));
                                }
                                let pvals: Vec<(u32, f64)> = params.iter().map(|p| (p.id, p.current)).collect();
                                self.clap_params.insert(dev_id, params);
                                self.clap_instances.insert(dev_id, inst_clap);
                                self.project.master.effects.push(Device {
                                    id: dev_id,
                                    bypassed: false,
                                    kind: DeviceKind::Clap {
                                        plugin_id: meta.id,
                                        plugin_name: meta.name,
                                        state: Vec::new(),
                                        param_values: pvals,
                                    },
                                });
                                self.fx_scope_master = true;
                                self.drawer_open = true;
                                self.drawer_tab = DrawerTab::Instrument;
                                self.clap_browser_open = false;
                                self.commit_edit("Add Master CLAP Effect", before);
                            }
                            Err(e) => self.notice = e,
                        }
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
                match ClapHostedInstance::load(&meta.path, &meta.id, &meta.name, true) {
                    Ok(mut inst_clap) => {
                        let params = inst_clap.params(512);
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
                        let params = inst_clap.params(512);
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
                    self.notice = "CLAP plugin not loaded (missing or open CLAP browser first)".into();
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
                self.px_per_beat = (self.px_per_beat / 1.25).max(12.0);
                self.invalidate_timeline();
            }
            Message::FitTimeline => {
                let total_beats = self
                    .project
                    .end_tick(&self.tempo_map, DEFAULT_SR)
                    .as_beats_f64()
                    .max(8.0) as f32;
                let insp = if self.inspector_open && matches!(self.inspector_mode, PanelMode::Docked) {
                    self.inspector_w + 14.0
                } else {
                    0.0
                };
                let avail_w = (self.win_size.width - insp - timeline::HEADER_WIDTH - 40.0).max(200.0);
                self.px_per_beat = (avail_w / total_beats).clamp(8.0, 200.0);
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
                TimelineMsg::ToggleMute(tid) => return self.update(Message::ToggleMute(tid)),
                TimelineMsg::ToggleSolo(tid) => return self.update(Message::ToggleSolo(tid)),
                TimelineMsg::SelectClip(tid, cid) => {
                    self.selected_track = Some(tid);
                    self.selected_clip = Some(cid);
                    self.selected_note = None;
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
                        .end_tick(&self.tempo_map, DEFAULT_SR)
                        .as_beats_f64()
                        .max(8.0) as f32;
                    let max_scroll = (total - vis * 0.5).max(0.0);
                    self.scroll_x_beats = (center_beats - vis * 0.5).clamp(0.0, max_scroll);
                    self.invalidate_timeline();
                }
                TimelineMsg::OverviewSeek(tick) => return self.update(Message::Timeline(TimelineMsg::Seek(tick))),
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
                PianoRollMsg::ScrollPitch(delta) => {
                    self.piano_low_pitch = (self.piano_low_pitch + delta).clamp(12, 84);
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
                Event::Keyboard(KbEvent::KeyPressed { physical_key, repeat, modifiers, .. }) => {
                    // On Drum tracks, Digit/Numpad 1-8 trigger Pads 1-8, Shift+1-8 or holding
                    // Numpad '.' + 1-8 trigger Pads 9-16 (avoids Shift+NumLock quirks on Linux),
                    // and 9 / Numpad 9 toggles Acoustic <-> Electronic kit. F1-F9 remain unmapped.
                    if let iced::keyboard::key::Physical::Code(iced::keyboard::key::Code::NumpadDecimal) = physical_key {
                        self.numpad_dot_held = true;
                        return iced::Task::none();
                    }
                    let is_drum_track = self.selected_track.is_some_and(|tid| {
                        self.project
                            .tracks
                            .iter()
                            .find(|t| t.id == tid)
                            .is_some_and(|t| matches!(t.instrument.as_ref().map(|d| &d.kind), Some(DeviceKind::DrumSampler { .. })))
                    });
                    if is_drum_track && self.kb.enabled && !repeat
                        && let iced::keyboard::key::Physical::Code(code) = physical_key
                    {
                        use iced::keyboard::key::Code;
                        let pad_base: Option<u8> = match code {
                            Code::Digit1 | Code::Numpad1 => Some(0),
                            Code::Digit2 | Code::Numpad2 => Some(1),
                            Code::Digit3 | Code::Numpad3 => Some(2),
                            Code::Digit4 | Code::Numpad4 => Some(3),
                            Code::Digit5 | Code::Numpad5 => Some(4),
                            Code::Digit6 | Code::Numpad6 => Some(5),
                            Code::Digit7 | Code::Numpad7 => Some(6),
                            Code::Digit8 | Code::Numpad8 => Some(7),
                            Code::Digit9 | Code::Numpad9 => {
                                let is_elec = self.selected_track.is_some_and(|tid| {
                                    self.project
                                        .tracks
                                        .iter()
                                        .find(|t| t.id == tid)
                                        .is_some_and(|t| matches!(
                                            t.instrument.as_ref().map(|d| &d.kind),
                                            Some(DeviceKind::DrumSampler { pads }) if pads.iter().any(|p| p.name.contains("808"))
                                        ))
                                });
                                return self.update(Message::SwitchDrumKit(!is_elec));
                            }
                            _ => None,
                        };
                        if let Some(base) = pad_base {
                            let bank_hi = modifiers.shift() || self.numpad_dot_held;
                            let idx = base + if bank_hi { 8 } else { 0 };
                            let pitch = DRUM_BASE_NOTE + idx;
                            let pad_name = self.selected_track.and_then(|tid| {
                                self.project.tracks.iter().find(|t| t.id == tid).and_then(|t| match t.instrument.as_ref().map(|d| &d.kind) {
                                    Some(DeviceKind::DrumSampler { pads }) => pads.iter().find(|p| p.index == idx).map(|p| p.name.clone()),
                                    _ => None,
                                })
                            }).unwrap_or_else(|| format!("Pad {}", idx + 1));
                            self.selected_drum_pad = idx;
                            self.last_note_label = format!("{pad_name} v{}", self.kb.velocity);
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
                    }
                    match self.kb.handle_press(physical_key, repeat) {
                        KeyAction::NoteOn { pitch, velocity } => {
                            let label = if is_drum_track && (36..=51).contains(&pitch) {
                                self.selected_track.and_then(|tid| {
                                    self.project.tracks.iter().find(|t| t.id == tid).and_then(|t| match t.instrument.as_ref().map(|d| &d.kind) {
                                        Some(DeviceKind::DrumSampler { pads }) => pads.iter().find(|p| p.index == pitch - 36).map(|p| p.name.clone()),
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
                Event::Keyboard(KbEvent::KeyReleased { physical_key, .. }) => {
                    if let iced::keyboard::key::Physical::Code(iced::keyboard::key::Code::NumpadDecimal) = physical_key {
                        self.numpad_dot_held = false;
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
                    self.numpad_dot_held = false;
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
                    self.notice = "Captured CLAP plugin state".into();
                }
                if show_controls {
                    self.drawer_open = true;
                    if matches!(self.editor_mode, PanelMode::Minimized) {
                        self.editor_mode = PanelMode::Docked;
                    }
                    self.drawer_tab = DrawerTab::Instrument;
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
            Some(DeviceKind::DrumSampler { pads }) => {
                if pads.iter().any(|p| p.name.contains("808")) {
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

    fn view(&self) -> Element<'_, Message> {
        let playhead_tick = self.tempo_map.samples_to_tick(self.playhead_samples, DEFAULT_SR);
        let bbt = playhead_tick.format_bbt(self.project.time_sig);
        let peak_max = self.peak_l.max(self.peak_r);

        // --- Logic Pro 3-Zone Top Control Bar ---
        let left_controls = row![
            image(self.logo_handle.clone()).width(Length::Fixed(22.0)).height(Length::Fixed(22.0)),
            text("ANTI-LOGIC").size(13).color(theme::TEXT_PRIMARY),
            container(space::horizontal().width(1)).width(Length::Fixed(1.0)).height(Length::Fixed(20.0)).style(theme::divider_v_style),
            icon_btn(IconKind::FileNew, theme::TEXT_SECONDARY, Message::NewProject, theme::btn_ghost, [5, 6]),
            icon_btn(IconKind::FolderOpen, theme::TEXT_SECONDARY, Message::OpenProject, theme::btn_ghost, [5, 6]),
            icon_btn(IconKind::Save, theme::TEXT_SECONDARY, Message::SaveProject, theme::btn_ghost, [5, 6]),
            icon_btn(IconKind::ImportAudio, theme::TEXT_SECONDARY, Message::ImportAudio, theme::btn_ghost, [5, 6]),
            icon_btn(IconKind::Bounce, theme::TEXT_SECONDARY, Message::BounceWav, theme::btn_ghost, [5, 6]),
            container(space::horizontal().width(1)).width(Length::Fixed(1.0)).height(Length::Fixed(20.0)).style(theme::divider_v_style),
            icon_btn(IconKind::Undo, theme::TEXT_SECONDARY, Message::Undo, theme::btn_ghost, [5, 6]),
            icon_btn(IconKind::Redo, theme::TEXT_SECONDARY, Message::Redo, theme::btn_ghost, [5, 6]),
            button(
                row![
                    icon(IconKind::Plugin, 12.0, if self.scanned_plugins.is_empty() { theme::TEXT_SECONDARY } else { theme::LCD_TEAL }),
                    text(if self.scanned_plugins.is_empty() {
                        "CLAP".to_string()
                    } else {
                        format!("CLAP ({})", self.scanned_plugins.len())
                    })
                    .size(11),
                ]
                .spacing(4)
                .align_y(iced::Alignment::Center),
            )
            .style(if self.clap_browser_open { theme::btn_blue } else { theme::btn_control })
            .padding([5, 8])
            .on_press(Message::ToggleClapBrowser),
        ]
        .spacing(4)
        .align_y(iced::Alignment::Center);

        let transport_cluster = row![
            icon_btn(IconKind::Rewind, theme::TEXT_PRIMARY, Message::Rewind, theme::btn_control, [6, 8]),
            icon_btn(IconKind::Stop, theme::TEXT_PRIMARY, Message::Stop, theme::btn_control, [6, 8]),
            icon_btn(
                if self.playing { IconKind::Pause } else { IconKind::Play },
                if self.playing { iced::Color::WHITE } else { theme::ACCENT_GREEN },
                Message::TogglePlay,
                if self.playing { theme::btn_green } else { theme::btn_control },
                [6, 10],
            ),
            icon_btn(
                IconKind::Record,
                if self.recording { iced::Color::WHITE } else { theme::ACCENT_RED },
                Message::ToggleRecord,
                if self.recording { theme::btn_red } else { theme::btn_control },
                [6, 8],
            ),
            icon_btn(
                IconKind::Cycle,
                if self.project.loop_enabled {
                    iced::Color::from_rgb(0.08, 0.07, 0.03)
                } else {
                    theme::ACCENT_YELLOW
                },
                Message::ToggleLoop,
                theme::btn_cycle(self.project.loop_enabled),
                [6, 8],
            ),
        ]
        .spacing(3)
        .align_y(iced::Alignment::Center);

        let lcd = container(
            row![
                column![
                    text("POSITION").size(8).color(theme::LCD_MUTED),
                    text(bbt).size(15).color(theme::LCD_TEXT),
                ]
                .spacing(1)
                .align_x(iced::Alignment::Center),
                container(space::horizontal().width(1)).width(Length::Fixed(1.0)).height(Length::Fixed(24.0)).style(theme::divider_v_style),
                column![
                    text("TEMPO").size(8).color(theme::LCD_MUTED),
                    text_input("BPM", &self.bpm_draft)
                        .style(theme::lcd_input_style)
                        .on_input(Message::BpmInputChanged)
                        .on_submit(Message::BpmCommit)
                        .size(12)
                        .padding([1, 4])
                        .width(Length::Fixed(46.0)),
                ]
                .spacing(1)
                .align_x(iced::Alignment::Center),
                column![
                    text("SIG").size(8).color(theme::LCD_MUTED),
                    text(format!("{}/{}", self.project.time_sig.0, self.project.time_sig.1))
                        .size(13)
                        .color(theme::LCD_TEAL),
                ]
                .spacing(1)
                .align_x(iced::Alignment::Center),
                container(space::horizontal().width(1)).width(Length::Fixed(1.0)).height(Length::Fixed(24.0)).style(theme::divider_v_style),
                column![
                    text("CPU / XR").size(8).color(theme::LCD_MUTED),
                    text(format!("{:.1}% | {}", self.cpu_load * 100.0, self.xruns))
                        .size(11)
                        .color(if self.xruns > 0 { theme::ACCENT_RED } else { theme::LCD_TEXT }),
                ]
                .spacing(2)
                .align_x(iced::Alignment::Center),
                container(space::horizontal().width(1)).width(Length::Fixed(1.0)).height(Length::Fixed(24.0)).style(theme::divider_v_style),
                column![
                    text("NOTE").size(8).color(theme::LCD_MUTED),
                    text(&self.last_note_label)
                        .size(11)
                        .color(theme::LCD_TEAL),
                ]
                .spacing(2)
                .align_x(iced::Alignment::Center),
            ]
            .spacing(10)
            .align_y(iced::Alignment::Center),
        )
        .padding([4, 12])
        .style(theme::lcd_style);

        let right_controls = row![
            text(format!("O{}", self.kb.octave)).size(10).color(theme::TEXT_MUTED),
            button(text("-").size(10)).style(theme::btn_control).padding([3, 6]).on_press(Message::OctaveDown),
            button(text("+").size(10)).style(theme::btn_control).padding([3, 6]).on_press(Message::OctaveUp),
            text(format!("V{}", self.kb.velocity)).size(10).color(theme::TEXT_MUTED),
            button(text("-").size(10)).style(theme::btn_control).padding([3, 6]).on_press(Message::VelocityDown),
            button(text("+").size(10)).style(theme::btn_control).padding([3, 6]).on_press(Message::VelocityUp),
            icon_label_btn(
                IconKind::SoundFontKeys,
                "Keys",
                if self.keys_strip_open { iced::Color::WHITE } else { theme::TEXT_SECONDARY },
                Message::ToggleKeysStrip,
                theme::btn_tab(self.keys_strip_open),
            ),
            container(space::horizontal().width(1)).width(Length::Fixed(1.0)).height(Length::Fixed(20.0)).style(theme::divider_v_style),
            icon_btn(IconKind::Panic, theme::ACCENT_AMBER, Message::Panic, theme::btn_control, [5, 7]),
            icon_label_btn(
                IconKind::Help,
                "Guide",
                if self.manual_open { iced::Color::WHITE } else { theme::LCD_TEAL },
                Message::ToggleManual,
                if self.manual_open { theme::btn_blue } else { theme::btn_control },
            ),
            icon_btn(
                IconKind::Drawer,
                if self.inspector_open && !matches!(self.inspector_mode, PanelMode::Minimized) {
                    iced::Color::WHITE
                } else {
                    theme::TEXT_SECONDARY
                },
                Message::ToggleInspector,
                theme::btn_tab(self.inspector_open && !matches!(self.inspector_mode, PanelMode::Minimized)),
                [5, 7],
            ),
        ]
        .spacing(4)
        .align_y(iced::Alignment::Center);

        let topbar = container(
            row![
                left_controls,
                space::horizontal(),
                transport_cluster,
                lcd,
                space::horizontal(),
                right_controls,
            ]
            .spacing(10)
            .align_y(iced::Alignment::Center),
        )
        .padding([6, 12])
        .width(Length::Fill)
        .style(theme::topbar_style);

        // --- Left Inspector Channel Strip ---
        let sel_track = self
            .selected_track
            .and_then(|id| self.project.tracks.iter().find(|t| t.id == id))
            .or_else(|| self.project.tracks.first());

        let mut track_list = column![].spacing(3);
        for t in &self.project.tracks {
            let active = self.selected_track == Some(t.id);
            let col = theme::track_color(t.color_index);
            track_list = track_list.push(
                button(
                    row![
                        icon(track_icon_kind(t), 12.0, col),
                        text(&t.name).size(11.5),
                    ]
                    .spacing(6)
                    .align_y(iced::Alignment::Center),
                )
                .style(theme::btn_track(active, col))
                .padding([5, 8])
                .on_press(Message::SelectTrack(t.id))
                .width(Length::Fill),
            );
        }

        let mut add_opts = vec![
            TrackAddChoice::Synth,
            TrackAddChoice::AcousticDrums,
            TrackAddChoice::ElectronicDrums,
            TrackAddChoice::SoundFont,
            TrackAddChoice::AudioTrack,
        ];
        let mut inst_opts = vec![
            InstrumentChoice::Synth,
            InstrumentChoice::AcousticDrums,
            InstrumentChoice::ElectronicDrums,
            InstrumentChoice::SoundFont,
            InstrumentChoice::AudioOnly,
        ];
        for p in &self.scanned_plugins {
            if p.is_instrument {
                let cc = ClapChoice { id: p.id.clone(), name: p.name.clone() };
                add_opts.push(TrackAddChoice::Clap(cc.clone()));
                inst_opts.push(InstrumentChoice::Clap(cc));
            }
        }

        let insp_is_undocked = matches!(self.inspector_mode, PanelMode::Undocked { .. });
        let insp_header: Element<'_, Message> = if insp_is_undocked {
            row![
                mouse_area(
                    row![
                        icon(IconKind::Drawer, 11.0, theme::LCD_TEAL),
                        text("INSPECTOR (drag)").size(9.5).color(theme::TEXT_PRIMARY),
                        space::horizontal(),
                    ]
                    .spacing(4)
                    .align_y(iced::Alignment::Center),
                )
                .on_press(Message::BeginDrag(DragHandle::FloatMove(PanelId::Inspector)))
                .interaction(mouse::Interaction::Grab),
                icon_btn(IconKind::Minimize, theme::TEXT_SECONDARY, Message::SetPanelMode(PanelId::Inspector, PanelMode::Minimized), theme::btn_ghost, [2, 4]),
                icon_btn(IconKind::Redock, theme::LCD_TEAL, Message::RedockPanel(PanelId::Inspector), theme::btn_ghost, [2, 4]),
            ]
            .spacing(2)
            .align_y(iced::Alignment::Center)
            .into()
        } else {
            row![
                text("TRACKS · click to select").size(9.5).color(theme::TEXT_MUTED),
                space::horizontal(),
                icon_btn(
                    IconKind::Undock,
                    theme::TEXT_SECONDARY,
                    Message::SetPanelMode(PanelId::Inspector, PanelMode::Undocked { x: 24.0, y: 74.0, w: self.inspector_w.max(260.0), h: 560.0 }),
                    theme::btn_ghost,
                    [2, 4],
                ),
                icon_btn(
                    IconKind::Minimize,
                    theme::TEXT_SECONDARY,
                    Message::SetPanelMode(PanelId::Inspector, PanelMode::Minimized),
                    theme::btn_ghost,
                    [2, 4],
                ),
            ]
            .spacing(2)
            .align_y(iced::Alignment::Center)
            .into()
        };

        let mut inspector_col = column![
            insp_header,
            pick_list(add_opts, None::<TrackAddChoice>, Message::AddTrackByChoice)
                .style(theme::pick_list_style)
                .menu_style(theme::menu_style)
                .text_size(11)
                .placeholder("+ Add Track...")
                .width(Length::Fill),
            scrollable(track_list).style(theme::scrollable_style).height(Length::Fixed(186.0)),
            container(space::vertical().height(1)).width(Length::Fill).height(Length::Fixed(1.0)).style(theme::divider_v_style),
            text("CHANNEL STRIP").size(9.5).color(theme::TEXT_MUTED),
        ]
        .spacing(5);

        if let Some(t) = sel_track {
            let tid = t.id;
            let accent = theme::track_color(t.color_index);
            let cur_inst = self.current_instrument_choice(t);
            let inst_label = t.instrument.as_ref().map(|d| d.display_name()).unwrap_or_else(|| "Audio".into());
            inspector_col = inspector_col
                .push(
                    text_input("Track name", &self.track_name_draft)
                        .style(theme::text_input_style)
                        .on_input(Message::TrackNameChanged)
                        .on_submit(Message::TrackNameCommit)
                        .size(12)
                        .padding([4, 7]),
                )
                .push(
                    column![
                        text("INSTRUMENT").size(8.5).color(theme::TEXT_MUTED),
                        pick_list(inst_opts, Some(cur_inst), Message::SwitchTrackInstrument)
                            .style(theme::pick_list_style)
                            .menu_style(theme::menu_style)
                            .text_size(11)
                            .width(Length::Fill),
                        text(format!("{} · {} clip(s)", inst_label, t.clips.len()))
                            .size(9.5)
                            .color(theme::TEXT_MUTED),
                    ]
                    .spacing(3),
                )
                .push(
                    row![
                        button(text("M").size(11))
                            .style(theme::btn_mute(t.strip.muted))
                            .padding([4, 12])
                            .on_press(Message::ToggleMute(tid)),
                        button(text("S").size(11))
                            .style(theme::btn_solo(t.solo))
                            .padding([4, 12])
                            .on_press(Message::ToggleSolo(tid)),
                        text("Mute · Solo").size(9.5).color(theme::TEXT_MUTED),
                        space::horizontal(),
                        icon_btn(IconKind::Trash, theme::TEXT_SECONDARY, Message::DeleteTrack(tid), theme::btn_neutral, [4, 7]),
                    ]
                    .spacing(4)
                    .align_y(iced::Alignment::Center),
                )
                .push(
                    container(
                        column![
                            row![
                                text("VOLUME (Track Level)").size(8.5).color(theme::TEXT_MUTED),
                                space::horizontal(),
                                text(format!("{:+.1} dB", t.strip.gain_db)).size(10.5).color(theme::LCD_TEAL),
                            ],
                            slider(-48.0..=6.0, t.strip.gain_db, Message::TrackGainChanged)
                                .step(0.5_f32)
                                .style(theme::fader_style),
                            row![
                                text("PAN (L / R)").size(8.5).color(theme::TEXT_MUTED),
                                space::horizontal(),
                                text(format!("{:+.2}", t.strip.pan)).size(10.5).color(theme::TEXT_SECONDARY),
                            ],
                            slider(-1.0..=1.0, t.strip.pan, Message::TrackPanChanged)
                                .step(0.01_f32)
                                .style(theme::slider_style(accent)),
                        ]
                        .spacing(4),
                    )
                    .padding(8)
                    .style(theme::card_style),
                );
        }
        inspector_col = inspector_col
            .push(space::vertical())
            .push(
                container(
                    column![
                        row![
                            text("MASTER OUTPUT (L/R)").size(9).color(theme::TEXT_MUTED),
                            space::horizontal(),
                            text(peak_db_label(peak_max))
                                .size(10)
                                .color(if peak_max > 0.95 {
                                    theme::ACCENT_RED
                                } else if peak_max > 0.72 {
                                    theme::ACCENT_YELLOW
                                } else {
                                    theme::LCD_TEAL
                                }),
                        ],
                        Canvas::new(MeterProgram {
                            peak_l: self.peak_l,
                            peak_r: self.peak_r,
                        })
                        .width(Length::Fill)
                        .height(Length::Fixed(24.0)),
                        text("Combined peak of all active tracks").size(8.5).color(theme::TEXT_MUTED),
                    ]
                    .spacing(3),
                )
                .padding(7)
                .style(theme::well_style),
            )
            .push(text(&self.status_line).size(9.5).color(theme::TEXT_MUTED));

        let mut inspector_inner = Some(
            container(inspector_col)
                .padding(9)
                .width(Length::Fill)
                .height(Length::Fill)
                .style(theme::panel_style),
        );

        // --- Center Tracks Timeline Area (with Adobe Audition-style Overview Minimap!) ---
        let total_beats = self
            .project
            .end_tick(&self.tempo_map, DEFAULT_SR)
            .as_beats_f64()
            .max(16.0) as f32;
        let vis_beats = self.timeline_visible_beats();

        let overview_canvas = Canvas::new(TimelineOverviewCanvas {
            project: &self.project,
            tempo_map: &self.tempo_map,
            sample_rate: DEFAULT_SR,
            playhead_tick,
            scroll_x_beats: self.scroll_x_beats,
            visible_beats: vis_beats,
            total_beats,
        })
        .width(Length::Fill)
        .height(Length::Fixed(32.0));

        let timeline_canvas = Canvas::new(TimelineCanvas {
            project: &self.project,
            tempo_map: &self.tempo_map,
            sample_rate: DEFAULT_SR,
            playhead_tick,
            recording: self.recording,
            selected_track: self.selected_track,
            selected_clip: self.selected_clip,
            scroll_x_beats: self.scroll_x_beats,
            scroll_y_px: self.scroll_y_px,
            px_per_beat: self.px_per_beat,
            grid_cache: &self.grid_cache,
            clips_cache: &self.clips_cache,
            peaks: &self.peaks,
        })
        .width(Length::Fill)
        .height(Length::Fill);

        let tl_portion = ((self.drawer_ratio * 1000.0).round() as u16).clamp(250, 820);
        let ed_portion = 1000u16.saturating_sub(tl_portion).max(180);
        let editor_docked = self.drawer_open && matches!(self.editor_mode, PanelMode::Docked);

        let timeline_box = container(
            column![
                row![
                    text(&self.project.name).size(11.5).color(theme::TEXT_PRIMARY),
                    text("·").size(11).color(theme::TEXT_MUTED),
                    text("Minimap: drag to jump, right-click to seek  |  Timeline: click lane = new clip, drag = move")
                        .size(9.5)
                        .color(theme::TEXT_MUTED),
                    space::horizontal(),
                    button(text("Fit").size(10.5)).style(theme::btn_control).padding([3, 8]).on_press(Message::FitTimeline),
                    icon_btn(IconKind::ZoomOut, theme::TEXT_SECONDARY, Message::ZoomOut, theme::btn_ghost, [3, 5]),
                    icon_btn(IconKind::ZoomIn, theme::TEXT_SECONDARY, Message::ZoomIn, theme::btn_ghost, [3, 5]),
                    icon_label_btn(
                        IconKind::Drawer,
                        if self.drawer_open && !matches!(self.editor_mode, PanelMode::Minimized) { "Hide Editor" } else { "Editor" },
                        if self.drawer_open && !matches!(self.editor_mode, PanelMode::Minimized) { iced::Color::WHITE } else { theme::TEXT_SECONDARY },
                        Message::ToggleDrawer,
                        theme::btn_tab(self.drawer_open && !matches!(self.editor_mode, PanelMode::Minimized)),
                    ),
                ]
                .spacing(5)
                .align_y(iced::Alignment::Center),
                Element::from(overview_canvas).map(Message::Timeline),
                Element::from(timeline_canvas).map(Message::Timeline),
            ]
            .spacing(5),
        )
        .padding(7)
        .width(Length::Fill)
        .height(if editor_docked { Length::FillPortion(tl_portion) } else { Length::Fill })
        .style(theme::panel_style);

        // --- Bottom Editor Dock / Floating Panel Builder ---
        let mut center_col = column![timeline_box].spacing(0).height(Length::Fill);

        let build_editor_panel = |is_float: bool| -> Element<'_, Message> {
            let mut tab_bar = row![
                icon_label_btn(
                    IconKind::PianoRoll,
                    "Piano Roll",
                    if self.drawer_tab == DrawerTab::PianoRoll { iced::Color::WHITE } else { theme::TEXT_SECONDARY },
                    Message::SelectDrawerTab(DrawerTab::PianoRoll),
                    theme::btn_tab(self.drawer_tab == DrawerTab::PianoRoll),
                ),
                icon_label_btn(
                    IconKind::Automation,
                    "Automation",
                    if self.drawer_tab == DrawerTab::Automation { iced::Color::WHITE } else { theme::TEXT_SECONDARY },
                    Message::SelectDrawerTab(DrawerTab::Automation),
                    theme::btn_tab(self.drawer_tab == DrawerTab::Automation),
                ),
                icon_label_btn(
                    IconKind::SmartControls,
                    "Instrument & FX",
                    if self.drawer_tab == DrawerTab::Instrument { iced::Color::WHITE } else { theme::TEXT_SECONDARY },
                    Message::SelectDrawerTab(DrawerTab::Instrument),
                    theme::btn_tab(self.drawer_tab == DrawerTab::Instrument),
                ),
                space::horizontal(),
            ]
            .spacing(5)
            .align_y(iced::Alignment::Center);

            if is_float {
                tab_bar = tab_bar.push(
                    mouse_area(text("⠿ Drag").size(10).color(theme::LCD_TEAL))
                        .on_press(Message::BeginDrag(DragHandle::FloatMove(PanelId::Editor)))
                        .interaction(mouse::Interaction::Grab),
                );
            }

            if self.drawer_tab == DrawerTab::PianoRoll {
                let is_drums = sel_track.is_some_and(|t| {
                    matches!(
                        t.instrument.as_ref().map(|d| &d.kind),
                        Some(DeviceKind::DrumSampler { .. })
                    )
                });
                if !is_drums {
                    tab_bar = tab_bar
                        .push(icon_btn(IconKind::ChevronDown, theme::TEXT_SECONDARY, Message::PianoOctDown, theme::btn_control, [4, 6]))
                        .push(icon_btn(IconKind::ChevronUp, theme::TEXT_SECONDARY, Message::PianoOctUp, theme::btn_control, [4, 6]));
                }
                tab_bar = tab_bar
                    .push(button(text("Mute Note").size(10.5)).style(theme::btn_neutral).padding([4, 8]).on_press(Message::ToggleSelectedNoteMute))
                    .push(button(text("Del Note").size(10.5)).style(theme::btn_neutral).padding([4, 8]).on_press(Message::DeleteSelectedNote));
            }
            if is_float {
                tab_bar = tab_bar
                    .push(icon_btn(IconKind::Minimize, theme::TEXT_SECONDARY, Message::SetPanelMode(PanelId::Editor, PanelMode::Minimized), theme::btn_ghost, [3, 5]))
                    .push(icon_btn(IconKind::Redock, theme::LCD_TEAL, Message::RedockPanel(PanelId::Editor), theme::btn_ghost, [3, 5]));
            } else {
                tab_bar = tab_bar
                    .push(icon_btn(IconKind::Undock, theme::TEXT_SECONDARY, Message::SetPanelMode(PanelId::Editor, PanelMode::Undocked { x: 260.0, y: 310.0, w: 960.0, h: 420.0 }), theme::btn_ghost, [3, 5]))
                    .push(icon_btn(IconKind::Minimize, theme::TEXT_SECONDARY, Message::SetPanelMode(PanelId::Editor, PanelMode::Minimized), theme::btn_ghost, [3, 5]));
            }

            let helper_bar: Element<'_, Message> = row![
                text(match self.drawer_tab {
                    DrawerTab::PianoRoll => "Piano Roll: Click empty = add note · Drag = move · Drag right edge = resize · Right-click = delete · Middle-click = mute",
                    DrawerTab::Automation => "Automation: Click = add node · Drag = reshape curve · Right-click = delete node",
                    DrawerTab::Instrument => "Smart Controls: Edit active instrument parameters, choose SoundFont presets, or insert/toggle FX on the right",
                })
                .size(9.5)
                .color(theme::TEXT_MUTED),
                space::horizontal(),
                text(&self.notice).size(10).color(theme::ACCENT_YELLOW),
            ]
            .align_y(iced::Alignment::Center)
            .into();

            let drawer_body: Element<'_, Message> = match self.drawer_tab {
                DrawerTab::PianoRoll => {
                    if let Some(tid) = self.selected_track
                        && let Some(track) = self.project.tracks.iter().find(|t| t.id == tid)
                        && let Some(cid) = self.selected_clip
                        && let Some(clip) = track.clips.iter().find(|c| c.id() == cid)
                        && matches!(clip, Clip::Midi { .. })
                    {
                        let drum_pads = match track.instrument.as_ref().map(|d| &d.kind) {
                            Some(DeviceKind::DrumSampler { pads }) => Some(pads.as_slice()),
                            _ => None,
                        };
                        let (lo, hi) = if drum_pads.is_some() {
                            (36, 51)
                        } else {
                            (self.piano_low_pitch, (self.piano_low_pitch + 27).min(108))
                        };
                        let held_pitches = self.kb.held_pitches();
                        Element::from(
                            Canvas::new(PianoRollCanvas {
                                track_id: tid,
                                clip,
                                selected_note: self.selected_note,
                                px_per_beat: 74.0,
                                time_sig: self.project.time_sig,
                                accent: theme::track_color(track.color_index),
                                low_pitch: lo,
                                high_pitch: hi,
                                drum_pads,
                                active_pitches: held_pitches,
                            })
                            .width(Length::Fill)
                            .height(Length::Fill),
                        )
                        .map(Message::PianoRoll)
                    } else {
                        container(text("Select or create a MIDI region on the timeline.").color(theme::TEXT_MUTED))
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
                        let total_beats = self
                            .project
                            .end_tick(&self.tempo_map, DEFAULT_SR)
                            .as_beats_f64()
                            .max(16.0) as f32;
                        let curve_opts = vec![
                            "Linear".to_string(),
                            "Step".to_string(),
                            "EaseIn".to_string(),
                            "EaseOut".to_string(),
                        ];
                        let cur_curve = format!("{:?}", self.auto_curve);
                        let controls = row![
                            text("Target").size(11).color(theme::TEXT_MUTED),
                            pick_list(choices, Some(sel.clone()), Message::SelectAutoTarget)
                                .style(theme::pick_list_style)
                                .menu_style(theme::menu_style)
                                .text_size(11),
                            text("Curve").size(11).color(theme::TEXT_MUTED),
                            pick_list(curve_opts, Some(cur_curve), Message::SelectAutoCurve)
                                .style(theme::pick_list_style)
                                .menu_style(theme::menu_style)
                                .text_size(11),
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
                                total_beats,
                                px_per_beat: 48.0,
                                time_sig: self.project.time_sig,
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
                        let accent = theme::track_color(t.color_index);
                        match &inst.kind {
                            DeviceKind::BuiltinSynth(p) => {
                                let wf_label = SYNTH_WAVEFORMS[p.waveform as usize % SYNTH_WAVEFORMS.len()].to_string();
                                let opts: Vec<String> = SYNTH_WAVEFORMS.iter().map(|s| s.to_string()).collect();
                                let mut card = column![
                                    row![
                                        icon(IconKind::SynthWave, 14.0, accent),
                                        text("SUBTRACTIVE SYNTH").size(11.5).color(theme::TEXT_PRIMARY),
                                    ]
                                    .spacing(6)
                                    .align_y(iced::Alignment::Center),
                                    row![
                                        text("Waveform").width(Length::Fixed(92.0)).size(11).color(theme::TEXT_SECONDARY),
                                        pick_list(opts, Some(wf_label), Message::WaveformSelected)
                                            .style(theme::pick_list_style)
                                            .menu_style(theme::menu_style)
                                            .text_size(11),
                                    ]
                                    .spacing(8)
                                    .align_y(iced::Alignment::Center),
                                ]
                                .spacing(5);
                                for desc in SYNTH_PARAMS.iter().skip(1) {
                                    let val = p.get(desc.id).unwrap_or(desc.default);
                                    let id = desc.id;
                                    card = card.push(
                                        row![
                                            text(desc.name).width(Length::Fixed(92.0)).size(11).color(theme::TEXT_SECONDARY),
                                            slider(desc.min..=desc.max, val, move |v| Message::SynthParamChanged(id, v))
                                                .style(theme::slider_style(accent))
                                                .width(Length::Fill),
                                            container(
                                                text(format!("{val:.1} {}", desc.unit))
                                                    .size(10)
                                                    .color(theme::LCD_TEAL),
                                            )
                                            .padding([2, 6])
                                            .width(Length::Fixed(74.0))
                                            .style(theme::well_style),
                                        ]
                                        .spacing(8)
                                        .align_y(iced::Alignment::Center),
                                    );
                                }
                                left_col = left_col.push(container(card).padding(9).style(theme::card_style));
                            }
                            DeviceKind::DrumSampler { pads } => {
                                let mut card = column![
                                    row![
                                        icon(IconKind::DrumPads, 14.0, accent),
                                        text("16-PAD DRUM SAMPLER").size(11.5).color(theme::TEXT_PRIMARY),
                                        space::horizontal(),
                                        button(text("Acoustic Kit").size(10.5)).style(theme::btn_neutral).padding([4, 8]).on_press(Message::SwitchDrumKit(false)),
                                        button(text("Electronic Kit").size(10.5)).style(theme::btn_neutral).padding([4, 8]).on_press(Message::SwitchDrumKit(true)),
                                    ]
                                    .spacing(6)
                                    .align_y(iced::Alignment::Center),
                                ]
                                .spacing(5);
                                for r in 0..4u8 {
                                    let mut prow = row![].spacing(5);
                                    for c in 0..4u8 {
                                        let pi = r * 4 + c;
                                        let (label, muted) = pads
                                            .iter()
                                            .find(|p| p.index == pi)
                                            .map(|p| (format!("{}: {}", pi + 1, p.name), p.muted))
                                            .unwrap_or_else(|| (format!("Pad {}", pi + 1), false));
                                        let sel = self.selected_drum_pad == pi;
                                        prow = prow.push(
                                            button(text(label).size(10.5))
                                                .style(theme::btn_pad(sel, muted))
                                                .padding([6, 6])
                                                .on_press(Message::TriggerDrumPad(pi))
                                                .width(Length::Fill),
                                        );
                                    }
                                    card = card.push(prow);
                                }
                                if let Some(pad) = pads.iter().find(|p| p.index == self.selected_drum_pad) {
                                    let pi = pad.index;
                                    card = card.push(
                                        row![
                                            text(format!("Pad {} ({}) choke={:?}  |  Keys: 1-8 / Numpad 1-8 · Numpad.+1-8 or Shift+1-8 (9-16) · 9 Switch Kit · A-P", pi + 1, pad.name, pad.choke_group)).size(10).color(theme::TEXT_MUTED),
                                            space::horizontal(),
                                            button(text(if pad.muted { "Unmute" } else { "Mute" }).size(10.5))
                                                .style(theme::btn_mute(pad.muted))
                                                .padding([3, 8])
                                                .on_press(Message::DrumPadToggleMute(pi)),
                                        ]
                                        .spacing(6)
                                        .align_y(iced::Alignment::Center),
                                    );
                                    card = card.push(
                                        row![
                                            text(format!("Gain {:.1}dB", pad.gain_db)).width(Length::Fixed(72.0)).size(10).color(theme::LCD_TEAL),
                                            slider(-48.0..=12.0, pad.gain_db, move |v| Message::DrumPadParamChanged(pi, DrumPadParamId::GainDb as u32, v))
                                                .style(theme::slider_style(accent)),
                                            text(format!("Pan {:+.2}", pad.pan)).width(Length::Fixed(60.0)).size(10).color(theme::TEXT_SECONDARY),
                                            slider(-1.0..=1.0, pad.pan, move |v| Message::DrumPadParamChanged(pi, DrumPadParamId::Pan as u32, v))
                                                .style(theme::slider_style(accent)),
                                            text(format!("Tune {:+.0}st", pad.tune_semitones)).width(Length::Fixed(64.0)).size(10).color(theme::TEXT_SECONDARY),
                                            slider(-24.0..=24.0, pad.tune_semitones, move |v| Message::DrumPadParamChanged(pi, DrumPadParamId::TuneSemitones as u32, v))
                                                .style(theme::slider_style(accent)),
                                        ]
                                        .spacing(6)
                                        .align_y(iced::Alignment::Center),
                                    );
                                }
                                left_col = left_col.push(container(card).padding(9).style(theme::card_style));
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
                                let preset_choices: Vec<SfPresetChoice> = kits::SOUNDFONT_PRESETS
                                    .iter()
                                    .map(|&(name, b, p)| SfPresetChoice { name: name.to_string(), bank: b, program: p })
                                    .collect();
                                let cur_preset = SfPresetChoice {
                                    name: kits::soundfont_preset_name(*bank, *program),
                                    bank: *bank,
                                    program: *program,
                                };
                                let mut card = column![
                                    row![
                                        icon(IconKind::SoundFontKeys, 14.0, accent),
                                        text("SOUNDFONT PLAYER (SF2)").size(11.5).color(theme::TEXT_PRIMARY),
                                        space::horizontal(),
                                        button(text("Load .sf2").size(10.5)).style(theme::btn_neutral).padding([4, 8]).on_press(Message::LoadCustomSoundFont),
                                    ]
                                    .spacing(6)
                                    .align_y(iced::Alignment::Center),
                                    row![
                                        text("Preset").size(11).color(theme::TEXT_SECONDARY),
                                        pick_list(preset_choices, Some(cur_preset), Message::SelectSoundFontPreset)
                                            .style(theme::pick_list_style)
                                            .menu_style(theme::menu_style)
                                            .text_size(11)
                                            .width(Length::Fixed(180.0)),
                                        container(text(format!("B{bank}:P{program}")).size(10.5).color(theme::LCD_TEAL)).padding([3, 7]).style(theme::well_style),
                                        button(text("-").size(10.5)).style(theme::btn_control).padding([3, 6]).on_press(Message::SoundFontProgramChanged(program.saturating_sub(1))),
                                        button(text("+").size(10.5)).style(theme::btn_control).padding([3, 6]).on_press(Message::SoundFontProgramChanged(program.saturating_add(1).min(127))),
                                    ]
                                    .spacing(5)
                                    .align_y(iced::Alignment::Center),
                                ]
                                .spacing(6);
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
                                    card = card.push(
                                        row![
                                            text(desc.name).width(Length::Fixed(104.0)).size(11).color(theme::TEXT_SECONDARY),
                                            slider(desc.min..=desc.max, *val, move |v| Message::SoundFontParamChanged(id, v))
                                                .style(theme::slider_style(accent)),
                                            container(text(format!("{val:.1}")).size(10).color(theme::LCD_TEAL))
                                                .padding([2, 6])
                                                .width(Length::Fixed(48.0))
                                                .style(theme::well_style),
                                        ]
                                        .spacing(6)
                                        .align_y(iced::Alignment::Center),
                                    );
                                }
                                left_col = left_col.push(container(card).padding(9).style(theme::card_style));
                            }
                            DeviceKind::Clap { plugin_name, .. } => {
                                let dev_id = inst.id;
                                let ed_open = self.clap_instances.get(&dev_id).is_some_and(|c| c.is_editor_open());
                                let loaded = self.clap_instances.contains_key(&dev_id);
                                let mut card = column![
                                    row![
                                        icon(IconKind::ClapPlug, 14.0, if loaded { theme::LCD_TEAL } else { theme::ACCENT_RED }),
                                        text(format!("CLAP: {plugin_name}")).size(11.5).color(if loaded {
                                            theme::TEXT_PRIMARY
                                        } else {
                                            theme::ACCENT_RED
                                        }),
                                        space::horizontal(),
                                        icon_label_btn(
                                            IconKind::ExternalUi,
                                            if ed_open { "Close Window" } else { "Pop-out UI" },
                                            if ed_open { iced::Color::WHITE } else { theme::TEXT_PRIMARY },
                                            Message::ToggleClapEditor(dev_id),
                                            if ed_open { theme::btn_blue } else { theme::btn_neutral },
                                        ),
                                        button(text("Save State").size(10.5))
                                            .style(theme::btn_neutral)
                                            .padding([5, 8])
                                            .on_press(Message::SaveClapStates),
                                    ]
                                    .spacing(6)
                                    .align_y(iced::Alignment::Center),
                                    text("X11 CLAP plugins float in a separate window while audio runs inside Anti-Logic.")
                                        .size(9.5)
                                        .color(theme::TEXT_MUTED),
                                ]
                                .spacing(5);
                                if !loaded {
                                    card = card.push(
                                        text("Plugin missing — saved state preserved safely.").size(10.5).color(theme::ACCENT_YELLOW),
                                    );
                                } else if let Some(params) = self.clap_params.get(&dev_id) {
                                    let q = self.clap_param_filter.trim().to_lowercase();
                                    let filtered: Vec<&ClapParamInfo> = params
                                        .iter()
                                        .filter(|p| q.is_empty() || p.name.to_lowercase().contains(&q))
                                        .collect();
                                    let show_limit = if self.clap_show_all_params { filtered.len() } else { 12 };
                                    card = card.push(
                                        row![
                                            text_input("Filter params...", &self.clap_param_filter)
                                                .style(theme::text_input_style)
                                                .on_input(Message::ClapFilterChanged)
                                                .on_submit(Message::ClapFilterSubmit)
                                                .size(10.5)
                                                .padding([3, 7])
                                                .width(Length::Fill),
                                            button(text("Clear").size(9.5))
                                                .style(theme::btn_ghost)
                                                .padding([3, 6])
                                                .on_press(Message::ClearClapFilter),
                                            button(text(if self.clap_show_all_params {
                                                "Top 12".to_string()
                                            } else {
                                                format!("All ({})", filtered.len())
                                            }).size(9.5))
                                                .style(theme::btn_control)
                                                .padding([3, 7])
                                                .on_press(Message::ToggleClapShowAll),
                                        ]
                                        .spacing(4)
                                        .align_y(iced::Alignment::Center),
                                    );
                                    for p in filtered.into_iter().take(show_limit) {
                                        let pid = p.id;
                                        card = card.push(
                                            row![
                                                text(&p.name).width(Length::Fixed(130.0)).size(10.5).color(theme::TEXT_SECONDARY),
                                                slider(p.min as f32..=p.max as f32, p.current as f32, move |v| Message::ClapParamChanged(dev_id, pid, v))
                                                    .style(theme::slider_style(accent)),
                                                container(text(format!("{:.2}", p.current)).size(9.5).color(theme::LCD_TEAL))
                                                    .padding([2, 5])
                                                    .width(Length::Fixed(52.0))
                                                    .style(theme::well_style),
                                            ]
                                            .spacing(6)
                                            .align_y(iced::Alignment::Center),
                                        );
                                    }
                                }
                                left_col = left_col.push(container(card).padding(9).style(theme::card_style));
                            }
                            _ => {
                                left_col = left_col.push(text(inst.display_name()).size(12));
                            }
                        }
                    } else {
                        left_col = left_col.push(
                            container(text("Audio Track — insert effects on the right.").size(11.5).color(theme::TEXT_MUTED))
                                .padding(12)
                                .style(theme::card_style),
                        );
                    }

                    // Right column: Track FX | Master Bus scope switcher + always-visible CLAP card
                    let mut fx_col = column![
                        row![
                            icon(IconKind::SmartControls, 13.0, theme::LCD_TEAL),
                            text(if self.fx_scope_master { "MASTER BUS FX" } else { "TRACK INSERT FX" })
                                .size(11.5)
                                .color(theme::TEXT_PRIMARY),
                            space::horizontal(),
                            button(text("Track").size(10))
                                .style(theme::btn_tab(!self.fx_scope_master))
                                .padding([3, 8])
                                .on_press(Message::SetFxScopeMaster(false)),
                            button(text("Master").size(10))
                                .style(theme::btn_tab(self.fx_scope_master))
                                .padding([3, 8])
                                .on_press(Message::SetFxScopeMaster(true)),
                        ]
                        .spacing(4)
                        .align_y(iced::Alignment::Center),
                    ]
                    .spacing(6)
                    .width(Length::FillPortion(2));

                    if self.fx_scope_master {
                        fx_col = fx_col
                            .push(
                                container(
                                    column![
                                        row![
                                            text("MASTER GAIN").size(9).color(theme::TEXT_MUTED),
                                            space::horizontal(),
                                            text(format!("{:+.1} dB", self.project.master.gain_db)).size(10).color(theme::LCD_TEAL),
                                        ],
                                        slider(-24.0..=6.0, self.project.master.gain_db, Message::MasterGainChanged)
                                            .step(0.5_f32)
                                            .style(theme::fader_style),
                                        row![
                                            text("MASTER PAN").size(9).color(theme::TEXT_MUTED),
                                            space::horizontal(),
                                            text(format!("{:+.2}", self.project.master.pan)).size(10).color(theme::TEXT_SECONDARY),
                                        ],
                                        slider(-1.0..=1.0, self.project.master.pan, Message::MasterPanChanged)
                                            .step(0.01_f32)
                                            .style(theme::slider_style(theme::LCD_TEAL)),
                                    ]
                                    .spacing(4),
                                )
                                .padding(8)
                                .style(theme::card_style),
                            )
                            .push(
                                row![
                                    button(text("+Filt").size(10)).style(theme::btn_neutral).padding([4, 7]).on_press(Message::AddMasterEffect(EffectParams::default_filter())),
                                    button(text("+EQ").size(10)).style(theme::btn_neutral).padding([4, 7]).on_press(Message::AddMasterEffect(EffectParams::default_eq())),
                                    button(text("+Cmp").size(10)).style(theme::btn_neutral).padding([4, 7]).on_press(Message::AddMasterEffect(EffectParams::default_compressor())),
                                    button(text("+Dly").size(10)).style(theme::btn_neutral).padding([4, 7]).on_press(Message::AddMasterEffect(EffectParams::default_delay())),
                                    button(text("+Rev").size(10)).style(theme::btn_neutral).padding([4, 7]).on_press(Message::AddMasterEffect(EffectParams::default_reverb())),
                                    button(text("+Drv").size(10)).style(theme::btn_neutral).padding([4, 7]).on_press(Message::AddMasterEffect(EffectParams::default_drive())),
                                ]
                                .spacing(3),
                            );
                        for fx in &self.project.master.effects {
                            let fx_id = fx.id;
                            match &fx.kind {
                                DeviceKind::BuiltinEffect(params) => {
                                    let mut card = column![
                                        row![
                                            icon_btn(
                                                IconKind::Power,
                                                if fx.bypassed { theme::TEXT_MUTED } else { iced::Color::WHITE },
                                                Message::ToggleMasterEffectBypass(fx_id),
                                                if fx.bypassed { theme::btn_neutral } else { theme::btn_green },
                                                [3, 5],
                                            ),
                                            text(params.kind_name()).size(11.5).color(if fx.bypassed { theme::TEXT_MUTED } else { theme::TEXT_PRIMARY }),
                                            space::horizontal(),
                                            icon_btn(IconKind::Close, theme::TEXT_SECONDARY, Message::RemoveMasterEffect(fx_id), theme::btn_ghost, [3, 5]),
                                        ]
                                        .spacing(6)
                                        .align_y(iced::Alignment::Center),
                                    ]
                                    .spacing(4);
                                    for d in params.descriptors() {
                                        let val = params.get(d.id).unwrap_or(d.default);
                                        let pid = d.id;
                                        card = card.push(
                                            row![
                                                text(d.name).width(Length::Fixed(78.0)).size(10).color(theme::TEXT_SECONDARY),
                                                slider(d.min..=d.max, val, move |v| Message::MasterEffectParamChanged(fx_id, pid, v))
                                                    .style(theme::slider_style(theme::ACCENT_YELLOW)),
                                                container(text(format!("{val:.1}")).size(9.5).color(theme::LCD_TEAL))
                                                    .padding([1, 4])
                                                    .width(Length::Fixed(46.0))
                                                    .style(theme::well_style),
                                            ]
                                            .spacing(5)
                                            .align_y(iced::Alignment::Center),
                                        );
                                    }
                                    fx_col = fx_col.push(container(card).padding(8).style(theme::card_style));
                                }
                                DeviceKind::Clap { plugin_name, .. } => {
                                    let ed_open = self.clap_instances.get(&fx_id).is_some_and(|c| c.is_editor_open());
                                    let loaded = self.clap_instances.contains_key(&fx_id);
                                    let mut card = column![
                                        row![
                                            icon_btn(
                                                IconKind::Power,
                                                if fx.bypassed { theme::TEXT_MUTED } else { iced::Color::WHITE },
                                                Message::ToggleMasterEffectBypass(fx_id),
                                                if fx.bypassed { theme::btn_neutral } else { theme::btn_green },
                                                [3, 5],
                                            ),
                                            text(format!("CLAP: {plugin_name}")).size(11).color(if loaded { theme::TEXT_PRIMARY } else { theme::ACCENT_RED }),
                                            space::horizontal(),
                                            icon_btn(IconKind::ExternalUi, if ed_open { iced::Color::WHITE } else { theme::TEXT_PRIMARY }, Message::ToggleClapEditor(fx_id), if ed_open { theme::btn_blue } else { theme::btn_neutral }, [3, 5]),
                                            icon_btn(IconKind::Close, theme::TEXT_SECONDARY, Message::RemoveMasterEffect(fx_id), theme::btn_ghost, [3, 5]),
                                        ]
                                        .spacing(4)
                                        .align_y(iced::Alignment::Center),
                                    ]
                                    .spacing(4);
                                    if !loaded {
                                        card = card.push(text("Missing — state preserved").size(10).color(theme::ACCENT_YELLOW));
                                    } else if let Some(params) = self.clap_params.get(&fx_id) {
                                        for p in params.iter().take(6) {
                                            let pid = p.id;
                                            card = card.push(
                                                row![
                                                    text(&p.name).width(Length::Fixed(86.0)).size(10).color(theme::TEXT_SECONDARY),
                                                    slider(p.min as f32..=p.max as f32, p.current as f32, move |v| Message::ClapParamChanged(fx_id, pid, v))
                                                        .style(theme::slider_style(theme::LCD_TEAL)),
                                                    container(text(format!("{:.2}", p.current)).size(9.5).color(theme::LCD_TEAL))
                                                        .padding([1, 4])
                                                        .width(Length::Fixed(44.0))
                                                        .style(theme::well_style),
                                                ]
                                                .spacing(4)
                                                .align_y(iced::Alignment::Center),
                                            );
                                        }
                                    }
                                    fx_col = fx_col.push(container(card).padding(8).style(theme::card_style));
                                }
                                _ => {}
                            }
                        }
                    } else {
                        fx_col = fx_col.push(
                            row![
                                button(text("+Filt").size(10)).style(theme::btn_neutral).padding([4, 7]).on_press(Message::AddBuiltinEffect(EffectParams::default_filter())),
                                button(text("+EQ").size(10)).style(theme::btn_neutral).padding([4, 7]).on_press(Message::AddBuiltinEffect(EffectParams::default_eq())),
                                button(text("+Cmp").size(10)).style(theme::btn_neutral).padding([4, 7]).on_press(Message::AddBuiltinEffect(EffectParams::default_compressor())),
                                button(text("+Dly").size(10)).style(theme::btn_neutral).padding([4, 7]).on_press(Message::AddBuiltinEffect(EffectParams::default_delay())),
                                button(text("+Rev").size(10)).style(theme::btn_neutral).padding([4, 7]).on_press(Message::AddBuiltinEffect(EffectParams::default_reverb())),
                                button(text("+Drv").size(10)).style(theme::btn_neutral).padding([4, 7]).on_press(Message::AddBuiltinEffect(EffectParams::default_drive())),
                            ]
                            .spacing(3),
                        );

                        if let Some(t) = sel_track {
                            for fx in &t.strip.effects {
                                let fx_id = fx.id;
                                match &fx.kind {
                                    DeviceKind::BuiltinEffect(params) => {
                                        let mut card = column![
                                            row![
                                                icon_btn(
                                                    IconKind::Power,
                                                    if fx.bypassed { theme::TEXT_MUTED } else { iced::Color::WHITE },
                                                    Message::ToggleEffectBypass(fx_id),
                                                    if fx.bypassed { theme::btn_neutral } else { theme::btn_green },
                                                    [3, 5],
                                                ),
                                                text(params.kind_name()).size(11.5).color(if fx.bypassed {
                                                    theme::TEXT_MUTED
                                                } else {
                                                    theme::TEXT_PRIMARY
                                                }),
                                                space::horizontal(),
                                                icon_btn(IconKind::Close, theme::TEXT_SECONDARY, Message::RemoveEffect(fx_id), theme::btn_ghost, [3, 5]),
                                            ]
                                            .spacing(6)
                                            .align_y(iced::Alignment::Center),
                                        ]
                                        .spacing(4);
                                        for d in params.descriptors() {
                                            let val = params.get(d.id).unwrap_or(d.default);
                                            let pid = d.id;
                                            card = card.push(
                                                row![
                                                    text(d.name).width(Length::Fixed(78.0)).size(10).color(theme::TEXT_SECONDARY),
                                                    slider(d.min..=d.max, val, move |v| Message::EffectParamChanged(fx_id, pid, v))
                                                        .style(theme::slider_style(theme::ACCENT_BLUE)),
                                                    container(text(format!("{val:.1}")).size(9.5).color(theme::LCD_TEAL))
                                                        .padding([1, 4])
                                                        .width(Length::Fixed(46.0))
                                                        .style(theme::well_style),
                                                ]
                                                .spacing(5)
                                                .align_y(iced::Alignment::Center),
                                            );
                                        }
                                        fx_col = fx_col.push(container(card).padding(8).style(theme::card_style));
                                    }
                                    DeviceKind::Clap { plugin_name, .. } => {
                                        let ed_open = self.clap_instances.get(&fx_id).is_some_and(|c| c.is_editor_open());
                                        let loaded = self.clap_instances.contains_key(&fx_id);
                                        let mut card = column![
                                            row![
                                                icon_btn(
                                                    IconKind::Power,
                                                    if fx.bypassed { theme::TEXT_MUTED } else { iced::Color::WHITE },
                                                    Message::ToggleEffectBypass(fx_id),
                                                    if fx.bypassed { theme::btn_neutral } else { theme::btn_green },
                                                    [3, 5],
                                                ),
                                                text(format!("CLAP: {plugin_name}")).size(11).color(if loaded {
                                                    theme::TEXT_PRIMARY
                                                } else {
                                                    theme::ACCENT_RED
                                                }),
                                                space::horizontal(),
                                                icon_btn(
                                                    IconKind::ExternalUi,
                                                    if ed_open { iced::Color::WHITE } else { theme::TEXT_PRIMARY },
                                                    Message::ToggleClapEditor(fx_id),
                                                    if ed_open { theme::btn_blue } else { theme::btn_neutral },
                                                    [3, 5],
                                                ),
                                                icon_btn(IconKind::Close, theme::TEXT_SECONDARY, Message::RemoveEffect(fx_id), theme::btn_ghost, [3, 5]),
                                            ]
                                            .spacing(4)
                                            .align_y(iced::Alignment::Center),
                                        ]
                                        .spacing(4);
                                        if !loaded {
                                            card = card.push(text("Missing — state preserved").size(10).color(theme::ACCENT_YELLOW));
                                        } else if let Some(params) = self.clap_params.get(&fx_id) {
                                            for p in params.iter().take(6) {
                                                let pid = p.id;
                                                card = card.push(
                                                    row![
                                                        text(&p.name).width(Length::Fixed(86.0)).size(10).color(theme::TEXT_SECONDARY),
                                                        slider(p.min as f32..=p.max as f32, p.current as f32, move |v| Message::ClapParamChanged(fx_id, pid, v))
                                                            .style(theme::slider_style(theme::LCD_TEAL)),
                                                        container(text(format!("{:.2}", p.current)).size(9.5).color(theme::LCD_TEAL))
                                                            .padding([1, 4])
                                                            .width(Length::Fixed(44.0))
                                                            .style(theme::well_style),
                                                    ]
                                                    .spacing(4)
                                                    .align_y(iced::Alignment::Center),
                                                );
                                            }
                                        }
                                        fx_col = fx_col.push(container(card).padding(8).style(theme::card_style));
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }

                    // Always-visible CLAP Plugins card (no hidden dropdowns!)
                    let mut clap_card = column![
                        row![
                            icon(IconKind::ClapPlug, 12.0, theme::LCD_TEAL),
                            text(if self.scanned_plugins.is_empty() {
                                "CLAP PLUGINS".to_string()
                            } else {
                                format!("CLAP PLUGINS ({})", self.scanned_plugins.len())
                            })
                            .size(10.5)
                            .color(theme::TEXT_PRIMARY),
                            space::horizontal(),
                            button(text(if self.scanned_plugins.is_empty() { "Scan..." } else { "Browse..." }).size(10))
                                .style(theme::btn_control)
                                .padding([3, 8])
                                .on_press(Message::ToggleClapBrowser),
                        ]
                        .spacing(5)
                        .align_y(iced::Alignment::Center),
                    ]
                    .spacing(5);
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
                            clap_card = clap_card.push(
                                pick_list(clap_insts, None::<ClapChoice>, Message::AddClapInstrument)
                                    .style(theme::pick_list_style)
                                    .menu_style(theme::menu_style)
                                    .text_size(10.5)
                                    .placeholder("+ Add CLAP Instrument Track...")
                                    .width(Length::Fill),
                            );
                        }
                        if !clap_fxs.is_empty() {
                            clap_card = clap_card.push(
                                pick_list(clap_fxs, None::<ClapChoice>, if self.fx_scope_master { Message::AddClapMasterEffect } else { Message::AddClapEffect })
                                    .style(theme::pick_list_style)
                                    .menu_style(theme::menu_style)
                                    .text_size(10.5)
                                    .placeholder(if self.fx_scope_master { "+ Add Master CLAP Effect..." } else { "+ Add Track CLAP Effect..." })
                                    .width(Length::Fill),
                            );
                        }
                    } else {
                        clap_card = clap_card.push(
                            text("Click Scan... to discover installed CLAP synths & effects.").size(9.5).color(theme::TEXT_MUTED),
                        );
                    }
                    fx_col = fx_col.push(container(clap_card).padding(8).style(theme::well_style));

                    row![
                        scrollable(container(left_col).padding([0, 10]))
                            .style(theme::scrollable_style)
                            .height(Length::Fill)
                            .width(Length::FillPortion(3)),
                        scrollable(container(fx_col).padding([0, 10]))
                            .style(theme::scrollable_style)
                            .height(Length::Fill)
                            .width(Length::FillPortion(2)),
                    ]
                    .spacing(10)
                    .height(Length::Fill)
                    .into()
                }
            };

            container(column![tab_bar, helper_bar, drawer_body].spacing(5))
                .padding(7)
                .width(Length::Fill)
                .height(Length::Fill)
                .style(theme::panel_style)
                .into()
        };

        // Compose docked center column with draggable horizontal splitter
        if editor_docked {
            let h_splitter = mouse_area(
                container(
                    row![
                        space::horizontal(),
                        container(space::horizontal().width(44))
                            .width(Length::Fixed(44.0))
                            .height(Length::Fixed(3.0))
                            .style(theme::divider_v_style),
                        space::horizontal(),
                    ]
                    .align_y(iced::Alignment::Center),
                )
                .width(Length::Fill)
                .height(Length::Fixed(7.0))
                .align_y(iced::Alignment::Center),
            )
            .on_press(Message::BeginDrag(DragHandle::EditorSplit))
            .interaction(mouse::Interaction::ResizingVertically);

            center_col = center_col.push(h_splitter).push(
                container(build_editor_panel(false))
                    .width(Length::Fill)
                    .height(Length::FillPortion(ed_portion)),
            );
        }

        // Compose docked workspace with draggable vertical splitter
        let insp_docked = self.inspector_open && matches!(self.inspector_mode, PanelMode::Docked);
        let workspace: Element<'_, Message> = if insp_docked {
            let v_splitter = mouse_area(
                container(
                    column![
                        space::vertical(),
                        container(space::vertical().height(44))
                            .width(Length::Fixed(3.0))
                            .height(Length::Fixed(44.0))
                            .style(theme::divider_v_style),
                        space::vertical(),
                    ]
                    .align_x(iced::Alignment::Center),
                )
                .width(Length::Fixed(7.0))
                .height(Length::Fill)
                .align_x(iced::Alignment::Center),
            )
            .on_press(Message::BeginDrag(DragHandle::InspectorSplit))
            .interaction(mouse::Interaction::ResizingHorizontally);

            row![
                container(inspector_inner.take().unwrap()).width(Length::Fixed(self.inspector_w)).height(Length::Fill),
                v_splitter,
                center_col,
            ]
            .padding(7)
            .height(Length::Fill)
            .into()
        } else {
            row![center_col].padding(7).height(Length::Fill).into()
        };

        // Collapsed bottom dock rail when any panel is minimized
        let insp_min = self.inspector_open && matches!(self.inspector_mode, PanelMode::Minimized);
        let ed_min = self.drawer_open && matches!(self.editor_mode, PanelMode::Minimized);
        let mut base_col = column![topbar, workspace].height(Length::Fill);
        if self.keys_strip_open {
            let strip_accent = sel_track
                .map(|t| theme::track_color(t.color_index))
                .unwrap_or(theme::ACCENT_BLUE);
            let drum_labels = sel_track.and_then(|t| match t.instrument.as_ref().map(|d| &d.kind) {
                Some(DeviceKind::DrumSampler { pads }) => {
                    let mut v = vec![String::new(); 16];
                    for p in pads {
                        if (p.index as usize) < 16 {
                            v[p.index as usize] = p.name.clone();
                        }
                    }
                    Some(v)
                }
                _ => None,
            });
            let held_now = self.kb.held_pitches();
            base_col = base_col.push(
                container(
                    Element::from(
                        Canvas::new(KeysStripCanvas {
                            octave: self.kb.octave,
                            velocity: self.kb.velocity,
                            held_pitches: held_now,
                            accent: strip_accent,
                            drum_labels,
                        })
                        .width(Length::Fill)
                        .height(Length::Fixed(62.0)),
                    )
                    .map(Message::KeysStrip),
                )
                .padding([2, 8])
                .width(Length::Fill)
                .style(theme::topbar_style),
            );
        }
        if insp_min || ed_min {
            let mut rail = row![text("DOCK:").size(9.5).color(theme::TEXT_MUTED)].spacing(6).align_y(iced::Alignment::Center);
            if insp_min {
                rail = rail.push(icon_label_btn(IconKind::Redock, "Restore Inspector", theme::LCD_TEAL, Message::RedockPanel(PanelId::Inspector), theme::btn_control));
            }
            if ed_min {
                rail = rail.push(icon_label_btn(IconKind::Redock, "Restore Editor", theme::LCD_TEAL, Message::RedockPanel(PanelId::Editor), theme::btn_control));
            }
            rail = rail.push(space::horizontal());
            if !self.notice.is_empty() {
                rail = rail.push(text(&self.notice).size(9.5).color(theme::ACCENT_YELLOW));
            }
            base_col = base_col.push(
                container(rail)
                    .padding([4, 12])
                    .width(Length::Fill)
                    .style(theme::topbar_style),
            );
        }

        // Layer floating undocked panels + interactive Manual overlay using Stack
        let mut layers = Stack::new().push(
            container(base_col)
                .width(Length::Fill)
                .height(Length::Fill)
                .style(theme::root_style),
        );

        if self.inspector_open
            && let PanelMode::Undocked { x, y, w, h } = self.inspector_mode
        {
            let resize_corner = mouse_area(
                container(text("◢").size(9).color(theme::TEXT_MUTED)).padding([0, 3]),
            )
            .on_press(Message::BeginDrag(DragHandle::FloatResize(PanelId::Inspector)))
            .interaction(mouse::Interaction::ResizingDiagonallyDown);
            let floating = container(column![
                container(inspector_inner.take().unwrap()).width(Length::Fixed(w)).height(Length::Fixed(h)),
                row![space::horizontal(), resize_corner],
            ])
            .style(theme::root_style);
            layers = layers.push(
                column![
                    space::vertical().height(Length::Fixed(y)),
                    row![space::horizontal().width(Length::Fixed(x)), floating, space::horizontal()],
                    space::vertical(),
                ]
                .width(Length::Fill)
                .height(Length::Fill),
            );
        }

        if self.drawer_open
            && let PanelMode::Undocked { x, y, w, h } = self.editor_mode
        {
            let resize_corner = mouse_area(
                container(text("◢").size(9).color(theme::TEXT_MUTED)).padding([0, 3]),
            )
            .on_press(Message::BeginDrag(DragHandle::FloatResize(PanelId::Editor)))
            .interaction(mouse::Interaction::ResizingDiagonallyDown);
            let floating = container(column![
                container(build_editor_panel(true)).width(Length::Fixed(w)).height(Length::Fixed(h)),
                row![space::horizontal(), resize_corner],
            ])
            .style(theme::root_style);
            layers = layers.push(
                column![
                    space::vertical().height(Length::Fixed(y)),
                    row![space::horizontal().width(Length::Fixed(x)), floating, space::horizontal()],
                    space::vertical(),
                ]
                .width(Length::Fill)
                .height(Length::Fill),
            );
        }

        if self.clap_browser_open {
            let has_track = self.selected_track.is_some();
            layers = layers.push(
                container(clap_browser::render_clap_browser(
                    &self.scanned_plugins,
                    has_track,
                    Message::ScanClapPlugins,
                    Message::ToggleClapBrowser,
                    |id, name| Message::AddClapInstrument(ClapChoice { id, name }),
                    |id, name| Message::SwitchTrackInstrument(InstrumentChoice::Clap(ClapChoice { id, name })),
                    |id, name| Message::AddClapEffect(ClapChoice { id, name }),
                    |id, name| Message::AddClapMasterEffect(ClapChoice { id, name }),
                ))
                .width(Length::Fill)
                .height(Length::Fill)
                .center_x(Length::Fill)
                .center_y(Length::Fill)
                .style(|_| container::Style {
                    background: Some(iced::Background::Color(iced::Color::from_rgba(0.0, 0.0, 0.0, 0.52))),
                    ..Default::default()
                }),
            );
        }

        if self.manual_open {
            layers = layers.push(
                container(manual::render_manual(
                    self.manual_section,
                    Message::SelectManualSection,
                    Message::ToggleManual,
                ))
                .width(Length::Fill)
                .height(Length::Fill)
                .center_x(Length::Fill)
                .center_y(Length::Fill)
                .style(|_| container::Style {
                    background: Some(iced::Background::Color(iced::Color::from_rgba(0.0, 0.0, 0.0, 0.52))),
                    ..Default::default()
                }),
            );
        }

        layers.into()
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

fn run_headless_bounce(folder: &std::path::Path, out_wav: &std::path::Path) -> Result<(), String> {
    let loaded = project_io::load_project_folder(folder)?;
    if !loaded.missing_assets.is_empty() {
        eprintln!("Warning: missing assets: {}", loaded.missing_assets.join(", "));
    }
    let mut audio_assets = HashMap::new();
    let mut soundfonts = HashMap::new();
    for asset in &loaded.project.assets {
        if let Some(path) = project_io::resolve_asset_path(&loaded.folder, &asset.location) {
            match asset.kind {
                AssetKind::Audio { .. } => {
                    let dec = audio_files::decode_audio_file(&path, DEFAULT_SR)?;
                    audio_assets.insert(asset.id, dec.buffer);
                }
                AssetKind::SoundFont => {
                    let sf = audio_files::load_soundfont(&path)?;
                    soundfonts.insert(asset.id, sf);
                }
            }
        }
    }
    let rep = audio_files::bounce_project_to_wav(
        &loaded.project,
        &audio_assets,
        &soundfonts,
        &HashMap::new(),
        out_wav,
        DEFAULT_SR,
        2.0,
    )?;
    let peak_db = if rep.peak > 1e-5 { 20.0 * rep.peak.log10() } else { -100.0 };
    let rms_db = if rep.rms > 1e-5 { 20.0 * rep.rms.log10() } else { -100.0 };
    println!(
        "bounced {:.2}s ({} frames @ {}Hz) -> {} | peak={peak_db:.2} dBFS rms={rms_db:.2} dBFS",
        rep.frames as f64 / rep.sample_rate as f64,
        rep.frames,
        rep.sample_rate,
        out_wav.display()
    );
    Ok(())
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
        icon: iced::window::icon::from_rgba(
            include_bytes!("../../../assets/branding/icon-64.rgba").to_vec(),
            64,
            64,
        )
        .ok(),
        ..Default::default()
    };
    win.platform_specific.application_id = "anti-logic".to_string();

    iced::application(
        move || TaktApp::new_with_open(open_folder.clone()),
        TaktApp::update,
        TaktApp::view,
    )
    .title("Anti-Logic")
    .subscription(TaktApp::subscription)
    .window(win)
    .theme(|_: &TaktApp| theme::takt_theme())
    .run()
}
