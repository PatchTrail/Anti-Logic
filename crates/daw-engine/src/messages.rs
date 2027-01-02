//! Lock-free message types exchanged between UI/main thread and the audio callback.

use crate::dsp_drums::{DrumSampler, PadBuffer};
use crate::dsp_fx::BuiltinEffectDsp;
use crate::dsp_synth::SubtractiveSynth;
use crate::snapshot::ArrangementSnapshot;
use daw_core::{DeviceId, ParamId, TrackId};
use std::sync::Arc;

/// Trait implemented by external audio processors (e.g., CLAP instruments & effects in `daw-plugins`).
/// Must be real-time safe inside `process`: no allocations, locks, or logging.
pub trait ExternalAudioProcessor: Send {
    fn note_on(&mut self, pitch: u8, velocity: u8);
    fn note_off(&mut self, pitch: u8);
    fn pitch_bend(&mut self, value: i16);
    /// A knob, slider or wheel of a MIDI device.
    fn control_change(&mut self, _cc: u8, _value: u8) {}
    fn set_param(&mut self, param_id: u32, value: f64);
    fn all_notes_off(&mut self);
    fn reset(&mut self);
    /// Optional host time-signature update (called before `process` when playing/rendering).
    fn set_time_signature(&mut self, _num: u16, _den: u16) {}
    /// Song position of the next block in quarter notes, following every tempo change.
    fn set_beat(&mut self, _quarter_notes: f64) {}
    /// Process stereo audio in-place (for effects) or generate stereo audio (for instruments).
    /// `left` and `right` have identical length `<= MAX_CHUNK_FRAMES`.
    fn process(&mut self, left: &mut [f32], right: &mut [f32], is_playing: bool, sample_pos: u64, tempo_bpm: f64);
    fn latency_samples(&self) -> u32 {
        0
    }
}

/// Pre-built live DSP objects constructed off the audio thread and installed via queue.
pub enum LiveProcessorPayload {
    Synth(Box<SubtractiveSynth>),
    Drums(Box<DrumSampler>),
    Effect(Box<BuiltinEffectDsp>),
    SoundFont(Box<rustysynth::Synthesizer>),
    DrumPad {
        pad_index: usize,
        buffer: Option<PadBuffer>,
    },
    External(Box<dyn ExternalAudioProcessor>),
}

#[derive(Debug, Clone, Copy)]
pub enum LiveMidiMsg {
    NoteOn { pitch: u8, velocity: u8 },
    NoteOff { pitch: u8 },
    PitchBend { value: i16 },
    ControlChange { cc: u8, value: u8 },
}

#[derive(Debug, Clone, Copy)]
pub enum TransportCmd {
    Play,
    Stop,
    Seek(u64),
    SetLoop { enabled: bool, start: u64, end: u64 },
    SetMetronome(bool),
}

/// Commands pushed from UI/main thread -> audio callback (single producer, single consumer).
pub enum EngineCommand {
    SetSnapshot(Arc<ArrangementSnapshot>),
    InstallProcessor {
        device: DeviceId,
        payload: LiveProcessorPayload,
    },
    Transport(TransportCmd),
    LiveMidi {
        track: TrackId,
        msg: LiveMidiMsg,
    },
    SetParam {
        target: ParamId,
        value: f32,
    },
    AllNotesOff,
}

/// Retired objects sent from audio callback -> main thread to be freed safely off-RT.
pub enum RetiredItem {
    Snapshot(Arc<ArrangementSnapshot>),
    Synth(Box<SubtractiveSynth>),
    Drums(Box<DrumSampler>),
    Effect(Box<BuiltinEffectDsp>),
    SoundFont(Box<rustysynth::Synthesizer>),
    PadBuffer(PadBuffer),
    External(Box<dyn ExternalAudioProcessor>),
}

/// Drop-safe telemetry pushed from audio callback -> UI thread.
#[derive(Debug, Clone, Copy, Default)]
pub struct TelemetryMsg {
    pub playhead_samples: u64,
    pub is_playing: bool,
    pub master_peak_l: f32,
    pub master_peak_r: f32,
    /// Loudness since playback started, of the last 0.4 s, and the highest true peak (1.0 = full scale).
    pub lufs: f32,
    pub lufs_now: f32,
    pub true_peak: f32,
    /// Processor cores helping with this song.
    pub helpers: u32,
    pub cpu_load: f32, // 0.0..=1.0+
    pub xruns: u64,
}

/// Loudest sample per track since the UI last asked. Written by the audio thread without locks.
pub struct TrackMeters(Vec<(std::sync::atomic::AtomicU64, std::sync::atomic::AtomicU32)>);

impl TrackMeters {
    pub(crate) fn new(slots: usize) -> Self {
        Self((0..slots).map(|_| Default::default()).collect())
    }

    pub(crate) fn note(&self, slot: usize, track: daw_core::TrackId, peak: f32) {
        use std::sync::atomic::Ordering::Relaxed;
        if let Some((id, level)) = self.0.get(slot) {
            id.store(track.0, Relaxed);
            if peak > f32::from_bits(level.load(Relaxed)) {
                level.store(peak.to_bits(), Relaxed);
            }
        }
    }

    pub fn take(&self, track: daw_core::TrackId) -> f32 {
        use std::sync::atomic::Ordering::Relaxed;
        self.0
            .iter()
            .find(|(id, _)| id.load(Relaxed) == track.0)
            .map_or(0.0, |(_, level)| f32::from_bits(level.swap(0, Relaxed)))
    }
}
