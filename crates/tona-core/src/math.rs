//! Fast `f32` DSP math, lookup tables, PolyBLEP anti-aliasing, and deterministic PRNG.
//! Designed for JieLi AC791N (PI32v2 `fprev1` FPU) with zero slow trig/pow inside audio loops.

#![forbid(unsafe_code)]

pub const PI: f32 = core::f32::consts::PI;
pub const TWO_PI: f32 = core::f32::consts::TAU;
pub const SIN_N: usize = 512;
const SIN_MASK: usize = SIN_N - 1;

/// Precomputed math tables initialized once at boot.
pub struct MathTables {
    pub sin_lut: [f32; SIN_N + 1],
    pub midi_hz: [f32; 128],
}

impl MathTables {
    /// Zeroed tables (call [`MathTables::init`] before audio).
    pub const fn new() -> Self {
        Self {
            sin_lut: [0.0; SIN_N + 1],
            midi_hz: [440.0; 128],
        }
    }

    /// Populate sine LUT and 12-TET MIDI frequency table without `libm`.
    pub fn init(&mut self) {
        let mut i = 0;
        while i <= SIN_N {
            let x = (i as f32) / (SIN_N as f32);
            self.sin_lut[i] = sin_approx_init(x);
            i += 1;
        }
        let mut n = 0;
        while n < 128 {
            self.midi_hz[n] = 440.0 * exp2_fast(((n as f32) - 69.0) * (1.0 / 12.0));
            n += 1;
        }
    }

    /// Fast interpolated sine for normalized phase `ph` (any real value, period 1.0).
    #[inline]
    pub fn sin01(&self, ph: f32) -> f32 {
        let mut p = ph - (ph as i32) as f32;
        if p < 0.0 {
            p += 1.0;
        }
        let f = p * (SIN_N as f32);
        let i = (f as usize) & SIN_MASK;
        let frac = f - (f as i32) as f32;
        let a = self.sin_lut[i];
        a + (self.sin_lut[i + 1] - a) * frac
    }

    /// Fast interpolated cosine for normalized phase `ph` (period 1.0).
    #[inline]
    pub fn cos01(&self, ph: f32) -> f32 {
        self.sin01(ph + 0.25)
    }

    /// Fast sine from radians.
    #[inline]
    pub fn sin_rad(&self, rad: f32) -> f32 {
        self.sin01(rad * (1.0 / TWO_PI))
    }

    /// Fast cosine from radians.
    #[inline]
    pub fn cos_rad(&self, rad: f32) -> f32 {
        self.sin01(rad * (1.0 / TWO_PI) + 0.25)
    }

    /// Interpolated MIDI note number (`0..=127`) to Hz.
    #[inline]
    pub fn note_to_hz(&self, midi: f32) -> f32 {
        let m = clampf(midi, 0.0, 127.0);
        let i = m as usize;
        if i >= 127 {
            return self.midi_hz[127];
        }
        let frac = m - (i as f32);
        let a = self.midi_hz[i];
        a + (self.midi_hz[i + 1] - a) * frac
    }
}

impl Default for MathTables {
    fn default() -> Self {
        Self::new()
    }
}

/// High-accuracy polynomial sine on `[0, 1)` used once at boot to fill `sin_lut` (`< 1e-6` error).
fn sin_approx_init(x01: f32) -> f32 {
    let mut x = x01 - (x01 as i32) as f32;
    if x < 0.0 {
        x += 1.0;
    }
    let sign = if x >= 0.5 {
        x -= 0.5;
        -1.0
    } else {
        1.0
    };
    if x > 0.25 {
        x = 0.5 - x;
    }
    // Now x in [0, 0.25], theta in [0, pi/2]
    let t = x * TWO_PI;
    let t2 = t * t;
    let s = t
        * (1.0
            + t2 * (-0.166_666_67
                + t2 * (0.008_333_33 + t2 * (-0.000_198_41 + t2 * 0.000_002_76))));
    sign * s
}

#[inline]
pub fn clampf(x: f32, lo: f32, hi: f32) -> f32 {
    if x < lo {
        lo
    } else if x > hi {
        hi
    } else {
        x
    }
}

#[inline]
pub fn absf(x: f32) -> f32 {
    if x < 0.0 { -x } else { x }
}

/// Fast rational `tanh` soft clipper bounded to `[-1, 1]`.
#[inline]
pub fn tanh_fast(x: f32) -> f32 {
    if x < -3.0 {
        return -1.0;
    }
    if x > 3.0 {
        return 1.0;
    }
    let x2 = x * x;
    x * (27.0 + x2) / (27.0 + 9.0 * x2)
}

/// Analog tape warmth with subtle 2nd-harmonic saturation.
#[inline]
pub fn tape_sat(x: f32, amt: f32) -> f32 {
    if amt <= 0.001 {
        return x;
    }
    let g = 1.0 + amt * 2.8;
    let y = tanh_fast(x * g + amt * 0.06 * x * x);
    y / (1.0 + amt * 0.55)
}

/// Fast IEEE-754 `2^x` approximation (`< 0.2%` relative error).
#[inline]
pub fn exp2_fast(x: f32) -> f32 {
    let x = clampf(x, -20.0, 20.0);
    let mut ip = x as i32;
    if x < (ip as f32) {
        ip -= 1;
    }
    let f = x - (ip as f32);
    let p = 1.0 + f * (0.695_146 + f * (0.227_564 + f * 0.077_119));
    let exp = (ip + 127).clamp(1, 254) as u32;
    f32::from_bits(exp << 23) * p
}

/// Fast `10^x`.
#[inline]
pub fn pow10_fast(x: f32) -> f32 {
    exp2_fast(x * core::f32::consts::LOG2_10)
}

/// Convert dB to linear amplitude.
#[inline]
pub fn db_to_lin(db: f32) -> f32 {
    exp2_fast(db * 0.166_096_4)
}

/// Fast square root via Newton-Raphson seeded from IEEE-754 exponent halving (`no_std` safe).
#[inline]
pub fn sqrt_fast(x: f32) -> f32 {
    if x <= 0.0 {
        return 0.0;
    }
    let mut y = f32::from_bits((x.to_bits() >> 1) + 0x1fc0_0000);
    y = 0.5 * (y + x / y);
    y = 0.5 * (y + x / y);
    y
}

/// Normalized `0..=1` filter cutoff mapped exponentially to `40..=16000 Hz`.
#[inline]
pub fn cut_norm_to_hz(norm: f32) -> f32 {
    40.0 * exp2_fast(clampf(norm, 0.0, 1.0) * 8.643_856)
}

/// Normalized `0..=1` ADSR time to per-sample 1-pole coefficient (`2 ms .. 2.5 s`).
#[inline]
pub fn env_time_to_coeff(norm: f32, fs: f32) -> f32 {
    let sec = 0.002 + norm * norm * 2.5;
    1.0 - exp2_fast(-core::f32::consts::LOG2_E / (sec * fs))
}

/// PolyBLEP anti-aliasing residual for Saw and Square/Pulse oscillators.
#[inline]
pub fn polyblep(t: f32, dt: f32) -> f32 {
    if t < dt {
        let u = t / dt;
        u + u - u * u - 1.0
    } else if t > 1.0 - dt {
        let u = (t - 1.0) / dt;
        u * u + u + u + 1.0
    } else {
        0.0
    }
}

/// Deterministic Xorshift32 PRNG (no `std` dependency).
#[derive(Clone, Copy, Debug)]
pub struct Rng(pub u32);

impl Rng {
    #[inline]
    pub fn next_u32(&mut self) -> u32 {
        let mut x = if self.0 == 0 { 0xA51F_932D } else { self.0 };
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }

    /// Uniform float in `[-1.0, 1.0]`.
    #[inline]
    pub fn next_f32(&mut self) -> f32 {
        ((self.next_u32() as i32) as f32) * (1.0 / 2_147_483_648.0)
    }
}
