//! Shared UI message, panel layout, and picker choice types for Anti-Logic.

use crate::automation_view::AutomationMsg;
use crate::keys_strip::KeysStripMsg;
use crate::manual;
use crate::piano_roll::PianoRollMsg;
use crate::timeline::TimelineMsg;
use daw_core::{ClipId, DeviceId, EffectParams, ParamId, TrackId};
use iced::event::Event;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DrawerTab {
    PianoRoll,
    Automation,
    Instrument,
    Mixer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AutomationScope {
    Track,
    Clip,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AutoTargetChoice {
    pub(crate) label: String,
    pub(crate) target: ParamId,
    pub(crate) min_bits: u32,
    pub(crate) max_bits: u32,
}

impl std::fmt::Display for AutoTargetChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label)
    }
}

/// What plays the sound: Windows itself, or the ASIO driver of this name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SoundOutput(pub(crate) Option<String>);

impl std::fmt::Display for SoundOutput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.0 {
            None => f.write_str("Windows sound (standard)"),
            Some(driver) => write!(f, "ASIO: {driver}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClapChoice {
    pub(crate) id: String,
    pub(crate) name: String,
}

impl std::fmt::Display for ClapChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.name)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PanelId {
    Inspector,
    Editor,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum PanelMode {
    Docked,
    Undocked { x: f32, y: f32, w: f32, h: f32 },
    Minimized,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DragHandle {
    None,
    InspectorSplit,
    EditorSplit,
    FloatMove(PanelId),
    FloatResize(PanelId),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TrackAddChoice {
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
            Self::Clap(c) => write!(f, "Plugin: {}", c.name),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum InstrumentChoice {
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
            Self::Clap(c) => write!(f, "Plugin: {}", c.name),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SfPresetChoice {
    pub(crate) name: String,
    pub(crate) bank: u16,
    pub(crate) program: u8,
}

impl std::fmt::Display for SfPresetChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.name)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum SettingsTab {
    #[default]
    Audio,
    Paths,
    Shortcuts,
    Layouts,
    Neural,
}

impl SettingsTab {
    pub(crate) const ALL: &'static [Self] = &[
        Self::Audio,
        Self::Paths,
        Self::Shortcuts,
        Self::Layouts,
        Self::Neural,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Audio => "Audio & Theme",
            Self::Paths => "Folders & Plugins",
            Self::Shortcuts => "Hotkeys",
            Self::Layouts => "Layouts",
            Self::Neural => "Advanced / AI",
        }
    }
}

pub(crate) const TEXT_INPUT_IDS: [&str; 4] = [
    "bpm_input",
    "track_name_input",
    "clap_param_filter",
    "plugin_search_input",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PendingDiscardAction {
    Quit,
    NewProject(crate::templates::Template),
    OpenDialog,
    OpenRecent(std::path::PathBuf),
    StartTour,
}

#[derive(Debug, Clone)]
pub(crate) enum Message {
    // Transport
    Rewind,
    TogglePlay,
    Stop,
    ToggleRecord,
    ToggleLoopRecord,
    ToggleLoop,
    ToggleLooperBar,
    SetLooperBars(u8),
    ToggleMicBar,
    ToggleMicArm,
    RefreshMicDevices,
    SelectMicDevice(String),
    SetMicGainDb(f32),
    SetMicLatencyOffsetMs(f32),
    ToggleMicMonitor,
    ToggleMetronome,
    CycleTimeSig,
    CycleQuantizeGrid,
    QuantizeActiveClip,
    ClearActiveLoopClip,
    ClearLoop,
    ToggleSettings,
    SetConfigSampleRate(u32),
    SetConfigBufferSize(u32),
    SetSoundOutput(SoundOutput),
    PickExportDir,
    PluginPathDraftChanged(String),
    AddCustomPluginDir,
    RemoveCustomPluginDir(std::path::PathBuf),
    CopyBridgeToken,
    LayoutNameDraftChanged(String),
    SaveCurrentLayout,
    LoadSavedLayout(String),
    DeleteSavedLayout(String),
    Panic,
    BpmInputChanged(String),
    BpmCommit,
    // Project I/O & Undo
    NewProject(crate::templates::Template),
    OpenProject,
    SaveProject,
    SaveProjectAs,
    ToggleRecentMenu,
    OpenRecentProject(std::path::PathBuf),
    RemoveRecentProject(std::path::PathBuf),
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
    SelectDrumBankKit { bank_b: bool, kit_id: String },
    ToggleDrumBank,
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
    DuplicateTrack(TrackId),
    DeleteTrack(TrackId),
    TrackNameChanged(String),
    TrackNameCommit,
    TrackGainChanged(f32),
    TrackPanChanged(f32),
    ToggleMute(TrackId),
    ToggleSolo(TrackId),
    ToggleTrackLock(TrackId),
    ToggleTrackArm(TrackId),
    ToggleClipLoop(TrackId, daw_core::ClipId),
    ToggleSelectedClipLoop,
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
    ToggleFreePlugins,
    InstallFreePlugin(&'static str),
    ToggleClapBrowser,
    AddClapInstrument(ClapChoice),
    AddClapEffect(ClapChoice),
    AddClapMasterEffect(ClapChoice),
    ToggleClapEditor(DeviceId),
    ClapParamChanged(DeviceId, u32, f32),
    ClapFilterChanged(String),
    ClearClapFilter,
    ClapFilterSubmit,
    PluginBrowserSearchChanged(String),
    PluginBrowserSearchSubmit,
    ClearPluginBrowserSearch,
    PluginBrowserFormatSelected(Option<daw_core::PluginFormat>),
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
    PianoZoomIn,
    PianoZoomOut,
    PianoZoomFit,
    ToggleTimelineFollow,
    TogglePianoFollow,
    ToggleIsolateNotes,
    ToggleSelectedNoteMute,
    DeleteSelectedNote,
    DeleteSelectedClip,
    CloseClipMenu,
    DuplicateClip(TrackId, daw_core::ClipId),
    SplitClipAtPlayhead(TrackId, daw_core::ClipId),
    CrossfadeClip(TrackId, daw_core::ClipId),
    DraftClipSpeed(crate::clip_speed::SpeedDraft),
    ApplyClipSpeed(TrackId, daw_core::ClipId),
    ResetClipSpeed(TrackId, daw_core::ClipId),
    PickTake(TrackId, daw_core::ClipId, usize),
    FitClipToBars(TrackId, daw_core::ClipId),
    ConvertClipToMidi(TrackId, daw_core::ClipId),
    /// `true`: voice and instrumental; `false`: voice, drums, bass and other.
    SeparateClipStems(TrackId, daw_core::ClipId, bool),
    InstallSeparation,
    SetMidiInput(bool),
    ScreenshotTaken(iced::window::Screenshot),
    SetVoiceModel(crate::config::VoiceModel),
    ToggleFreeze(TrackId),
    Mixer(crate::mixer::MixerMsg),
    SaveSharingCopy,
    CleanClip(TrackId, daw_core::ClipId, crate::clean_vocal::CleanStrength),
    ToggleCleanVersion(TrackId, daw_core::ClipId),
    AddVocalPolish(TrackId),
    CancelAiTask,
    ExtractPolyMidi(TrackId, daw_core::ClipId),
    PickWorkerPath,
    ClearWorkerPath,
    EditClipInPianoRoll(TrackId, daw_core::ClipId),
    ApplyClipFadeIn(TrackId, daw_core::ClipId, daw_core::Tick),
    ApplyClipFadeOut(TrackId, daw_core::ClipId, daw_core::Tick),
    SetClipFadeInCurve(TrackId, daw_core::ClipId, daw_core::AutomationCurve),
    SetClipFadeOutCurve(TrackId, daw_core::ClipId, daw_core::AutomationCurve),
    ClearClipFades(TrackId, daw_core::ClipId),
    RecoverAutosave,
    DiscardAutosave,
    WindowCloseRequested,
    ConfirmSaveAndQuit,
    ConfirmDiscardAndQuit,
    CancelQuit,
    SetThemePreset(crate::config::ThemePreset),
    SetStartupMode(crate::config::StartupProjectMode),
    ToggleSplitNumpadBanks,
    ToggleAgentBridge,
    RegenerateAgentToken,
    ExportThemeJson,
    ImportMidiFile,
    ExportMidiFile,
    BounceStems,
    CancelExport,
    DismissMissingAssets,
    DismissNotice,
    ToggleFileMenu,
    SelectSettingsTab(SettingsTab),
    CreateClipOnSelectedTrack,
    ResetKeyMap,
    StartKeyCapture(crate::keymap::ShortcutAction),
    CancelKeyCapture,
    StartGuidedTour,
    SkipGuidedTourToPrefs,
    DismissTourBanner,
    TourNext,
    TourBack,
    TourStop,
    PickModelsDir,
    RescanModels,
    InsertChordProgression(crate::chords::ChordMoodPreset),
    SelectChordMood(crate::chords::ChordMoodPreset),
    // Automation
    SelectAutoScope(AutomationScope),
    SelectAutoTarget(AutoTargetChoice),
    SelectAutoCurve(String),
    ToggleAutoMode,
    ClipGainChanged(f32),
    ResetClipGain,
    ToggleClipPreviewRaw,
    ToggleClipReverse(TrackId, ClipId),
    NormalizeClip(TrackId, ClipId),
    ResetClipGainFor(TrackId, ClipId),
    OpenClipAutomation(TrackId, ClipId),
    ApplyAutoPreset(crate::automation_view::AutoPreset),
    // Canvas messages
    Timeline(TimelineMsg),
    PianoRoll(PianoRollMsg),
    Automation(AutomationMsg),
    Waveform(crate::waveform_view::WaveformMsg),
    // Events & loop tick
    TextFocusResult(usize, bool),
    AppEvent(Event),
    FrameTick,
}
