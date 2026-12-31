//! 16-pad drum sampler with fixed `[Option<PadBuffer>; 16]` storage, per-pad gain/pan/tune/mute,
//! and choke groups. Zero heap allocations during audio processing.

use daw_core::{
    DRUM_BASE_NOTE, DRUM_PAD_COUNT, DRUM_TOTAL_PADS, DrumPad, DrumPadParamId, db_to_linear,
    pan_gains,
};
use std::sync::Arc;

const MAX_DRUM_VOICES: usize = 32;
const CHOKE_FADE_MS: f32 = 4.0;

#[derive(Clone)]
pub struct PadBuffer {
    pub left: Arc<[f32]>,
    pub right: Arc<[f32]>,
}

impl PadBuffer {
    pub fn len(&self) -> usize {
        self.left.len().min(self.right.len())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[derive(Clone, Copy)]
struct PadConfig {
    gain: f32,
    pan_l: f32,
    pan_r: f32,
    ratio: f32,
    muted: bool,
    choke_group: Option<u8>,
}

impl Default for PadConfig {
    fn default() -> Self {
        Self {
            gain: 1.0,
            pan_l: std::f32::consts::FRAC_1_SQRT_2,
            pan_r: std::f32::consts::FRAC_1_SQRT_2,
            ratio: 1.0,
            muted: false,
            choke_group: None,
        }
    }
}

#[derive(Clone, Copy, Default)]
struct DrumVoice {
    active: bool,
    pad: usize,
    pos: f64,
    velocity: f32,
    choke_group: Option<u8>,
    choking: bool,
    choke_gain: f32,
}

pub struct DrumSampler {
    sample_rate: f32,
    buffers: [Option<PadBuffer>; DRUM_TOTAL_PADS],
    configs: [PadConfig; DRUM_TOTAL_PADS],
    voices: [DrumVoice; MAX_DRUM_VOICES],
    choke_step: f32,
}

impl DrumSampler {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            sample_rate,
            buffers: std::array::from_fn(|_| None),
            configs: [PadConfig::default(); DRUM_TOTAL_PADS],
            voices: [DrumVoice::default(); MAX_DRUM_VOICES],
            choke_step: 1.0 / (CHOKE_FADE_MS * 0.001 * sample_rate).max(1.0),
        }
    }

    pub fn set_sample_rate(&mut self, sample_rate: f32) {
        self.sample_rate = sample_rate;
        self.choke_step = 1.0 / (CHOKE_FADE_MS * 0.001 * sample_rate).max(1.0);
    }

    /// Replace a pad buffer (`0..=15` Bank A, `16..=31` Bank B); returns the old buffer for RT-safe retirement.
    pub fn swap_pad_buffer(&mut self, index: usize, buffer: Option<PadBuffer>) -> Option<PadBuffer> {
        if index >= DRUM_TOTAL_PADS {
            return buffer;
        }
        // Stop any active voices referencing the swapped pad to prevent abrupt index change clicks.
        for v in &mut self.voices {
            if v.active && v.pad == index {
                v.choking = true;
            }
        }
        std::mem::replace(&mut self.buffers[index], buffer)
    }

    pub fn apply_pad_configs(&mut self, pads: &[DrumPad]) {
        self.apply_pad_configs_bank(0, pads);
    }

    pub fn apply_pad_configs_bank(&mut self, bank: usize, pads: &[DrumPad]) {
        let base = if bank == 0 { 0 } else { DRUM_PAD_COUNT };
        for pad in pads {
            let local = pad.index as usize;
            if local >= DRUM_PAD_COUNT {
                continue;
            }
            let idx = base + local;
            let (pan_l, pan_r) = pan_gains(pad.pan);
            self.configs[idx] = PadConfig {
                gain: db_to_linear(pad.gain_db),
                pan_l,
                pan_r,
                ratio: 2.0f32.powf(pad.tune_semitones.clamp(-24.0, 24.0) / 12.0),
                muted: pad.muted,
                choke_group: pad.choke_group,
            };
        }
    }

    pub fn set_pad_param(&mut self, pad: u8, param: u32, value: f32) {
        let idx = pad as usize;
        if idx >= DRUM_TOTAL_PADS {
            return;
        }
        let cfg = &mut self.configs[idx];
        match param {
            x if x == DrumPadParamId::GainDb as u32 => cfg.gain = db_to_linear(value.clamp(-48.0, 12.0)),
            x if x == DrumPadParamId::Pan as u32 => {
                let (l, r) = pan_gains(value);
                cfg.pan_l = l;
                cfg.pan_r = r;
            }
            x if x == DrumPadParamId::TuneSemitones as u32 => {
                cfg.ratio = 2.0f32.powf(value.clamp(-24.0, 24.0) / 12.0);
            }
            x if x == DrumPadParamId::Muted as u32 => cfg.muted = value >= 0.5,
            _ => {}
        }
    }

    pub fn note_on(&mut self, note: u8, velocity: u8) {
        if note < DRUM_BASE_NOTE {
            return;
        }
        let idx = (note - DRUM_BASE_NOTE) as usize;
        if idx >= DRUM_TOTAL_PADS {
            return;
        }
        let cfg = self.configs[idx];
        if cfg.muted || self.buffers[idx].is_none() {
            return;
        }
        let bank = idx / DRUM_PAD_COUNT;
        // Choke only active voices inside the SAME bank & choke group so Bank A/B tails never cut each other.
        if let Some(group) = cfg.choke_group {
            for v in &mut self.voices {
                if v.active && (v.pad / DRUM_PAD_COUNT) == bank && v.choke_group == Some(group) {
                    v.choking = true;
                }
            }
        }
        // Allocate free voice or steal oldest furthest-along voice.
        let slot = self
            .voices
            .iter()
            .position(|v| !v.active)
            .unwrap_or_else(|| {
                self.voices
                    .iter()
                    .enumerate()
                    .max_by(|(_, a), (_, b)| a.pos.total_cmp(&b.pos))
                    .map(|(i, _)| i)
                    .unwrap_or(0)
            });
        self.voices[slot] = DrumVoice {
            active: true,
            pad: idx,
            pos: 0.0,
            velocity: (velocity.max(1) as f32 / 127.0).clamp(0.0, 1.0),
            choke_group: cfg.choke_group,
            choking: false,
            choke_gain: 1.0,
        };
    }

    pub fn all_notes_off(&mut self) {
        for v in &mut self.voices {
            if v.active {
                v.choking = true;
            }
        }
    }

    pub fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        for v in &mut self.voices {
            if !v.active {
                continue;
            }
            let Some(buf) = &self.buffers[v.pad] else {
                v.active = false;
                continue;
            };
            let len = buf.len();
            if len < 2 {
                v.active = false;
                continue;
            }
            let cfg = self.configs[v.pad];
            let step = cfg.ratio as f64;
            let amp_l = v.velocity * cfg.gain * cfg.pan_l * std::f32::consts::SQRT_2;
            let amp_r = v.velocity * cfg.gain * cfg.pan_r * std::f32::consts::SQRT_2;

            for (l_out, r_out) in left.iter_mut().zip(right.iter_mut()) {
                let i = v.pos as usize;
                if i + 1 >= len {
                    v.active = false;
                    break;
                }
                let frac = (v.pos - i as f64) as f32;
                let sl = buf.left[i] + (buf.left[i + 1] - buf.left[i]) * frac;
                let sr = buf.right[i] + (buf.right[i + 1] - buf.right[i]) * frac;
                if v.choking {
                    v.choke_gain -= self.choke_step;
                    if v.choke_gain <= 0.0 {
                        v.active = false;
                        break;
                    }
                }
                *l_out += sl * amp_l * v.choke_gain;
                *r_out += sr * amp_r * v.choke_gain;
                v.pos += step;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dual_banks_play_independently_and_isolate_choke_groups() {
        let mut ds = DrumSampler::new(48_000.0);
        let buf = PadBuffer {
            left: Arc::from(vec![0.5f32; 4096]),
            right: Arc::from(vec![0.5f32; 4096]),
        };
        // Bank A pad 6 (MIDI 42) and Bank B pad 6 (MIDI 58) share choke_group 1
        ds.swap_pad_buffer(6, Some(buf.clone()));
        ds.swap_pad_buffer(16 + 6, Some(buf));
        ds.apply_pad_configs_bank(0, &[DrumPad {
            index: 6, name: "CHH A".into(), asset: None, gain_db: 0.0, pan: 0.0,
            tune_semitones: 0.0, muted: false, choke_group: Some(1),
        }]);
        ds.apply_pad_configs_bank(1, &[DrumPad {
            index: 6, name: "OHH B".into(), asset: None, gain_db: 0.0, pan: 0.0,
            tune_semitones: 0.0, muted: false, choke_group: Some(1),
        }]);

        // Trigger Bank B (MIDI 58), then Bank A (MIDI 42) — Bank B voice must NOT choke!
        ds.note_on(58, 127);
        ds.note_on(42, 127);
        let active_b = ds.voices.iter().find(|v| v.active && v.pad == 22).expect("bank B active");
        assert!(!active_b.choking, "Bank A choke must not cut Bank B tails");

        let mut l = vec![0.0f32; 128];
        let mut r = vec![0.0f32; 128];
        ds.process(&mut l, &mut r);
        assert!(l[10] > 0.7, "both banks sum simultaneously");
    }
}
