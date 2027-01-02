//! Built-in 8-voice subtractive synthesizer with PolyBLEP oscillators,
//! resonant state-variable low-pass filter, filter envelope, and ADSR amp envelope.

use crate::smoothing::{SmoothedParam, flush_denormal};
use daw_core::{SynthParamId, SynthParams, db_to_linear};
use std::f32::consts::TAU;

pub const SYNTH_VOICES: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EnvStage {
    Idle,
    Attack,
    Decay,
    Sustain,
    Release,
}

#[derive(Debug, Clone, Copy)]
struct Voice {
    active: bool,
    note: u8,
    velocity: f32,
    age: u64,
    phase: f32,
    phase2: f32,
    env_stage: EnvStage,
    env: f32,
    fenv_stage: EnvStage,
    fenv: f32,
    // Cytomic / Chamberlin SVF state
    ic1eq: f32,
    ic2eq: f32,
}

impl Default for Voice {
    fn default() -> Self {
        Self {
            active: false,
            note: 0,
            velocity: 0.0,
            age: 0,
            phase: 0.0,
            phase2: 0.0,
            env_stage: EnvStage::Idle,
            env: 0.0,
            fenv_stage: EnvStage::Idle,
            fenv: 0.0,
            ic1eq: 0.0,
            ic2eq: 0.0,
        }
    }
}

#[inline]
fn poly_blep(t: f32, dt: f32) -> f32 {
    if t < dt {
        let x = t / dt;
        x + x - x * x - 1.0
    } else if t > 1.0 - dt {
        let x = (t - 1.0) / dt;
        x * x + x + x + 1.0
    } else {
        0.0
    }
}

#[inline]
fn osc_sample(waveform: u8, phase: f32, dt: f32) -> f32 {
    match waveform {
        0 => {
            // Sawtooth with PolyBLEP
            (2.0 * phase - 1.0) - poly_blep(phase, dt)
        }
        1 => {
            // Square with PolyBLEP
            let base = if phase < 0.5 { 1.0 } else { -1.0 };
            let p2 = (phase + 0.5).fract();
            base + poly_blep(phase, dt) - poly_blep(p2, dt)
        }
        2 => {
            // Triangle
            let s = if phase < 0.5 {
                4.0 * phase - 1.0
            } else {
                3.0 - 4.0 * phase
            };
            s.clamp(-1.0, 1.0)
        }
        _ => (phase * TAU).sin(),
    }
}

#[inline]
fn midi_to_hz(note: f32) -> f32 {
    440.0 * 2.0f32.powf((note - 69.0) / 12.0)
}

pub struct SubtractiveSynth {
    sample_rate: f32,
    voices: [Voice; SYNTH_VOICES],
    voice_counter: u64,
    params: SynthParams,
    cutoff_smooth: SmoothedParam,
    res_smooth: SmoothedParam,
    fenv_smooth: SmoothedParam,
    detune_smooth: SmoothedParam,
    sustain_smooth: SmoothedParam,
    gain_smooth: SmoothedParam,
    pitch_bend_semitones: f32,
}

impl SubtractiveSynth {
    pub fn new(sample_rate: f32, params: SynthParams) -> Self {
        Self {
            sample_rate,
            voices: [Voice::default(); SYNTH_VOICES],
            voice_counter: 0,
            params,
            cutoff_smooth: SmoothedParam::new(params.filter_cutoff_hz, 15.0, sample_rate),
            res_smooth: SmoothedParam::new(params.filter_resonance, 15.0, sample_rate),
            fenv_smooth: SmoothedParam::new(params.filter_env_amount, 10.0, sample_rate),
            detune_smooth: SmoothedParam::new(params.detune_cents, 15.0, sample_rate),
            sustain_smooth: SmoothedParam::new(params.amp_sustain, 10.0, sample_rate),
            gain_smooth: SmoothedParam::new(db_to_linear(params.gain_db), 15.0, sample_rate),
            pitch_bend_semitones: 0.0,
        }
    }

    pub fn set_sample_rate(&mut self, sample_rate: f32) {
        self.sample_rate = sample_rate;
        self.cutoff_smooth.set_sample_rate(15.0, sample_rate);
        self.res_smooth.set_sample_rate(15.0, sample_rate);
        self.fenv_smooth.set_sample_rate(10.0, sample_rate);
        self.detune_smooth.set_sample_rate(15.0, sample_rate);
        self.sustain_smooth.set_sample_rate(10.0, sample_rate);
        self.gain_smooth.set_sample_rate(15.0, sample_rate);
    }

    pub fn apply_params(&mut self, params: SynthParams) {
        self.params = params;
        self.cutoff_smooth.set_target(params.filter_cutoff_hz);
        self.res_smooth.set_target(params.filter_resonance);
        self.fenv_smooth.set_target(params.filter_env_amount);
        self.detune_smooth.set_target(params.detune_cents);
        self.sustain_smooth.set_target(params.amp_sustain);
        self.gain_smooth.set_target(db_to_linear(params.gain_db));
    }

    pub fn set_param(&mut self, id: u32, value: f32) {
        if self.params.set(id, value) {
            match id {
                x if x == SynthParamId::FilterCutoffHz as u32 => {
                    self.cutoff_smooth.set_target(self.params.filter_cutoff_hz)
                }
                x if x == SynthParamId::FilterResonance as u32 => {
                    self.res_smooth.set_target(self.params.filter_resonance)
                }
                x if x == SynthParamId::FilterEnvAmount as u32 => {
                    self.fenv_smooth.set_target(self.params.filter_env_amount)
                }
                x if x == SynthParamId::Detune as u32 => {
                    self.detune_smooth.set_target(self.params.detune_cents)
                }
                x if x == SynthParamId::AmpSustain as u32 => {
                    self.sustain_smooth.set_target(self.params.amp_sustain)
                }
                x if x == SynthParamId::GainDb as u32 => {
                    self.gain_smooth.set_target(db_to_linear(self.params.gain_db))
                }
                _ => {}
            }
        }
    }

    pub fn note_on(&mut self, note: u8, velocity: u8) {
        let vel = (velocity.max(1) as f32 / 127.0).clamp(0.0, 1.0);
        // Prefer free voice; otherwise steal releasing voice, else oldest active voice.
        let idx = self
            .voices
            .iter()
            .position(|v| !v.active)
            .or_else(|| {
                self.voices
                    .iter()
                    .enumerate()
                    .filter(|(_, v)| v.env_stage == EnvStage::Release)
                    .min_by_key(|(_, v)| v.age)
                    .map(|(i, _)| i)
            })
            .unwrap_or_else(|| {
                self.voices
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, v)| v.age)
                    .map(|(i, _)| i)
                    .unwrap_or(0)
            });

        self.voice_counter = self.voice_counter.wrapping_add(1);
        let v = &mut self.voices[idx];
        v.active = true;
        v.note = note;
        v.velocity = vel;
        v.age = self.voice_counter;
        v.phase = 0.0;
        v.phase2 = 0.0;
        v.env_stage = EnvStage::Attack;
        v.fenv_stage = EnvStage::Attack;
        // Retain filter state softly or zero on fresh voice to avoid pops when idle.
        if v.env < 0.001 {
            v.env = 0.0;
            v.fenv = 0.0;
            v.ic1eq = 0.0;
            v.ic2eq = 0.0;
        }
    }

    pub fn note_off(&mut self, note: u8) {
        for v in &mut self.voices {
            if v.active && v.note == note && v.env_stage != EnvStage::Release {
                v.env_stage = EnvStage::Release;
                v.fenv_stage = EnvStage::Release;
            }
        }
    }

    pub fn set_pitch_bend(&mut self, bend: i16) {
        // Standard +/- 2 semitones
        self.pitch_bend_semitones = (bend.clamp(-8192, 8191) as f32 / 8192.0) * 2.0;
    }

    pub fn all_notes_off(&mut self) {
        for v in &mut self.voices {
            if v.active {
                v.env_stage = EnvStage::Release;
                v.fenv_stage = EnvStage::Release;
            }
        }
    }

    pub fn panic(&mut self) {
        for v in &mut self.voices {
            *v = Voice::default();
        }
    }

    pub fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        let atk_step = 1.0 / (self.params.amp_attack_ms.max(1.0) * 0.001 * self.sample_rate);
        let dec_step = 1.0 / (self.params.amp_decay_ms.max(5.0) * 0.001 * self.sample_rate);
        let rel_step = 1.0 / (self.params.amp_release_ms.max(5.0) * 0.001 * self.sample_rate);
        let fatk_step = 1.0 / (5.0 * 0.001 * self.sample_rate);
        let fdec_step = 1.0 / (self.params.amp_decay_ms.max(20.0) * 0.001 * self.sample_rate);
        let sr = self.sample_rate;
        let max_cut = sr * 0.44;
        let waveform = self.params.waveform;
        let bend = self.pitch_bend_semitones;

        for (l_out, r_out) in left.iter_mut().zip(right.iter_mut()) {
            let base_cut = self.cutoff_smooth.next();
            let res = self.res_smooth.next().clamp(0.0, 0.92);
            let fenv_amt = self.fenv_smooth.next();
            let detune_semi = self.detune_smooth.next() * 0.01;
            let sustain = self.sustain_smooth.next().clamp(0.0, 1.0);
            let out_gain = self.gain_smooth.next();

            let mut sum_l = 0.0f32;
            let mut sum_r = 0.0f32;

            for v in &mut self.voices {
                if !v.active {
                    continue;
                }

                // Advance amp ADSR
                match v.env_stage {
                    EnvStage::Idle => {
                        v.active = false;
                        continue;
                    }
                    EnvStage::Attack => {
                        v.env += atk_step;
                        if v.env >= 1.0 {
                            v.env = 1.0;
                            v.env_stage = EnvStage::Decay;
                        }
                    }
                    EnvStage::Decay => {
                        v.env -= (v.env - sustain) * (dec_step * 4.0).min(1.0);
                        if (v.env - sustain).abs() < 0.001 {
                            v.env = sustain;
                            v.env_stage = EnvStage::Sustain;
                        }
                    }
                    EnvStage::Sustain => {
                        v.env = sustain;
                    }
                    EnvStage::Release => {
                        v.env -= v.env * (rel_step * 4.5).min(1.0) + 1e-5;
                        if v.env <= 0.0005 {
                            v.env = 0.0;
                            v.env_stage = EnvStage::Idle;
                            v.active = false;
                            v.ic1eq = 0.0;
                            v.ic2eq = 0.0;
                            continue;
                        }
                    }
                }

                // Advance filter envelope
                match v.fenv_stage {
                    EnvStage::Attack => {
                        v.fenv += fatk_step;
                        if v.fenv >= 1.0 {
                            v.fenv = 1.0;
                            v.fenv_stage = EnvStage::Decay;
                        }
                    }
                    EnvStage::Decay | EnvStage::Sustain | EnvStage::Release => {
                        // Flushed far below audibility: denormals are slow on some CPUs.
                        v.fenv = crate::smoothing::flush_denormal(v.fenv * (1.0 - (fdec_step * 3.0).min(0.99)));
                    }
                    EnvStage::Idle => v.fenv = 0.0,
                }

                let note_f = v.note as f32 + bend;
                let freq1 = midi_to_hz(note_f - detune_semi * 0.5).clamp(20.0, max_cut);
                let freq2 = midi_to_hz(note_f + detune_semi * 0.5).clamp(20.0, max_cut);
                let dt1 = freq1 / sr;
                let dt2 = freq2 / sr;

                let s1 = osc_sample(waveform, v.phase, dt1);
                let s2 = osc_sample(waveform, v.phase2, dt2);
                v.phase = (v.phase + dt1).fract();
                v.phase2 = (v.phase2 + dt2).fract();

                // Slight stereo spread between oscillator pair
                let raw_l = s1 * 0.55 + s2 * 0.45;
                let raw_r = s1 * 0.45 + s2 * 0.55;
                let mono = (raw_l + raw_r) * 0.5;

                // Cytomic SVF low-pass filter
                let cut = (base_cut + fenv_amt * v.fenv).clamp(40.0, max_cut);
                let g = (std::f32::consts::PI * cut / sr).tan();
                let k = 2.0 - 2.0 * res;
                let a1 = 1.0 / (1.0 + g * (g + k));
                let a2 = g * a1;
                let a3 = g * a2;
                let v3 = mono - v.ic2eq;
                let v1 = a1 * v.ic1eq + a2 * v3;
                let v2 = v.ic2eq + a2 * v.ic1eq + a3 * v3;
                v.ic1eq = flush_denormal(2.0 * v1 - v.ic1eq);
                v.ic2eq = flush_denormal(2.0 * v2 - v.ic2eq);

                let amp = v.env * v.velocity * 0.28;
                let side = (raw_l - raw_r) * 0.25;
                sum_l += (v2 + side) * amp;
                sum_r += (v2 - side) * amp;
            }

            *l_out += sum_l * out_gain;
            *r_out += sum_r * out_gain;
        }
    }
}
