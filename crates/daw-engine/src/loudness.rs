//! Loudness as streaming services measure it: ITU-R BS.1770 / EBU R128 (LUFS) and true peak.
//! Fixed memory, so it can run on the audio thread.

/// Shown for silence.
pub const SILENCE_LUFS: f32 = -70.0;

const BINS: usize = 800; // 0.1 LU each, from -70 to +10 LUFS
const BLOCKS: usize = 4; // gating blocks of 400 ms, a new one every 100 ms

#[derive(Clone, Copy, Default)]
struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
    z: [f64; 2],
}

impl Biquad {
    #[inline]
    fn run(&mut self, x: f64) -> f64 {
        let y = self.b[0] * x + self.z[0];
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}

/// The two stages of the K weighting, for any sample rate.
fn k_weighting(rate: f64) -> [Biquad; 2] {
    let shelf = {
        let (f0, gain, q) = (1_681.974_450_955_533, 3.999_843_853_973_347, 0.707_175_236_955_419_6);
        let k = (std::f64::consts::PI * f0 / rate).tan();
        let vh = 10f64.powf(gain / 20.0);
        let vb = vh.powf(0.499_666_774_154_541_6);
        let a0 = 1.0 + k / q + k * k;
        Biquad {
            b: [(vh + vb * k / q + k * k) / a0, 2.0 * (k * k - vh) / a0, (vh - vb * k / q + k * k) / a0],
            a: [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
            z: [0.0; 2],
        }
    };
    let highpass = {
        let (f0, q) = (38.135_470_876_024_44, 0.500_327_037_323_877_3);
        let k = (std::f64::consts::PI * f0 / rate).tan();
        let a0 = 1.0 + k / q + k * k;
        Biquad { b: [1.0, -2.0, 1.0], a: [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0], z: [0.0; 2] }
    };
    [shelf, highpass]
}

const TAPS: usize = 12;
const PHASES: usize = 4;

pub struct LoudnessMeter {
    rate: f64,
    filters: [[Biquad; 2]; 2],
    hop: u32,
    filled: u32,
    energy: f64,
    recent: [f64; BLOCKS],
    hops: u64,
    counts: [u32; BINS],
    momentary: f32,
    integrated: f32,
    /// Interpolation filter for the peaks between samples.
    sinc: [[f32; TAPS]; PHASES],
    past: [[f32; TAPS]; 2],
    pos: usize,
    true_peak: f32,
}

fn to_lufs(energy: f64) -> f32 {
    if energy <= 1e-10 { SILENCE_LUFS } else { ((-0.691 + 10.0 * energy.log10()) as f32).max(SILENCE_LUFS) }
}

fn bin_energy(bin: usize) -> f64 {
    10f64.powf((-70.0 + (bin as f64 + 0.5) * 0.1 + 0.691) / 10.0)
}

impl LoudnessMeter {
    pub fn new(sample_rate: u32) -> Self {
        let rate = f64::from(sample_rate.max(8_000));
        let k = k_weighting(rate);
        let mut sinc = [[0.0; TAPS]; PHASES];
        for (p, taps) in sinc.iter_mut().enumerate() {
            for (i, t) in taps.iter_mut().enumerate() {
                let x = i as f64 - (TAPS as f64 / 2.0 - 1.0) - p as f64 / PHASES as f64;
                let s = if x.abs() < 1e-9 { 1.0 } else { (std::f64::consts::PI * x).sin() / (std::f64::consts::PI * x) };
                let w = (std::f64::consts::PI * x / TAPS as f64).cos().powi(2);
                *t = (s * w) as f32;
            }
            let sum: f32 = taps.iter().sum();
            taps.iter_mut().for_each(|t| *t /= sum);
        }
        Self {
            rate,
            filters: [k, k],
            hop: (rate / 10.0).round() as u32,
            filled: 0,
            energy: 0.0,
            recent: [0.0; BLOCKS],
            hops: 0,
            counts: [0; BINS],
            momentary: SILENCE_LUFS,
            integrated: SILENCE_LUFS,
            sinc,
            past: [[0.0; TAPS]; 2],
            pos: 0,
            true_peak: 0.0,
        }
    }

    /// Start measuring a new song.
    pub fn reset(&mut self) {
        let k = k_weighting(self.rate);
        self.filters = [k, k];
        (self.filled, self.energy, self.hops) = (0, 0.0, 0);
        self.recent = [0.0; BLOCKS];
        self.counts = [0; BINS];
        (self.momentary, self.integrated, self.true_peak) = (SILENCE_LUFS, SILENCE_LUFS, 0.0);
        self.past = [[0.0; TAPS]; 2];
    }

    pub fn process(&mut self, left: &[f32], right: &[f32]) {
        for (l, r) in left.iter().zip(right) {
            self.pos = (self.pos + 1) % TAPS;
            for (ch, x) in [*l, *r].into_iter().enumerate() {
                let x = if x.is_finite() { x } else { 0.0 };
                let [shelf, highpass] = &mut self.filters[ch];
                let y = highpass.run(shelf.run(f64::from(x)));
                self.energy += y * y;
                self.past[ch][self.pos] = x;
                self.true_peak = self.true_peak.max(x.abs());
                // Peaks between samples only matter near the top: skipping the rest saves most of the work.
                // The peak that is worked out here lies between the two samples in the middle.
                let middle = self.past[ch][(self.pos + TAPS / 2) % TAPS].abs().max(self.past[ch][(self.pos + TAPS / 2 + 1) % TAPS].abs());
                if middle > self.true_peak * 0.5 {
                    for taps in &self.sinc[1..] {
                        let mut v = 0.0;
                        for (i, t) in taps.iter().enumerate() {
                            v += t * self.past[ch][(self.pos + 1 + i) % TAPS];
                        }
                        self.true_peak = self.true_peak.max(v.abs());
                    }
                }
            }
            self.filled += 1;
            if self.filled == self.hop {
                self.finish_hop();
            }
        }
    }

    fn finish_hop(&mut self) {
        self.recent[(self.hops % BLOCKS as u64) as usize] = self.energy / f64::from(self.hop);
        self.hops += 1;
        (self.energy, self.filled) = (0.0, 0);
        let block = self.recent.iter().sum::<f64>() / BLOCKS as f64;
        self.momentary = to_lufs(block);
        if self.hops < BLOCKS as u64 || self.momentary <= SILENCE_LUFS {
            return;
        }
        let bin = ((f64::from(self.momentary) + 70.0) * 10.0) as usize;
        self.counts[bin.min(BINS - 1)] += 1;
        // Quiet passages, 10 LU below the average, do not count.
        let average = |from: usize| {
            let (mut sum, mut n) = (0.0, 0u64);
            for (i, c) in self.counts.iter().enumerate().skip(from).filter(|(_, c)| **c > 0) {
                sum += bin_energy(i) * f64::from(*c);
                n += u64::from(*c);
            }
            if n == 0 { 0.0 } else { sum / n as f64 }
        };
        let gate = f64::from(to_lufs(average(0))) - 10.0;
        self.integrated = to_lufs(average(((gate + 70.0) * 10.0).max(0.0) as usize));
    }

    /// Loudness of the last 0.4 seconds.
    pub fn momentary(&self) -> f32 {
        self.momentary
    }

    /// Loudness of everything since the last reset.
    pub fn integrated(&self) -> f32 {
        self.integrated
    }

    /// Highest peak, including between samples. 1.0 = full scale.
    pub fn true_peak(&self) -> f32 {
        self.true_peak
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: u32, hz: f32, db: f32, secs: f32) -> Vec<f32> {
        let a = 10f32.powf(db / 20.0);
        (0..(rate as f32 * secs) as usize)
            .map(|i| a * (std::f64::consts::TAU * f64::from(hz) * i as f64 / f64::from(rate)).sin() as f32)
            .collect()
    }

    #[test]
    fn matches_the_ebu_reference_signals() {
        // EBU Tech 3341, cases 1 to 3: 1 kHz stereo tones.
        for rate in [44_100, 48_000, 96_000] {
            for db in [-23.0, -33.0] {
                let x = tone(rate, 1_000.0, db, 20.0);
                let mut m = LoudnessMeter::new(rate);
                x.chunks(333).for_each(|c| m.process(c, c));
                assert!((m.integrated() - db).abs() < 0.1, "{rate} Hz: {} instead of {db}", m.integrated());
                assert!((m.momentary() - db).abs() < 0.1);
            }
        }
        let mut m = LoudnessMeter::new(48_000);
        for (db, secs) in [(-36.0, 10.0), (-23.0, 60.0), (-36.0, 10.0)] {
            let x = tone(48_000, 1_000.0, db, secs);
            m.process(&x, &x);
        }
        assert!((m.integrated() + 23.0).abs() < 0.1, "quiet parts counted: {}", m.integrated());
        m.reset();
        assert_eq!((m.integrated(), m.true_peak()), (SILENCE_LUFS, 0.0));
    }

    #[test]
    fn finds_peaks_between_the_samples() {
        // A quarter of the sample rate, sampled 45 degrees off its peaks: the samples reach 0.707 only.
        let x: Vec<f32> = (0..4_800).map(|i| (std::f32::consts::FRAC_PI_2 * (i as f32 + 0.5)).sin()).collect();
        let mut m = LoudnessMeter::new(48_000);
        m.process(&x, &x);
        assert!((m.true_peak() - 1.0).abs() < 0.05, "{}", m.true_peak());
    }
}
