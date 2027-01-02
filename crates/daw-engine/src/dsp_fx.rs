//! Built-in stereo insert effects: Filter, 3-Band EQ, Compressor, Delay, Reverb, and Drive.
//! All buffers are preallocated at construction / sample-rate change; zero allocations in `process`.

use crate::smoothing::{SmoothedParam, flush_denormal};
use daw_core::{
    CompressorParamId, DelayParamId, DriveParamId, EQ_PARAMS, EffectParams, EqParamId,
    FilterParamId, ReverbParamId, db_to_linear,
};
use std::f32::consts::PI;

const MAX_DELAY_SECS: f32 = 1.6;
// Classic Freeverb comb/allpass tunings scaled from 44.1 kHz
const COMB_TUNINGS_44K: [usize; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
const ALLPASS_TUNINGS_44K: [usize; 4] = [556, 441, 341, 225];
const STEREO_SPREAD_44K: usize = 23;

#[derive(Clone, Copy, Default)]
struct BiquadCoeffs {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
}

impl BiquadCoeffs {
    fn lowpass(sr: f32, freq: f32, q: f32) -> Self {
        let w0 = 2.0 * PI * freq.clamp(20.0, sr * 0.45) / sr;
        let alpha = w0.sin() / (2.0 * q.max(0.2));
        let cw = w0.cos();
        let a0 = 1.0 + alpha;
        Self {
            b0: (1.0 - cw) * 0.5 / a0,
            b1: (1.0 - cw) / a0,
            b2: (1.0 - cw) * 0.5 / a0,
            a1: -2.0 * cw / a0,
            a2: (1.0 - alpha) / a0,
        }
    }

    fn highpass(sr: f32, freq: f32, q: f32) -> Self {
        let w0 = 2.0 * PI * freq.clamp(20.0, sr * 0.45) / sr;
        let alpha = w0.sin() / (2.0 * q.max(0.2));
        let cw = w0.cos();
        let a0 = 1.0 + alpha;
        Self {
            b0: (1.0 + cw) * 0.5 / a0,
            b1: -(1.0 + cw) / a0,
            b2: (1.0 + cw) * 0.5 / a0,
            a1: -2.0 * cw / a0,
            a2: (1.0 - alpha) / a0,
        }
    }

    fn bandpass(sr: f32, freq: f32, q: f32) -> Self {
        let w0 = 2.0 * PI * freq.clamp(20.0, sr * 0.45) / sr;
        let alpha = w0.sin() / (2.0 * q.max(0.2));
        let cw = w0.cos();
        let a0 = 1.0 + alpha;
        Self {
            b0: alpha / a0,
            b1: 0.0,
            b2: -alpha / a0,
            a1: -2.0 * cw / a0,
            a2: (1.0 - alpha) / a0,
        }
    }

    fn low_shelf(sr: f32, freq: f32, db: f32) -> Self {
        let a = 10.0f32.powf(db / 40.0);
        let w0 = 2.0 * PI * freq.clamp(20.0, sr * 0.45) / sr;
        let cw = w0.cos();
        let alpha = w0.sin() * 0.5 * 2.0f32.sqrt();
        let sa = 2.0 * a.sqrt() * alpha;
        let a0 = (a + 1.0) + (a - 1.0) * cw + sa;
        Self {
            b0: a * ((a + 1.0) - (a - 1.0) * cw + sa) / a0,
            b1: 2.0 * a * ((a - 1.0) - (a + 1.0) * cw) / a0,
            b2: a * ((a + 1.0) - (a - 1.0) * cw - sa) / a0,
            a1: -2.0 * ((a - 1.0) + (a + 1.0) * cw) / a0,
            a2: ((a + 1.0) + (a - 1.0) * cw - sa) / a0,
        }
    }

    fn high_shelf(sr: f32, freq: f32, db: f32) -> Self {
        let a = 10.0f32.powf(db / 40.0);
        let w0 = 2.0 * PI * freq.clamp(20.0, sr * 0.45) / sr;
        let cw = w0.cos();
        let alpha = w0.sin() * 0.5 * 2.0f32.sqrt();
        let sa = 2.0 * a.sqrt() * alpha;
        let a0 = (a + 1.0) - (a - 1.0) * cw + sa;
        Self {
            b0: a * ((a + 1.0) + (a - 1.0) * cw + sa) / a0,
            b1: -2.0 * a * ((a - 1.0) + (a + 1.0) * cw) / a0,
            b2: a * ((a + 1.0) + (a - 1.0) * cw - sa) / a0,
            a1: 2.0 * ((a - 1.0) - (a + 1.0) * cw) / a0,
            a2: ((a + 1.0) - (a - 1.0) * cw - sa) / a0,
        }
    }

    fn peaking(sr: f32, freq: f32, db: f32, q: f32) -> Self {
        let a = 10.0f32.powf(db / 40.0);
        let w0 = 2.0 * PI * freq.clamp(20.0, sr * 0.45) / sr;
        let cw = w0.cos();
        let alpha = w0.sin() / (2.0 * q.max(0.2));
        let a0 = 1.0 + alpha / a;
        Self {
            b0: (1.0 + alpha * a) / a0,
            b1: -2.0 * cw / a0,
            b2: (1.0 - alpha * a) / a0,
            a1: -2.0 * cw / a0,
            a2: (1.0 - alpha / a) / a0,
        }
    }
}

#[derive(Clone, Copy, Default)]
pub struct BiquadState {
    x1: f32,
    x2: f32,
    y1: f32,
    y2: f32,
}

impl BiquadState {
    #[inline]
    fn tick(&mut self, c: &BiquadCoeffs, x: f32) -> f32 {
        let y = c.b0 * x + c.b1 * self.x1 + c.b2 * self.x2 - c.a1 * self.y1 - c.a2 * self.y2;
        self.x2 = self.x1;
        self.x1 = x;
        self.y2 = self.y1;
        self.y1 = flush_denormal(y);
        self.y1
    }
}

pub struct CombFilter {
    buf: Vec<f32>,
    idx: usize,
    filterstore: f32,
}

impl CombFilter {
    fn new(len: usize) -> Self {
        Self {
            buf: vec![0.0; len.max(1)],
            idx: 0,
            filterstore: 0.0,
        }
    }

    #[inline]
    fn tick(&mut self, input: f32, feedback: f32, damp: f32) -> f32 {
        let output = self.buf[self.idx];
        self.filterstore = flush_denormal(output * (1.0 - damp) + self.filterstore * damp);
        self.buf[self.idx] = flush_denormal(input + self.filterstore * feedback);
        self.idx += 1;
        if self.idx >= self.buf.len() {
            self.idx = 0;
        }
        output
    }

    fn reset(&mut self) {
        self.buf.fill(0.0);
        self.idx = 0;
        self.filterstore = 0.0;
    }
}

pub struct AllpassFilter {
    buf: Vec<f32>,
    idx: usize,
}

impl AllpassFilter {
    fn new(len: usize) -> Self {
        Self {
            buf: vec![0.0; len.max(1)],
            idx: 0,
        }
    }

    #[inline]
    fn tick(&mut self, input: f32) -> f32 {
        let bufout = self.buf[self.idx];
        let output = -input + bufout;
        self.buf[self.idx] = flush_denormal(input + bufout * 0.5);
        self.idx += 1;
        if self.idx >= self.buf.len() {
            self.idx = 0;
        }
        output
    }

    fn reset(&mut self) {
        self.buf.fill(0.0);
        self.idx = 0;
    }
}

pub enum BuiltinEffectDsp {
    Filter {
        mode: u8,
        cutoff: SmoothedParam,
        res: SmoothedParam,
        mix: SmoothedParam,
        st_l: BiquadState,
        st_r: BiquadState,
    },
    Eq {
        low_db: SmoothedParam,
        mid_db: SmoothedParam,
        mid_freq: SmoothedParam,
        high_db: SmoothedParam,
        low_l: BiquadState,
        low_r: BiquadState,
        mid_l: BiquadState,
        mid_r: BiquadState,
        hi_l: BiquadState,
        hi_r: BiquadState,
    },
    Compressor {
        thresh_db: SmoothedParam,
        ratio: SmoothedParam,
        attack_ms: f32,
        release_ms: f32,
        makeup: SmoothedParam,
        env_db: f32,
    },
    Delay {
        time_ms: SmoothedParam,
        feedback: SmoothedParam,
        mix: SmoothedParam,
        buf_l: Vec<f32>,
        buf_r: Vec<f32>,
        write_idx: usize,
    },
    Reverb {
        room_size: SmoothedParam,
        damping: SmoothedParam,
        mix: SmoothedParam,
        combs_l: Vec<CombFilter>,
        combs_r: Vec<CombFilter>,
        ap_l: Vec<AllpassFilter>,
        ap_r: Vec<AllpassFilter>,
    },
    Drive {
        amount: SmoothedParam,
        tone_hz: SmoothedParam,
        mix: SmoothedParam,
        out_gain: SmoothedParam,
        lp_l: BiquadState,
        lp_r: BiquadState,
    },
    PitchCorrect(Box<crate::dsp_pitch::PitchCorrectDsp>),
    VocalTune(Box<crate::vocal_tune::VocalTuneDsp>),
}

impl BuiltinEffectDsp {
    pub fn from_params(params: EffectParams, sample_rate: f32) -> Self {
        match params {
            EffectParams::Filter { mode, cutoff_hz, resonance, mix } => Self::Filter {
                mode,
                cutoff: SmoothedParam::new(cutoff_hz, 15.0, sample_rate),
                res: SmoothedParam::new(resonance, 15.0, sample_rate),
                mix: SmoothedParam::new(mix, 10.0, sample_rate),
                st_l: BiquadState::default(),
                st_r: BiquadState::default(),
            },
            EffectParams::Eq { low_gain_db, mid_gain_db, mid_freq_hz, high_gain_db } => Self::Eq {
                low_db: SmoothedParam::new(low_gain_db, 15.0, sample_rate),
                mid_db: SmoothedParam::new(mid_gain_db, 15.0, sample_rate),
                mid_freq: SmoothedParam::new(mid_freq_hz, 15.0, sample_rate),
                high_db: SmoothedParam::new(high_gain_db, 15.0, sample_rate),
                low_l: BiquadState::default(),
                low_r: BiquadState::default(),
                mid_l: BiquadState::default(),
                mid_r: BiquadState::default(),
                hi_l: BiquadState::default(),
                hi_r: BiquadState::default(),
            },
            EffectParams::Compressor { threshold_db, ratio, attack_ms, release_ms, makeup_db } => {
                Self::Compressor {
                    thresh_db: SmoothedParam::new(threshold_db, 10.0, sample_rate),
                    ratio: SmoothedParam::new(ratio, 10.0, sample_rate),
                    attack_ms,
                    release_ms,
                    makeup: SmoothedParam::new(db_to_linear(makeup_db), 15.0, sample_rate),
                    env_db: -96.0,
                }
            }
            EffectParams::Delay { time_ms, feedback, mix } => {
                let cap = (sample_rate * MAX_DELAY_SECS).ceil() as usize + 8;
                Self::Delay {
                    time_ms: SmoothedParam::new(time_ms, 25.0, sample_rate),
                    feedback: SmoothedParam::new(feedback, 15.0, sample_rate),
                    mix: SmoothedParam::new(mix, 15.0, sample_rate),
                    buf_l: vec![0.0; cap],
                    buf_r: vec![0.0; cap],
                    write_idx: 0,
                }
            }
            EffectParams::Reverb { room_size, damping, mix } => {
                let scale = sample_rate / 44_100.0;
                let spread = (STEREO_SPREAD_44K as f32 * scale).round() as usize;
                let combs_l = COMB_TUNINGS_44K
                    .iter()
                    .map(|&n| CombFilter::new((n as f32 * scale).round() as usize))
                    .collect();
                let combs_r = COMB_TUNINGS_44K
                    .iter()
                    .map(|&n| CombFilter::new((n as f32 * scale).round() as usize + spread))
                    .collect();
                let ap_l = ALLPASS_TUNINGS_44K
                    .iter()
                    .map(|&n| AllpassFilter::new((n as f32 * scale).round() as usize))
                    .collect();
                let ap_r = ALLPASS_TUNINGS_44K
                    .iter()
                    .map(|&n| AllpassFilter::new((n as f32 * scale).round() as usize + spread))
                    .collect();
                Self::Reverb {
                    room_size: SmoothedParam::new(room_size, 20.0, sample_rate),
                    damping: SmoothedParam::new(damping, 20.0, sample_rate),
                    mix: SmoothedParam::new(mix, 15.0, sample_rate),
                    combs_l,
                    combs_r,
                    ap_l,
                    ap_r,
                }
            }
            EffectParams::Drive { amount, tone_hz, mix, output_db } => Self::Drive {
                amount: SmoothedParam::new(amount, 10.0, sample_rate),
                tone_hz: SmoothedParam::new(tone_hz, 15.0, sample_rate),
                mix: SmoothedParam::new(mix, 10.0, sample_rate),
                out_gain: SmoothedParam::new(db_to_linear(output_db), 15.0, sample_rate),
                lp_l: BiquadState::default(),
                lp_r: BiquadState::default(),
            },
            EffectParams::PitchCorrect { key, scale, retune_ms, mix } => Self::PitchCorrect(Box::new(
                crate::dsp_pitch::PitchCorrectDsp::new(key, scale, retune_ms, mix, sample_rate),
            )),
            EffectParams::VocalTune { key, scale, robot, amount } => Self::VocalTune(Box::new(
                crate::vocal_tune::VocalTuneDsp::new(key, scale, robot, amount, sample_rate),
            )),
        }
    }

    pub fn matches_params(&self, params: EffectParams) -> bool {
        matches!(
            (self, params),
            (Self::Filter { .. }, EffectParams::Filter { .. })
                | (Self::Eq { .. }, EffectParams::Eq { .. })
                | (Self::Compressor { .. }, EffectParams::Compressor { .. })
                | (Self::Delay { .. }, EffectParams::Delay { .. })
                | (Self::Reverb { .. }, EffectParams::Reverb { .. })
                | (Self::Drive { .. }, EffectParams::Drive { .. })
                | (Self::PitchCorrect(_), EffectParams::PitchCorrect { .. })
                | (Self::VocalTune(_), EffectParams::VocalTune { .. })
        )
    }

    pub fn apply_params(&mut self, params: EffectParams) {
        match (self, params) {
            (
                Self::Filter { mode, cutoff, res, mix, .. },
                EffectParams::Filter { mode: m, cutoff_hz, resonance, mix: mx },
            ) => {
                *mode = m;
                cutoff.set_target(cutoff_hz);
                res.set_target(resonance);
                mix.set_target(mx);
            }
            (
                Self::Eq { low_db, mid_db, mid_freq, high_db, .. },
                EffectParams::Eq { low_gain_db, mid_gain_db, mid_freq_hz, high_gain_db },
            ) => {
                low_db.set_target(low_gain_db);
                mid_db.set_target(mid_gain_db);
                mid_freq.set_target(mid_freq_hz);
                high_db.set_target(high_gain_db);
            }
            (
                Self::Compressor { thresh_db, ratio, attack_ms, release_ms, makeup, .. },
                EffectParams::Compressor { threshold_db, ratio: r, attack_ms: a, release_ms: rl, makeup_db },
            ) => {
                thresh_db.set_target(threshold_db);
                ratio.set_target(r);
                *attack_ms = a;
                *release_ms = rl;
                makeup.set_target(db_to_linear(makeup_db));
            }
            (
                Self::Delay { time_ms, feedback, mix, .. },
                EffectParams::Delay { time_ms: t, feedback: f, mix: m },
            ) => {
                time_ms.set_target(t);
                feedback.set_target(f);
                mix.set_target(m);
            }
            (
                Self::Reverb { room_size, damping, mix, .. },
                EffectParams::Reverb { room_size: r, damping: d, mix: m },
            ) => {
                room_size.set_target(r);
                damping.set_target(d);
                mix.set_target(m);
            }
            (
                Self::Drive { amount, tone_hz, mix, out_gain, .. },
                EffectParams::Drive { amount: a, tone_hz: t, mix: m, output_db },
            ) => {
                amount.set_target(a);
                tone_hz.set_target(t);
                mix.set_target(m);
                out_gain.set_target(db_to_linear(output_db));
            }
            (
                Self::PitchCorrect(pc),
                EffectParams::PitchCorrect { key, scale, retune_ms, mix },
            ) => {
                pc.apply_params(key, scale, retune_ms, mix);
            }
            (Self::VocalTune(t), EffectParams::VocalTune { key, scale, robot, amount }) => {
                t.apply_params(key, scale, robot, amount);
            }
            _ => {}
        }
    }

    pub fn set_param(&mut self, id: u32, val: f32) {
        let _ = EQ_PARAMS;
        match self {
            Self::Filter { mode, cutoff, res, mix, .. } => match id {
                x if x == FilterParamId::Mode as u32 => *mode = val.round().clamp(0.0, 2.0) as u8,
                x if x == FilterParamId::CutoffHz as u32 => cutoff.set_target(val.clamp(20.0, 20_000.0)),
                x if x == FilterParamId::Resonance as u32 => res.set_target(val.clamp(0.2, 10.0)),
                x if x == FilterParamId::Mix as u32 => mix.set_target(val.clamp(0.0, 1.0)),
                _ => {}
            },
            Self::Eq { low_db, mid_db, mid_freq, high_db, .. } => match id {
                x if x == EqParamId::LowGainDb as u32 => low_db.set_target(val.clamp(-18.0, 18.0)),
                x if x == EqParamId::MidGainDb as u32 => mid_db.set_target(val.clamp(-18.0, 18.0)),
                x if x == EqParamId::MidFreqHz as u32 => mid_freq.set_target(val.clamp(200.0, 6_000.0)),
                x if x == EqParamId::HighGainDb as u32 => high_db.set_target(val.clamp(-18.0, 18.0)),
                _ => {}
            },
            Self::Compressor { thresh_db, ratio, attack_ms, release_ms, makeup, .. } => match id {
                x if x == CompressorParamId::ThresholdDb as u32 => thresh_db.set_target(val.clamp(-48.0, 0.0)),
                x if x == CompressorParamId::Ratio as u32 => ratio.set_target(val.clamp(1.0, 20.0)),
                x if x == CompressorParamId::AttackMs as u32 => *attack_ms = val.clamp(0.5, 200.0),
                x if x == CompressorParamId::ReleaseMs as u32 => *release_ms = val.clamp(10.0, 1_000.0),
                x if x == CompressorParamId::MakeupDb as u32 => makeup.set_target(db_to_linear(val.clamp(-12.0, 24.0))),
                _ => {}
            },
            Self::Delay { time_ms, feedback, mix, .. } => match id {
                x if x == DelayParamId::TimeMs as u32 => time_ms.set_target(val.clamp(10.0, 1_500.0)),
                x if x == DelayParamId::Feedback as u32 => feedback.set_target(val.clamp(0.0, 0.92)),
                x if x == DelayParamId::Mix as u32 => mix.set_target(val.clamp(0.0, 1.0)),
                _ => {}
            },
            Self::Reverb { room_size, damping, mix, .. } => match id {
                x if x == ReverbParamId::RoomSize as u32 => room_size.set_target(val.clamp(0.1, 0.98)),
                x if x == ReverbParamId::Damping as u32 => damping.set_target(val.clamp(0.0, 0.95)),
                x if x == ReverbParamId::Mix as u32 => mix.set_target(val.clamp(0.0, 1.0)),
                _ => {}
            },
            Self::Drive { amount, tone_hz, mix, out_gain, .. } => match id {
                x if x == DriveParamId::Amount as u32 => amount.set_target(val.clamp(0.0, 1.0)),
                x if x == DriveParamId::ToneHz as u32 => tone_hz.set_target(val.clamp(400.0, 16_000.0)),
                x if x == DriveParamId::Mix as u32 => mix.set_target(val.clamp(0.0, 1.0)),
                x if x == DriveParamId::OutputDb as u32 => out_gain.set_target(db_to_linear(val.clamp(-24.0, 12.0))),
                _ => {}
            },
            Self::PitchCorrect(pc) => pc.set_param(id, val),
            Self::VocalTune(t) => {
                let (key, scale, robot, amount) = t.params();
                let mut p = EffectParams::VocalTune { key, scale, robot, amount };
                if p.set(id, val)
                    && let EffectParams::VocalTune { key, scale, robot, amount } = p
                {
                    t.apply_params(key, scale, robot, amount);
                }
            }
        }
    }

    pub fn reset(&mut self) {
        match self {
            Self::Filter { st_l, st_r, .. } => {
                *st_l = BiquadState::default();
                *st_r = BiquadState::default();
            }
            Self::Eq { low_l, low_r, mid_l, mid_r, hi_l, hi_r, .. } => {
                *low_l = BiquadState::default();
                *low_r = BiquadState::default();
                *mid_l = BiquadState::default();
                *mid_r = BiquadState::default();
                *hi_l = BiquadState::default();
                *hi_r = BiquadState::default();
            }
            Self::Compressor { env_db, .. } => *env_db = -96.0,
            Self::Delay { buf_l, buf_r, write_idx, .. } => {
                buf_l.fill(0.0);
                buf_r.fill(0.0);
                *write_idx = 0;
            }
            Self::Reverb { combs_l, combs_r, ap_l, ap_r, .. } => {
                for c in combs_l.iter_mut().chain(combs_r.iter_mut()) {
                    c.reset();
                }
                for a in ap_l.iter_mut().chain(ap_r.iter_mut()) {
                    a.reset();
                }
            }
            Self::Drive { lp_l, lp_r, .. } => {
                *lp_l = BiquadState::default();
                *lp_r = BiquadState::default();
            }
            Self::PitchCorrect(pc) => pc.reset(),
            Self::VocalTune(t) => t.reset(),
        }
    }

    pub fn process(&mut self, left: &mut [f32], right: &mut [f32], sample_rate: f32) {
        match self {
            Self::Filter { mode, cutoff, res, mix, st_l, st_r } => {
                for (l, r) in left.iter_mut().zip(right.iter_mut()) {
                    let f = cutoff.next();
                    let q = res.next();
                    let mx = mix.next();
                    let c = match *mode {
                        1 => BiquadCoeffs::highpass(sample_rate, f, q),
                        2 => BiquadCoeffs::bandpass(sample_rate, f, q),
                        _ => BiquadCoeffs::lowpass(sample_rate, f, q),
                    };
                    let wl = st_l.tick(&c, *l);
                    let wr = st_r.tick(&c, *r);
                    *l = *l * (1.0 - mx) + wl * mx;
                    *r = *r * (1.0 - mx) + wr * mx;
                }
            }
            Self::Eq { low_db, mid_db, mid_freq, high_db, low_l, low_r, mid_l, mid_r, hi_l, hi_r } => {
                for (l, r) in left.iter_mut().zip(right.iter_mut()) {
                    let cl = BiquadCoeffs::low_shelf(sample_rate, 120.0, low_db.next());
                    let cm = BiquadCoeffs::peaking(sample_rate, mid_freq.next(), mid_db.next(), 1.2);
                    let ch = BiquadCoeffs::high_shelf(sample_rate, 8_000.0, high_db.next());
                    let mut sl = low_l.tick(&cl, *l);
                    let mut sr = low_r.tick(&cl, *r);
                    sl = mid_l.tick(&cm, sl);
                    sr = mid_r.tick(&cm, sr);
                    *l = hi_l.tick(&ch, sl);
                    *r = hi_r.tick(&ch, sr);
                }
            }
            Self::Compressor { thresh_db, ratio, attack_ms, release_ms, makeup, env_db } => {
                let atk = (-1.0 / (attack_ms.max(0.5) * 0.001 * sample_rate)).exp();
                let rel = (-1.0 / (release_ms.max(10.0) * 0.001 * sample_rate)).exp();
                if !env_db.is_finite() {
                    *env_db = -96.0;
                }
                for (l, r) in left.iter_mut().zip(right.iter_mut()) {
                    let th = thresh_db.next();
                    let rt = ratio.next().max(1.0);
                    let mk = makeup.next();
                    let det = l.abs().max(r.abs()).clamp(1e-6, 1e6);
                    let det_db = 20.0 * det.log10();
                    if det_db > *env_db {
                        *env_db = atk * (*env_db - det_db) + det_db;
                    } else {
                        *env_db = rel * (*env_db - det_db) + det_db;
                    }
                    let over = (*env_db - th).max(0.0);
                    let gain_red_db = -over * (1.0 - 1.0 / rt);
                    let gr = 10.0f32.powf(gain_red_db * 0.05) * mk;
                    *l *= gr;
                    *r *= gr;
                }
            }
            Self::Delay { time_ms, feedback, mix, buf_l, buf_r, write_idx } => {
                let cap = buf_l.len();
                let max_delay = (cap - 2) as f32;
                for (l, r) in left.iter_mut().zip(right.iter_mut()) {
                    let d_samp = (time_ms.next() * 0.001 * sample_rate).clamp(1.0, max_delay);
                    let fb = feedback.next().clamp(0.0, 0.92);
                    let mx = mix.next().clamp(0.0, 1.0);
                    let read_pos = (*write_idx as f64 - d_samp as f64).rem_euclid(cap as f64);
                    let i0 = (read_pos as usize) % cap;
                    let i1 = (i0 + 1) % cap;
                    let frac = (read_pos - read_pos.floor()) as f32;
                    let wl = buf_l[i0] + (buf_l[i1] - buf_l[i0]) * frac;
                    let wr = buf_r[i0] + (buf_r[i1] - buf_r[i0]) * frac;
                    buf_l[*write_idx] = flush_denormal(*l + wl * fb);
                    buf_r[*write_idx] = flush_denormal(*r + wr * fb);
                    *write_idx += 1;
                    if *write_idx >= cap {
                        *write_idx = 0;
                    }
                    *l = *l * (1.0 - mx) + wl * mx;
                    *r = *r * (1.0 - mx) + wr * mx;
                }
            }
            Self::Reverb { room_size, damping, mix, combs_l, combs_r, ap_l, ap_r } => {
                for (l, r) in left.iter_mut().zip(right.iter_mut()) {
                    let fb = (room_size.next() * 0.28 + 0.70).clamp(0.70, 0.975);
                    let dp = damping.next().clamp(0.0, 0.95) * 0.5;
                    let mx = mix.next().clamp(0.0, 1.0);
                    let input = (*l + *r) * 0.015;
                    let mut out_l = 0.0f32;
                    let mut out_r = 0.0f32;
                    for c in combs_l.iter_mut() {
                        out_l += c.tick(input, fb, dp);
                    }
                    for c in combs_r.iter_mut() {
                        out_r += c.tick(input, fb, dp);
                    }
                    for a in ap_l.iter_mut() {
                        out_l = a.tick(out_l);
                    }
                    for a in ap_r.iter_mut() {
                        out_r = a.tick(out_r);
                    }
                    *l = *l * (1.0 - mx) + out_l * mx * 1.4;
                    *r = *r * (1.0 - mx) + out_r * mx * 1.4;
                }
            }
            Self::Drive { amount, tone_hz, mix, out_gain, lp_l, lp_r } => {
                for (l, r) in left.iter_mut().zip(right.iter_mut()) {
                    let amt = amount.next();
                    let drive = 1.0 + amt * 11.0;
                    let tone = BiquadCoeffs::lowpass(sample_rate, tone_hz.next(), 0.707);
                    let mx = mix.next();
                    let og = out_gain.next();
                    let wl = lp_l.tick(&tone, (*l * drive).tanh());
                    let wr = lp_r.tick(&tone, (*r * drive).tanh());
                    *l = (*l * (1.0 - mx) + wl * mx) * og;
                    *r = (*r * (1.0 - mx) + wr * mx) * og;
                }
            }
            Self::PitchCorrect(pc) => pc.process(left, right, sample_rate),
            Self::VocalTune(t) => t.process(left, right),
        }
    }
}
