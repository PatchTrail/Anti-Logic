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

/// While this exists, the processor treats numbers far too small to hear (denormals) as zero on this
/// thread. Fading reverbs and filters, also those in plugins, otherwise become many times slower.
pub struct NoDenormals {
    before: u64,
}

impl NoDenormals {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        let before = float_mode();
        // x86: flush to zero and denormals are zero. ARM: flush to zero.
        #[cfg(target_arch = "x86_64")]
        set_float_mode(before | 0x8040);
        #[cfg(target_arch = "aarch64")]
        set_float_mode(before | 1 << 24);
        Self { before }
    }
}

impl Drop for NoDenormals {
    fn drop(&mut self) {
        set_float_mode(self.before);
    }
}

#[cfg(target_arch = "x86_64")]
fn float_mode() -> u64 {
    let mut mode = 0u32;
    // SAFETY: stores this thread's SSE control register into `mode`.
    unsafe { std::arch::asm!("stmxcsr [{}]", in(reg) &mut mode, options(nostack, preserves_flags)) };
    u64::from(mode)
}

#[cfg(target_arch = "x86_64")]
fn set_float_mode(mode: u64) {
    let mode = mode as u32;
    // SAFETY: only ever called with a value read from the register, plus the two denormal bits.
    unsafe { std::arch::asm!("ldmxcsr [{}]", in(reg) &mode, options(nostack, readonly, preserves_flags)) };
}

#[cfg(target_arch = "aarch64")]
fn float_mode() -> u64 {
    let mode: u64;
    // SAFETY: reads this thread's floating point control register.
    unsafe { std::arch::asm!("mrs {}, fpcr", out(reg) mode, options(nomem, nostack, preserves_flags)) };
    mode
}

#[cfg(target_arch = "aarch64")]
fn set_float_mode(mode: u64) {
    // SAFETY: only ever called with a value read from the register, plus the flush bit.
    unsafe { std::arch::asm!("msr fpcr, {}", in(reg) mode, options(nomem, nostack, preserves_flags)) };
}

#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
fn float_mode() -> u64 {
    0
}

#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
fn set_float_mode(_: u64) {}

/// Prevent subnormal floating-point slowdown in IIR feedback loops.
#[inline]
pub fn flush_denormal(x: f32) -> f32 {
    if !x.is_finite() || x.abs() < 1e-24 {
        0.0
    } else {
        x
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::hint::black_box;

    #[test]
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    fn denormals_are_zero_only_while_the_guard_exists() {
        let half = |x: f32| black_box(black_box(x) * 0.5);
        assert!(half(f32::MIN_POSITIVE) > 0.0);
        {
            let _guard = NoDenormals::new();
            assert_eq!(half(f32::MIN_POSITIVE), 0.0);
            assert_eq!(half(1.0), 0.5);
        }
        assert!(half(f32::MIN_POSITIVE) > 0.0);
    }
}
