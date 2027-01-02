//! Built-in Tier 0 real-time Pitch Correction (`Auto-Tune`) DSP behind a clean
//! `PitchDetector` trait so future optional CPU neural detectors (e.g. `FCPE` ONNX)
//! drop straight into the exact same pitch-shifter and UI card.
//!
//! Zero heap allocations inside `process`.

use crate::smoothing::SmoothedParam;
use daw_core::PitchCorrectParamId;
use std::f32::consts::TAU;

const ANALYSIS_WIN: usize = 1024;
const DECIM_WIN: usize = ANALYSIS_WIN / 2;
/// Average delay of the two overlapping grains: what the shifted voice lags behind the input.
pub const PITCH_CORRECT_LATENCY: usize = 4 + GRAIN_LEN as usize / 2;
const ANALYSIS_HOP: usize = 512;
const RING_CAP: usize = 4096;
const GRAIN_LEN: f32 = 1024.0;
const MIN_HZ: f32 = 75.0;
const MAX_HZ: f32 = 1100.0;

/// Swappable monophonic pitch-detection backend (Tier 0 YIN DSP today, optional neural later).
pub trait PitchDetector: Send {
    fn detect_hz(&mut self, ring: &[f32], write_idx: usize, sample_rate: f32) -> Option<f32>;
}

/// Zero-allocation, 2x-decimated YIN fundamental-frequency estimator with parabolic interpolation.
/// Copying into a contiguous decimated slice removes ring-buffer modulo divisions from the hot loop
/// and reduces compute ~25-30x so real-time 128-sample callbacks stay well within budget.
pub struct YinPitchDetector {
    decim: Vec<f32>,
    diff: Vec<f32>,
    cmnd: Vec<f32>,
    max_lag: usize,
    /// 2 at 44.1/48 kHz, 4 at 88.2/96 kHz…: keeps the analysed time span, and so the lowest note, the same.
    decimation: usize,
    threshold: f32,
}

impl YinPitchDetector {
    pub fn new(sample_rate: f32) -> Self {
        let decimation = decimation_for(sample_rate);
        let eff_sr = sample_rate / decimation as f32;
        let max_lag = ((eff_sr / MIN_HZ).ceil() as usize).clamp(32, DECIM_WIN - 4);
        Self {
            decim: vec![0.0; DECIM_WIN],
            diff: vec![0.0; max_lag + 2],
            cmnd: vec![0.0; max_lag + 2],
            max_lag,
            decimation,
            threshold: 0.16,
        }
    }
}

fn decimation_for(sample_rate: f32) -> usize {
    ((sample_rate / 48_000.0).round() as usize).clamp(1, 4) * 2
}

impl PitchDetector for YinPitchDetector {
    fn detect_hz(&mut self, ring: &[f32], write_idx: usize, sample_rate: f32) -> Option<f32> {
        let cap = ring.len();
        let dec = self.decimation;
        let dwin = DECIM_WIN.min(cap / 2 / dec);
        let win = dwin * dec;
        if dwin < 32 {
            return None;
        }
        let eff_sr = sample_rate / dec as f32;
        let min_lag = ((eff_sr / MAX_HZ).floor() as usize).max(2);
        let max_lag = self.max_lag.min(dwin - 4);
        if max_lag <= min_lag + 2 {
            return None;
        }

        // Copy latest `win` samples into a contiguous decimated buffer (box-average anti-alias)
        // and measure energy in a single pass with zero modulo inside the inner YIN loop.
        let base = (write_idx + cap - win) % cap;
        let mut energy = 0.0f32;
        for i in 0..dwin {
            let mut idx = (base + i * dec) % cap;
            let mut s = 0.0;
            for _ in 0..dec {
                s += ring[idx];
                idx = if idx + 1 < cap { idx + 1 } else { 0 };
            }
            let s = s / dec as f32;
            self.decim[i] = s;
            energy += s * s;
        }
        let rms = (energy / dwin as f32).sqrt();
        if rms < 0.008 {
            return None;
        }

        let buf = &self.decim[..dwin];
        self.diff[0] = 0.0;
        for lag in 1..=max_lag {
            let limit = dwin - lag;
            let a = &buf[..limit];
            let b = &buf[lag..dwin];
            let mut sum = 0.0f32;
            for (&x, &y) in a.iter().zip(b.iter()) {
                let d = x - y;
                sum += d * d;
            }
            self.diff[lag] = sum;
        }

        // Cumulative mean normalized difference (CMND)
        self.cmnd[0] = 1.0;
        let mut running = 0.0f32;
        for lag in 1..=max_lag {
            running += self.diff[lag];
            self.cmnd[lag] = if running > 1e-12 {
                self.diff[lag] * (lag as f32) / running
            } else {
                1.0
            };
        }

        // First local minimum beneath threshold, falling back to global minimum if clear.
        let mut best_lag = None;
        let mut lag = min_lag;
        while lag < max_lag {
            if self.cmnd[lag] < self.threshold {
                while lag + 1 < max_lag && self.cmnd[lag + 1] < self.cmnd[lag] {
                    lag += 1;
                }
                best_lag = Some(lag);
                break;
            }
            lag += 1;
        }
        let tau = best_lag.or_else(|| {
            let mut min_i = min_lag;
            let mut min_v = f32::MAX;
            for k in min_lag..max_lag {
                if self.cmnd[k] < min_v {
                    min_v = self.cmnd[k];
                    min_i = k;
                }
            }
            (min_v < 0.35).then_some(min_i)
        })?;

        // Parabolic refinement around `tau` for sub-sample accuracy
        let better_tau = if tau > 1 && tau + 1 < max_lag {
            let s0 = self.cmnd[tau - 1];
            let s1 = self.cmnd[tau];
            let s2 = self.cmnd[tau + 1];
            let denom = 2.0 * (2.0 * s1 - s2 - s0);
            if denom.abs() > 1e-9 {
                (tau as f32 + (s2 - s0) / denom).clamp(min_lag as f32, max_lag as f32)
            } else {
                tau as f32
            }
        } else {
            tau as f32
        };

        let hz = eff_sr / better_tau;
        (hz >= MIN_HZ && hz <= MAX_HZ).then_some(hz)
    }
}

/// Snap a continuous MIDI note number to the nearest degree in `(key, scale)`.
pub fn quantize_midi_to_scale(midi: f32, key: u8, scale: u8) -> f32 {
    let degrees: &[u8] = match scale {
        1 => &[0, 2, 4, 5, 7, 9, 11], // Major
        2 => &[0, 2, 3, 5, 7, 8, 10], // Natural Minor
        3 => &[0, 2, 4, 7, 9],        // Major Pentatonic
        4 => &[0, 3, 5, 7, 10],       // Minor Pentatonic
        _ => &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11], // Chromatic
    };
    let root = (key % 12) as i32;
    let base_note = midi.round() as i32;
    let mut best = base_note as f32;
    let mut best_dist = f32::MAX;
    for candidate in (base_note - 6)..=(base_note + 6) {
        let pc = (candidate - root).rem_euclid(12) as u8;
        if degrees.contains(&pc) {
            let dist = (candidate as f32 - midi).abs();
            if dist < best_dist {
                best_dist = dist;
                best = candidate as f32;
            }
        }
    }
    best
}

pub struct PitchCorrectDsp {
    key: u8,
    scale: u8,
    retune_ms: f32,
    mix: SmoothedParam,
    mono_ring: Vec<f32>,
    buf_l: Vec<f32>,
    buf_r: Vec<f32>,
    write_idx: usize,
    mono_idx: usize,
    hop_counter: usize,
    phase: f32,
    cur_ratio: f32,
    target_ratio: f32,
    detector: Box<dyn PitchDetector>,
}

impl PitchCorrectDsp {
    pub fn new(key: u8, scale: u8, retune_ms: f32, mix: f32, sample_rate: f32) -> Self {
        Self {
            key: key % 12,
            scale: scale.min(4),
            retune_ms: retune_ms.clamp(0.0, 200.0),
            mix: SmoothedParam::new(mix.clamp(0.0, 1.0), 10.0, sample_rate),
            mono_ring: vec![0.0; RING_CAP.max(DECIM_WIN * decimation_for(sample_rate) * 2)],
            buf_l: vec![0.0; RING_CAP],
            buf_r: vec![0.0; RING_CAP],
            write_idx: 0,
            mono_idx: 0,
            hop_counter: 0,
            phase: 0.0,
            cur_ratio: 1.0,
            target_ratio: 1.0,
            detector: Box::new(YinPitchDetector::new(sample_rate)),
        }
    }

    pub fn apply_params(&mut self, key: u8, scale: u8, retune_ms: f32, mix: f32) {
        self.key = key % 12;
        self.scale = scale.min(4);
        self.retune_ms = retune_ms.clamp(0.0, 200.0);
        self.mix.set_target(mix.clamp(0.0, 1.0));
    }

    pub fn set_param(&mut self, id: u32, val: f32) {
        match id {
            x if x == PitchCorrectParamId::Key as u32 => self.key = val.round().clamp(0.0, 11.0) as u8,
            x if x == PitchCorrectParamId::Scale as u32 => self.scale = val.round().clamp(0.0, 4.0) as u8,
            x if x == PitchCorrectParamId::RetuneMs as u32 => self.retune_ms = val.clamp(0.0, 200.0),
            x if x == PitchCorrectParamId::Mix as u32 => self.mix.set_target(val.clamp(0.0, 1.0)),
            _ => {}
        }
    }

    pub fn reset(&mut self) {
        self.mono_ring.fill(0.0);
        self.buf_l.fill(0.0);
        self.buf_r.fill(0.0);
        self.write_idx = 0;
        self.mono_idx = 0;
        self.hop_counter = 0;
        self.phase = 0.0;
        self.cur_ratio = 1.0;
        self.target_ratio = 1.0;
    }

    #[inline]
    fn read_linear(buf: &[f32], write_idx: usize, delay_samples: f32) -> f32 {
        let cap = buf.len();
        let d = delay_samples.clamp(0.0, (cap - 2) as f32);
        let pos = (write_idx as f32 - d).rem_euclid(cap as f32);
        let i0 = (pos as usize) % cap;
        let i1 = (i0 + 1) % cap;
        let frac = pos - pos.floor();
        buf[i0] + (buf[i1] - buf[i0]) * frac
    }

    pub fn process(&mut self, left: &mut [f32], right: &mut [f32], sample_rate: f32) {
        let cap = self.buf_l.len();
        let coeff = if self.retune_ms <= 0.5 {
            1.0
        } else {
            1.0 - (-1.0 / (self.retune_ms * 0.001 * sample_rate)).exp()
        };

        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            let dry_l = *l;
            let dry_r = *r;
            self.buf_l[self.write_idx] = dry_l;
            self.buf_r[self.write_idx] = dry_r;
            self.mono_ring[self.mono_idx] = 0.5 * (dry_l + dry_r);

            self.hop_counter += 1;
            if self.hop_counter >= ANALYSIS_HOP {
                self.hop_counter = 0;
                if let Some(hz) = self.detector.detect_hz(&self.mono_ring, self.mono_idx, sample_rate) {
                    let midi = 69.0 + 12.0 * (hz / 440.0).log2();
                    let target_midi = quantize_midi_to_scale(midi, self.key, self.scale);
                    let target_hz = 440.0 * 2.0f32.powf((target_midi - 69.0) / 12.0);
                    self.target_ratio = (target_hz / hz).clamp(0.5, 2.0);
                } else {
                    self.target_ratio = 1.0;
                }
            }

            self.cur_ratio += (self.target_ratio - self.cur_ratio) * coeff;

            // Constant-power dual-tap Hann granular shift (`w0 + w1 == 1.0` at every sample).
            let phase2 = (self.phase + 0.5) % 1.0;
            let d0 = 4.0 + self.phase * GRAIN_LEN;
            let d1 = 4.0 + phase2 * GRAIN_LEN;
            let w0 = 0.5 * (1.0 - (TAU * self.phase).cos());
            let w1 = 0.5 * (1.0 - (TAU * phase2).cos());

            let wl = Self::read_linear(&self.buf_l, self.write_idx, d0) * w0
                + Self::read_linear(&self.buf_l, self.write_idx, d1) * w1;
            let wr = Self::read_linear(&self.buf_r, self.write_idx, d0) * w0
                + Self::read_linear(&self.buf_r, self.write_idx, d1) * w1;

            self.phase = (self.phase + (1.0 - self.cur_ratio) / GRAIN_LEN).rem_euclid(1.0);
            // The dry part waits for the shifted part, so blending them does not smear the voice.
            let dry_idx = (self.write_idx + cap - PITCH_CORRECT_LATENCY) % cap;
            let (dry_l, dry_r) = (self.buf_l[dry_idx], self.buf_r[dry_idx]);

            self.mono_idx = (self.mono_idx + 1) % self.mono_ring.len();
            self.write_idx += 1;
            if self.write_idx >= cap {
                self.write_idx = 0;
            }

            let mx = self.mix.next().clamp(0.0, 1.0);
            *l = dry_l * (1.0 - mx) + wl * mx;
            *r = dry_r * (1.0 - mx) + wr * mx;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_quantization_snaps_to_d_major_and_chromatic() {
        // D Major: D(2), E(4), F#(6), G(7), A(9), B(11), C#(1)
        // MIDI 65 is F4 (not in D Major) -> snaps cleanly to F#4 (66) or E4 (64)
        let q = quantize_midi_to_scale(65.3, 2, 1);
        assert_eq!(q, 66.0);
        // Chromatic snaps 69.37 (sharp A4) directly to 69.0 (A4)
        assert_eq!(quantize_midi_to_scale(69.37, 0, 0), 69.0);
    }

    #[test]
    fn pitch_correct_snaps_460hz_sine_to_chromatic_and_scale_targets() {
        let sr = 48_000.0;
        let len = 48_000; // 1.0s
        let base_wave: Vec<f32> = (0..len)
            .map(|i| (TAU * 460.0 * i as f32 / sr).sin() * 0.5)
            .collect();

        // 1. Chromatic: 460 Hz is closer to A#4 (466.16 Hz) than A4 (440 Hz)
        let mut l = base_wave.clone();
        let mut r = base_wave.clone();
        let mut dsp_chrom = PitchCorrectDsp::new(0, 0, 0.0, 1.0, sr);
        dsp_chrom.process(&mut l, &mut r, sr);
        assert!(l.iter().all(|x| x.is_finite() && x.abs() <= 1.0));
        let mut det = YinPitchDetector::new(sr);
        let got_chrom = det.detect_hz(&l[len - 4096..], 4095, sr).expect("chromatic pitch");
        let cents_chrom = 1200.0 * (got_chrom / 466.1638).log2().abs();
        assert!(
            cents_chrom < 15.0,
            "expected Chromatic A#4 (466.16 Hz), got {got_chrom:.2} Hz ({cents_chrom:.1} cents off)"
        );

        // 2. D Major (contains A4 = 440 Hz, excludes A#4): pulls 460 Hz cleanly down to 440 Hz
        let mut l2 = base_wave.clone();
        let mut r2 = base_wave;
        let mut dsp_dmaj = PitchCorrectDsp::new(2, 1, 0.0, 1.0, sr);
        dsp_dmaj.process(&mut l2, &mut r2, sr);
        let got_dmaj = det.detect_hz(&l2[len - 4096..], 4095, sr).expect("D major pitch");
        let cents_dmaj = 1200.0 * (got_dmaj / 440.0).log2().abs();
        assert!(
            cents_dmaj < 15.0,
            "expected D Major A4 (440.00 Hz), got {got_dmaj:.2} Hz ({cents_dmaj:.1} cents off)"
        );
    }

    #[test]
    fn low_notes_are_found_at_high_sample_rates() {
        for sr in [44_100.0f32, 88_200.0, 96_000.0, 192_000.0] {
            let ring: Vec<f32> =
                (0..8192).map(|i| (TAU * 98.0 * i as f32 / sr).sin() * 0.5).collect();
            let hz = YinPitchDetector::new(sr).detect_hz(&ring, 8191, sr).expect("G2 pitch");
            assert!((1200.0 * (hz / 98.0).log2()).abs() < 15.0, "{sr}: got {hz}");
        }
    }

    #[test]
    fn dry_signal_is_delayed_by_the_reported_latency() {
        let mut l = vec![0.0f32; 2048];
        l[10] = 1.0;
        let mut r = l.clone();
        PitchCorrectDsp::new(0, 0, 0.0, 0.0, 48_000.0).process(&mut l, &mut r, 48_000.0);
        let at = l.iter().position(|x| *x > 0.5).unwrap();
        assert_eq!(at, 10 + PITCH_CORRECT_LATENCY);
    }

    #[test]
    fn decimated_yin_detects_low_vocal_pitch_accurately() {
        let sr = 48_000.0;
        let ring: Vec<f32> = (0..4096)
            .map(|i| (TAU * 138.59 * i as f32 / sr).sin() * 0.5)
            .collect();
        let mut det = YinPitchDetector::new(sr);
        let hz = det.detect_hz(&ring, 4095, sr).expect("C#3 pitch");
        let cents = 1200.0 * (hz / 138.59).log2().abs();
        assert!(cents < 12.0, "expected ~138.59 Hz (C#3), got {hz:.2} Hz ({cents:.1} cents off)");
    }
}
