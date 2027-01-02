//! Single source of truth for built-in device parameter IDs, ranges, defaults, and smoothing.
//! UI, automation, and DSP all read from these descriptor tables. Saved numeric IDs are never reused.

use serde::{Deserialize, Serialize};

/// Stable descriptor shared by UI controls, automation lanes, and DSP parameter smoothing.
#[derive(Debug, Clone, Copy)]
pub struct ParamDescriptor {
    pub id: u32,
    pub name: &'static str,
    pub unit: &'static str,
    pub min: f32,
    pub max: f32,
    pub default: f32,
    /// Smoothing time constant in milliseconds (0.0 for stepped/discrete parameters).
    pub smoothing_ms: f32,
    /// Optional labels for discrete stepped integer parameters.
    pub enum_labels: &'static [&'static str],
}

impl ParamDescriptor {
    pub fn clamp(&self, value: f32) -> f32 {
        if !value.is_finite() {
            return self.default;
        }
        value.clamp(self.min, self.max)
    }

    pub fn normalize(&self, value: f32) -> f32 {
        let span = (self.max - self.min).max(f32::EPSILON);
        ((value - self.min) / span).clamp(0.0, 1.0)
    }

    pub fn denormalize(&self, norm: f32) -> f32 {
        self.min + norm.clamp(0.0, 1.0) * (self.max - self.min)
    }
}

/// Built-in 8-voice subtractive synth parameter IDs (never reuse numeric values).
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SynthParamId {
    Waveform = 1,
    Detune = 2,
    FilterCutoffHz = 3,
    FilterResonance = 4,
    FilterEnvAmount = 5,
    AmpAttackMs = 6,
    AmpDecayMs = 7,
    AmpSustain = 8,
    AmpReleaseMs = 9,
    GainDb = 10,
}

pub const SYNTH_WAVEFORMS: &[&str] = &["Saw", "Square", "Triangle", "Sine"];

pub const SYNTH_PARAMS: &[ParamDescriptor] = &[
    ParamDescriptor {
        id: SynthParamId::Waveform as u32,
        name: "Waveform",
        unit: "",
        min: 0.0,
        max: 3.0,
        default: 0.0,
        smoothing_ms: 0.0,
        enum_labels: SYNTH_WAVEFORMS,
    },
    ParamDescriptor {
        id: SynthParamId::Detune as u32,
        name: "Detune",
        unit: "ct",
        min: 0.0,
        max: 50.0,
        default: 6.0,
        smoothing_ms: 15.0,
        enum_labels: &[],
    },
    ParamDescriptor {
        id: SynthParamId::FilterCutoffHz as u32,
        name: "Cutoff",
        unit: "Hz",
        min: 40.0,
        max: 18_000.0,
        default: 2_800.0,
        smoothing_ms: 15.0,
        enum_labels: &[],
    },
    ParamDescriptor {
        id: SynthParamId::FilterResonance as u32,
        name: "Resonance",
        unit: "",
        min: 0.0,
        max: 0.92,
        default: 0.18,
        smoothing_ms: 15.0,
        enum_labels: &[],
    },
    ParamDescriptor {
        id: SynthParamId::FilterEnvAmount as u32,
        name: "Filter Env",
        unit: "Hz",
        min: -8_000.0,
        max: 8_000.0,
        default: 1_800.0,
        smoothing_ms: 10.0,
        enum_labels: &[],
    },
    ParamDescriptor {
        id: SynthParamId::AmpAttackMs as u32,
        name: "Attack",
        unit: "ms",
        min: 1.0,
        max: 2_000.0,
        default: 8.0,
        smoothing_ms: 0.0,
        enum_labels: &[],
    },
    ParamDescriptor {
        id: SynthParamId::AmpDecayMs as u32,
        name: "Decay",
        unit: "ms",
        min: 5.0,
        max: 3_000.0,
        default: 180.0,
        smoothing_ms: 0.0,
        enum_labels: &[],
    },
    ParamDescriptor {
        id: SynthParamId::AmpSustain as u32,
        name: "Sustain",
        unit: "",
        min: 0.0,
        max: 1.0,
        default: 0.72,
        smoothing_ms: 10.0,
        enum_labels: &[],
    },
    ParamDescriptor {
        id: SynthParamId::AmpReleaseMs as u32,
        name: "Release",
        unit: "ms",
        min: 5.0,
        max: 4_000.0,
        default: 240.0,
        smoothing_ms: 0.0,
        enum_labels: &[],
    },
    ParamDescriptor {
        id: SynthParamId::GainDb as u32,
        name: "Output",
        unit: "dB",
        min: -36.0,
        max: 6.0,
        default: -8.0,
        smoothing_ms: 15.0,
        enum_labels: &[],
    },
];

/// Drum sampler per-pad parameter IDs.
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DrumPadParamId {
    GainDb = 1,
    Pan = 2,
    TuneSemitones = 3,
    Muted = 4,
}

pub const DRUM_PAD_PARAMS: &[ParamDescriptor] = &[
    ParamDescriptor {
        id: DrumPadParamId::GainDb as u32,
        name: "Gain",
        unit: "dB",
        min: -48.0,
        max: 12.0,
        default: 0.0,
        smoothing_ms: 10.0,
        enum_labels: &[],
    },
    ParamDescriptor {
        id: DrumPadParamId::Pan as u32,
        name: "Pan",
        unit: "",
        min: -1.0,
        max: 1.0,
        default: 0.0,
        smoothing_ms: 10.0,
        enum_labels: &[],
    },
    ParamDescriptor {
        id: DrumPadParamId::TuneSemitones as u32,
        name: "Tune",
        unit: "st",
        min: -24.0,
        max: 24.0,
        default: 0.0,
        smoothing_ms: 0.0,
        enum_labels: &[],
    },
    ParamDescriptor {
        id: DrumPadParamId::Muted as u32,
        name: "Mute",
        unit: "",
        min: 0.0,
        max: 1.0,
        default: 0.0,
        smoothing_ms: 0.0,
        enum_labels: &["Off", "On"],
    },
];

/// SoundFont player parameter IDs.
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SoundFontParamId {
    Volume = 1,
    Pan = 2,
    Expression = 3,
    ReverbSend = 4,
    ChorusSend = 5,
    GainDb = 6,
}

pub const SOUNDFONT_PARAMS: &[ParamDescriptor] = &[
    ParamDescriptor {
        id: SoundFontParamId::Volume as u32,
        name: "Volume (CC7)",
        unit: "",
        min: 0.0,
        max: 127.0,
        default: 100.0,
        smoothing_ms: 0.0,
        enum_labels: &[],
    },
    ParamDescriptor {
        id: SoundFontParamId::Pan as u32,
        name: "Pan (CC10)",
        unit: "",
        min: 0.0,
        max: 127.0,
        default: 64.0,
        smoothing_ms: 0.0,
        enum_labels: &[],
    },
    ParamDescriptor {
        id: SoundFontParamId::Expression as u32,
        name: "Expr (CC11)",
        unit: "",
        min: 0.0,
        max: 127.0,
        default: 127.0,
        smoothing_ms: 0.0,
        enum_labels: &[],
    },
    ParamDescriptor {
        id: SoundFontParamId::ReverbSend as u32,
        name: "Reverb (CC91)",
        unit: "",
        min: 0.0,
        max: 127.0,
        default: 40.0,
        smoothing_ms: 0.0,
        enum_labels: &[],
    },
    ParamDescriptor {
        id: SoundFontParamId::ChorusSend as u32,
        name: "Chorus (CC93)",
        unit: "",
        min: 0.0,
        max: 127.0,
        default: 10.0,
        smoothing_ms: 0.0,
        enum_labels: &[],
    },
    ParamDescriptor {
        id: SoundFontParamId::GainDb as u32,
        name: "Trim",
        unit: "dB",
        min: -24.0,
        max: 12.0,
        // GeneralUser GS renders ~6 dB louder in rustysynth than FluidSynth default (Phase 0).
        default: -6.0,
        smoothing_ms: 15.0,
        enum_labels: &[],
    },
];

/// Filter effect parameter IDs.
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FilterParamId {
    Mode = 1,
    CutoffHz = 2,
    Resonance = 3,
    Mix = 4,
}

pub const FILTER_MODES: &[&str] = &["Low-Pass", "High-Pass", "Band-Pass"];

pub const FILTER_PARAMS: &[ParamDescriptor] = &[
    ParamDescriptor {
        id: FilterParamId::Mode as u32,
        name: "Mode",
        unit: "",
        min: 0.0,
        max: 2.0,
        default: 0.0,
        smoothing_ms: 0.0,
        enum_labels: FILTER_MODES,
    },
    ParamDescriptor {
        id: FilterParamId::CutoffHz as u32,
        name: "Cutoff",
        unit: "Hz",
        min: 20.0,
        max: 20_000.0,
        default: 1_800.0,
        smoothing_ms: 15.0,
        enum_labels: &[],
    },
    ParamDescriptor {
        id: FilterParamId::Resonance as u32,
        name: "Q",
        unit: "",
        min: 0.2,
        max: 10.0,
        default: 0.707,
        smoothing_ms: 15.0,
        enum_labels: &[],
    },
    ParamDescriptor {
        id: FilterParamId::Mix as u32,
        name: "Mix",
        unit: "",
        min: 0.0,
        max: 1.0,
        default: 1.0,
        smoothing_ms: 10.0,
        enum_labels: &[],
    },
];

/// 3-band EQ parameter IDs.
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EqParamId {
    LowGainDb = 1,
    MidGainDb = 2,
    MidFreqHz = 3,
    HighGainDb = 4,
}

pub const EQ_PARAMS: &[ParamDescriptor] = &[
    ParamDescriptor {
        id: EqParamId::LowGainDb as u32,
        name: "Low (120Hz)",
        unit: "dB",
        min: -18.0,
        max: 18.0,
        default: 0.0,
        smoothing_ms: 15.0,
        enum_labels: &[],
    },
    ParamDescriptor {
        id: EqParamId::MidGainDb as u32,
        name: "Mid",
        unit: "dB",
        min: -18.0,
        max: 18.0,
        default: 0.0,
        smoothing_ms: 15.0,
        enum_labels: &[],
    },
    ParamDescriptor {
        id: EqParamId::MidFreqHz as u32,
        name: "Mid Freq",
        unit: "Hz",
        min: 200.0,
        max: 6_000.0,
        default: 1_000.0,
        smoothing_ms: 15.0,
        enum_labels: &[],
    },
    ParamDescriptor {
        id: EqParamId::HighGainDb as u32,
        name: "High (8kHz)",
        unit: "dB",
        min: -18.0,
        max: 18.0,
        default: 0.0,
        smoothing_ms: 15.0,
        enum_labels: &[],
    },
];

/// Dynamics compressor parameter IDs.
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CompressorParamId {
    ThresholdDb = 1,
    Ratio = 2,
    AttackMs = 3,
    ReleaseMs = 4,
    MakeupDb = 5,
}

pub const COMPRESSOR_PARAMS: &[ParamDescriptor] = &[
    ParamDescriptor {
        id: CompressorParamId::ThresholdDb as u32,
        name: "Threshold",
        unit: "dB",
        min: -48.0,
        max: 0.0,
        default: -14.0,
        smoothing_ms: 10.0,
        enum_labels: &[],
    },
    ParamDescriptor {
        id: CompressorParamId::Ratio as u32,
        name: "Ratio",
        unit: ":1",
        min: 1.0,
        max: 20.0,
        default: 4.0,
        smoothing_ms: 10.0,
        enum_labels: &[],
    },
    ParamDescriptor {
        id: CompressorParamId::AttackMs as u32,
        name: "Attack",
        unit: "ms",
        min: 0.5,
        max: 200.0,
        default: 10.0,
        smoothing_ms: 0.0,
        enum_labels: &[],
    },
    ParamDescriptor {
        id: CompressorParamId::ReleaseMs as u32,
        name: "Release",
        unit: "ms",
        min: 10.0,
        max: 1_000.0,
        default: 120.0,
        smoothing_ms: 0.0,
        enum_labels: &[],
    },
    ParamDescriptor {
        id: CompressorParamId::MakeupDb as u32,
        name: "Makeup",
        unit: "dB",
        min: -12.0,
        max: 24.0,
        default: 2.0,
        smoothing_ms: 15.0,
        enum_labels: &[],
    },
];

/// Stereo delay parameter IDs.
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DelayParamId {
    TimeMs = 1,
    Feedback = 2,
    Mix = 3,
}

pub const DELAY_PARAMS: &[ParamDescriptor] = &[
    ParamDescriptor {
        id: DelayParamId::TimeMs as u32,
        name: "Time",
        unit: "ms",
        min: 10.0,
        max: 1_500.0,
        default: 375.0,
        smoothing_ms: 25.0,
        enum_labels: &[],
    },
    ParamDescriptor {
        id: DelayParamId::Feedback as u32,
        name: "Feedback",
        unit: "",
        min: 0.0,
        max: 0.92,
        default: 0.35,
        smoothing_ms: 15.0,
        enum_labels: &[],
    },
    ParamDescriptor {
        id: DelayParamId::Mix as u32,
        name: "Mix",
        unit: "",
        min: 0.0,
        max: 1.0,
        default: 0.28,
        smoothing_ms: 15.0,
        enum_labels: &[],
    },
];

/// Stereo algorithmic reverb parameter IDs.
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ReverbParamId {
    RoomSize = 1,
    Damping = 2,
    Mix = 3,
}

pub const REVERB_PARAMS: &[ParamDescriptor] = &[
    ParamDescriptor {
        id: ReverbParamId::RoomSize as u32,
        name: "Size",
        unit: "",
        min: 0.1,
        max: 0.98,
        default: 0.62,
        smoothing_ms: 20.0,
        enum_labels: &[],
    },
    ParamDescriptor {
        id: ReverbParamId::Damping as u32,
        name: "Damping",
        unit: "",
        min: 0.0,
        max: 0.95,
        default: 0.45,
        smoothing_ms: 20.0,
        enum_labels: &[],
    },
    ParamDescriptor {
        id: ReverbParamId::Mix as u32,
        name: "Mix",
        unit: "",
        min: 0.0,
        max: 1.0,
        default: 0.25,
        smoothing_ms: 15.0,
        enum_labels: &[],
    },
];

/// Soft-clipping/tube-style drive parameter IDs.
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DriveParamId {
    Amount = 1,
    ToneHz = 2,
    Mix = 3,
    OutputDb = 4,
}

pub const DRIVE_PARAMS: &[ParamDescriptor] = &[
    ParamDescriptor {
        id: DriveParamId::Amount as u32,
        name: "Drive",
        unit: "",
        min: 0.0,
        max: 1.0,
        default: 0.35,
        smoothing_ms: 10.0,
        enum_labels: &[],
    },
    ParamDescriptor {
        id: DriveParamId::ToneHz as u32,
        name: "Tone",
        unit: "Hz",
        min: 400.0,
        max: 16_000.0,
        default: 6_500.0,
        smoothing_ms: 15.0,
        enum_labels: &[],
    },
    ParamDescriptor {
        id: DriveParamId::Mix as u32,
        name: "Mix",
        unit: "",
        min: 0.0,
        max: 1.0,
        default: 0.75,
        smoothing_ms: 10.0,
        enum_labels: &[],
    },
    ParamDescriptor {
        id: DriveParamId::OutputDb as u32,
        name: "Output",
        unit: "dB",
        min: -24.0,
        max: 12.0,
        default: 0.0,
        smoothing_ms: 15.0,
        enum_labels: &[],
    },
];

/// Built-in real-time pitch-correction (Auto-Tune) parameter IDs.
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PitchCorrectParamId {
    Key = 1,
    Scale = 2,
    RetuneMs = 3,
    Mix = 4,
}

pub const PITCH_KEYS: &[&str] = &[
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];

pub const PITCH_SCALES: &[&str] = &[
    "Chromatic",
    "Major",
    "Minor",
    "Pent Maj",
    "Pent Min",
];

pub const PITCH_CORRECT_PARAMS: &[ParamDescriptor] = &[
    ParamDescriptor {
        id: PitchCorrectParamId::Key as u32,
        name: "Key",
        unit: "",
        min: 0.0,
        max: 11.0,
        default: 0.0, // C
        smoothing_ms: 0.0,
        enum_labels: PITCH_KEYS,
    },
    ParamDescriptor {
        id: PitchCorrectParamId::Scale as u32,
        name: "Scale",
        unit: "",
        min: 0.0,
        max: 4.0,
        default: 0.0, // Chromatic
        smoothing_ms: 0.0,
        enum_labels: PITCH_SCALES,
    },
    ParamDescriptor {
        id: PitchCorrectParamId::RetuneMs as u32,
        name: "Retune",
        unit: "ms",
        min: 0.0,
        max: 200.0,
        default: 18.0,
        smoothing_ms: 0.0,
        enum_labels: &[],
    },
    ParamDescriptor {
        id: PitchCorrectParamId::Mix as u32,
        name: "Mix",
        unit: "",
        min: 0.0,
        max: 1.0,
        default: 1.0,
        smoothing_ms: 10.0,
        enum_labels: &[],
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum VocalTuneParamId {
    Key = 1,
    Scale = 2,
    Robot = 3,
    Amount = 4,
}

pub const VOCAL_TUNE_PARAMS: &[ParamDescriptor] = &[
    ParamDescriptor {
        id: VocalTuneParamId::Key as u32,
        name: "Key",
        unit: "",
        min: 0.0,
        max: 11.0,
        default: 0.0,
        smoothing_ms: 0.0,
        enum_labels: PITCH_KEYS,
    },
    ParamDescriptor {
        id: VocalTuneParamId::Scale as u32,
        name: "Scale",
        unit: "",
        min: 0.0,
        max: 4.0,
        default: 0.0,
        smoothing_ms: 0.0,
        enum_labels: PITCH_SCALES,
    },
    // 0 = natural, 1 = robot.
    ParamDescriptor {
        id: VocalTuneParamId::Robot as u32,
        name: "Robot",
        unit: "",
        min: 0.0,
        max: 1.0,
        default: 0.2,
        smoothing_ms: 0.0,
        enum_labels: &[],
    },
    ParamDescriptor {
        id: VocalTuneParamId::Amount as u32,
        name: "Amount",
        unit: "",
        min: 0.0,
        max: 1.0,
        default: 1.0,
        smoothing_ms: 0.0,
        enum_labels: &[],
    },
];

pub fn find_descriptor(table: &'static [ParamDescriptor], id: u32) -> Option<&'static ParamDescriptor> {
    table.iter().find(|d| d.id == id)
}
