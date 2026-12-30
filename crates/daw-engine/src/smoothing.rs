//! One-pole exponential parameter smoother to eliminate zipper noise and clicks.

#[derive(Debug, Clone, Copy)]
pub struct SmoothedParam {
    current: f32,
    target: f32,
    coeff: f32,
}

impl SmoothedParam {
    pub fn new(initial: f32, smoothing_ms: f32, sample_rate: f32) -> Self {
        let coeff = Self::calc_coeff(smoothing_ms, sample_rate);
        Self {
            current: initial,
            target: initial,
            coeff,
        }
    }

    pub fn set_sample_rate(&mut self, smoothing_ms: f32, sample_rate: f32) {
        self.coeff = Self::calc_coeff(smoothing_ms, sample_rate);
    }

    fn calc_coeff(smoothing_ms: f32, sample_rate: f32) -> f32 {
        if smoothing_ms <= 0.0 || sample_rate <= 0.0 {
            0.0
        } else {
            (-1.0 / (smoothing_ms * 0.001 * sample_rate)).exp()
        }
    }

    #[inline]
    pub fn set_target(&mut self, target: f32) {
        if target.is_finite() {
            self.target = target;
        }
    }

    #[inline]
    pub fn snap(&mut self, value: f32) {
        if value.is_finite() {
            self.current = value;
            self.target = value;
        }
    }

    #[inline]
    pub fn current(&self) -> f32 {
        self.current
    }

    #[inline]
    pub fn next(&mut self) -> f32 {
        if self.coeff == 0.0 {
            self.current = self.target;
        } else {
            let diff = self.target - self.current;
            if diff.abs() < 1e-7 {
                self.current = self.target;
            } else {
                self.current += (1.0 - self.coeff) * diff;
            }
        }
        self.current
    }
}

/// Prevent subnormal floating-point slowdown in IIR feedback loops.
#[inline]
pub fn flush_denormal(x: f32) -> f32 {
    if !x.is_finite() || x.abs() < 1e-24 {
        0.0
    } else {
        x
    }
}
