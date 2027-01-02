//! "Vocal Tune": pitch correction for a single recorded voice, on the processor.
//!
//! The voice is cut into grains of exactly two vocal cycles, and the grains are laid down again at the
//! corrected distance (pitch-synchronous overlap-add). Each grain keeps its shape, so the character of
//! the voice (its formants) stays while the note moves. Sounds without a pitch, such as breaths and
//! "s", pass through unchanged. Nothing is allocated in `process`.

use crate::dsp_pitch::quantize_midi_to_scale;
use std::f32::consts::PI;

const MIN_HZ: f32 = 65.0;
const MAX_HZ: f32 = 1_100.0;
/// All of these are at the analysis rate of about 24 kHz.
const WINDOW: usize = 512;
const MAX_LAG: usize = 380;
const SPAN: usize = WINDOW + MAX_LAG;
const TRACK: usize = 128;
const MARKS: usize = 256;
/// Interpolation filter length for grains placed between two samples.
const TAPS: usize = 16;

/// Delay of the effect in samples; playback and export compensate for it.
pub fn vocal_tune_latency(sample_rate: f32) -> usize {
    (sample_rate * 0.064) as usize
}

#[derive(Clone, Copy, Default)]
struct Frame {
    at: f64,
    /// Cycle length in samples, 0 without a pitch.
    period: f32,
    /// Corrected pitch divided by sung pitch.
    ratio: f32,
}

#[derive(Clone, Copy, Default)]
struct Mark {
    at: f64,
    half: f32,
    /// 0 without a pitch.
    ratio: f32,
}

pub struct VocalTuneDsp {
    key: u8,
    scale: u8,
    robot: f32,
    amount: f32,
    sample_rate: f32,
    decim: usize,
    hop: usize,
    latency: usize,
    mask: usize,
    input: [Vec<f32>; 2],
    mono: Vec<f32>,
    out: [Vec<f32>; 2],
    weight: Vec<f32>,
    /// Samples received so far.
    now: i64,
    low_pass: [f32; 4],
    small: Vec<f32>,
    small_n: i64,
    window: Vec<f32>,
    diff: Vec<f32>,
    frames: [Frame; TRACK],
    frame_n: usize,
    raw: [f32; 3],
    voiced: bool,
    last_period: f32,
    marks: [Mark; MARKS],
    mark_n: usize,
    next_grain: f64,
    // note choice
    singing: bool,
    heard: f32,
    note: f32,
    correction: f32,
}

impl VocalTuneDsp {
    pub fn new(key: u8, scale: u8, robot: f32, amount: f32, sample_rate: f32) -> Self {
        let decim = ((sample_rate / 24_000.0).round() as usize).max(1);
        let latency = vocal_tune_latency(sample_rate);
        let size = (latency * 2 + SPAN * decim).next_power_of_two();
        let mut s = Self {
            key: 0,
            scale: 0,
            robot: 0.0,
            amount: 0.0,
            sample_rate,
            decim,
            hop: ((sample_rate * 0.005) as usize).max(1),
            latency,
            mask: size - 1,
            input: [vec![0.0; size], vec![0.0; size]],
            mono: vec![0.0; size],
            out: [vec![0.0; size], vec![0.0; size]],
            weight: vec![0.0; size],
            now: 0,
            low_pass: [0.0; 4],
            small: vec![0.0; SPAN.next_power_of_two() * 2],
            small_n: 0,
            window: vec![0.0; SPAN + 1],
            diff: vec![0.0; MAX_LAG + 1],
            frames: [Frame::default(); TRACK],
            frame_n: 0,
            raw: [0.0; 3],
            voiced: false,
            last_period: 0.0,
            marks: [Mark::default(); MARKS],
            mark_n: 0,
            next_grain: 0.0,
            singing: false,
            heard: 0.0,
            note: 0.0,
            correction: 0.0,
        };
        s.apply_params(key, scale, robot, amount);
        s
    }

    pub fn apply_params(&mut self, key: u8, scale: u8, robot: f32, amount: f32) {
        self.key = key % 12;
        self.scale = scale.min(4);
        self.robot = robot.clamp(0.0, 1.0);
        self.amount = amount.clamp(0.0, 1.0);
    }

    pub fn params(&self) -> (u8, u8, f32, f32) {
        (self.key, self.scale, self.robot, self.amount)
    }

    pub fn reset(&mut self) {
        for b in self.input.iter_mut().chain(&mut self.out) {
            b.fill(0.0);
        }
        self.mono.fill(0.0);
        self.weight.fill(0.0);
        self.small.fill(0.0);
        self.low_pass = [0.0; 4];
        self.now = 0;
        self.small_n = 0;
        self.frame_n = 0;
        self.raw = [0.0; 3];
        self.voiced = false;
        self.mark_n = 0;
        self.next_grain = 0.0;
        self.singing = false;
        self.correction = 0.0;
    }

    pub fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        // Two gentle low-pass stages keep hiss out of the pitch analysis.
        let lp = 1.0 - (-2.0 * PI * 2_500.0 / self.sample_rate).exp();
        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            let i = self.now as usize & self.mask;
            let (x, y) = (if l.is_finite() { *l } else { 0.0 }, if r.is_finite() { *r } else { 0.0 });
            self.input[0][i] = x;
            self.input[1][i] = y;
            let mut m = 0.5 * (x + y);
            for z in &mut self.low_pass[..3] {
                *z += lp * (m - *z);
                m = *z;
            }
            self.mono[i] = m;
            if self.now % self.decim as i64 == 0 {
                let k = self.small_n as usize % self.small.len();
                self.small[k] = m;
                self.small_n += 1;
            }
            self.now += 1;
            if self.now % self.hop as i64 == 0 {
                self.analyse();
                self.add_marks();
                self.add_grains();
            }

            let o = self.now - 1 - self.latency as i64;
            if o >= 0 {
                let o = o as usize & self.mask;
                let w = self.weight[o].max(0.1);
                *l = self.out[0][o] / w;
                *r = self.out[1][o] / w;
                self.out[0][o] = 0.0;
                self.out[1][o] = 0.0;
                self.weight[o] = 0.0;
            } else {
                *l = 0.0;
                *r = 0.0;
            }
        }
    }

    /// Cycle length around the middle of the newest stretch of audio, in analysis samples.
    fn detect(&mut self) -> Option<f32> {
        if self.small_n < SPAN as i64 + 1 {
            return None;
        }
        let n = self.small.len() as i64;
        let start = self.small_n - SPAN as i64 - 1;
        for (j, w) in self.window.iter_mut().enumerate() {
            *w = self.small[((start + j as i64) % n) as usize];
        }
        let x = &self.window;
        let energy = x.iter().map(|v| v * v).sum::<f32>() / SPAN as f32;
        if energy < 1e-7 {
            return None;
        }
        // Both compared stretches lie symmetrically around the same middle, whatever the lag.
        for lag in 1..=MAX_LAG {
            let a = (SPAN - WINDOW - lag) / 2;
            let (p, q) = (&x[a..a + WINDOW], &x[a + lag..a + lag + WINDOW]);
            self.diff[lag] = p.iter().zip(q).map(|(p, q)| (p - q) * (p - q)).sum();
        }
        let rate = self.sample_rate / self.decim as f32;
        let min_lag = ((rate / MAX_HZ) as usize).max(2);
        let mut sum = 0.0;
        for lag in 1..=MAX_LAG {
            sum += self.diff[lag];
            self.diff[lag] = if sum > 0.0 { self.diff[lag] * lag as f32 / sum } else { 1.0 };
        }
        let d = &self.diff;
        let is_dip = |l: usize| d[l] <= d[l - 1] && d[l] < d[l + 1];
        let lowest = (min_lag..MAX_LAG).filter(|&l| is_dip(l)).map(|l| d[l]).fold(f32::MAX, f32::min);
        if lowest > if self.voiced { 0.35 } else { 0.2 } {
            return None;
        }
        // The shortest clear cycle is the note; jumps away from the current note need better evidence.
        let mut best = (f32::MAX, 0);
        for l in (min_lag..MAX_LAG).filter(|&l| is_dip(l) && d[l] < lowest + 0.12) {
            let mut cost = d[l] + 0.05 * (l as f32).log2();
            if self.voiced && self.last_period > 0.0 {
                cost += 0.12 * (l as f32 * self.decim as f32 / self.last_period).log2().abs().min(1.0);
            }
            if cost < best.0 {
                best = (cost, l);
            }
        }
        let l = best.1;
        if l == 0 {
            return None;
        }
        let (a, b, c) = (d[l - 1], d[l], d[l + 1]);
        let curve = a - 2.0 * b + c;
        let shift = if curve > 1e-9 { (0.5 * (a - c) / curve).clamp(-0.5, 0.5) } else { 0.0 };
        Some(l as f32 + shift)
    }

    fn analyse(&mut self) {
        let period = self.detect().map_or(0.0, |p| p * self.decim as f32);
        self.voiced = period > 0.0 && period < self.sample_rate / MIN_HZ;
        if self.voiced {
            self.last_period = period;
        }
        // The middle of three readings removes single wrong ones.
        self.raw = [self.raw[1], self.raw[2], if self.voiced { period } else { 0.0 }];
        let [a, b, c] = self.raw;
        let period = a.max(b).min(a.min(b).max(c));
        let at = (self.now - ((SPAN + 1) * self.decim) as i64 / 2 - self.hop as i64) as f64;
        let ratio = self.choose_ratio(period);
        self.frames[self.frame_n % TRACK] = Frame { at, period, ratio };
        self.frame_n += 1;
    }

    fn choose_ratio(&mut self, period: f32) -> f32 {
        if period <= 0.0 {
            self.singing = false;
            self.correction = 0.0;
            return 1.0;
        }
        let sung = 69.0 + 12.0 * (self.sample_rate / period / 440.0).log2();
        let natural = 1.0 - self.robot;
        let step = self.hop as f32 / self.sample_rate;
        // 1 follows at once; smaller values follow within about `secs`.
        let follow = |secs: f32| if secs < step { 1.0 } else { step / secs };
        let starting = !self.singing || (sung - self.heard).abs() > 2.0;
        self.singing = true;
        // The note is chosen from a slightly calmer pitch, so that vibrato does not flip it.
        self.heard = if starting { sung } else { self.heard + (sung - self.heard) * follow(0.03 * natural) };
        let nearest = quantize_midi_to_scale(self.heard, self.key, self.scale);
        let farther = (self.heard - self.note).abs() - (self.heard - nearest).abs();
        // Near the border between two notes, stay on the current one.
        if starting || farther > 0.2 || quantize_midi_to_scale(self.note, self.key, self.scale) != self.note {
            self.note = nearest;
        }
        let wanted = self.note - sung;
        if starting {
            self.correction = 0.5 * (1.0 + self.robot) * wanted;
        }
        // Steady errors are pulled in, while movement faster than this, like vibrato, mostly stays.
        self.correction += (wanted - self.correction) * follow(0.055 * natural);
        // The correction lags behind quick note changes. It may not push the voice away from its note
        // or past it by more than this.
        let slack = 0.05 * natural;
        let applied = self.correction.clamp(wanted.min(0.0) - slack, wanted.max(0.0) + slack);
        2.0_f32.powf(applied.clamp(-12.0, 12.0) * self.amount / 12.0)
    }

    fn frame_at(&self, at: f64) -> Frame {
        let newest = self.frame_n - 1;
        let back = ((self.frames[newest % TRACK].at - at) / self.hop as f64).round().max(0.0) as usize;
        self.frames[(newest - back.min(newest).min(TRACK - 1)) % TRACK]
    }

    /// Mark every vocal cycle, always at the same point of its shape.
    fn add_marks(&mut self) {
        let limit = self.frames[(self.frame_n - 1) % TRACK].at;
        loop {
            let prev = if self.mark_n == 0 { Mark::default() } else { self.marks[(self.mark_n - 1) % MARKS] };
            let f = self.frame_at(prev.at);
            let plain = self.hop as f64;
            let mut next = Mark { at: prev.at + plain, half: plain as f32, ratio: 0.0 };
            if f.period > 0.0 {
                let p = f.period as f64;
                if prev.at + 1.3 * p > limit {
                    return;
                }
                next.at = if prev.ratio > 0.0 { self.align(prev.at, p) } else { self.loudest(prev.at + 0.5 * p, p) };
                let g = self.frame_at(next.at);
                if g.period > 0.0 {
                    next.half = g.period;
                    next.ratio = g.ratio;
                }
            }
            if next.at > limit {
                return;
            }
            self.marks[self.mark_n % MARKS] = next;
            self.mark_n += 1;
        }
    }

    fn mono_at(&self, i: i64) -> f32 {
        if i < 0 { 0.0 } else { self.mono[i as usize & self.mask] }
    }

    fn loudest(&self, from: f64, period: f64) -> f64 {
        let from = from as i64;
        (from..from + period as i64)
            .max_by(|a, b| self.mono_at(*a).abs().total_cmp(&self.mono_at(*b).abs()))
            .unwrap_or(from) as f64
    }

    /// The place about one cycle after `prev` that looks most like it.
    fn align(&self, prev: f64, period: f64) -> f64 {
        let (base, half) = (prev.round() as i64, (period * 0.5) as i64);
        let reach = ((period * 0.12) as i64).max(2);
        let guess = (prev + period).round() as i64;
        let match_at = |c: i64| {
            let (mut dot, mut power) = (0.0_f32, 1e-9_f32);
            for j in -half..=half {
                let y = self.mono_at(c + j);
                dot += self.mono_at(base + j) * y;
                power += y * y;
            }
            dot / power.sqrt()
        };
        let mut best = (f32::MIN, guess);
        for c in guess - reach..=guess + reach {
            let m = match_at(c);
            if m > best.0 {
                best = (m, c);
            }
        }
        let (a, b, c) = (match_at(best.1 - 1), best.0, match_at(best.1 + 1));
        let curve = a - 2.0 * b + c;
        let shift = if curve < -1e-12 { (0.5 * (a - c) / curve).clamp(-0.5, 0.5) } else { 0.0 };
        // `base` was rounded, so carry its remainder.
        best.1 as f64 + shift as f64 + (prev - base as f64)
    }

    fn add_grains(&mut self) {
        let oldest = self.mark_n.saturating_sub(MARKS);
        let Some(last) = self.mark_n.checked_sub(1) else { return };
        let limit = self.marks[last % MARKS].at;
        while self.next_grain <= limit {
            let c = self.next_grain;
            let mut i = last;
            while i > oldest && (self.marks[(i - 1) % MARKS].at - c).abs() <= (self.marks[i % MARKS].at - c).abs() {
                i -= 1;
            }
            let m = self.marks[i % MARKS];
            if m.ratio > 0.0 {
                self.lay_grain(c, m);
                self.next_grain = c + (m.half / m.ratio) as f64;
            } else {
                // No pitch: put the sound back exactly where it was.
                self.lay_grain(m.at, m);
                self.next_grain = if i < last { self.marks[(i + 1) % MARKS].at } else { m.at + m.half as f64 };
            }
        }
    }

    fn lay_grain(&mut self, centre: f64, m: Mark) {
        let half = m.half as f64;
        let first = (centre - half).ceil() as i64;
        let end = (centre + half).floor() as i64;
        let earliest = self.now - self.latency as i64;
        let offset = m.at - centre;
        let whole = offset.floor() as i64;
        let frac = (offset - offset.floor()) as f32;
        let mut taps = [0.0_f32; TAPS];
        let exact = !(1e-4..=1.0 - 1e-4).contains(&frac);
        let whole = if exact && frac > 0.5 { whole + 1 } else { whole };
        if !exact {
            let mut sum = 0.0;
            for (k, t) in taps.iter_mut().enumerate() {
                let d = k as f32 - (TAPS / 2 - 1) as f32 - frac;
                *t = (PI * d).sin() / (PI * d) * (0.5 + 0.5 * (2.0 * PI * d / (TAPS as f32 + 1.0)).cos());
                sum += *t;
            }
            taps.iter_mut().for_each(|t| *t /= sum);
        }
        for n in first.max(earliest).max(0)..=end {
            let w = 0.5 + 0.5 * (std::f64::consts::PI * (n as f64 - centre) / half).cos() as f32;
            let o = n as usize & self.mask;
            let src = n + whole;
            for (out, input) in self.out.iter_mut().zip(&self.input) {
                let at = |i: i64| if i < 0 { 0.0 } else { input[i as usize & self.mask] };
                let v = if exact {
                    at(src)
                } else {
                    taps.iter().enumerate().map(|(k, t)| t * at(src + k as i64 - (TAPS / 2 - 1) as i64)).sum()
                };
                out[o] += v * w;
            }
            self.weight[o] += w;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48_000.0;

    fn run(key: u8, scale: u8, robot: f32, amount: f32, sr: f32, input: &[f32]) -> Vec<f32> {
        let mut t = VocalTuneDsp::new(key, scale, robot, amount, sr);
        let lat = vocal_tune_latency(sr);
        let mut l = input.to_vec();
        l.resize(input.len() + lat, 0.0);
        let mut r = l.clone();
        for (a, b) in l.chunks_mut(129).zip(r.chunks_mut(129)) {
            t.process(a, b);
        }
        assert_eq!(l, r);
        l.drain(..lat);
        l
    }

    /// A buzzy tone through two fixed resonances, like a sung vowel.
    fn voice(sr: f32, secs: f32, hz: impl Fn(f32) -> f32) -> Vec<f32> {
        let mut phase = 0.0_f64;
        (0..(sr * secs) as usize)
            .map(|i| {
                let f = hz(i as f32 / sr);
                phase += (f / sr) as f64;
                (1..30)
                    .map(|h| (h as f32, h as f32 * f))
                    .filter(|(_, fh)| *fh < 8_000.0)
                    .map(|(h, fh)| {
                        let peak = |c: f32, w: f32| 1.0 / (1.0 + ((fh - c) / w).powi(2));
                        let level = 0.25 * (peak(700.0, 130.0) + 0.6 * peak(1_200.0, 150.0)) + 0.01;
                        level * (std::f64::consts::TAU * phase * h as f64).sin() as f32
                    })
                    .sum()
            })
            .collect()
    }

    /// Strength of one frequency.
    fn tone(x: &[f32], hz: f32, sr: f32) -> f32 {
        let (mut s, mut c) = (0.0_f64, 0.0_f64);
        for (i, v) in x.iter().enumerate() {
            let w = 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / x.len() as f64).cos();
            let a = std::f64::consts::TAU * hz as f64 * i as f64 / sr as f64;
            s += *v as f64 * w * a.sin();
            c += *v as f64 * w * a.cos();
        }
        ((s * s + c * c).sqrt() / x.len() as f64) as f32
    }

    fn pitch(x: &[f32], near: f32, sr: f32) -> f32 {
        let cents = |c: i32| near * 2.0_f32.powf(c as f32 / 1200.0);
        let best = (-150..=150)
            .step_by(3)
            .max_by(|a, b| {
                let p = |c: i32| (1..4).map(|h| tone(x, cents(c) * h as f32, sr)).sum::<f32>();
                p(*a).total_cmp(&p(*b))
            })
            .unwrap();
        cents(best)
    }

    fn cents_off(hz: f32, want: f32) -> f32 {
        1200.0 * (hz / want).log2()
    }

    #[test]
    fn off_notes_land_on_the_note_at_every_height_and_rate() {
        for (sung, want, sr) in [
            (84.0, 82.41, 44_100.0),
            (84.0, 82.41, 96_000.0),
            (150.0, 146.83, 48_000.0),
            (226.0, 220.0, 44_100.0),
            (452.0, 440.0, 48_000.0),
            (800.0, 783.99, 96_000.0),
            (800.0, 783.99, 44_100.0),
        ] {
            let out = run(0, 0, 1.0, 1.0, sr, &voice(sr, 0.7, |_| sung));
            let mid = &out[(sr * 0.25) as usize..(sr * 0.6) as usize];
            let off = cents_off(pitch(mid, want, sr), want);
            assert!(off.abs() <= 6.0, "{sung} Hz at {sr}: {off} cents off");
        }
    }

    #[test]
    fn character_stays_when_the_note_moves() {
        // 210 Hz sung, moved up to A (220 Hz): the resonance at 700 Hz must stay.
        let x = voice(SR, 1.0, |_| 210.0);
        let out = run(9, 4, 1.0, 1.0, SR, &x);
        let envelope = |x: &[f32], f0: f32| {
            let m = &x[14_400..43_200];
            let (mut top, mut all) = (0.0, 0.0);
            for h in 1..10 {
                let a = tone(m, f0 * h as f32, SR);
                top += a * f0 * h as f32;
                all += a;
            }
            top / all
        };
        let (before, after) = (envelope(&x, 210.0), envelope(&out, 220.0));
        assert!((after / before - 1.0).abs() < 0.03, "brightness moved from {before} to {after} Hz");
    }

    #[test]
    fn sounds_without_pitch_and_silence_pass_unchanged() {
        let mut s = 1_u32;
        let noise: Vec<f32> = (0..48_000)
            .map(|_| {
                s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (s >> 8) as f32 / 8_388_608.0 - 1.0
            })
            .map(|v| v * 0.2)
            .collect();
        let out = run(0, 1, 1.0, 1.0, SR, &noise);
        let error = noise[2_000..46_000].iter().zip(&out[2_000..]).map(|(a, b)| (a - b) * (a - b)).sum::<f32>() / 44_000.0;
        assert!(error.sqrt() < 0.002, "noise changed by {}", error.sqrt());
        assert!(run(0, 1, 1.0, 1.0, SR, &[0.0; 9_000]).iter().all(|v| *v == 0.0));
    }

    #[test]
    fn natural_keeps_vibrato_and_robot_removes_it() {
        // A3, 8 cents flat, with 34 cents of vibrato either way.
        let x = voice(SR, 1.6, |t| 220.0 * 2.0_f32.powf((-0.08 + 0.34 * (t * 34.5).sin()) / 12.0));
        let wobble = |x: &[f32]| {
            let p: Vec<f32> = (0..14)
                .map(|i| cents_off(pitch(&x[28_800 + i * 1_600..][..2_400], 220.0, SR), 220.0))
                .collect();
            let mean = p.iter().sum::<f32>() / p.len() as f32;
            (mean, p.iter().fold(f32::MIN, |a, b| a.max(*b)) - p.iter().fold(f32::MAX, |a, b| a.min(*b)))
        };
        let (_, sung) = wobble(&x);
        let (centre, natural) = wobble(&run(0, 0, 0.0, 1.0, SR, &x));
        let (_, robot) = wobble(&run(0, 0, 1.0, 1.0, SR, &x));
        assert!(natural > 0.7 * sung, "vibrato {sung} became {natural}");
        assert!(centre.abs() < 8.0, "centre {centre} cents off");
        assert!(robot < 0.35 * sung, "robot kept {robot} of {sung}");
    }

    #[test]
    fn natural_corrects_both_of_two_neighbouring_notes() {
        // A flat A3, then a sharp B3, half a second each.
        let (a, b) = (220.0 * 2.0_f32.powf(-0.03), 246.94 * 2.0_f32.powf(0.03));
        let out = run(0, 0, 0.0, 1.0, SR, &voice(SR, 1.0, |t| if t < 0.5 { a } else { b }));
        for (from, want) in [(9_600, 220.0), (33_600, 246.94)] {
            let off = cents_off(pitch(&out[from..from + 12_000], want, SR), want);
            assert!(off.abs() <= 6.0, "{want} Hz is {off} cents off");
        }
    }

    #[test]
    fn natural_leaves_quick_in_tune_notes_in_tune() {
        // A new note of C major every 0.15 s, reached with a 30 ms slide.
        let notes = [60.0, 62.0, 64.0, 65.0, 67.0, 64.0, 62.0, 60.0_f32];
        let at = |t: f32| {
            let n = ((t / 0.15) as usize).min(notes.len() - 1);
            let from = notes[n.saturating_sub(1)];
            let m = from + (notes[n] - from) * ((t - n as f32 * 0.15) / 0.03).min(1.0);
            440.0 * 2.0_f32.powf((m - 69.0) / 12.0)
        };
        let out = run(0, 0, 0.2, 1.0, SR, &voice(SR, 1.2, at));
        for (n, note) in notes.iter().enumerate() {
            let want = 440.0 * 2.0_f32.powf((note - 69.0) / 12.0);
            let from = ((n as f32 * 0.15 + 0.05) * SR) as usize;
            let off = cents_off(pitch(&out[from..from + 4_000], want, SR), want);
            assert!(off.abs() <= 9.0, "note {n} is {off} cents off");
        }
    }

    #[test]
    fn moving_notes_have_no_clicks() {
        let x = voice(SR, 2.0, |t| if t < 1.0 { 200.0 + 60.0 * t } else { 330.0 });
        let out = run(0, 1, 0.3, 1.0, SR, &x);
        let rough = |x: &[f32]| x.windows(3).map(|w| (w[0] - 2.0 * w[1] + w[2]).abs()).fold(0.0, f32::max);
        assert!(rough(&out[4_800..91_200]) < 1.6 * rough(&x[4_800..91_200]), "{} vs {}", rough(&out), rough(&x));
    }
}
