// SPDX-License-Identifier: GPL-3.0-or-later
// ============================================================================
// OMORE PUNCH - STEREO DRUM BUS PARALLEL COMPRESSOR & CLIPPER
// Monolithic Architecture (src/lib.rs) - 100% Pure ASCII
// Compatible with Reaper on Linux (Debian) and Windows 11 (VST3 & CLAP)
// ============================================================================

// Suppress future-incompatibility lint triggered by transitive macro
// vst3_com::vtable! invoked through #[VST3] proxy structs (Rust issue #79813).
#![allow(semicolon_in_expressions_from_non_local_macros)]

use nih_plug::prelude::*;
use nih_plug_egui::{create_egui_editor, egui, EguiState};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;

const SAFETY_CLAMP_LIMIT: f32 = 4.0;
const DENORMAL_FLUSH_THRESHOLD: f32 = 1.0e-20;
const DENORMAL_FLUSH_THRESHOLD_F64: f64 = 1.0e-20;
const MIN_DETECTOR_PEAK: f32 = 1.0e-6;
const MIN_FLOOR_DB: f32 = -60.0;
const MAX_GR_METER_DB: f32 = 24.0;
const AUTO_SLOW_CHARGE_MS: f32 = 180.0;
const GAIN_MATCH_RMS_MS: f32 = 400.0;
const GAIN_MATCH_PRESENCE_MS: f32 = 50.0;
const GAIN_MATCH_SLEW_MS: f32 = 150.0;
const GAIN_MATCH_TOGGLE_SLEW_MS: f32 = 35.0;
const GAIN_MATCH_NOISE_FLOOR_POWER: f32 = 1.0e-6;
const GAIN_MATCH_MIN_DB: f32 = -24.0;
const GAIN_MATCH_MAX_DB: f32 = 24.0;
const BYPASS_RAMP_MS: f32 = 10.0;
const EQ_LOW_CUT_BYPASS_RAMP_MS: f32 = 15.0;
const AUTO_MAKEUP_RAMP_MS: f32 = 15.0;
const CLIPPER_XFADE_MS: f32 = 10.0;
const METER_PEAK_RELEASE_MS: f32 = 85.0;
const OS_STAGE1_HALF_TAPS: usize = 16;
const OS_STAGE1_EVEN_N: usize = 32;
const OS_STAGE2_HALF_TAPS: usize = 8;
const OS_STAGE2_EVEN_N: usize = 16;
const OS_LATENCY_2X: u32 = (2 * OS_STAGE1_HALF_TAPS - 1) as u32;
const OS_LATENCY_4X: u32 = (2 * OS_STAGE1_HALF_TAPS + OS_STAGE2_HALF_TAPS - 1) as u32;
const OS_PREWARM_2X: usize = 2 * OS_LATENCY_2X as usize;
const OS_PREWARM_4X: usize = 2 * OS_LATENCY_4X as usize;
const DRY_DELAY_CAPACITY: usize = 64;
const PRE_CLIP_HISTORY_CAPACITY: usize = 128;

/// Symmetric half-band Kaiser FIR taps (M1 = 16, N1 = 63, beta = 9.5, DC gain = 1.0).
/// Entry `k` is h[center +/- (2*k + 1)]; center tap is 0.5 and all other even-offset taps are 0.
const OS_STAGE1_COEFFS: [f64; OS_STAGE1_HALF_TAPS] = [
    3.168_237_468_979_212_5e-1,
    -1.017_218_547_138_291_2e-1,
    5.659_876_082_246_77e-2,
    -3.606_147_445_471_443e-2,
    2.403_003_045_686_465_5e-2,
    -1.614_514_209_444_557_4e-2,
    1.072_155_678_165_167_2e-2,
    -6.942_214_223_744_959e-3,
    4.333_257_082_412_825e-3,
    -2.577_613_171_005_612e-3,
    1.441_504_644_545_985_5e-3,
    -7.441_342_519_955_241e-4,
    3.447_458_547_148_135_5e-4,
    -1.362_876_889_645_795_2e-4,
    4.097_385_158_315_905_4e-5,
    -5.855_793_462_298_921e-6,
];

/// Symmetric half-band Kaiser FIR taps (M2 = 8, N2 = 31, beta = 10.0, DC gain = 1.0).
const OS_STAGE2_COEFFS: [f64; OS_STAGE2_HALF_TAPS] = [
    3.116_604_621_228_969e-1,
    -8.760_672_714_267_398e-2,
    3.703_885_555_945_119e-2,
    -1.525_166_709_353_790_7e-2,
    5.370_516_493_277_245e-3,
    -1.438_436_433_567_443_4e-3,
    2.345_329_308_601_722e-4,
    -7.536_436_706_168_643e-6,
];

// ----------------------------------------------------------------------------
// Helper Functions for Lock-Free Atomic f32 Storage
// ----------------------------------------------------------------------------

#[inline(always)]
fn store_f32_relaxed(atom: &AtomicU32, val: f32) {
    atom.store(val.to_bits(), Ordering::Relaxed);
}

#[inline(always)]
fn load_f32_relaxed(atom: &AtomicU32) -> f32 {
    f32::from_bits(atom.load(Ordering::Relaxed))
}

#[inline(always)]
fn flush_denormal(x: f32) -> f32 {
    if x.is_finite() && x.abs() > DENORMAL_FLUSH_THRESHOLD {
        x
    } else {
        0.0
    }
}

#[inline(always)]
fn flush_denormal_f64(x: f64) -> f64 {
    const MAX_F32: f64 = f32::MAX as f64;
    if x.is_finite() && x.abs() > DENORMAL_FLUSH_THRESHOLD_F64 && x.abs() <= MAX_F32 {
        x
    } else {
        0.0
    }
}

#[inline(always)]
fn flush_non_negative_denormal(x: f32) -> f32 {
    if x > 0.0 {
        flush_denormal(x)
    } else {
        0.0
    }
}

/// C1-continuous smoothstep on [0.0, 1.0]: exact 0.0 and 1.0 at endpoints with zero end slope.
#[inline(always)]
fn smoothstep01(t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

#[inline(always)]
pub fn sanitize_sample(x: f32) -> f32 {
    flush_denormal(x).clamp(-SAFETY_CLAMP_LIMIT, SAFETY_CLAMP_LIMIT)
}

#[inline(always)]
pub fn db_to_lin(db: f32) -> f32 {
    10.0_f32.powf(db * 0.05)
}

#[inline(always)]
pub fn lin_to_db(lin: f32) -> f32 {
    20.0 * lin.max(MIN_DETECTOR_PEAK).log10()
}

// ----------------------------------------------------------------------------
// Clipper Mode Enumeration
// ----------------------------------------------------------------------------

#[derive(Enum, PartialEq, Eq, Clone, Copy, Debug)]
pub enum ClipperMode {
    #[id = "soft_clip"]
    #[name = "Soft Clip (Omore Cubic/Tanh)"]
    SoftClip,

    #[id = "hard_clip"]
    #[name = "Hard Clip"]
    HardClip,

    #[id = "bypass_clip"]
    #[name = "Bypass Clipper"]
    Bypass,
}

impl ClipperMode {
    #[inline(always)]
    const fn index(self) -> usize {
        match self {
            ClipperMode::SoftClip => 0,
            ClipperMode::HardClip => 1,
            ClipperMode::Bypass => 2,
        }
    }
}

// ----------------------------------------------------------------------------
// Clipper Oversampling Enumeration
// ----------------------------------------------------------------------------

#[derive(Enum, PartialEq, Eq, Clone, Copy, Debug, Default)]
pub enum Oversampling {
    #[default]
    #[id = "1x"]
    #[name = "1x (Off)"]
    Off,

    #[id = "2x"]
    #[name = "2x"]
    X2,

    #[id = "4x"]
    #[name = "4x"]
    X4,
}

impl Oversampling {
    /// Returns the exact integer host-rate latency in samples introduced by the linear-phase
    /// clipper oversampler for this factor.
    #[inline(always)]
    pub const fn latency_samples(self) -> u32 {
        match self {
            Self::Off => 0,
            Self::X2 => OS_LATENCY_2X,
            Self::X4 => OS_LATENCY_4X,
        }
    }
}

// ----------------------------------------------------------------------------
// Release Mode Enumeration
// ----------------------------------------------------------------------------

#[derive(Enum, PartialEq, Eq, Clone, Copy, Debug)]
pub enum ReleaseMode {
    #[id = "manual"]
    #[name = "Manual"]
    Manual,

    #[id = "auto_tight"]
    #[name = "Auto Tight (50/600 ms)"]
    AutoTight,

    #[id = "auto_punch"]
    #[name = "Auto Punch (80/800 ms)"]
    AutoPunch,

    #[id = "auto_glue"]
    #[name = "Auto Glue (100/1200 ms)"]
    AutoGlue,
}

impl ReleaseMode {
    /// Returns `(fast_ms, slow_ms)` for dual-stage auto-release profiles, or `None` for manual.
    #[inline(always)]
    pub fn auto_time_constants_ms(self) -> Option<(f32, f32)> {
        match self {
            Self::Manual => None,
            Self::AutoTight => Some((50.0, 600.0)),
            Self::AutoPunch => Some((80.0, 800.0)),
            Self::AutoGlue => Some((100.0, 1200.0)),
        }
    }
}

// ----------------------------------------------------------------------------
// Pure Real-Time Stereo DSP Engine
// ----------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
struct BiquadCoeffs {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    neutral: bool,
}

impl Default for BiquadCoeffs {
    fn default() -> Self {
        Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
            neutral: true,
        }
    }
}

/// Stereo Direct Form II Transposed biquad in internal f64 precision (prevents f32
/// roundoff noise and cutoff drift at low fc/fs) with per-sample NaN/Inf and denormal protection.
#[derive(Clone, Debug, Default)]
struct StereoBiquad {
    coeffs: BiquadCoeffs,
    z1_l: f64,
    z2_l: f64,
    z1_r: f64,
    z2_r: f64,
}

impl StereoBiquad {
    #[inline(always)]
    fn reset(&mut self) {
        self.z1_l = 0.0;
        self.z2_l = 0.0;
        self.z1_r = 0.0;
        self.z2_r = 0.0;
    }

    #[inline(always)]
    fn is_state_zero(&self) -> bool {
        self.z1_l == 0.0 && self.z2_l == 0.0 && self.z1_r == 0.0 && self.z2_r == 0.0
    }

    /// Flushes a DF2T state pair (z1, z2) to exact (0.0, 0.0) when both states fall within
    /// DENORMAL_FLUSH_THRESHOLD_F64, or when either state is non-finite or exceeds f32::MAX
    /// (preventing a corrupted f64 state from sticking the f32 output at 0.0). Flushing z2
    /// independently while z1 survives and |a1| > 1 (e.g. 10 kHz High Shelf at 96 kHz) removes
    /// restoring feedback and creates a ~2e-20 limit cycle. Individual true f64 subnormals
    /// (< f64::MIN_POSITIVE) are still cleared so no subnormal float ever persists.
    #[inline(always)]
    fn flush_state_pair(z1: f64, z2: f64) -> (f64, f64) {
        const MAX_STATE: f64 = f32::MAX as f64;
        if !z1.is_finite()
            || !z2.is_finite()
            || z1.abs() > MAX_STATE
            || z2.abs() > MAX_STATE
            || (z1.abs() <= DENORMAL_FLUSH_THRESHOLD_F64
                && z2.abs() <= DENORMAL_FLUSH_THRESHOLD_F64)
        {
            (0.0, 0.0)
        } else {
            let clean_z1 = if z1.abs() >= f64::MIN_POSITIVE {
                z1
            } else {
                0.0
            };
            let clean_z2 = if z2.abs() >= f64::MIN_POSITIVE {
                z2
            } else {
                0.0
            };
            (clean_z1, clean_z2)
        }
    }

    #[inline(always)]
    fn process_channel(x: f32, coeffs: &BiquadCoeffs, z1: &mut f64, z2: &mut f64) -> f32 {
        const MAX_OUT: f64 = f32::MAX as f64;
        let clean_x = if x.is_finite() { x as f64 } else { 0.0 };
        let raw_y = coeffs.b0 * clean_x + *z1;
        if !raw_y.is_finite() || raw_y.abs() > MAX_OUT {
            *z1 = 0.0;
            *z2 = 0.0;
            return 0.0;
        }
        let next_z1 = coeffs.b1 * clean_x - coeffs.a1 * raw_y + *z2;
        let next_z2 = coeffs.b2 * clean_x - coeffs.a2 * raw_y;
        let (clean_z1, clean_z2) = Self::flush_state_pair(next_z1, next_z2);
        *z1 = clean_z1;
        *z2 = clean_z2;
        flush_denormal(raw_y as f32)
    }

    /// Decoupled unity-gain ring-out when b0 = 1, b1 = a1, b2 = a2:
    /// y = x + z1, next_z1 = -a1 * z1 + z2, next_z2 = -a2 * z1.
    /// Lets DF2T transient state decay smoothly along the filter's damped poles without
    /// injecting input roundoff noise, converging to exact 0.0 state.
    #[inline(always)]
    fn process_neutral_channel(x: f32, coeffs: &BiquadCoeffs, z1: &mut f64, z2: &mut f64) -> f32 {
        const MAX_OUT: f64 = f32::MAX as f64;
        let clean_x = if x.is_finite() { x as f64 } else { 0.0 };
        let raw_y = clean_x + *z1;
        if !raw_y.is_finite() || raw_y.abs() > MAX_OUT {
            *z1 = 0.0;
            *z2 = 0.0;
            return 0.0;
        }
        let cur_z1 = *z1;
        let next_z1 = -coeffs.a1 * cur_z1 + *z2;
        let next_z2 = -coeffs.a2 * cur_z1;
        let (clean_z1, clean_z2) = Self::flush_state_pair(next_z1, next_z2);
        *z1 = clean_z1;
        *z2 = clean_z2;
        flush_denormal(raw_y as f32)
    }

    #[inline(always)]
    fn process_sample(&mut self, in_l: f32, in_r: f32) -> (f32, f32) {
        if self.coeffs.neutral {
            if self.is_state_zero() {
                return (in_l, in_r);
            }
            let out_l =
                Self::process_neutral_channel(in_l, &self.coeffs, &mut self.z1_l, &mut self.z2_l);
            let out_r =
                Self::process_neutral_channel(in_r, &self.coeffs, &mut self.z1_r, &mut self.z2_r);
            return (out_l, out_r);
        }

        let out_l = Self::process_channel(in_l, &self.coeffs, &mut self.z1_l, &mut self.z2_l);
        let out_r = Self::process_channel(in_r, &self.coeffs, &mut self.z1_r, &mut self.z2_r);
        (out_l, out_r)
    }
}

/// Mono linear-phase polyphase 2x half-band FIR upsampler and decimator using fixed-size
/// power-of-2 ring buffers (`EVEN_N == 2 * M`) and symmetric tap folding in `f64`.
/// Combined upsample + downsample latency is exactly `2 * M - 1` samples at the base rate.
#[derive(Clone, Debug)]
struct HalfBand2xChannel<const M: usize, const EVEN_N: usize> {
    up_buf: [f64; EVEN_N],
    up_pos: usize,
    dn_even_buf: [f64; EVEN_N],
    dn_even_pos: usize,
    dn_odd_buf: [f64; M],
    dn_odd_pos: usize,
}

impl<const M: usize, const EVEN_N: usize> Default for HalfBand2xChannel<M, EVEN_N> {
    fn default() -> Self {
        Self {
            up_buf: [0.0; EVEN_N],
            up_pos: 0,
            dn_even_buf: [0.0; EVEN_N],
            dn_even_pos: 0,
            dn_odd_buf: [0.0; M],
            dn_odd_pos: 0,
        }
    }
}

impl<const M: usize, const EVEN_N: usize> HalfBand2xChannel<M, EVEN_N> {
    #[inline(always)]
    fn reset(&mut self) {
        self.up_buf = [0.0; EVEN_N];
        self.up_pos = 0;
        self.dn_even_buf = [0.0; EVEN_N];
        self.dn_even_pos = 0;
        self.dn_odd_buf = [0.0; M];
        self.dn_odd_pos = 0;
    }

    #[inline(always)]
    fn upsample(&mut self, x: f64, coeffs: &[f64; M]) -> (f64, f64) {
        let even_mask = EVEN_N - 1;
        let clean_x = flush_denormal_f64(x);
        self.up_pos = (self.up_pos + 1) & even_mask;
        self.up_buf[self.up_pos] = clean_x;

        let mut acc = 0.0_f64;
        for (k, &coeff) in coeffs.iter().enumerate() {
            let i1 = self.up_pos.wrapping_sub(M - 1 - k) & even_mask;
            let i2 = self.up_pos.wrapping_sub(M + k) & even_mask;
            acc += coeff * (self.up_buf[i1] + self.up_buf[i2]);
        }
        let y_even = flush_denormal_f64(2.0 * acc);
        let y_odd = self.up_buf[self.up_pos.wrapping_sub(M - 1) & even_mask];
        (y_even, y_odd)
    }

    #[inline(always)]
    fn downsample(&mut self, y_even: f64, y_odd: f64, coeffs: &[f64; M]) -> f64 {
        let even_mask = EVEN_N - 1;
        let odd_mask = M - 1;
        let clean_even = flush_denormal_f64(y_even);
        let clean_odd = flush_denormal_f64(y_odd);

        self.dn_even_pos = (self.dn_even_pos + 1) & even_mask;
        self.dn_even_buf[self.dn_even_pos] = clean_even;

        let delayed_odd = self.dn_odd_buf[self.dn_odd_pos];
        let mut acc = 0.0_f64;
        for (k, &coeff) in coeffs.iter().enumerate() {
            let i1 = self.dn_even_pos.wrapping_sub(M - 1 - k) & even_mask;
            let i2 = self.dn_even_pos.wrapping_sub(M + k) & even_mask;
            acc += coeff * (self.dn_even_buf[i1] + self.dn_even_buf[i2]);
        }
        let z = flush_denormal_f64(acc + 0.5 * delayed_odd);

        self.dn_odd_buf[self.dn_odd_pos] = clean_odd;
        self.dn_odd_pos = (self.dn_odd_pos + 1) & odd_mask;
        z
    }
}

/// Cascaded 2x/4x stereo linear-phase clipper oversampler with zero heap allocations.
/// Stage 1 yields exact integer latency 31 samples (2x); Stage 1 + Stage 2 with a 1-sample
/// 2x-rate alignment register yields exact integer latency 39 samples (4x).
#[derive(Clone, Debug, Default)]
struct StereoClipperOversampler {
    stage1_l: HalfBand2xChannel<OS_STAGE1_HALF_TAPS, OS_STAGE1_EVEN_N>,
    stage1_r: HalfBand2xChannel<OS_STAGE1_HALF_TAPS, OS_STAGE1_EVEN_N>,
    stage2_l: HalfBand2xChannel<OS_STAGE2_HALF_TAPS, OS_STAGE2_EVEN_N>,
    stage2_r: HalfBand2xChannel<OS_STAGE2_HALF_TAPS, OS_STAGE2_EVEN_N>,
    align_prev_l: f64,
    align_prev_r: f64,
}

impl StereoClipperOversampler {
    #[inline(always)]
    fn reset(&mut self) {
        self.stage1_l.reset();
        self.stage1_r.reset();
        self.stage2_l.reset();
        self.stage2_r.reset();
        self.align_prev_l = 0.0;
        self.align_prev_r = 0.0;
    }

    #[inline(always)]
    fn process_2x<F>(&mut self, in_l: f32, in_r: f32, mut eval_clip: F) -> (f32, f32, bool)
    where
        F: FnMut(f32, f32) -> (f32, f32, bool),
    {
        let (l0, l1) = self.stage1_l.upsample(in_l as f64, &OS_STAGE1_COEFFS);
        let (r0, r1) = self.stage1_r.upsample(in_r as f64, &OS_STAGE1_COEFFS);
        let (cl0, cr0, clip0) = eval_clip(l0 as f32, r0 as f32);
        let (cl1, cr1, clip1) = eval_clip(l1 as f32, r1 as f32);
        let out_l = self
            .stage1_l
            .downsample(cl0 as f64, cl1 as f64, &OS_STAGE1_COEFFS);
        let out_r = self
            .stage1_r
            .downsample(cr0 as f64, cr1 as f64, &OS_STAGE1_COEFFS);
        (
            flush_denormal(out_l as f32),
            flush_denormal(out_r as f32),
            clip0 || clip1,
        )
    }

    #[inline(always)]
    fn process_4x<F>(&mut self, in_l: f32, in_r: f32, mut eval_clip: F) -> (f32, f32, bool)
    where
        F: FnMut(f32, f32) -> (f32, f32, bool),
    {
        let (m0_l, m1_l) = self.stage1_l.upsample(in_l as f64, &OS_STAGE1_COEFFS);
        let (m0_r, m1_r) = self.stage1_r.upsample(in_r as f64, &OS_STAGE1_COEFFS);

        let (q0_l, q1_l) = self.stage2_l.upsample(m0_l, &OS_STAGE2_COEFFS);
        let (q0_r, q1_r) = self.stage2_r.upsample(m0_r, &OS_STAGE2_COEFFS);
        let (cq0_l, cq0_r, clip0) = eval_clip(q0_l as f32, q0_r as f32);
        let (cq1_l, cq1_r, clip1) = eval_clip(q1_l as f32, q1_r as f32);
        let r0_l = self
            .stage2_l
            .downsample(cq0_l as f64, cq1_l as f64, &OS_STAGE2_COEFFS);
        let r0_r = self
            .stage2_r
            .downsample(cq0_r as f64, cq1_r as f64, &OS_STAGE2_COEFFS);

        let (q2_l, q3_l) = self.stage2_l.upsample(m1_l, &OS_STAGE2_COEFFS);
        let (q2_r, q3_r) = self.stage2_r.upsample(m1_r, &OS_STAGE2_COEFFS);
        let (cq2_l, cq2_r, clip2) = eval_clip(q2_l as f32, q2_r as f32);
        let (cq3_l, cq3_r, clip3) = eval_clip(q3_l as f32, q3_r as f32);
        let r1_l = self
            .stage2_l
            .downsample(cq2_l as f64, cq3_l as f64, &OS_STAGE2_COEFFS);
        let r1_r = self
            .stage2_r
            .downsample(cq2_r as f64, cq3_r as f64, &OS_STAGE2_COEFFS);

        let out_l = self
            .stage1_l
            .downsample(self.align_prev_l, r0_l, &OS_STAGE1_COEFFS);
        let out_r = self
            .stage1_r
            .downsample(self.align_prev_r, r0_r, &OS_STAGE1_COEFFS);
        self.align_prev_l = flush_denormal_f64(r1_l);
        self.align_prev_r = flush_denormal_f64(r1_r);

        (
            flush_denormal(out_l as f32),
            flush_denormal(out_r as f32),
            clip0 || clip1 || clip2 || clip3,
        )
    }
}

/// Fixed-size power-of-2 stereo integer delay line and history ring buffer.
/// Always records incoming samples (even when `delay_samples == 0`) so live oversampling factor
/// switches never drop the dry path to zero while remaining bit-exact at `1x`.
#[derive(Clone, Debug)]
struct StereoDelayLine<const N: usize> {
    buf_l: [f32; N],
    buf_r: [f32; N],
    write_pos: usize,
}

impl<const N: usize> Default for StereoDelayLine<N> {
    fn default() -> Self {
        Self {
            buf_l: [0.0; N],
            buf_r: [0.0; N],
            write_pos: 0,
        }
    }
}

impl<const N: usize> StereoDelayLine<N> {
    #[inline(always)]
    fn reset(&mut self) {
        self.buf_l = [0.0; N];
        self.buf_r = [0.0; N];
        self.write_pos = 0;
    }

    #[inline(always)]
    fn push(&mut self, in_l: f32, in_r: f32) {
        let mask = N - 1;
        self.buf_l[self.write_pos] = in_l;
        self.buf_r[self.write_pos] = in_r;
        self.write_pos = (self.write_pos + 1) & mask;
    }

    /// Reads the stereo sample pushed `age` samples ago (`age == 1` is the most recent sample).
    #[inline(always)]
    fn read_back(&self, age: usize) -> (f32, f32) {
        let mask = N - 1;
        let clamped_age = age.clamp(1, N);
        let read_pos = self.write_pos.wrapping_sub(clamped_age) & mask;
        (self.buf_l[read_pos], self.buf_r[read_pos])
    }

    #[inline(always)]
    fn process(&mut self, in_l: f32, in_r: f32, delay_samples: usize) -> (f32, f32) {
        let mask = N - 1;
        let clamped_delay = delay_samples.min(N - 1);
        self.buf_l[self.write_pos] = in_l;
        self.buf_r[self.write_pos] = in_r;
        let read_pos = self.write_pos.wrapping_sub(clamped_delay) & mask;
        let out_l = self.buf_l[read_pos];
        let out_r = self.buf_r[read_pos];
        self.write_pos = (self.write_pos + 1) & mask;
        (out_l, out_r)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct DspConfig {
    pub input_db: f32,
    pub threshold_db: f32,
    pub ratio: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
    pub release_mode: ReleaseMode,
    pub sc_hpf_hz: f32,
    pub auto_makeup: bool,
    pub makeup_db: f32,
    pub eq_low_cut_hz: f32,
    pub eq_mid_cut_db: f32,
    pub eq_high_shelf_db: f32,
    pub clipper_mode: ClipperMode,
    pub oversampling: Oversampling,
    pub ceiling_db: f32,
    pub mix_pct: f32,
    pub gain_match: bool,
    pub bypass: bool,
}

impl Default for DspConfig {
    fn default() -> Self {
        Self {
            input_db: 0.0,
            threshold_db: 0.0,
            ratio: 4.0,
            attack_ms: 3.0,
            release_ms: 80.0,
            release_mode: ReleaseMode::Manual,
            sc_hpf_hz: 20.0,
            auto_makeup: true,
            makeup_db: 0.0,
            eq_low_cut_hz: 20.0,
            eq_mid_cut_db: 0.0,
            eq_high_shelf_db: 0.0,
            clipper_mode: ClipperMode::SoftClip,
            oversampling: Oversampling::Off,
            ceiling_db: 0.0,
            mix_pct: 100.0,
            gain_match: false,
            bypass: false,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct SampleOutput {
    pub out_l: f32,
    pub out_r: f32,
    pub gr_db: f32,
    pub clipped: bool,
    pub gain_match_db: f32,
}

#[derive(Clone, Debug)]
pub struct StereoPunchDsp {
    sample_rate: f32,
    cached_attack_ms: f32,
    cached_release_ms: f32,
    cached_release_mode: ReleaseMode,
    auto_coeffs_initialized: bool,
    attack_coeff: f32,
    release_coeff: f32,
    auto_fast_release_coeff: f32,
    auto_slow_release_coeff: f32,
    auto_slow_charge_coeff: f32,
    cached_sc_hpf_hz: f32,
    sc_hpf_coeff: f32,
    sc_prev_in_l: f32,
    sc_prev_in_r: f32,
    sc_prev_out_l: f32,
    sc_prev_out_r: f32,
    eq_low_cut: StereoBiquad,
    eq_mid_cut: StereoBiquad,
    eq_high_shelf: StereoBiquad,
    cached_eq_low_cut_hz: f32,
    cached_eq_mid_cut_db: f32,
    cached_eq_high_shelf_db: f32,
    eq_low_cut_wet: f32,
    eq_low_cut_target_wet: f32,
    eq_low_cut_ramp_step: f32,
    eq_low_cut_primed: bool,
    last_active_low_cut_hz: f32,
    auto_makeup_phase: f32,
    auto_makeup_ramp_step: f32,
    auto_makeup_primed: bool,
    clipper_phases: [f32; 3],
    clipper_xfade_step: f32,
    clipper_primed: bool,
    active_oversampling: Oversampling,
    clipper_os: StereoClipperOversampler,
    dry_delay: StereoDelayLine<DRY_DELAY_CAPACITY>,
    pre_clip_history: StereoDelayLine<PRE_CLIP_HISTORY_CAPACITY>,
    pre_clip_filled: usize,
    os_needs_prewarm: bool,
    cached_input_db: f32,
    cached_input_gain: f32,
    cached_ceiling_db: f32,
    cached_ceiling_lin: f32,
    gm_rms_coeff: f32,
    gm_presence_coeff: f32,
    gm_slew_coeff: f32,
    gm_off_slew_coeff: f32,
    gm_in_ms: f32,
    gm_post_ms: f32,
    gm_presence_ms: f32,
    pub gm_gain_db: f32,
    auto_slow_gr_db: f32,
    pub env_gr_db: f32,
    bypass_wet: f32,
    bypass_step: f32,
    bypass_settled: bool,
    bypass_unbypass_prime_remaining: usize,
}

impl Default for StereoPunchDsp {
    fn default() -> Self {
        let mut dsp = Self {
            sample_rate: 48000.0,
            cached_attack_ms: -1.0,
            cached_release_ms: -1.0,
            cached_release_mode: ReleaseMode::Manual,
            auto_coeffs_initialized: false,
            attack_coeff: 0.0,
            release_coeff: 0.0,
            auto_fast_release_coeff: 0.0,
            auto_slow_release_coeff: 0.0,
            auto_slow_charge_coeff: 0.0,
            cached_sc_hpf_hz: -1.0,
            sc_hpf_coeff: 0.0,
            sc_prev_in_l: 0.0,
            sc_prev_in_r: 0.0,
            sc_prev_out_l: 0.0,
            sc_prev_out_r: 0.0,
            eq_low_cut: StereoBiquad::default(),
            eq_mid_cut: StereoBiquad::default(),
            eq_high_shelf: StereoBiquad::default(),
            cached_eq_low_cut_hz: -1.0,
            cached_eq_mid_cut_db: -999.0,
            cached_eq_high_shelf_db: -999.0,
            eq_low_cut_wet: 0.0,
            eq_low_cut_target_wet: 0.0,
            eq_low_cut_ramp_step: 0.0,
            eq_low_cut_primed: false,
            last_active_low_cut_hz: 20.51,
            auto_makeup_phase: 0.0,
            auto_makeup_ramp_step: 0.0,
            auto_makeup_primed: false,
            clipper_phases: [1.0, 0.0, 0.0],
            clipper_xfade_step: 0.0,
            clipper_primed: false,
            active_oversampling: Oversampling::Off,
            clipper_os: StereoClipperOversampler::default(),
            dry_delay: StereoDelayLine::default(),
            pre_clip_history: StereoDelayLine::default(),
            pre_clip_filled: 0,
            os_needs_prewarm: false,
            cached_input_db: 0.0,
            cached_input_gain: 1.0,
            cached_ceiling_db: 0.0,
            cached_ceiling_lin: 1.0,
            gm_rms_coeff: 0.0,
            gm_presence_coeff: 0.0,
            gm_slew_coeff: 0.0,
            gm_off_slew_coeff: 0.0,
            gm_in_ms: 0.0,
            gm_post_ms: 0.0,
            gm_presence_ms: 0.0,
            gm_gain_db: 0.0,
            auto_slow_gr_db: 0.0,
            env_gr_db: 0.0,
            bypass_wet: 1.0,
            bypass_step: 0.0,
            bypass_settled: false,
            bypass_unbypass_prime_remaining: 0,
        };
        dsp.update_ballistics(48000.0, 3.0, 80.0, ReleaseMode::Manual);
        dsp.update_sidechain_hpf(48000.0, 20.0);
        dsp.update_eq(48000.0, 20.0, 0.0, 0.0);
        dsp.update_gain_match_coeffs(48000.0);
        dsp.update_bypass_coeff(48000.0);
        dsp.update_eq_ramp_coeff(48000.0);
        dsp.update_switch_ramp_coeffs(48000.0);
        dsp
    }
}

/// Resolved output clipper evaluation mode for the current host sample.
#[derive(Clone, Copy, Debug)]
enum ClipperEvalMode {
    Settled(ClipperMode),
    Blend { w0: f32, w1: f32, w2: f32 },
}

impl StereoPunchDsp {
    pub fn new(sample_rate: f32) -> Self {
        let mut dsp = Self::default();
        dsp.set_sample_rate(sample_rate);
        dsp
    }

    #[inline(always)]
    fn exp_coeff_from_ms(time_ms: f32, sample_rate: f32, min_sec: f32) -> f32 {
        let time_sec = (time_ms * 0.001).max(min_sec);
        (-1.0 / (time_sec * sample_rate)).exp()
    }

    #[inline(always)]
    fn sanitize_sample_rate(&self, sample_rate: f32) -> f32 {
        if sample_rate.is_finite() {
            sample_rate.max(8000.0)
        } else if self.sample_rate.is_finite() {
            self.sample_rate.max(8000.0)
        } else {
            48000.0
        }
    }

    #[inline(always)]
    fn update_gain_match_coeffs(&mut self, sample_rate: f32) {
        let sr = self.sanitize_sample_rate(sample_rate);
        self.gm_rms_coeff = Self::exp_coeff_from_ms(GAIN_MATCH_RMS_MS, sr, 0.001);
        self.gm_presence_coeff = Self::exp_coeff_from_ms(GAIN_MATCH_PRESENCE_MS, sr, 0.001);
        self.gm_slew_coeff = Self::exp_coeff_from_ms(GAIN_MATCH_SLEW_MS, sr, 0.001);
        self.gm_off_slew_coeff = Self::exp_coeff_from_ms(GAIN_MATCH_TOGGLE_SLEW_MS, sr, 0.001);
    }

    #[inline(always)]
    fn update_bypass_coeff(&mut self, sample_rate: f32) {
        let sr = self.sanitize_sample_rate(sample_rate);
        let ramp_samples = (BYPASS_RAMP_MS * 0.001 * sr).max(1.0);
        self.bypass_step = 1.0 / ramp_samples;
    }

    #[inline(always)]
    fn update_eq_ramp_coeff(&mut self, sample_rate: f32) {
        let sr = self.sanitize_sample_rate(sample_rate);
        let ramp_samples = (EQ_LOW_CUT_BYPASS_RAMP_MS * 0.001 * sr).max(1.0);
        self.eq_low_cut_ramp_step = 1.0 / ramp_samples;
    }

    #[inline(always)]
    fn update_switch_ramp_coeffs(&mut self, sample_rate: f32) {
        let sr = self.sanitize_sample_rate(sample_rate);
        let makeup_samples = (AUTO_MAKEUP_RAMP_MS * 0.001 * sr).max(1.0);
        self.auto_makeup_ramp_step = 1.0 / makeup_samples;
        let clip_samples = (CLIPPER_XFADE_MS * 0.001 * sr).max(1.0);
        self.clipper_xfade_step = 1.0 / clip_samples;
    }

    #[inline(always)]
    fn resolve_input_gain(&mut self, input_db: f32) -> f32 {
        let db = if input_db.is_finite() { input_db } else { 0.0 };
        if db != self.cached_input_db || !self.cached_input_gain.is_finite() {
            self.cached_input_db = db;
            let gain = db_to_lin(db);
            self.cached_input_gain = if gain.is_finite() { gain } else { 1.0 };
        }
        self.cached_input_gain
    }

    #[inline(always)]
    fn resolve_ceiling_lin(&mut self, ceiling_db: f32) -> f32 {
        let db = if ceiling_db.is_finite() {
            ceiling_db
        } else {
            0.0
        };
        if db != self.cached_ceiling_db || !self.cached_ceiling_lin.is_finite() {
            self.cached_ceiling_db = db;
            let ceiling = db_to_lin(db);
            self.cached_ceiling_lin = if ceiling.is_finite() {
                ceiling.max(1.0e-4)
            } else {
                1.0
            };
        }
        self.cached_ceiling_lin
    }

    #[inline(always)]
    fn apply_sample_rate_change(&mut self, sr: f32) {
        self.sample_rate = sr;
        self.cached_attack_ms = -1.0;
        self.cached_release_ms = -1.0;
        self.auto_coeffs_initialized = false;
        self.cached_sc_hpf_hz = -1.0;
        self.cached_eq_low_cut_hz = -1.0;
        self.cached_eq_mid_cut_db = -999.0;
        self.cached_eq_high_shelf_db = -999.0;
        self.auto_slow_gr_db = 0.0;
        self.update_gain_match_coeffs(sr);
        self.update_bypass_coeff(sr);
        self.update_eq_ramp_coeff(sr);
        self.update_switch_ramp_coeffs(sr);
        self.clipper_os.reset();
        self.dry_delay.reset();
        self.pre_clip_history.reset();
        self.pre_clip_filled = 0;
        self.os_needs_prewarm = false;
        let in_silent_bypass_or_prime = self.bypass_settled
            || self.bypass_unbypass_prime_remaining > 0
            || self.bypass_wet <= 0.0;
        self.bypass_unbypass_prime_remaining = if in_silent_bypass_or_prime {
            self.active_oversampling.latency_samples() as usize
        } else {
            0
        };
    }

    /// Updates the active clipper oversampling factor without allocations.
    /// Keeps `dry_delay` and `pre_clip_history` live across runtime factor switches so neither
    /// global bypass nor active playback drops to silence during the FIR startup window, while
    /// preserving/re-arming unbypass FIR priming whenever the wet path is silent.
    #[inline(always)]
    pub fn set_oversampling(&mut self, oversampling: Oversampling) {
        if oversampling != self.active_oversampling {
            self.active_oversampling = oversampling;
            self.clipper_os.reset();
            let in_silent_bypass_or_prime = self.bypass_settled
                || self.bypass_unbypass_prime_remaining > 0
                || self.bypass_wet <= 0.0;
            if in_silent_bypass_or_prime {
                self.bypass_unbypass_prime_remaining = oversampling.latency_samples() as usize;
                self.os_needs_prewarm = false;
            } else {
                self.bypass_unbypass_prime_remaining = 0;
                self.os_needs_prewarm =
                    oversampling != Oversampling::Off && self.pre_clip_filled > 0;
            }
        }
    }

    #[inline(always)]
    pub fn active_latency_samples(&self) -> u32 {
        self.active_oversampling.latency_samples()
    }

    /// Resets post-detector audio stages skipped during settled bypass while keeping the
    /// feed-forward compressor detector, envelopes, and dry alignment delay line live.
    #[inline(always)]
    fn reset_bypassed_audio_stage_state(&mut self) {
        self.eq_low_cut.reset();
        self.eq_mid_cut.reset();
        self.eq_high_shelf.reset();
        self.eq_low_cut_wet = 0.0;
        self.eq_low_cut_primed = false;
        self.auto_makeup_phase = 0.0;
        self.auto_makeup_primed = false;
        self.clipper_phases = [1.0, 0.0, 0.0];
        self.clipper_primed = false;
        self.clipper_os.reset();
        self.pre_clip_history.reset();
        self.pre_clip_filled = 0;
        self.os_needs_prewarm = false;
    }

    #[inline(always)]
    fn reset_transient_processing_state(&mut self) {
        self.env_gr_db = 0.0;
        self.auto_slow_gr_db = 0.0;
        self.sc_prev_in_l = 0.0;
        self.sc_prev_in_r = 0.0;
        self.sc_prev_out_l = 0.0;
        self.sc_prev_out_r = 0.0;
        self.reset_bypassed_audio_stage_state();
    }

    #[inline(always)]
    pub fn sync_bypass_state(&mut self, bypass: bool) {
        self.bypass_wet = if bypass { 0.0 } else { 1.0 };
        self.bypass_settled = bypass;
        if bypass {
            self.reset_transient_processing_state();
            self.bypass_unbypass_prime_remaining =
                self.active_oversampling.latency_samples() as usize;
        } else {
            self.bypass_unbypass_prime_remaining = 0;
        }
    }

    #[inline(always)]
    pub fn reset(&mut self) {
        self.reset_transient_processing_state();
        self.dry_delay.reset();
        self.gm_in_ms = 0.0;
        self.gm_post_ms = 0.0;
        self.gm_presence_ms = 0.0;
        self.gm_gain_db = 0.0;
        self.bypass_wet = 1.0;
        self.bypass_settled = false;
        self.bypass_unbypass_prime_remaining = 0;
    }

    #[inline(always)]
    pub fn set_sample_rate(&mut self, sample_rate: f32) {
        let sr = self.sanitize_sample_rate(sample_rate);
        if (sr - self.sample_rate).abs() > 1e-3 {
            let att = if self.cached_attack_ms.is_finite() && self.cached_attack_ms > 0.0 {
                self.cached_attack_ms.clamp(0.1, 100.0)
            } else {
                3.0
            };
            let rel = if self.cached_release_ms.is_finite() && self.cached_release_ms > 0.0 {
                self.cached_release_ms.clamp(10.0, 500.0)
            } else {
                80.0
            };
            let rel_mode = self.cached_release_mode;
            let hpf = if self.cached_sc_hpf_hz.is_finite() && self.cached_sc_hpf_hz > 0.0 {
                self.cached_sc_hpf_hz.clamp(20.0, 250.0)
            } else {
                20.0
            };
            let eq_lc = if self.eq_low_cut_target_wet <= 0.0 {
                20.0
            } else if self.cached_eq_low_cut_hz.is_finite() && self.cached_eq_low_cut_hz > 0.0 {
                self.cached_eq_low_cut_hz.clamp(20.0, 160.0)
            } else {
                20.0
            };
            let eq_mc = if !self.cached_eq_mid_cut_db.is_finite()
                || self.cached_eq_mid_cut_db < -100.0
            {
                0.0
            } else {
                self.cached_eq_mid_cut_db.clamp(-12.0, 0.0)
            };
            let eq_hs = if !self.cached_eq_high_shelf_db.is_finite()
                || self.cached_eq_high_shelf_db < -100.0
            {
                0.0
            } else {
                self.cached_eq_high_shelf_db.clamp(-6.0, 12.0)
            };
            self.apply_sample_rate_change(sr);
            self.update_ballistics(sr, att, rel, rel_mode);
            self.update_sidechain_hpf(sr, hpf);
            self.update_eq(sr, eq_lc, eq_mc, eq_hs);
        }
    }

    #[inline(always)]
    pub fn update_ballistics(
        &mut self,
        sample_rate: f32,
        attack_ms: f32,
        release_ms: f32,
        release_mode: ReleaseMode,
    ) {
        let sr = self.sanitize_sample_rate(sample_rate);
        let att_ms = if attack_ms.is_finite() {
            attack_ms.clamp(0.1, 100.0)
        } else {
            3.0
        };
        let rel_ms = if release_ms.is_finite() {
            release_ms.clamp(10.0, 500.0)
        } else {
            80.0
        };
        if (sr - self.sample_rate).abs() > 1e-3 {
            self.apply_sample_rate_change(sr);
        }

        let att_changed = (att_ms - self.cached_attack_ms).abs() > 1e-5;
        let rel_changed = (rel_ms - self.cached_release_ms).abs() > 1e-5;
        let mode_changed =
            !self.auto_coeffs_initialized || release_mode != self.cached_release_mode;

        if att_changed {
            self.cached_attack_ms = att_ms;
            self.attack_coeff = Self::exp_coeff_from_ms(att_ms, sr, 0.0001);
        }

        if rel_changed {
            self.cached_release_ms = rel_ms;
            self.release_coeff = Self::exp_coeff_from_ms(rel_ms, sr, 0.001);
        }

        if mode_changed {
            self.cached_release_mode = release_mode;
            if !self.auto_coeffs_initialized {
                self.auto_slow_charge_coeff =
                    Self::exp_coeff_from_ms(AUTO_SLOW_CHARGE_MS, sr, 0.001);
            }
            let (fast_ms, slow_ms) = release_mode.auto_time_constants_ms().unwrap_or((80.0, 800.0));
            self.auto_fast_release_coeff = Self::exp_coeff_from_ms(fast_ms, sr, 0.001);
            self.auto_slow_release_coeff = Self::exp_coeff_from_ms(slow_ms, sr, 0.001);
            self.auto_coeffs_initialized = true;
        }
    }

    #[inline(always)]
    pub fn update_sidechain_hpf(&mut self, sample_rate: f32, sc_hpf_hz: f32) {
        let sr = self.sanitize_sample_rate(sample_rate);
        let clamped_hz = if sc_hpf_hz.is_finite() {
            sc_hpf_hz.clamp(20.0, 250.0)
        } else {
            20.0
        };
        if (sr - self.sample_rate).abs() > 1e-3 {
            self.apply_sample_rate_change(sr);
        }

        if (clamped_hz - self.cached_sc_hpf_hz).abs() > 1e-4 {
            self.cached_sc_hpf_hz = clamped_hz;
            let rc = 1.0 / (2.0 * std::f32::consts::PI * clamped_hz);
            let dt = 1.0 / sr;
            self.sc_hpf_coeff = rc / (rc + dt);
        }
    }

    #[inline(always)]
    fn normalize_biquad_coeffs(
        b0: f64,
        b1: f64,
        b2: f64,
        a0: f64,
        a1: f64,
        a2: f64,
    ) -> BiquadCoeffs {
        if !a0.is_finite() || a0.abs() < 1.0e-12 {
            return BiquadCoeffs::default();
        }
        let inv_a0 = 1.0 / a0;
        BiquadCoeffs {
            b0: b0 * inv_a0,
            b1: b1 * inv_a0,
            b2: b2 * inv_a0,
            a1: a1 * inv_a0,
            a2: a2 * inv_a0,
            neutral: false,
        }
    }

    /// 2nd-order Butterworth high-pass filter (12 dB/oct, Q = 1/sqrt(2)), bypassed <= 20.5 Hz.
    #[inline(always)]
    fn calc_low_cut_coeffs(sample_rate: f32, low_cut_hz: f32) -> BiquadCoeffs {
        if low_cut_hz <= 20.5 {
            return BiquadCoeffs::default();
        }
        let sr = sample_rate as f64;
        let fc = (low_cut_hz as f64).min(0.45 * sr);
        let w0 = 2.0 * std::f64::consts::PI * fc / sr;
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        let q = std::f64::consts::FRAC_1_SQRT_2;
        let alpha = sin_w0 / (2.0 * q);
        let one_plus_cos = 1.0 + cos_w0;
        Self::normalize_biquad_coeffs(
            0.5 * one_plus_cos,
            -one_plus_cos,
            0.5 * one_plus_cos,
            1.0 + alpha,
            -2.0 * cos_w0,
            1.0 - alpha,
        )
    }

    /// Peaking EQ cut centered at 500 Hz (Q = 1.0); continuous unity ring-out when |gain| < 1e-3 dB.
    #[inline(always)]
    fn calc_mid_cut_coeffs(sample_rate: f32, mid_cut_db: f32) -> BiquadCoeffs {
        let sr = sample_rate as f64;
        let fc = 500.0_f64.min(0.45 * sr);
        let q = 1.0_f64;
        let w0 = 2.0 * std::f64::consts::PI * fc / sr;
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        let alpha = sin_w0 / (2.0 * q);
        if mid_cut_db.abs() < 1.0e-3 {
            let a0 = 1.0 + alpha;
            if !a0.is_finite() || a0.abs() < 1.0e-12 {
                return BiquadCoeffs::default();
            }
            let inv_a0 = 1.0 / a0;
            let a1 = (-2.0 * cos_w0) * inv_a0;
            let a2 = (1.0 - alpha) * inv_a0;
            return BiquadCoeffs {
                b0: 1.0,
                b1: a1,
                b2: a2,
                a1,
                a2,
                neutral: true,
            };
        }
        let a = 10.0_f64.powf((mid_cut_db as f64) * 0.025);
        Self::normalize_biquad_coeffs(
            1.0 + alpha * a,
            -2.0 * cos_w0,
            1.0 - alpha * a,
            1.0 + alpha / a,
            -2.0 * cos_w0,
            1.0 - alpha / a,
        )
    }

    /// 2nd-order High-Shelf filter centered at 10 kHz (S = 1.0); continuous unity ring-out when |gain| < 1e-3 dB.
    #[inline(always)]
    fn calc_high_shelf_coeffs(sample_rate: f32, high_shelf_db: f32) -> BiquadCoeffs {
        let sr = sample_rate as f64;
        let fc = 10000.0_f64.min(0.45 * sr);
        let s = 1.0_f64;
        let w0 = 2.0 * std::f64::consts::PI * fc / sr;
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        if high_shelf_db.abs() < 1.0e-3 {
            // Exact RBJ High-Shelf denominator at A = 1.0 (S = 1.0 => slope_term = 2.0).
            let alpha = 0.5 * sin_w0 * std::f64::consts::SQRT_2;
            let two_alpha = 2.0 * alpha;
            let a0 = 2.0 + two_alpha;
            if !a0.is_finite() || a0.abs() < 1.0e-12 {
                return BiquadCoeffs::default();
            }
            let inv_a0 = 1.0 / a0;
            let a1 = (-4.0 * cos_w0) * inv_a0;
            let a2 = (2.0 - two_alpha) * inv_a0;
            return BiquadCoeffs {
                b0: 1.0,
                b1: a1,
                b2: a2,
                a1,
                a2,
                neutral: true,
            };
        }
        let a = 10.0_f64.powf((high_shelf_db as f64) * 0.025);
        let slope_term = ((a + 1.0 / a) * (1.0 / s - 1.0) + 2.0).max(0.0);
        let alpha = 0.5 * sin_w0 * slope_term.sqrt();
        let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;
        let a_plus_1 = a + 1.0;
        let a_minus_1 = a - 1.0;
        Self::normalize_biquad_coeffs(
            a * (a_plus_1 + a_minus_1 * cos_w0 + two_sqrt_a_alpha),
            -2.0 * a * (a_minus_1 + a_plus_1 * cos_w0),
            a * (a_plus_1 + a_minus_1 * cos_w0 - two_sqrt_a_alpha),
            a_plus_1 - a_minus_1 * cos_w0 + two_sqrt_a_alpha,
            2.0 * (a_minus_1 - a_plus_1 * cos_w0),
            a_plus_1 - a_minus_1 * cos_w0 - two_sqrt_a_alpha,
        )
    }

    /// Updates the 3-band Drum Bus EQ coefficients only when sample rate or a parameter changes.
    #[inline(always)]
    pub fn update_eq(
        &mut self,
        sample_rate: f32,
        low_cut_hz: f32,
        mid_cut_db: f32,
        high_shelf_db: f32,
    ) {
        let sr = self.sanitize_sample_rate(sample_rate);
        if (sr - self.sample_rate).abs() > 1e-3 {
            self.apply_sample_rate_change(sr);
        }

        let lc_hz = if low_cut_hz.is_finite() {
            low_cut_hz.clamp(20.0, 160.0)
        } else {
            20.0
        };
        let mc_db = if mid_cut_db.is_finite() {
            mid_cut_db.clamp(-12.0, 0.0)
        } else {
            0.0
        };
        let hs_db = if high_shelf_db.is_finite() {
            high_shelf_db.clamp(-6.0, 12.0)
        } else {
            0.0
        };

        let low_cut_active = lc_hz > 20.5;
        self.eq_low_cut_target_wet = if low_cut_active { 1.0 } else { 0.0 };
        if low_cut_active {
            self.last_active_low_cut_hz = lc_hz;
            if (lc_hz - self.cached_eq_low_cut_hz).abs() > 1.0e-4 {
                self.cached_eq_low_cut_hz = lc_hz;
                self.eq_low_cut.coeffs = Self::calc_low_cut_coeffs(sr, lc_hz);
            }
        } else if !self.eq_low_cut_primed || self.eq_low_cut_wet <= 0.0 {
            if (lc_hz - self.cached_eq_low_cut_hz).abs() > 1.0e-4 {
                self.cached_eq_low_cut_hz = lc_hz;
                self.eq_low_cut.coeffs = BiquadCoeffs::default();
            }
        } else if self.cached_eq_low_cut_hz < 0.0 {
            // Sample rate changed while Low Cut was fading out: retune the held cutoff.
            let held_hz = self.last_active_low_cut_hz.clamp(20.51, 160.0);
            self.cached_eq_low_cut_hz = held_hz;
            self.eq_low_cut.coeffs = Self::calc_low_cut_coeffs(sr, held_hz);
        }

        if (mc_db - self.cached_eq_mid_cut_db).abs() > 1.0e-4 {
            self.cached_eq_mid_cut_db = mc_db;
            self.eq_mid_cut.coeffs = Self::calc_mid_cut_coeffs(sr, mc_db);
        }

        if (hs_db - self.cached_eq_high_shelf_db).abs() > 1.0e-4 {
            self.cached_eq_high_shelf_db = hs_db;
            self.eq_high_shelf.coeffs = Self::calc_high_shelf_coeffs(sr, hs_db);
        }
    }

    /// Processes the Low Cut biquad with a linear dry/wet crossfade when crossing the 20.5 Hz
    /// bypass threshold so returning to neutral never produces an audible click.
    #[inline(always)]
    fn process_low_cut(&mut self, in_l: f32, in_r: f32) -> (f32, f32) {
        if !self.eq_low_cut_wet.is_finite() {
            self.eq_low_cut_wet = self.eq_low_cut_target_wet;
        }
        if !self.eq_low_cut_primed {
            self.eq_low_cut_wet = self.eq_low_cut_target_wet;
            self.eq_low_cut_primed = true;
        } else if self.eq_low_cut_wet < self.eq_low_cut_target_wet {
            self.eq_low_cut_wet = (self.eq_low_cut_wet + self.eq_low_cut_ramp_step).min(1.0);
        } else if self.eq_low_cut_wet > self.eq_low_cut_target_wet {
            self.eq_low_cut_wet = (self.eq_low_cut_wet - self.eq_low_cut_ramp_step).max(0.0);
        }

        if self.eq_low_cut_target_wet <= 0.0 && self.eq_low_cut_wet <= 0.0 {
            if !self.eq_low_cut.is_state_zero() || !self.eq_low_cut.coeffs.neutral {
                self.eq_low_cut.reset();
                self.eq_low_cut.coeffs = BiquadCoeffs::default();
                self.cached_eq_low_cut_hz = 20.0;
            }
            return (in_l, in_r);
        }

        let (hp_l, hp_r) = self.eq_low_cut.process_sample(in_l, in_r);
        if self.eq_low_cut_wet >= 1.0 {
            (hp_l, hp_r)
        } else {
            let wet = self.eq_low_cut_wet;
            let dry = 1.0 - wet;
            (in_l * dry + hp_l * wet, in_r * dry + hp_r * wet)
        }
    }

    /// Soft knee saturator (unity gain below 50% of ceiling, C1 continuous tanh saturation
    /// above 50% of ceiling, followed by strict hard ceiling clamp).
    #[inline(always)]
    fn soft_clip_channel(sample: f32, ceiling_lin: f32) -> (f32, bool) {
        let ceil = ceiling_lin.max(1.0e-4);
        let is_over = sample.abs() > ceil;
        let x = sample / ceil;
        let abs_x = x.abs();

        let shaped_norm = if abs_x <= 0.5 {
            x
        } else {
            // C1 continuous transition at |x| = 0.5:
            // f(0.5) = 0.5, f'(0.5) = 0.5 * 2.0 * sech^2(0) = 1.0
            let excess = (abs_x - 0.5) * 2.0;
            let sat = 0.5 + 0.5 * excess.tanh();
            x.signum() * sat
        };

        let clamped = shaped_norm.clamp(-1.0, 1.0) * ceil;
        (clamped, is_over)
    }

    /// Computes auto-makeup gain in dB with an activation ramp (AUTO_MAKEUP_RAMP_MS,
    /// C1-smooth at endpoints, C0-continuous on mid-ramp reversal) so toggling Auto Makeup
    /// ON/OFF never produces an audible gain step.
    #[inline(always)]
    fn process_auto_makeup_db(&mut self, cfg: &DspConfig) -> f32 {
        let target = if cfg.auto_makeup && cfg.ratio.is_finite() && cfg.ratio > 1.01 {
            1.0_f32
        } else {
            0.0_f32
        };
        if !self.auto_makeup_phase.is_finite() || !self.auto_makeup_primed {
            self.auto_makeup_phase = target;
            self.auto_makeup_primed = true;
        } else if self.auto_makeup_phase < target {
            self.auto_makeup_phase = (self.auto_makeup_phase + self.auto_makeup_ramp_step).min(1.0);
        } else if self.auto_makeup_phase > target {
            self.auto_makeup_phase = (self.auto_makeup_phase - self.auto_makeup_ramp_step).max(0.0);
        }

        if self.auto_makeup_phase <= 0.0 {
            return 0.0;
        }
        if !cfg.threshold_db.is_finite() || !cfg.ratio.is_finite() || cfg.ratio <= 1.0 {
            return 0.0;
        }
        let full_auto_db = (-cfg.threshold_db) * (1.0 - 1.0 / cfg.ratio) * 0.35;
        if self.auto_makeup_phase >= 1.0 {
            full_auto_db
        } else {
            full_auto_db * smoothstep01(self.auto_makeup_phase)
        }
    }

    #[inline(always)]
    fn apply_clipper_mode(mode: ClipperMode, eq_l: f32, eq_r: f32, ceiling_lin: f32) -> (f32, f32) {
        match mode {
            ClipperMode::SoftClip => {
                let (cl_l, _) = Self::soft_clip_channel(eq_l, ceiling_lin);
                let (cl_r, _) = Self::soft_clip_channel(eq_r, ceiling_lin);
                (cl_l, cl_r)
            }
            ClipperMode::HardClip => (
                eq_l.clamp(-ceiling_lin, ceiling_lin),
                eq_r.clamp(-ceiling_lin, ceiling_lin),
            ),
            ClipperMode::Bypass => (eq_l, eq_r),
        }
    }

    /// Advances the 3-mode simplex crossfade once per host sample and returns either a settled
    /// single mode or normalized blend weights `(w0, w1, w2)` summing to 1.0.
    #[inline(always)]
    fn resolve_clipper_weights(&mut self, mode: ClipperMode) -> ClipperEvalMode {
        let target_idx = mode.index();

        let phases_valid = self.clipper_phases[0].is_finite()
            && self.clipper_phases[1].is_finite()
            && self.clipper_phases[2].is_finite();
        if !self.clipper_primed || !phases_valid {
            self.clipper_phases = [0.0, 0.0, 0.0];
            self.clipper_phases[target_idx] = 1.0;
            self.clipper_primed = true;
        }

        if self.clipper_phases[target_idx] >= 1.0 {
            return ClipperEvalMode::Settled(mode);
        }

        let step = self.clipper_xfade_step;
        let mut other_sum = 0.0_f32;
        for (idx, phase) in self.clipper_phases.iter_mut().enumerate() {
            if idx != target_idx {
                let next = (*phase - step).max(0.0);
                *phase = next;
                other_sum += next;
            }
        }
        self.clipper_phases[target_idx] = (1.0 - other_sum).clamp(0.0, 1.0);

        if self.clipper_phases[target_idx] >= 1.0 {
            self.clipper_phases = [0.0, 0.0, 0.0];
            self.clipper_phases[target_idx] = 1.0;
            return ClipperEvalMode::Settled(mode);
        }

        let w0 = smoothstep01(self.clipper_phases[0]);
        let w1 = smoothstep01(self.clipper_phases[1]);
        let w2 = smoothstep01(self.clipper_phases[2]);
        let sum_w = w0 + w1 + w2;
        if sum_w > 0.0 && sum_w.is_finite() {
            let inv_sum = 1.0 / sum_w;
            ClipperEvalMode::Blend {
                w0: w0 * inv_sum,
                w1: w1 * inv_sum,
                w2: w2 * inv_sum,
            }
        } else {
            ClipperEvalMode::Settled(mode)
        }
    }

    /// Evaluates the clipper transfer curves for a single stereo sample pair.
    #[inline(always)]
    fn eval_clipper_weighted(
        in_l: f32,
        in_r: f32,
        ceiling_lin: f32,
        eval_mode: ClipperEvalMode,
    ) -> (f32, f32, bool) {
        let over = in_l.abs() > ceiling_lin || in_r.abs() > ceiling_lin;

        match eval_mode {
            ClipperEvalMode::Settled(mode) => {
                let (out_l, out_r) = Self::apply_clipper_mode(mode, in_l, in_r, ceiling_lin);
                (out_l, out_r, mode != ClipperMode::Bypass && over)
            }
            ClipperEvalMode::Blend { w0, w1, w2 } => {
                let mut out_l = 0.0_f32;
                let mut out_r = 0.0_f32;
                if w0 > 0.0 {
                    let (sl, sr) =
                        Self::apply_clipper_mode(ClipperMode::SoftClip, in_l, in_r, ceiling_lin);
                    out_l += sl * w0;
                    out_r += sr * w0;
                }
                if w1 > 0.0 {
                    let (hl, hr) =
                        Self::apply_clipper_mode(ClipperMode::HardClip, in_l, in_r, ceiling_lin);
                    out_l += hl * w1;
                    out_r += hr * w1;
                }
                if w2 > 0.0 {
                    out_l += in_l * w2;
                    out_r += in_r * w2;
                }
                if w2 <= 0.0 {
                    // Prevent 1-ULP f32 rounding overshoot above ceiling_lin when blending SoftClip and HardClip.
                    out_l = out_l.clamp(-ceiling_lin, ceiling_lin);
                    out_r = out_r.clamp(-ceiling_lin, ceiling_lin);
                }

                // Report clipping whenever any active clipping curve (SoftClip or HardClip) has non-zero weight
                // and the input exceeds ceiling_lin, matching actual clipping activity during crossfades.
                let active_clipped = (w0 > 0.0 || w1 > 0.0) && over;
                (out_l, out_r, active_clipped)
            }
        }
    }

    /// Processes the output clipper with a 3-mode simplex crossfade (CLIPPER_XFADE_MS,
    /// C1-smooth at endpoints and C0-continuous on mid-ramp reversals or 3-mode switches)
    /// and selectable linear-phase oversampling (`1x` / `2x` / `4x`).
    #[inline(always)]
    fn process_clipper(
        &mut self,
        eq_l: f32,
        eq_r: f32,
        mode: ClipperMode,
        ceiling_lin: f32,
    ) -> (f32, f32, bool) {
        let eval_mode = self.resolve_clipper_weights(mode);
        let clean_eq_l = flush_denormal(eq_l);
        let clean_eq_r = flush_denormal(eq_r);

        if self.os_needs_prewarm {
            self.os_needs_prewarm = false;
            match self.active_oversampling {
                Oversampling::Off => {}
                Oversampling::X2 => {
                    let count = self.pre_clip_filled.min(OS_PREWARM_2X);
                    for age in (1..=count).rev() {
                        let (hl, hr) = self.pre_clip_history.read_back(age);
                        let _ = self.clipper_os.process_2x(hl, hr, |l, r| {
                            Self::eval_clipper_weighted(l, r, ceiling_lin, eval_mode)
                        });
                    }
                }
                Oversampling::X4 => {
                    let count = self.pre_clip_filled.min(OS_PREWARM_4X);
                    for age in (1..=count).rev() {
                        let (hl, hr) = self.pre_clip_history.read_back(age);
                        let _ = self.clipper_os.process_4x(hl, hr, |l, r| {
                            Self::eval_clipper_weighted(l, r, ceiling_lin, eval_mode)
                        });
                    }
                }
            }
        }

        self.pre_clip_history.push(clean_eq_l, clean_eq_r);
        if self.pre_clip_filled < OS_PREWARM_4X {
            self.pre_clip_filled += 1;
        }

        match self.active_oversampling {
            Oversampling::Off => Self::eval_clipper_weighted(eq_l, eq_r, ceiling_lin, eval_mode),
            Oversampling::X2 => self.clipper_os.process_2x(eq_l, eq_r, |l, r| {
                Self::eval_clipper_weighted(l, r, ceiling_lin, eval_mode)
            }),
            Oversampling::X4 => self.clipper_os.process_4x(eq_l, eq_r, |l, r| {
                Self::eval_clipper_weighted(l, r, ceiling_lin, eval_mode)
            }),
        }
    }

    /// Processes a single stereo sample frame without allocations or locks.
    #[inline(always)]
    pub fn process_sample(&mut self, raw_l: f32, raw_r: f32, cfg: &DspConfig) -> SampleOutput {
        // 0. Sanitize inputs so NaN / Inf can never enter the detector or dry path
        let dry_l = sanitize_sample(raw_l);
        let dry_r = sanitize_sample(raw_r);

        // Guard non-finite soft-bypass state before evaluating oversampling priming logic
        if !self.bypass_wet.is_finite() {
            self.bypass_wet = if cfg.bypass { 0.0 } else { 1.0 };
            if cfg.bypass {
                self.bypass_settled = false;
            } else {
                self.bypass_unbypass_prime_remaining = 0;
            }
        }

        // Apply clipper oversampling factor changes cleanly before dry-delay alignment
        self.set_oversampling(cfg.oversampling);
        let delay_samples = self.active_oversampling.latency_samples() as usize;
        let (delayed_dry_l, delayed_dry_r) = self.dry_delay.process(dry_l, dry_r, delay_samples);

        // Advance linear soft-bypass ramp (10 ms) with L-sample FIR priming on unbypass
        let mut priming_unbypass = false;
        let target_wet = if cfg.bypass { 0.0 } else { 1.0 };
        if self.bypass_wet < target_wet {
            if self.bypass_unbypass_prime_remaining > 0 {
                self.bypass_unbypass_prime_remaining -= 1;
                priming_unbypass = true;
            } else {
                self.bypass_wet = (self.bypass_wet + self.bypass_step).min(1.0);
            }
        } else if self.bypass_wet > target_wet {
            self.bypass_wet = (self.bypass_wet - self.bypass_step).max(0.0);
            self.bypass_unbypass_prime_remaining = 0;
        } else if !cfg.bypass {
            self.bypass_unbypass_prime_remaining = 0;
        }

        // Update detector and envelope coefficients only if parameters changed
        self.update_ballistics(
            self.sample_rate,
            cfg.attack_ms,
            cfg.release_ms,
            cfg.release_mode,
        );
        self.update_sidechain_hpf(self.sample_rate, cfg.sc_hpf_hz);

        // 1. Input Trim (Drive)
        let input_gain = self.resolve_input_gain(cfg.input_db);
        let driven_l = dry_l * input_gain;
        let driven_r = dry_r * input_gain;

        // 1b. Internal Sidechain High-Pass Filter (20 Hz to 250 Hz, 1st-order 6 dB/oct)
        let (det_l, det_r) = if cfg.sc_hpf_hz <= 20.5 {
            self.sc_prev_in_l = 0.0;
            self.sc_prev_in_r = 0.0;
            self.sc_prev_out_l = 0.0;
            self.sc_prev_out_r = 0.0;
            (driven_l, driven_r)
        } else {
            let raw_det_l = self.sc_hpf_coeff * (self.sc_prev_out_l + driven_l - self.sc_prev_in_l);
            let raw_det_r = self.sc_hpf_coeff * (self.sc_prev_out_r + driven_r - self.sc_prev_in_r);

            let clean_det_l = flush_denormal(raw_det_l);
            let clean_det_r = flush_denormal(raw_det_r);

            self.sc_prev_in_l = flush_denormal(driven_l);
            self.sc_prev_in_r = flush_denormal(driven_r);
            self.sc_prev_out_l = clean_det_l;
            self.sc_prev_out_r = clean_det_r;

            (clean_det_l, clean_det_r)
        };

        // 2. Stereo-Linked Peak Detector
        let peak_in = det_l.abs().max(det_r.abs()).max(MIN_DETECTOR_PEAK);
        let in_db = 20.0 * peak_in.log10();

        // 3. Feed-Forward Gain Reduction Calculation in dB
        let target_gr_db = if in_db > cfg.threshold_db && cfg.ratio > 1.01 {
            (in_db - cfg.threshold_db) * (1.0 - 1.0 / cfg.ratio)
        } else {
            0.0
        };

        // 4. Omore Punch Ballistics (Manual or Dual-Stage Auto-Release)
        let slow_coeff = if target_gr_db > self.auto_slow_gr_db {
            self.auto_slow_charge_coeff
        } else {
            self.auto_slow_release_coeff
        };
        self.auto_slow_gr_db =
            slow_coeff * self.auto_slow_gr_db + (1.0 - slow_coeff) * target_gr_db;
        self.auto_slow_gr_db = flush_non_negative_denormal(self.auto_slow_gr_db);

        if target_gr_db > self.env_gr_db {
            self.env_gr_db =
                self.attack_coeff * self.env_gr_db + (1.0 - self.attack_coeff) * target_gr_db;
        } else if cfg.release_mode == ReleaseMode::Manual {
            self.env_gr_db =
                self.release_coeff * self.env_gr_db + (1.0 - self.release_coeff) * target_gr_db;
        } else {
            let fast_next = self.auto_fast_release_coeff * self.env_gr_db
                + (1.0 - self.auto_fast_release_coeff) * target_gr_db;
            self.env_gr_db = fast_next.max(self.auto_slow_gr_db);
        }

        self.env_gr_db = flush_non_negative_denormal(self.env_gr_db);
        self.auto_slow_gr_db = self.auto_slow_gr_db.min(self.env_gr_db);

        // Settled bypass: detector/envelopes keep tracking live input so unbypass with slow attack
        // never bursts, while output stays bit-transparent delayed passthrough, GR/clip report
        // 0/false, Gain Match remains frozen, and bypassed audio stages are reset once on entry.
        if cfg.bypass && self.bypass_wet <= 0.0 {
            if !self.bypass_settled {
                self.reset_bypassed_audio_stage_state();
                self.bypass_settled = true;
                self.bypass_unbypass_prime_remaining = delay_samples;
            }
            return SampleOutput {
                out_l: delayed_dry_l,
                out_r: delayed_dry_r,
                gr_db: 0.0,
                clipped: false,
                gain_match_db: self.gm_gain_db,
            };
        }
        self.bypass_settled = false;

        // Update EQ coefficients only when active or ramping out of bypass
        self.update_eq(
            self.sample_rate,
            cfg.eq_low_cut_hz,
            cfg.eq_mid_cut_db,
            cfg.eq_high_shelf_db,
        );

        // 5. Gain Compensation (Omore Auto-Makeup + Manual Makeup)
        let auto_makeup_db = self.process_auto_makeup_db(cfg);
        let total_makeup_db = auto_makeup_db + cfg.makeup_db;
        let comp_gain = 10.0_f32.powf((-self.env_gr_db + total_makeup_db) * 0.05);

        let comp_l = driven_l * comp_gain;
        let comp_r = driven_r * comp_gain;

        // 5b. Drum Bus EQ (Low Cut -> 500Hz Cut -> High Shelf, immediately pre-clipper)
        let (eq_l, eq_r) = self.process_low_cut(comp_l, comp_r);
        let (eq_l, eq_r) = self.eq_mid_cut.process_sample(eq_l, eq_r);
        let (eq_l, eq_r) = self.eq_high_shelf.process_sample(eq_l, eq_r);

        // 6. Final Clipper Stage (Soft Knee / Hard Ceiling + C1 Mode Crossfade + Linear-Phase OS)
        let ceiling_lin = self.resolve_ceiling_lin(cfg.ceiling_db);
        let (wet_l, wet_r, clipped) =
            self.process_clipper(eq_l, eq_r, cfg.clipper_mode, ceiling_lin);

        // 7. Parallel Mix (Dry / Wet %) aligned with oversampler integer latency
        // Bit-exact delayed dry path at 0.0% mix
        let wet = (cfg.mix_pct * 0.01).clamp(0.0, 1.0);
        let (mixed_l, mixed_r) = if wet <= 0.0 {
            (delayed_dry_l, delayed_dry_r)
        } else if wet >= 1.0 {
            (wet_l, wet_r)
        } else {
            let dry_weight = 1.0 - wet;
            (
                delayed_dry_l * dry_weight + wet_l * wet,
                delayed_dry_r * dry_weight + wet_r * wet,
            )
        };

        // 8. Post-Processing Gain Match (Feed-Forward Stereo-Linked RMS, time-aligned with delayed dry)
        // While ramping into bypass or priming FIR on unbypass, freeze RMS accumulators and trim
        if !cfg.bypass && !priming_unbypass {
            let in_sq = 0.5 * (delayed_dry_l * delayed_dry_l + delayed_dry_r * delayed_dry_r);
            let post_sq = 0.5 * (mixed_l * mixed_l + mixed_r * mixed_r);

            // Fast presence detector freezes (Hold) RMS & trim below -60 dBFS
            let next_presence = self.gm_presence_coeff * self.gm_presence_ms
                + (1.0 - self.gm_presence_coeff) * in_sq;
            self.gm_presence_ms = flush_non_negative_denormal(next_presence);

            if self.gm_presence_ms >= GAIN_MATCH_NOISE_FLOOR_POWER {
                let next_in_ms =
                    self.gm_rms_coeff * self.gm_in_ms + (1.0 - self.gm_rms_coeff) * in_sq;
                let next_post_ms =
                    self.gm_rms_coeff * self.gm_post_ms + (1.0 - self.gm_rms_coeff) * post_sq;

                self.gm_in_ms = flush_non_negative_denormal(next_in_ms);
                self.gm_post_ms = flush_non_negative_denormal(next_post_ms);

                if cfg.gain_match {
                    let ratio_power =
                        self.gm_in_ms.max(1.0e-12) / self.gm_post_ms.max(1.0e-12);
                    let target_db = (10.0 * ratio_power.log10())
                        .clamp(GAIN_MATCH_MIN_DB, GAIN_MATCH_MAX_DB);
                    self.gm_gain_db = self.gm_slew_coeff * self.gm_gain_db
                        + (1.0 - self.gm_slew_coeff) * target_db;
                }
            }

            if !cfg.gain_match {
                self.gm_gain_db *= self.gm_off_slew_coeff;
                if !self.gm_gain_db.is_finite() || self.gm_gain_db.abs() < 1.0e-5 {
                    self.gm_gain_db = 0.0;
                }
            } else {
                self.gm_gain_db = flush_denormal(self.gm_gain_db)
                    .clamp(GAIN_MATCH_MIN_DB, GAIN_MATCH_MAX_DB);
            }
        }

        let (matched_l, matched_r, gain_match_clipped) =
            if self.gm_gain_db.is_finite() && self.gm_gain_db != 0.0 {
                let gm_lin = db_to_lin(self.gm_gain_db);
                let ml = mixed_l * gm_lin;
                let mr = mixed_r * gm_lin;
                let over = !cfg.bypass
                    && !priming_unbypass
                    && cfg.gain_match
                    && (ml.abs() > 1.0 || mr.abs() > 1.0);
                (ml, mr, over)
            } else {
                (mixed_l, mixed_r, false)
            };

        // 9. Soft-Bypass Crossfade + Final Safety Sanitization & Clamp [-4.0, 4.0]
        let (final_l, final_r) = if self.bypass_wet >= 1.0 {
            (matched_l, matched_r)
        } else if self.bypass_wet <= 0.0 {
            (delayed_dry_l, delayed_dry_r)
        } else {
            let dry_weight = 1.0 - self.bypass_wet;
            (
                delayed_dry_l * dry_weight + matched_l * self.bypass_wet,
                delayed_dry_r * dry_weight + matched_r * self.bypass_wet,
            )
        };
        let out_l = sanitize_sample(final_l);
        let out_r = sanitize_sample(final_r);

        SampleOutput {
            out_l,
            out_r,
            gr_db: if cfg.bypass { 0.0 } else { self.env_gr_db },
            clipped: if cfg.bypass || priming_unbypass {
                false
            } else {
                clipped || gain_match_clipped
            },
            gain_match_db: self.gm_gain_db,
        }
    }
}

// ----------------------------------------------------------------------------
// Shared Atomic Telemetry for GUI and Host Metering
// ----------------------------------------------------------------------------

#[derive(Default)]
pub struct MeterTelemetry {
    pub in_peak_l: AtomicU32,
    pub in_peak_r: AtomicU32,
    pub out_peak_l: AtomicU32,
    pub out_peak_r: AtomicU32,
    /// Instantaneous gain reduction in positive dB (e.g. 4.8 means -4.8 dB GR)
    pub current_gr_db: AtomicU32,
    /// Maximum peak gain reduction held in positive dB
    pub max_gr_db: AtomicU32,
    /// Current applied Gain Match compensation trim in dB
    pub gain_match_db: AtomicU32,
    /// Clipper activity indicator latch
    pub clip_latched: AtomicBool,
}

impl MeterTelemetry {
    pub fn reset_peaks(&self) {
        store_f32_relaxed(&self.max_gr_db, 0.0);
        self.clip_latched.store(false, Ordering::Relaxed);
    }

    /// Returns the instantaneous gain adjustment in dB for DAW host metering
    /// (`0.0` when idle or non-finite, negative down to `-MAX_GR_METER_DB` when compressing).
    #[inline(always)]
    pub fn host_gain_reduction_db(&self) -> f64 {
        let raw = load_f32_relaxed(&self.current_gr_db);
        if !raw.is_finite() || raw <= 0.0 {
            0.0
        } else {
            -(raw.min(MAX_GR_METER_DB) as f64)
        }
    }

    /// Clears the instantaneous gain reduction telemetry back to `0.0`.
    #[inline(always)]
    pub fn clear_gain_reduction(&self) {
        store_f32_relaxed(&self.current_gr_db, 0.0);
    }

    /// Clears live instantaneous meters (GR and stereo In/Out peaks) back to `0.0`
    /// when audio stops without resetting Gain Match DSP state.
    #[inline(always)]
    pub fn clear_live_meters(&self) {
        self.clear_gain_reduction();
        store_f32_relaxed(&self.in_peak_l, 0.0);
        store_f32_relaxed(&self.in_peak_r, 0.0);
        store_f32_relaxed(&self.out_peak_l, 0.0);
        store_f32_relaxed(&self.out_peak_r, 0.0);
    }

    /// Clears live meters, gain reduction, and Gain Match trim readout back to `0.0`
    /// on lifecycle resets, deactivation, or state loads.
    #[inline(always)]
    pub fn clear_lifecycle_telemetry(&self) {
        self.clear_live_meters();
        store_f32_relaxed(&self.gain_match_db, 0.0);
    }
}

// ----------------------------------------------------------------------------
// Plugin Parameters Definition
// ----------------------------------------------------------------------------

#[derive(Params)]
pub struct OmorePunchParams {
    #[id = "input_db"]
    pub input_db: FloatParam,

    #[id = "threshold_db"]
    pub threshold_db: FloatParam,

    #[id = "ratio"]
    pub ratio: FloatParam,

    #[id = "attack_ms"]
    pub attack_ms: FloatParam,

    #[id = "release_ms"]
    pub release_ms: FloatParam,

    #[id = "release_mode"]
    pub release_mode: EnumParam<ReleaseMode>,

    #[id = "sc_hpf_hz"]
    pub sc_hpf_hz: FloatParam,

    #[id = "auto_makeup"]
    pub auto_makeup: BoolParam,

    #[id = "makeup_db"]
    pub makeup_db: FloatParam,

    #[id = "eq_low_cut_hz"]
    pub eq_low_cut_hz: FloatParam,

    #[id = "eq_mid_cut_db"]
    pub eq_mid_cut_db: FloatParam,

    #[id = "eq_high_shelf_db"]
    pub eq_high_shelf_db: FloatParam,

    #[id = "clipper_mode"]
    pub clipper_mode: EnumParam<ClipperMode>,

    #[id = "oversampling"]
    pub oversampling: EnumParam<Oversampling>,

    #[id = "ceiling_db"]
    pub ceiling_db: FloatParam,

    #[id = "mix_pct"]
    pub mix_pct: FloatParam,

    #[id = "gain_match"]
    pub gain_match: BoolParam,

    #[id = "bypass"]
    pub bypass: BoolParam,
}

/// Builds the `Release` parameter with a configurable default so tests can exercise wide readouts.
fn make_release_ms_param(default_ms: f32) -> FloatParam {
    FloatParam::new(
        "Release",
        default_ms,
        FloatRange::Skewed {
            min: 10.0,
            max: 500.0,
            factor: FloatRange::skew_factor(-1.2),
        },
    )
    .with_smoother(SmoothingStyle::Linear(5.0))
    .with_unit(" ms")
    .with_value_to_string(formatters::v2s_f32_rounded(1))
}

impl Default for OmorePunchParams {
    fn default() -> Self {
        Self {
            input_db: FloatParam::new(
                "Input Trim",
                0.0,
                FloatRange::Linear {
                    min: -12.0,
                    max: 12.0,
                },
            )
            .with_smoother(SmoothingStyle::Linear(5.0))
            .with_unit(" dB")
            .with_value_to_string(formatters::v2s_f32_rounded(2)),

            threshold_db: FloatParam::new(
                "Threshold",
                0.0,
                FloatRange::Linear {
                    min: -40.0,
                    max: 0.0,
                },
            )
            .with_smoother(SmoothingStyle::Linear(5.0))
            .with_unit(" dB")
            .with_value_to_string(formatters::v2s_f32_rounded(2)),

            ratio: FloatParam::new(
                "Ratio",
                4.0,
                FloatRange::Skewed {
                    min: 1.0,
                    max: 20.0,
                    factor: FloatRange::skew_factor(-1.5),
                },
            )
            .with_smoother(SmoothingStyle::Linear(5.0))
            .with_unit(":1")
            .with_value_to_string(formatters::v2s_f32_rounded(2)),

            attack_ms: FloatParam::new(
                "Attack",
                3.0,
                FloatRange::Skewed {
                    min: 0.1,
                    max: 100.0,
                    factor: FloatRange::skew_factor(-1.5),
                },
            )
            .with_smoother(SmoothingStyle::Linear(5.0))
            .with_unit(" ms")
            .with_value_to_string(formatters::v2s_f32_rounded(2)),

            release_ms: make_release_ms_param(80.0),

            release_mode: EnumParam::new("Release Mode", ReleaseMode::Manual),

            sc_hpf_hz: FloatParam::new(
                "SC HPF",
                20.0,
                FloatRange::Skewed {
                    min: 20.0,
                    max: 250.0,
                    factor: FloatRange::skew_factor(-1.0),
                },
            )
            .with_smoother(SmoothingStyle::Linear(5.0))
            .with_unit(" Hz")
            .with_value_to_string(formatters::v2s_f32_rounded(1)),

            auto_makeup: BoolParam::new("Auto Makeup", true),

            makeup_db: FloatParam::new(
                "Makeup Gain",
                0.0,
                FloatRange::Linear {
                    min: -12.0,
                    max: 24.0,
                },
            )
            .with_smoother(SmoothingStyle::Linear(5.0))
            .with_unit(" dB")
            .with_value_to_string(formatters::v2s_f32_rounded(2)),

            eq_low_cut_hz: FloatParam::new(
                "EQ Low Cut",
                20.0,
                FloatRange::Skewed {
                    min: 20.0,
                    max: 160.0,
                    factor: FloatRange::skew_factor(-1.0),
                },
            )
            .with_smoother(SmoothingStyle::Linear(5.0))
            .with_unit(" Hz")
            .with_value_to_string(formatters::v2s_f32_rounded(1)),

            eq_mid_cut_db: FloatParam::new(
                "EQ 500Hz Cut",
                0.0,
                FloatRange::Linear {
                    min: -12.0,
                    max: 0.0,
                },
            )
            .with_smoother(SmoothingStyle::Linear(5.0))
            .with_unit(" dB")
            .with_value_to_string(formatters::v2s_f32_rounded(2)),

            eq_high_shelf_db: FloatParam::new(
                "EQ High Shelf",
                0.0,
                FloatRange::Linear {
                    min: -6.0,
                    max: 12.0,
                },
            )
            .with_smoother(SmoothingStyle::Linear(5.0))
            .with_unit(" dB")
            .with_value_to_string(formatters::v2s_f32_rounded(2)),

            clipper_mode: EnumParam::new("Clipper Mode", ClipperMode::SoftClip),

            oversampling: EnumParam::new("Oversampling", Oversampling::Off),

            ceiling_db: FloatParam::new(
                "Clip Ceiling",
                0.0,
                FloatRange::Linear {
                    min: -6.0,
                    max: 0.0,
                },
            )
            .with_smoother(SmoothingStyle::Linear(5.0))
            .with_unit(" dB")
            .with_value_to_string(formatters::v2s_f32_rounded(2)),

            mix_pct: FloatParam::new(
                "Mix Dry/Wet",
                100.0,
                FloatRange::Linear {
                    min: 0.0,
                    max: 100.0,
                },
            )
            .with_smoother(SmoothingStyle::Linear(5.0))
            .with_unit(" %")
            .with_value_to_string(formatters::v2s_f32_rounded(1)),

            gain_match: BoolParam::new("Gain Match", false),

            bypass: BoolParam::new("Bypass", false).make_bypass(),
        }
    }
}

// ----------------------------------------------------------------------------
// Preset & State Sanitization (Backward Compatibility + Range Clamping)
// ----------------------------------------------------------------------------

struct FloatParamSpec {
    id: &'static str,
    default: f32,
    min: f32,
    max: f32,
}

const FLOAT_PARAM_SPECS: &[FloatParamSpec] = &[
    FloatParamSpec {
        id: "input_db",
        default: 0.0,
        min: -12.0,
        max: 12.0,
    },
    FloatParamSpec {
        id: "threshold_db",
        default: 0.0,
        min: -40.0,
        max: 0.0,
    },
    FloatParamSpec {
        id: "ratio",
        default: 4.0,
        min: 1.0,
        max: 20.0,
    },
    FloatParamSpec {
        id: "attack_ms",
        default: 3.0,
        min: 0.1,
        max: 100.0,
    },
    FloatParamSpec {
        id: "release_ms",
        default: 80.0,
        min: 10.0,
        max: 500.0,
    },
    FloatParamSpec {
        id: "sc_hpf_hz",
        default: 20.0,
        min: 20.0,
        max: 250.0,
    },
    FloatParamSpec {
        id: "makeup_db",
        default: 0.0,
        min: -12.0,
        max: 24.0,
    },
    FloatParamSpec {
        id: "eq_low_cut_hz",
        default: 20.0,
        min: 20.0,
        max: 160.0,
    },
    FloatParamSpec {
        id: "eq_mid_cut_db",
        default: 0.0,
        min: -12.0,
        max: 0.0,
    },
    FloatParamSpec {
        id: "eq_high_shelf_db",
        default: 0.0,
        min: -6.0,
        max: 12.0,
    },
    FloatParamSpec {
        id: "ceiling_db",
        default: 0.0,
        min: -6.0,
        max: 0.0,
    },
    FloatParamSpec {
        id: "mix_pct",
        default: 100.0,
        min: 0.0,
        max: 100.0,
    },
];

const BOOL_PARAM_SPECS: &[(&str, bool)] = &[
    ("auto_makeup", true),
    ("gain_match", false),
    ("bypass", false),
];

struct EnumParamSpec {
    id: &'static str,
    default_id: &'static str,
    variant_ids: &'static [&'static str],
}

const ENUM_PARAM_SPECS: &[EnumParamSpec] = &[
    EnumParamSpec {
        id: "release_mode",
        default_id: "manual",
        variant_ids: &["manual", "auto_tight", "auto_punch", "auto_glue"],
    },
    EnumParamSpec {
        id: "clipper_mode",
        default_id: "soft_clip",
        variant_ids: &["soft_clip", "hard_clip", "bypass_clip"],
    },
    EnumParamSpec {
        id: "oversampling",
        default_id: "1x",
        variant_ids: &["1x", "2x", "4x"],
    },
];

/// Normalizes a deserialized `PluginState` before `nih_plug` applies it so partial,
/// legacy, or malformed Reaper presets fill missing defaults, clamp floats, validate
/// enums, and drop unknown keys without retaining stale parameters.
///
/// Real-time safety boundary: this function performs heap allocations (`BTreeMap`, `String`)
/// and replaces `state.params`. Host preset/project loads run it safely on the main thread,
/// but the `egui` editor MUST NEVER call `GuiContext::set_state` during active playback
/// because `nih_plug` dispatches UI-initiated state restoration on the audio thread at the
/// end of `process()` wrapped in `permit_alloc` (hiding allocations even in debug builds).
pub fn sanitize_plugin_state(state: &mut PluginState) {
    use nih_plug::wrapper::state::ParamValue;
    use std::collections::BTreeMap;

    let mut clean_params = BTreeMap::new();

    for spec in FLOAT_PARAM_SPECS {
        let value = match state.params.get(spec.id) {
            Some(ParamValue::F32(v)) if v.is_finite() => v.clamp(spec.min, spec.max),
            Some(ParamValue::I32(v)) => (*v as f32).clamp(spec.min, spec.max),
            _ => spec.default,
        };
        clean_params.insert(spec.id.to_string(), ParamValue::F32(value));
    }

    for &(id, default_val) in BOOL_PARAM_SPECS {
        let value = match state.params.get(id) {
            Some(ParamValue::Bool(b)) => *b,
            _ => default_val,
        };
        clean_params.insert(id.to_string(), ParamValue::Bool(value));
    }

    for spec in ENUM_PARAM_SPECS {
        let variant_id = match state.params.get(spec.id) {
            Some(ParamValue::String(s)) if spec.variant_ids.contains(&s.as_str()) => s.as_str(),
            Some(ParamValue::I32(idx)) if *idx >= 0 && (*idx as usize) < spec.variant_ids.len() => {
                spec.variant_ids[*idx as usize]
            }
            _ => spec.default_id,
        };
        clean_params.insert(spec.id.to_string(), ParamValue::String(variant_id.to_string()));
    }

    state.params = clean_params;
    state.fields.remove("editor-state");
}

// ----------------------------------------------------------------------------
// Main Plugin Struct
// ----------------------------------------------------------------------------

thread_local! {
    static LAST_CREATED_TELEMETRY: std::cell::RefCell<Option<Arc<MeterTelemetry>>> =
        const { std::cell::RefCell::new(None) };
}

fn take_last_created_telemetry() -> Option<Arc<MeterTelemetry>> {
    LAST_CREATED_TELEMETRY.with(|slot| slot.borrow_mut().take())
}

/// Retrieves the `MeterTelemetry` published synchronously by `OmorePunch::default()`
/// on the calling thread during `nih-plug` wrapper construction.
///
/// If a future `nih-plug` upgrade changes that synchronous instantiation contract,
/// this reports a non-panicking `nih_debug_assert_failure!` in DAW debug builds
/// (upgraded to a panicking `debug_assert!` during unit tests) and logs a `nih_warn!`
/// in release builds instead of silently returning a disconnected telemetry instance.
fn take_created_telemetry_or_fallback(format_label: &str) -> Arc<MeterTelemetry> {
    if let Some(telemetry) = take_last_created_telemetry() {
        return telemetry;
    }

    #[cfg(not(debug_assertions))]
    nih_plug::nih_warn!(
        "Omore Punch ({}) proxy did not observe thread-local telemetry from OmorePunch::default(); host gain-reduction metering will read 0 dB for this instance (check nih-plug instantiation contract)",
        format_label
    );
    nih_plug::nih_debug_assert_failure!(
        "Omore Punch ({}) proxy missed thread-local telemetry from OmorePunch::default(); host gain-reduction metering will read 0 dB for this instance",
        format_label
    );
    Arc::default()
}

#[cfg(test)]
thread_local! {
    static LAST_INSPECTABLE_TELEMETRY: std::cell::RefCell<Option<Arc<MeterTelemetry>>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn take_last_inspectable_telemetry() -> Option<Arc<MeterTelemetry>> {
    LAST_INSPECTABLE_TELEMETRY.with(|slot| slot.borrow_mut().take())
}

/// Per-sample peak meter ballistics for the stereo In/Out UI meters
/// (index order: In L, In R, Out L, Out R).
///
/// The decay coefficient is precomputed outside `process()`, so the release curve is
/// identical whatever the host buffer size or sample rate. Each audio block publishes
/// the maximum envelope value reached during the block, so a transient is never
/// under-reported, even when it lands at the start of a large buffer.
#[derive(Clone, Debug)]
struct PeakMeterBallistics {
    decay_coeff: f32,
    env: [f32; 4],
}

impl PeakMeterBallistics {
    fn new(sample_rate: f32) -> Self {
        let mut meters = Self {
            decay_coeff: 0.0,
            env: [0.0; 4],
        };
        meters.set_sample_rate(sample_rate);
        meters
    }

    /// Recomputes the decay coefficient from an already sanitized sample rate
    /// (never called from `process()`).
    fn set_sample_rate(&mut self, sample_rate: f32) {
        self.decay_coeff =
            StereoPunchDsp::exp_coeff_from_ms(METER_PEAK_RELEASE_MS, sample_rate, 0.001);
    }

    #[inline(always)]
    fn reset(&mut self) {
        self.env = [0.0; 4];
    }

    /// Advances the four envelopes by one sample and folds them into `block_max`.
    #[inline(always)]
    fn tick(&mut self, values: [f32; 4], block_max: &mut [f32; 4]) {
        for idx in 0..4 {
            let next = flush_denormal((self.env[idx] * self.decay_coeff).max(values[idx].abs()));
            self.env[idx] = next;
            block_max[idx] = block_max[idx].max(next);
        }
    }
}

pub struct OmorePunch {
    params: Arc<OmorePunchParams>,
    editor_state: Arc<EguiState>,
    dsp: StereoPunchDsp,
    meters: PeakMeterBallistics,
    telemetry: Arc<MeterTelemetry>,
    reported_latency: u32,
}

impl Default for OmorePunch {
    fn default() -> Self {
        let telemetry = Arc::new(MeterTelemetry::default());
        LAST_CREATED_TELEMETRY.with(|slot| {
            *slot.borrow_mut() = Some(telemetry.clone());
        });
        #[cfg(test)]
        LAST_INSPECTABLE_TELEMETRY.with(|slot| {
            *slot.borrow_mut() = Some(telemetry.clone());
        });
        let dsp = StereoPunchDsp::default();
        let meters = PeakMeterBallistics::new(dsp.sample_rate);
        Self {
            params: Arc::new(OmorePunchParams::default()),
            editor_state: EguiState::from_size(UI_WINDOW_WIDTH, UI_WINDOW_HEIGHT),
            dsp,
            meters,
            telemetry,
            reported_latency: 0,
        }
    }
}

impl OmorePunch {
    /// Returns the instantaneous gain adjustment in dB (negative when attenuating,
    /// e.g. -4.8) for CLAP `clap.gain-adjustment-metering/0` and VST3 `IGainReductionInfo`.
    #[inline(always)]
    pub fn current_gain_adjustment_db(&self) -> f64 {
        self.telemetry.host_gain_reduction_db()
    }
}

impl Plugin for OmorePunch {
    const NAME: &'static str = "Omore Punch";
    const VENDOR: &'static str = "Omore";
    const URL: &'static str = "https://omore-audio.local";
    const EMAIL: &'static str = "contact@omore-audio.local";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");

    const AUDIO_IO_LAYOUTS: &'static [AudioIOLayout] = &[AudioIOLayout {
        main_input_channels: NonZeroU32::new(2),
        main_output_channels: NonZeroU32::new(2),
        aux_input_ports: &[],
        aux_output_ports: &[],
        names: PortNames::const_default(),
    }];

    const MIDI_INPUT: MidiConfig = MidiConfig::None;
    const MIDI_OUTPUT: MidiConfig = MidiConfig::None;
    const SAMPLE_ACCURATE_AUTOMATION: bool = true;

    type SysExMessage = ();
    type BackgroundTask = ();

    fn params(&self) -> Arc<dyn Params> {
        self.params.clone()
    }

    fn initialize(
        &mut self,
        _audio_io_layout: &AudioIOLayout,
        buffer_config: &BufferConfig,
        context: &mut impl InitContext<Self>,
    ) -> bool {
        let oversampling = self.params.oversampling.value();
        self.dsp.set_sample_rate(buffer_config.sample_rate);
        self.meters.set_sample_rate(self.dsp.sample_rate);
        self.meters.reset();
        self.dsp.reset();
        self.dsp.set_oversampling(oversampling);
        self.dsp.sync_bypass_state(self.params.bypass.value());
        let latency = oversampling.latency_samples();
        self.reported_latency = latency;
        context.set_latency_samples(latency);
        self.telemetry.clear_lifecycle_telemetry();
        self.telemetry.reset_peaks();
        true
    }

    fn reset(&mut self) {
        self.dsp.reset();
        self.dsp.set_oversampling(self.params.oversampling.value());
        self.dsp.sync_bypass_state(self.params.bypass.value());
        self.meters.reset();
        self.telemetry.clear_lifecycle_telemetry();
    }

    // Real-time boundary: sanitize_plugin_state allocates (BTreeMap/String) and must only run
    // on main-thread host state loads; never trigger it from UI via GuiContext::set_state
    // during active playback.
    fn filter_state(state: &mut PluginState) {
        sanitize_plugin_state(state);
    }

    fn editor(&mut self, _async_executor: AsyncExecutor<Self>) -> Option<Box<dyn Editor>> {
        let params = self.params.clone();
        let telemetry = self.telemetry.clone();

        create_egui_editor(
            self.editor_state.clone(),
            (),
            |_, _| {},
            move |egui_ctx, setter, _state| {
                draw_omore_punch_ui(egui_ctx, setter, &params, &telemetry);
            },
        )
    }

    fn process(
        &mut self,
        buffer: &mut Buffer,
        _aux: &mut AuxiliaryBuffers,
        context: &mut impl ProcessContext<Self>,
    ) -> ProcessStatus {
        let mut meter_block_max = [0.0_f32; 4];
        let mut meter_frames_seen = false;
        let mut block_max_gr = 0.0_f32;
        let mut block_clipped = false;
        let mut block_active = false;

        let auto_makeup = self.params.auto_makeup.value();
        let release_mode = self.params.release_mode.value();
        let clipper_mode = self.params.clipper_mode.value();
        let oversampling = self.params.oversampling.value();
        let target_latency = oversampling.latency_samples();
        if target_latency != self.reported_latency {
            self.reported_latency = target_latency;
            context.set_latency_samples(target_latency);
        }
        let gain_match = self.params.gain_match.value();
        let mut last_bypass = self.params.bypass.value();

        for mut channel_samples in buffer.iter_samples() {
            if channel_samples.len() < 2 {
                continue;
            }

            let bypass = self.params.bypass.value();
            last_bypass = bypass;
            if !bypass {
                block_active = true;
            }

            let cfg = DspConfig {
                input_db: self.params.input_db.smoothed.next(),
                threshold_db: self.params.threshold_db.smoothed.next(),
                ratio: self.params.ratio.smoothed.next(),
                attack_ms: self.params.attack_ms.smoothed.next(),
                release_ms: self.params.release_ms.smoothed.next(),
                release_mode,
                sc_hpf_hz: self.params.sc_hpf_hz.smoothed.next(),
                auto_makeup,
                makeup_db: self.params.makeup_db.smoothed.next(),
                eq_low_cut_hz: self.params.eq_low_cut_hz.smoothed.next(),
                eq_mid_cut_db: self.params.eq_mid_cut_db.smoothed.next(),
                eq_high_shelf_db: self.params.eq_high_shelf_db.smoothed.next(),
                clipper_mode,
                oversampling,
                ceiling_db: self.params.ceiling_db.smoothed.next(),
                mix_pct: self.params.mix_pct.smoothed.next(),
                gain_match,
                bypass,
            };

            let raw_l = *channel_samples.get_mut(0).unwrap();
            let raw_r = *channel_samples.get_mut(1).unwrap();

            let clean_in_l = sanitize_sample(raw_l);
            let clean_in_r = sanitize_sample(raw_r);

            let out = self.dsp.process_sample(clean_in_l, clean_in_r, &cfg);

            *channel_samples.get_mut(0).unwrap() = out.out_l;
            *channel_samples.get_mut(1).unwrap() = out.out_r;

            self.meters.tick(
                [clean_in_l, clean_in_r, out.out_l, out.out_r],
                &mut meter_block_max,
            );
            meter_frames_seen = true;
            if !bypass {
                block_max_gr = block_max_gr.max(out.gr_db);
                if out.clipped {
                    block_clipped = true;
                }
            }
        }

        // Publish the true per-block meter peak (maximum envelope reached in the block);
        // an empty block republishes the current envelope unchanged.
        let meter_display = if meter_frames_seen {
            meter_block_max
        } else {
            self.meters.env
        };
        store_f32_relaxed(&self.telemetry.in_peak_l, meter_display[0]);
        store_f32_relaxed(&self.telemetry.in_peak_r, meter_display[1]);
        store_f32_relaxed(&self.telemetry.out_peak_l, meter_display[2]);
        store_f32_relaxed(&self.telemetry.out_peak_r, meter_display[3]);
        let reported_gr = if block_active && !last_bypass {
            self.dsp.env_gr_db
        } else {
            0.0
        };
        store_f32_relaxed(&self.telemetry.current_gr_db, reported_gr);
        store_f32_relaxed(&self.telemetry.gain_match_db, self.dsp.gm_gain_db);

        let held_max_gr = load_f32_relaxed(&self.telemetry.max_gr_db);
        if block_max_gr > held_max_gr {
            store_f32_relaxed(&self.telemetry.max_gr_db, block_max_gr);
        }

        if block_clipped {
            self.telemetry.clip_latched.store(true, Ordering::Relaxed);
        }

        ProcessStatus::Normal
    }
}

// ----------------------------------------------------------------------------
// EGUI User Interface (Dark Omore Style - 100% ASCII)
// ----------------------------------------------------------------------------

const UI_WINDOW_WIDTH: u32 = 900;
const UI_WINDOW_HEIGHT: u32 = 650;
const UI_LEFT_COL_WIDTH: f32 = 510.0;
const UI_RIGHT_COL_WIDTH: f32 = 352.0;
const UI_COL_GAP: f32 = 14.0;
const UI_KNOB_COLS_MAX: usize = 4;
const UI_KNOB_CELL_WIDTH: f32 = 110.0;
const UI_KNOB_CELL_HEIGHT: f32 = 94.0;
const UI_KNOB_DIAMETER: f32 = 44.0;
const UI_KNOB_GRID_SPACING_X: f32 = 8.0;
const UI_KNOB_GRID_SPACING_Y: f32 = 4.0;
const UI_KNOB_STEP_BTN_WIDTH: f32 = 22.0;
const UI_KNOB_RESET_BTN_WIDTH: f32 = 46.0;
const UI_KNOB_BTN_HEIGHT: f32 = 16.0;
const UI_METER_HEIGHT: f32 = 384.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SslKnobColor {
    GainDrive,
    Dynamics,
    Envelope,
    Filter,
    ClipperMix,
}

impl SslKnobColor {
    fn cap_color(self, active_or_hovered: bool) -> egui::Color32 {
        let (r, g, b) = match self {
            Self::GainDrive => (215_u8, 145_u8, 30_u8),
            Self::Dynamics => (150_u8, 158_u8, 170_u8),
            Self::Envelope => (55_u8, 155_u8, 95_u8),
            Self::Filter => (55_u8, 125_u8, 195_u8),
            Self::ClipperMix => (195_u8, 65_u8, 60_u8),
        };
        if active_or_hovered {
            egui::Color32::from_rgb(
                r.saturating_add(24),
                g.saturating_add(24),
                b.saturating_add(24),
            )
        } else {
            egui::Color32::from_rgb(r, g, b)
        }
    }
}

fn apply_omore_dark_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = egui::Color32::from_rgb(18, 19, 24);
    visuals.window_fill = egui::Color32::from_rgb(24, 26, 32);
    visuals.extreme_bg_color = egui::Color32::from_rgb(10, 11, 14);
    visuals.widgets.noninteractive.bg_fill = egui::Color32::from_rgb(28, 30, 38);
    visuals.widgets.inactive.bg_fill = egui::Color32::from_rgb(38, 41, 52);
    visuals.widgets.hovered.bg_fill = egui::Color32::from_rgb(56, 61, 78);
    visuals.widgets.active.bg_fill = egui::Color32::from_rgb(225, 145, 25);
    visuals.selection.bg_fill = egui::Color32::from_rgb(215, 135, 20);
    ctx.set_visuals(visuals);
}

#[allow(clippy::too_many_arguments)]
fn draw_ssl_knob_cell(
    ui: &mut egui::Ui,
    setter: &ParamSetter,
    param: &FloatParam,
    label: &str,
    step: f32,
    min_val: f32,
    max_val: f32,
    color_family: SslKnobColor,
) {
    draw_ssl_knob_cell_ex(
        ui,
        setter,
        param,
        label,
        step,
        min_val,
        max_val,
        color_family,
        false,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_ssl_knob_cell_ex(
    ui: &mut egui::Ui,
    setter: &ParamSetter,
    param: &FloatParam,
    label: &str,
    step: f32,
    min_val: f32,
    max_val: f32,
    color_family: SslKnobColor,
    auto_override: bool,
) {
    let current_val = param.value();
    let default_val = param.default_plain_value();
    let formatted_val = param.to_string();

    ui.allocate_ui_with_layout(
        egui::vec2(UI_KNOB_CELL_WIDTH, UI_KNOB_CELL_HEIGHT),
        egui::Layout::top_down(egui::Align::Center),
        |ui| {
            ui.set_width(UI_KNOB_CELL_WIDTH);
            ui.spacing_mut().item_spacing.y = 2.0;

            let label_color = if auto_override {
                egui::Color32::from_rgb(135, 142, 154)
            } else {
                egui::Color32::from_rgb(220, 224, 232)
            };
            ui.label(
                egui::RichText::new(label)
                    .monospace()
                    .strong()
                    .size(11.0)
                    .color(label_color),
            );

            let (knob_rect, resp) = ui.allocate_exact_size(
                egui::vec2(UI_KNOB_DIAMETER, UI_KNOB_DIAMETER),
                egui::Sense::click_and_drag(),
            );
            let hover_msg = if auto_override {
                "Overridden by Auto-Release (drag or step to pre-stage Manual Release, double-click to reset)"
            } else {
                "Drag vertically to adjust (hold Shift for fine control, double-click to reset)"
            };
            let resp = resp.on_hover_text(hover_msg);

            if resp.drag_started() {
                setter.begin_set_parameter(param);
            }
            if resp.dragged() {
                let dy = resp.drag_delta().y;
                if dy.abs() > f32::EPSILON {
                    let fine = ui.input(|i| i.modifiers.shift);
                    let sensitivity = if fine { 600.0_f32 } else { 150.0_f32 };
                    let current_norm = param.modulated_normalized_value();
                    let next_norm = (current_norm - dy / sensitivity).clamp(0.0, 1.0);
                    let next_plain = param.preview_plain(next_norm).clamp(min_val, max_val);
                    setter.set_parameter(param, next_plain);
                }
            }
            if resp.drag_stopped() {
                setter.end_set_parameter(param);
            }
            if resp.double_clicked() {
                setter.begin_set_parameter(param);
                setter.set_parameter(param, default_val);
                setter.end_set_parameter(param);
            }

            let norm = param.modulated_normalized_value().clamp(0.0, 1.0);
            let painter = ui.painter();
            let center = knob_rect.center();
            let outer_r = UI_KNOB_DIAMETER * 0.5;

            // 11 radial graduation ticks over 270 deg (-135 deg to +135 deg from top vertical)
            for idx in 0..=10 {
                let tick_norm = (idx as f32) / 10.0;
                let tick_angle = (-135.0_f32 + tick_norm * 270.0_f32).to_radians();
                let dir = egui::vec2(tick_angle.sin(), -tick_angle.cos());
                let p_in = center + dir * (outer_r - 4.0);
                let p_out = center + dir * (outer_r - 0.5);
                let tick_color = if tick_norm <= norm + 0.001 {
                    if auto_override {
                        egui::Color32::from_rgb(108, 114, 126)
                    } else {
                        egui::Color32::from_rgb(245, 185, 45)
                    }
                } else {
                    egui::Color32::from_rgb(85, 92, 108)
                };
                painter.line_segment([p_in, p_out], egui::Stroke::new(1.5_f32, tick_color));
            }

            // Outer dark skirt
            let skirt_r = outer_r - 5.5;
            painter.circle_filled(center, skirt_r, egui::Color32::from_rgb(16, 18, 22));
            painter.circle_stroke(
                center,
                skirt_r,
                egui::Stroke::new(1.2_f32, egui::Color32::from_rgb(62, 68, 82)),
            );

            // Inner SSL colored cap (dimmed when overridden by Auto-Release)
            let cap_r = outer_r - 8.5;
            let active_or_hovered = resp.hovered() || resp.dragged();
            let base_cap = color_family.cap_color(active_or_hovered);
            let cap_color = if auto_override {
                egui::Color32::from_rgb(
                    base_cap.r() / 3 + 38,
                    base_cap.g() / 3 + 38,
                    base_cap.b() / 3 + 40,
                )
            } else {
                base_cap
            };
            painter.circle_filled(center, cap_r, cap_color);
            painter.circle_stroke(
                center,
                cap_r,
                egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(25, 28, 34)),
            );

            // Angular pointer line
            let val_angle = (-135.0_f32 + norm * 270.0_f32).to_radians();
            let val_dir = egui::vec2(val_angle.sin(), -val_angle.cos());
            let pointer_color = if auto_override {
                egui::Color32::from_rgb(155, 160, 170)
            } else {
                egui::Color32::from_rgb(250, 250, 245)
            };
            painter.line_segment(
                [center + val_dir * 2.5, center + val_dir * (skirt_r - 1.5)],
                egui::Stroke::new(2.2_f32, pointer_color),
            );
            painter.circle_filled(center, 2.0, egui::Color32::from_rgb(25, 28, 34));

            if auto_override {
                let auto_readout = format!("AUTO ({})", formatted_val);
                ui.label(
                    egui::RichText::new(auto_readout)
                        .monospace()
                        .size(10.0)
                        .color(egui::Color32::from_rgb(150, 156, 168)),
                );
            } else {
                ui.label(
                    egui::RichText::new(formatted_val)
                        .monospace()
                        .size(11.0)
                        .color(egui::Color32::from_rgb(245, 185, 45)),
                );
            }

            ui.horizontal(|ui| {
                let btn_gap = 3.0_f32;
                let total_btns_w =
                    2.0 * UI_KNOB_STEP_BTN_WIDTH + UI_KNOB_RESET_BTN_WIDTH + 2.0 * btn_gap;
                let pad = ((UI_KNOB_CELL_WIDTH - total_btns_w) * 0.5).max(0.0);
                ui.add_space(pad);
                ui.spacing_mut().item_spacing.x = btn_gap;
                ui.spacing_mut().button_padding = egui::vec2(2.0, 1.0);
                ui.spacing_mut().interact_size.y = UI_KNOB_BTN_HEIGHT;

                if ui
                    .add_sized(
                        [UI_KNOB_STEP_BTN_WIDTH, UI_KNOB_BTN_HEIGHT],
                        egui::Button::new(egui::RichText::new("-").monospace().size(11.0)),
                    )
                    .on_hover_text("Decrease value")
                    .clicked()
                {
                    let next_val = (current_val - step).clamp(min_val, max_val);
                    setter.begin_set_parameter(param);
                    setter.set_parameter(param, next_val);
                    setter.end_set_parameter(param);
                }

                if ui
                    .add_sized(
                        [UI_KNOB_STEP_BTN_WIDTH, UI_KNOB_BTN_HEIGHT],
                        egui::Button::new(egui::RichText::new("+").monospace().size(11.0)),
                    )
                    .on_hover_text("Increase value")
                    .clicked()
                {
                    let next_val = (current_val + step).clamp(min_val, max_val);
                    setter.begin_set_parameter(param);
                    setter.set_parameter(param, next_val);
                    setter.end_set_parameter(param);
                }

                if ui
                    .add_sized(
                        [UI_KNOB_RESET_BTN_WIDTH, UI_KNOB_BTN_HEIGHT],
                        egui::Button::new(egui::RichText::new("Reset").monospace().size(10.5)),
                    )
                    .on_hover_text("Reset to default value")
                    .clicked()
                {
                    setter.begin_set_parameter(param);
                    setter.set_parameter(param, default_val);
                    setter.end_set_parameter(param);
                }
            });
        },
    );
}

fn draw_vertical_level_meter(
    ui: &mut egui::Ui,
    title: &str,
    peak_l: f32,
    peak_r: f32,
    height: f32,
) {
    let db_l = lin_to_db(peak_l).clamp(MIN_FLOOR_DB, 6.0);
    let db_r = lin_to_db(peak_r).clamp(MIN_FLOOR_DB, 6.0);
    let norm_l = ((db_l - MIN_FLOOR_DB) / (0.0 - MIN_FLOOR_DB)).clamp(0.0, 1.0);
    let norm_r = ((db_r - MIN_FLOOR_DB) / (0.0 - MIN_FLOOR_DB)).clamp(0.0, 1.0);

    ui.vertical(|ui| {
        ui.label(
            egui::RichText::new(title)
                .monospace()
                .strong()
                .color(egui::Color32::from_rgb(200, 205, 215)),
        );

        let (rect, _resp) =
            ui.allocate_exact_size(egui::vec2(48.0, height), egui::Sense::hover());
        let painter = ui.painter();

        painter.rect_filled(rect, 3.0, egui::Color32::from_rgb(12, 13, 16));
        painter.rect_stroke(
            rect,
            3.0,
            egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(55, 60, 72)),
            egui::StrokeKind::Inside,
        );

        let inner_margin = 4.0;
        let bar_width = (rect.width() - inner_margin * 3.0) * 0.5;
        let max_bar_h = rect.height() - inner_margin * 2.0;

        for (idx, norm) in [norm_l, norm_r].iter().enumerate() {
            let x0 = rect.left() + inner_margin + (idx as f32) * (bar_width + inner_margin);
            let bar_h = max_bar_h * (*norm);
            let y1 = rect.bottom() - inner_margin;
            let y0 = y1 - bar_h;

            let bar_rect = egui::Rect::from_min_max(egui::pos2(x0, y0), egui::pos2(x0 + bar_width, y1));
            let color = if *norm > 0.98 {
                egui::Color32::from_rgb(235, 65, 55)
            } else if *norm > 0.80 {
                egui::Color32::from_rgb(240, 190, 40)
            } else {
                egui::Color32::from_rgb(55, 200, 110)
            };
            painter.rect_filled(bar_rect, 1.5, color);
        }

        let max_db = db_l.max(db_r);
        let readout = if max_db <= MIN_FLOOR_DB + 0.1 {
            "-inf dB".to_string()
        } else {
            format!("{:+5.1} dB", max_db)
        };
        ui.label(
            egui::RichText::new(readout)
                .monospace()
                .size(11.0)
                .color(egui::Color32::from_rgb(175, 180, 190)),
        );
    });
}

fn draw_reaper_style_gr_meter(
    ui: &mut egui::Ui,
    current_gr_db: f32,
    max_gr_db: f32,
    height: f32,
) {
    let clamped_gr = current_gr_db.clamp(0.0, MAX_GR_METER_DB);
    let clamped_max = max_gr_db.clamp(0.0, MAX_GR_METER_DB);
    let norm_gr = (clamped_gr / MAX_GR_METER_DB).clamp(0.0, 1.0);
    let norm_max = (clamped_max / MAX_GR_METER_DB).clamp(0.0, 1.0);

    ui.vertical(|ui| {
        ui.label(
            egui::RichText::new("GR (0 to -24 dB)")
                .monospace()
                .strong()
                .color(egui::Color32::from_rgb(245, 190, 40)),
        );

        ui.horizontal(|ui| {
            let (rect, _resp) =
                ui.allocate_exact_size(egui::vec2(58.0, height), egui::Sense::hover());
            let painter = ui.painter();

            painter.rect_filled(rect, 3.0, egui::Color32::from_rgb(12, 13, 16));
            painter.rect_stroke(
                rect,
                3.0,
                egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(80, 70, 35)),
                egui::StrokeKind::Inside,
            );

            let pad = 4.0;
            let inner_top = rect.top() + pad;
            let inner_bottom = rect.bottom() - pad;
            let inner_height = (inner_bottom - inner_top).max(1.0);

            // Top-down descending yellow/amber bar (0.0 dB at top -> -24.0 dB at bottom)
            let bar_bottom = inner_top + inner_height * norm_gr;
            let gr_rect = egui::Rect::from_min_max(
                egui::pos2(rect.left() + pad, inner_top),
                egui::pos2(rect.right() - pad, bar_bottom),
            );
            painter.rect_filled(gr_rect, 2.0, egui::Color32::from_rgb(245, 180, 25));

            // Peak GR Hold horizontal marker line
            if norm_max > 0.005 {
                let peak_y = inner_top + inner_height * norm_max;
                painter.line_segment(
                    [
                        egui::pos2(rect.left() + 2.0, peak_y),
                        egui::pos2(rect.right() - 2.0, peak_y),
                    ],
                    egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(255, 95, 45)),
                );
            }

            // Scale tick marks (-3, -6, -12, -18, -24 dB)
            for db_mark in [0.0_f32, 3.0, 6.0, 12.0, 18.0, 24.0] {
                let y = inner_top + inner_height * (db_mark / MAX_GR_METER_DB);
                painter.line_segment(
                    [egui::pos2(rect.left(), y), egui::pos2(rect.left() + 6.0, y)],
                    egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(110, 115, 125)),
                );
            }

            // Scale labels column
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = (height - 110.0).max(4.0) / 5.0;
                for label in [" 0 dB", "-3 dB", "-6 dB", "-12dB", "-18dB", "-24dB"] {
                    ui.label(
                        egui::RichText::new(label)
                            .monospace()
                            .size(10.5)
                            .color(egui::Color32::from_rgb(150, 155, 165)),
                    );
                }
            });
        });
    });
}

/// Splits a package version string into `(base_version, is_dev)`.
/// Only the `-dev` suffix triggers the distinct `[DEV ...]` header badge;
/// other pre-release suffixes (e.g. `-rc.1`) remain intact with `is_dev = false`.
fn parse_display_version(version: &str) -> (&str, bool) {
    match version.strip_suffix("-dev") {
        Some(base) if !base.is_empty() => (base, true),
        _ => (version, false),
    }
}

/// Formats the development build badge label from the compile-time Git tag.
/// Falls back to `"[DEV]"` when no valid ASCII Git tag is available.
fn format_dev_badge_label(git_tag: &str) -> String {
    let trimmed = git_tag.trim();
    if trimmed.is_empty() || !trimmed.is_ascii() {
        "[DEV]".to_string()
    } else {
        format!("[DEV {}]", trimmed)
    }
}

fn draw_header_bar(
    egui_ctx: &egui::Context,
    setter: &ParamSetter,
    params: &OmorePunchParams,
    telemetry: &MeterTelemetry,
    raw_version: &str,
    git_tag: &str,
) {
    let is_clipped = telemetry.clip_latched.load(Ordering::Relaxed);
    let is_bypassed = params.bypass.value();
    let (base_version, is_dev) = parse_display_version(raw_version);
    let header_amber = egui::Color32::from_rgb(245, 185, 35);
    let header_text = |text: String| {
        egui::RichText::new(text)
            .monospace()
            .strong()
            .size(12.0)
            .color(header_amber)
    };

    egui::TopBottomPanel::top("omore_punch_header").show(egui_ctx, |ui| {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;

            if is_dev {
                ui.label(header_text(format!("OMORE PUNCH v{}", base_version)));
                egui::Frame::new()
                    .fill(egui::Color32::from_rgb(28, 78, 120))
                    .stroke(egui::Stroke::new(
                        1.0_f32,
                        egui::Color32::from_rgb(70, 155, 220),
                    ))
                    .corner_radius(3.0)
                    .inner_margin(egui::Margin::symmetric(4, 1))
                    .show(ui, |ui| {
                        ui.label(
                            egui::RichText::new(format_dev_badge_label(git_tag))
                                .monospace()
                                .strong()
                                .size(10.5)
                                .color(egui::Color32::from_rgb(235, 248, 255)),
                        );
                    });
                ui.label(header_text(
                    "|  STEREO DRUM BUS COMPRESSOR & CLIPPER".to_string(),
                ));
            } else {
                ui.label(header_text(format!(
                    "OMORE PUNCH v{}  |  STEREO DRUM BUS COMPRESSOR & CLIPPER",
                    base_version
                )));
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.spacing_mut().button_padding = egui::vec2(5.0, 2.0);

                let clip_text = if is_clipped {
                    "[CLIP: ACTIVE - CLICK TO RESET]"
                } else {
                    "[CLIP: OK]"
                };
                let clip_color = if is_clipped {
                    egui::Color32::from_rgb(220, 45, 45)
                } else {
                    egui::Color32::from_rgb(40, 55, 45)
                };
                if ui
                    .add(
                        egui::Button::new(
                            egui::RichText::new(clip_text)
                                .monospace()
                                .strong()
                                .size(11.0)
                                .color(egui::Color32::WHITE),
                        )
                        .fill(clip_color),
                    )
                    .clicked()
                {
                    telemetry.clip_latched.store(false, Ordering::Relaxed);
                }

                let (bypass_text, bypass_fill, bypass_text_color, bypass_stroke) = if is_bypassed {
                    (
                        "[BYPASS: ON]",
                        egui::Color32::from_rgb(230, 150, 25),
                        egui::Color32::from_rgb(16, 17, 22),
                        egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(255, 220, 105)),
                    )
                } else {
                    (
                        "[BYPASS: OFF]",
                        egui::Color32::from_rgb(40, 44, 54),
                        egui::Color32::from_rgb(215, 220, 230),
                        egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(72, 78, 94)),
                    )
                };
                if ui
                    .add(
                        egui::Button::new(
                            egui::RichText::new(bypass_text)
                                .monospace()
                                .strong()
                                .size(11.0)
                                .color(bypass_text_color),
                        )
                        .fill(bypass_fill)
                        .stroke(bypass_stroke),
                    )
                    .on_hover_text("Soft-bypass all audio processing for A/B comparison")
                    .clicked()
                {
                    setter.begin_set_parameter(&params.bypass);
                    setter.set_parameter(&params.bypass, !is_bypassed);
                    setter.end_set_parameter(&params.bypass);
                }
            });
        });
        ui.add_space(4.0);
    });
}

fn draw_omore_punch_ui(
    egui_ctx: &egui::Context,
    setter: &ParamSetter,
    params: &Arc<OmorePunchParams>,
    telemetry: &Arc<MeterTelemetry>,
) {
    apply_omore_dark_theme(egui_ctx);

    let is_bypassed = params.bypass.value();
    let in_l = load_f32_relaxed(&telemetry.in_peak_l);
    let in_r = load_f32_relaxed(&telemetry.in_peak_r);
    let out_l = load_f32_relaxed(&telemetry.out_peak_l);
    let out_r = load_f32_relaxed(&telemetry.out_peak_r);
    let current_gr_db = load_f32_relaxed(&telemetry.current_gr_db);
    let max_gr_db = load_f32_relaxed(&telemetry.max_gr_db);
    let gain_match_db_raw = load_f32_relaxed(&telemetry.gain_match_db);
    let gain_match_db_display =
        if !gain_match_db_raw.is_finite() || gain_match_db_raw.abs() < 0.05 {
            0.0
        } else {
            gain_match_db_raw
        };

    draw_header_bar(
        egui_ctx,
        setter,
        params,
        telemetry,
        env!("CARGO_PKG_VERSION"),
        option_env!("OMORE_GIT_TAG").unwrap_or(""),
    );

    egui::CentralPanel::default().show(egui_ctx, |ui| {
        let panel_height = ui.available_height();
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = UI_COL_GAP;

                    // ================================================================
                    // LEFT COLUMN: COMPRESSOR, CLIPPER, PARALLEL MIX & DRUM BUS EQ
                    // ================================================================
                    ui.allocate_ui_with_layout(
                        egui::vec2(UI_LEFT_COL_WIDTH, panel_height),
                egui::Layout::top_down(egui::Align::Min),
                |left_col| {
                    left_col.set_width(UI_LEFT_COL_WIDTH);
                    if is_bypassed {
                        left_col.set_opacity(0.55);
                    }

                    left_col.group(|ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            egui::RichText::new("1. COMPRESSOR & ENVELOPE BALLISTICS")
                                .monospace()
                                .strong()
                                .color(egui::Color32::from_rgb(245, 185, 35)),
                        );
                        ui.separator();

                        let comp_knobs = [
                            (
                                &params.input_db,
                                "Input Drive",
                                0.5_f32,
                                -12.0_f32,
                                12.0_f32,
                                SslKnobColor::GainDrive,
                            ),
                            (
                                &params.threshold_db,
                                "Threshold",
                                0.5,
                                -40.0,
                                0.0,
                                SslKnobColor::Dynamics,
                            ),
                            (
                                &params.ratio,
                                "Ratio",
                                0.25,
                                1.0,
                                20.0,
                                SslKnobColor::Dynamics,
                            ),
                            (
                                &params.attack_ms,
                                "Attack",
                                0.5,
                                0.1,
                                100.0,
                                SslKnobColor::Envelope,
                            ),
                            (
                                &params.release_ms,
                                "Release",
                                5.0,
                                10.0,
                                500.0,
                                SslKnobColor::Envelope,
                            ),
                            (
                                &params.sc_hpf_hz,
                                "SC HPF",
                                5.0,
                                20.0,
                                250.0,
                                SslKnobColor::Filter,
                            ),
                            (
                                &params.makeup_db,
                                "Makeup Gain",
                                0.5,
                                -12.0,
                                24.0,
                                SslKnobColor::GainDrive,
                            ),
                        ];

                        let current_rel_mode = params.release_mode.value();
                        let is_auto_release = current_rel_mode != ReleaseMode::Manual;

                        for (row_idx, chunk) in comp_knobs.chunks(UI_KNOB_COLS_MAX).enumerate() {
                            if row_idx > 0 {
                                ui.add_space(UI_KNOB_GRID_SPACING_Y);
                            }
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = UI_KNOB_GRID_SPACING_X;
                                for &(param, label, step, min_val, max_val, color_family) in chunk {
                                    let auto_override =
                                        is_auto_release && std::ptr::eq(param, &params.release_ms);
                                    draw_ssl_knob_cell_ex(
                                        ui,
                                        setter,
                                        param,
                                        label,
                                        step,
                                        min_val,
                                        max_val,
                                        color_family,
                                        auto_override,
                                    );
                                }
                            });
                        }

                        ui.add_space(2.0);
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new("Release Mode:")
                                    .monospace()
                                    .strong(),
                            );
                            for (mode, text, hover) in [
                                (
                                    ReleaseMode::Manual,
                                    "[Manual]",
                                    "Use manual Release knob setting",
                                ),
                                (
                                    ReleaseMode::AutoTight,
                                    "[Auto Tight]",
                                    "Dual-stage Auto-Release: ~50 ms fast / ~600 ms slow",
                                ),
                                (
                                    ReleaseMode::AutoPunch,
                                    "[Auto Punch]",
                                    "Dual-stage Auto-Release: ~80 ms fast / ~800 ms slow",
                                ),
                                (
                                    ReleaseMode::AutoGlue,
                                    "[Auto Glue]",
                                    "Dual-stage Auto-Release: ~100 ms fast / ~1200 ms slow",
                                ),
                            ] {
                                let active = current_rel_mode == mode;
                                let fill = if active {
                                    egui::Color32::from_rgb(195, 125, 20)
                                } else {
                                    egui::Color32::from_rgb(45, 48, 58)
                                };
                                if ui
                                    .add(
                                        egui::Button::new(
                                            egui::RichText::new(text).monospace().strong(),
                                        )
                                        .fill(fill),
                                    )
                                    .on_hover_text(hover)
                                    .clicked()
                                {
                                    setter.begin_set_parameter(&params.release_mode);
                                    setter.set_parameter(&params.release_mode, mode);
                                    setter.end_set_parameter(&params.release_mode);
                                }
                            }
                        });

                        ui.add_space(2.0);
                        ui.horizontal(|ui| {
                            if ui
                                .button(
                                    egui::RichText::new("[Punch 3ms / 80ms]")
                                        .monospace()
                                        .strong(),
                                )
                                .on_hover_text(
                                    "Set Omore Sampler signature Drum Bus Attack (3.0 ms), Manual Release (80.0 ms), and Release Mode to Manual",
                                )
                                .clicked()
                            {
                                setter.begin_set_parameter(&params.attack_ms);
                                setter.set_parameter(&params.attack_ms, 3.0);
                                setter.end_set_parameter(&params.attack_ms);

                                setter.begin_set_parameter(&params.release_ms);
                                setter.set_parameter(&params.release_ms, 80.0);
                                setter.end_set_parameter(&params.release_ms);

                                setter.begin_set_parameter(&params.release_mode);
                                setter.set_parameter(&params.release_mode, ReleaseMode::Manual);
                                setter.end_set_parameter(&params.release_mode);
                            }

                            if ui
                                .button(
                                    egui::RichText::new("[Snare Safe 200Hz]")
                                        .monospace()
                                        .strong(),
                                )
                                .on_hover_text(
                                    "Set Sidechain HPF to 200.0 Hz so Kick and Snare body (up to 200 Hz) do not pump the Drum Bus",
                                )
                                .clicked()
                            {
                                setter.begin_set_parameter(&params.sc_hpf_hz);
                                setter.set_parameter(&params.sc_hpf_hz, 200.0);
                                setter.end_set_parameter(&params.sc_hpf_hz);
                            }

                            let auto_mk = params.auto_makeup.value();
                            let auto_label = if auto_mk {
                                "[Auto Makeup: ON]"
                            } else {
                                "[Auto Makeup: OFF]"
                            };
                            let auto_fill = if auto_mk {
                                egui::Color32::from_rgb(195, 125, 20)
                            } else {
                                egui::Color32::from_rgb(45, 48, 58)
                            };
                            if ui
                                .add(
                                    egui::Button::new(
                                        egui::RichText::new(auto_label).monospace().strong(),
                                    )
                                    .fill(auto_fill),
                                )
                                .on_hover_text(
                                    "Enable 35% automatic threshold/ratio gain compensation from Omore Sampler",
                                )
                                .clicked()
                            {
                                setter.begin_set_parameter(&params.auto_makeup);
                                setter.set_parameter(&params.auto_makeup, !auto_mk);
                                setter.end_set_parameter(&params.auto_makeup);
                            }
                        });
                    });

                    left_col.add_space(6.0);

                    left_col.group(|ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            egui::RichText::new("2. OUTPUT CLIPPER & PARALLEL MIX")
                                .monospace()
                                .strong()
                                .color(egui::Color32::from_rgb(245, 185, 35)),
                        );
                        ui.separator();

                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new("Clipper Mode:")
                                    .monospace()
                                    .strong(),
                            );
                            let current_mode = params.clipper_mode.value();
                            for (mode, text) in [
                                (ClipperMode::SoftClip, "[Soft Clip]"),
                                (ClipperMode::HardClip, "[Hard Clip]"),
                                (ClipperMode::Bypass, "[Bypass]"),
                            ] {
                                let active = current_mode == mode;
                                let fill = if active {
                                    egui::Color32::from_rgb(195, 125, 20)
                                } else {
                                    egui::Color32::from_rgb(45, 48, 58)
                                };
                                if ui
                                    .add(
                                        egui::Button::new(
                                            egui::RichText::new(text).monospace().strong(),
                                        )
                                        .fill(fill),
                                    )
                                    .clicked()
                                {
                                    setter.begin_set_parameter(&params.clipper_mode);
                                    setter.set_parameter(&params.clipper_mode, mode);
                                    setter.end_set_parameter(&params.clipper_mode);
                                }
                            }
                        });

                        ui.add_space(2.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = UI_KNOB_GRID_SPACING_X;
                            draw_ssl_knob_cell(
                                ui,
                                setter,
                                &params.ceiling_db,
                                "Clip Ceiling",
                                0.25,
                                -6.0,
                                0.0,
                                SslKnobColor::ClipperMix,
                            );
                            draw_ssl_knob_cell(
                                ui,
                                setter,
                                &params.mix_pct,
                                "Mix Dry/Wet",
                                5.0,
                                0.0,
                                100.0,
                                SslKnobColor::ClipperMix,
                            );
                            ui.add_space(6.0);
                            ui.vertical(|ui| {
                                ui.add_space(6.0);
                                ui.label(
                                    egui::RichText::new("Oversampling:")
                                        .monospace()
                                        .strong(),
                                );
                                ui.add_space(4.0);
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0;
                                    let current_os = params.oversampling.value();
                                    for (os_mode, text) in [
                                        (Oversampling::Off, "[1x]"),
                                        (Oversampling::X2, "[2x]"),
                                        (Oversampling::X4, "[4x]"),
                                    ] {
                                        let active = current_os == os_mode;
                                        let fill = if active {
                                            egui::Color32::from_rgb(195, 125, 20)
                                        } else {
                                            egui::Color32::from_rgb(45, 48, 58)
                                        };
                                        if ui
                                            .add(
                                                egui::Button::new(
                                                    egui::RichText::new(text).monospace().strong(),
                                                )
                                                .fill(fill),
                                            )
                                            .clicked()
                                        {
                                            setter.begin_set_parameter(&params.oversampling);
                                            setter.set_parameter(&params.oversampling, os_mode);
                                            setter.end_set_parameter(&params.oversampling);
                                        }
                                    }
                                });
                                ui.add_space(6.0);
                                let latency_spl = params.oversampling.value().latency_samples();
                                ui.label(
                                    egui::RichText::new(format!("Latency: {} spl", latency_spl))
                                        .monospace()
                                        .size(11.0)
                                        .color(egui::Color32::from_rgb(165, 172, 188)),
                                );
                            });
                        });
                    });

                    left_col.add_space(6.0);

                    left_col.group(|ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            egui::RichText::new("3. DRUM BUS EQ")
                                .monospace()
                                .strong()
                                .color(egui::Color32::from_rgb(245, 185, 35)),
                        );
                        ui.separator();

                        let eq_knobs = [
                            (&params.eq_low_cut_hz, "Low Cut", 5.0_f32, 20.0_f32, 160.0_f32),
                            (&params.eq_mid_cut_db, "500Hz Cut", 0.5_f32, -12.0_f32, 0.0_f32),
                            (
                                &params.eq_high_shelf_db,
                                "High Shelf",
                                0.5_f32,
                                -6.0_f32,
                                12.0_f32,
                            ),
                        ];
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = UI_KNOB_GRID_SPACING_X;
                            for &(param, label, step, min_val, max_val) in &eq_knobs {
                                draw_ssl_knob_cell(
                                    ui,
                                    setter,
                                    param,
                                    label,
                                    step,
                                    min_val,
                                    max_val,
                                    SslKnobColor::Filter,
                                );
                            }
                        });
                    });
                },
            );

            // ================================================================
            // RIGHT COLUMN: GAIN REDUCTION & STEREO IN/OUT METERS
            // ================================================================
            ui.allocate_ui_with_layout(
                egui::vec2(UI_RIGHT_COL_WIDTH, panel_height),
                egui::Layout::top_down(egui::Align::Min),
                |right_col| {
                    right_col.set_width(UI_RIGHT_COL_WIDTH);

                    right_col.group(|ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            egui::RichText::new("4. GAIN REDUCTION & STEREO BUS METERING")
                                .monospace()
                                .strong()
                                .color(egui::Color32::from_rgb(245, 185, 35)),
                        );
                        ui.separator();

                        // Large ASCII Digital Readouts for Instant GR and Peak GR Hold
                        ui.horizontal(|ui| {
                            ui.group(|ui| {
                                ui.vertical(|ui| {
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "GR: -{:04.1} dB",
                                            current_gr_db
                                        ))
                                        .monospace()
                                        .strong()
                                        .size(20.0)
                                        .color(egui::Color32::from_rgb(250, 195, 40)),
                                    );
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "Max GR: -{:04.1} dB",
                                            max_gr_db
                                        ))
                                        .monospace()
                                        .strong()
                                        .size(15.0)
                                        .color(egui::Color32::from_rgb(255, 125, 65)),
                                    );
                                });
                            });

                            ui.vertical(|ui| {
                                if ui
                                    .add_sized(
                                        [112.0, 32.0],
                                        egui::Button::new(
                                            egui::RichText::new("[Reset Peak]")
                                                .monospace()
                                                .strong(),
                                        ),
                                    )
                                    .on_hover_text(
                                        "Reset Max Gain Reduction Hold and Clipper Latch",
                                    )
                                    .clicked()
                                {
                                    telemetry.reset_peaks();
                                }
                            });
                        });

                        ui.add_space(4.0);
                        ui.scope(|ui| {
                            if is_bypassed {
                                ui.set_opacity(0.55);
                            }
                            ui.horizontal(|ui| {
                                let gain_match_on = params.gain_match.value();
                                let gm_label = if gain_match_on {
                                    "[Gain Match: ON]"
                                } else {
                                    "[Gain Match: OFF]"
                                };
                                let gm_fill = if gain_match_on {
                                    egui::Color32::from_rgb(195, 125, 20)
                                } else {
                                    egui::Color32::from_rgb(45, 48, 58)
                                };
                                if ui
                                    .add_sized(
                                        [158.0, 24.0],
                                        egui::Button::new(
                                            egui::RichText::new(gm_label).monospace().strong(),
                                        )
                                        .fill(gm_fill),
                                    )
                                    .on_hover_text(
                                        "Match post-processing output RMS volume to raw input level",
                                    )
                                    .clicked()
                                {
                                    setter.begin_set_parameter(&params.gain_match);
                                    setter.set_parameter(&params.gain_match, !gain_match_on);
                                    setter.end_set_parameter(&params.gain_match);
                                }

                                ui.add_space(6.0);
                                let trim_color = if gain_match_on {
                                    egui::Color32::from_rgb(245, 185, 35)
                                } else {
                                    egui::Color32::from_rgb(145, 150, 162)
                                };
                                ui.label(
                                    egui::RichText::new(format!(
                                        "Trim: {:+.1} dB",
                                        gain_match_db_display
                                    ))
                                    .monospace()
                                    .strong()
                                    .size(13.5)
                                    .color(trim_color),
                                );
                            });
                        });

                        ui.add_space(6.0);

                        // Vertical Meters Row: In L/R, Out L/R, and Reaper-Style Top-Down GR Bar
                        ui.horizontal(|ui| {
                            ui.add_space(8.0);
                            draw_vertical_level_meter(ui, "In L/R", in_l, in_r, UI_METER_HEIGHT);
                            ui.add_space(18.0);
                            draw_reaper_style_gr_meter(
                                ui,
                                current_gr_db,
                                max_gr_db,
                                UI_METER_HEIGHT,
                            );
                            ui.add_space(18.0);
                            draw_vertical_level_meter(ui, "Out L/R", out_l, out_r, UI_METER_HEIGHT);
                        });
                    });
                },
            );
                });
            });
    });

    // Request continuous 60 FPS repaint for smooth metering while editor is open
    egui_ctx.request_repaint();
}

// ----------------------------------------------------------------------------
// CLAP and VST3 Format Exports
// ----------------------------------------------------------------------------

impl ClapPlugin for OmorePunch {
    const CLAP_ID: &'static str = "local.omore-audio.omore-punch";
    const CLAP_DESCRIPTION: Option<&'static str> =
        Some("Stereo Drum Bus Parallel Compressor and Clipper");
    const CLAP_MANUAL_URL: Option<&'static str> = Some(Self::URL);
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] = &[
        ClapFeature::AudioEffect,
        ClapFeature::Compressor,
        ClapFeature::Limiter,
        ClapFeature::Distortion,
        ClapFeature::Stereo,
    ];
}

impl Vst3Plugin for OmorePunch {
    const VST3_CLASS_ID: [u8; 16] = *b"OmorePunchBusV01";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[
        Vst3SubCategory::Fx,
        Vst3SubCategory::Dynamics,
        Vst3SubCategory::Distortion,
        Vst3SubCategory::Stereo,
    ];
}

mod clap {
    #![warn(unsafe_op_in_unsafe_fn)]
    #![warn(clippy::undocumented_unsafe_blocks)]

    use super::{
        take_created_telemetry_or_fallback, take_last_created_telemetry, MeterTelemetry, OmorePunch,
    };
    use nih_plug::wrapper::clap::{
        clap_host, clap_plugin, clap_plugin_descriptor, clap_plugin_entry, clap_plugin_factory,
        PluginDescriptor, Wrapper as ClapWrapper, CLAP_PLUGIN_FACTORY_ID, CLAP_VERSION,
    };
    use nih_plug::wrapper::setup_logger;
    use std::ffi::{c_char, c_void, CStr};
    use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};
    use std::sync::{Arc, OnceLock};

    const CLAP_EXT_GAIN_ADJUSTMENT_METERING: &CStr = c"clap.gain-adjustment-metering/0";
    const CLAP_EXT_STATE: &CStr = c"clap.state";
    const CLAP_EXT_PARAMS: &CStr = c"clap.params";
    const CLAP_PARAM_RESCAN_VALUES: u32 = 1 << 0;

    #[repr(C)]
    pub struct ClapPluginGainAdjustmentMetering {
        pub get: Option<unsafe extern "C" fn(plugin: *const clap_plugin) -> f64>,
    }

    #[repr(C)]
    pub struct ClapPluginState {
        pub save: Option<
            unsafe extern "C" fn(plugin: *const clap_plugin, stream: *const c_void) -> bool,
        >,
        pub load: Option<
            unsafe extern "C" fn(plugin: *const clap_plugin, stream: *const c_void) -> bool,
        >,
    }

    #[repr(C)]
    pub struct ClapHostParams {
        pub rescan: Option<unsafe extern "C" fn(host: *const clap_host, flags: u32)>,
        pub clear: Option<unsafe extern "C" fn(host: *const clap_host, param_id: u32, flags: u32)>,
        pub request_flush: Option<unsafe extern "C" fn(host: *const clap_host)>,
    }

    static CLAP_GAIN_ADJUSTMENT_METERING: ClapPluginGainAdjustmentMetering =
        ClapPluginGainAdjustmentMetering {
            get: Some(clap_gain_adjustment_get),
        };

    static CLAP_STATE: ClapPluginState = ClapPluginState {
        save: Some(clap_state_save),
        load: Some(clap_state_load),
    };

    #[repr(C)]
    struct ClapGainReductionBox {
        // Must remain the first field so `*const clap_plugin` casts cleanly to `*mut Self`.
        plugin: clap_plugin,
        host: *const clap_host,
        inner_destroy: Option<unsafe extern "C" fn(plugin: *const clap_plugin)>,
        inner_deactivate: Option<unsafe extern "C" fn(plugin: *const clap_plugin)>,
        inner_stop_processing: Option<unsafe extern "C" fn(plugin: *const clap_plugin)>,
        inner_reset: Option<unsafe extern "C" fn(plugin: *const clap_plugin)>,
        inner_get_extension: Option<
            unsafe extern "C" fn(plugin: *const clap_plugin, id: *const c_char) -> *const c_void,
        >,
        inner_state: AtomicPtr<ClapPluginState>,
        rescanning_state: AtomicBool,
        telemetry: Arc<MeterTelemetry>,
    }

    const _: () = assert!(std::mem::offset_of!(ClapGainReductionBox, plugin) == 0);

    fn plugin_descriptor() -> &'static PluginDescriptor {
        static DESCRIPTOR: OnceLock<PluginDescriptor> = OnceLock::new();
        DESCRIPTOR.get_or_init(PluginDescriptor::for_plugin::<OmorePunch>)
    }

    #[cfg(test)]
    pub unsafe fn test_telemetry(plugin: *const clap_plugin) -> Arc<MeterTelemetry> {
        // SAFETY: Caller passes a live pointer returned by `clap_create_plugin`, which
        // retains full allocation provenance over `#[repr(C)] ClapGainReductionBox`
        // (with `plugin` at offset 0).
        let boxed = unsafe { &*(plugin as *const ClapGainReductionBox) };
        boxed.telemetry.clone()
    }

    unsafe extern "C" fn clap_gain_adjustment_get(plugin: *const clap_plugin) -> f64 {
        if plugin.is_null() {
            return 0.0;
        }
        // SAFETY: `plugin` is non-null and was allocated by `clap_create_plugin` with
        // full provenance over `ClapGainReductionBox` (`plugin` at offset 0).
        // Per CLAP `[audio-thread]` contract, this only performs a lock-free atomic read.
        let boxed = unsafe { &*(plugin as *const ClapGainReductionBox) };
        boxed.telemetry.host_gain_reduction_db()
    }

    unsafe extern "C" fn clap_state_save(
        plugin: *const clap_plugin,
        stream: *const c_void,
    ) -> bool {
        if plugin.is_null() || stream.is_null() {
            return false;
        }
        // SAFETY: `plugin` is a live `ClapGainReductionBox` from `clap_create_plugin`.
        let boxed = unsafe { &*(plugin as *const ClapGainReductionBox) };
        let inner_state = boxed.inner_state.load(Ordering::Acquire);
        if inner_state.is_null() {
            return false;
        }
        // SAFETY: `inner_state` was captured from nih-plug's static `clap.state` extension
        // in `clap_get_extension` and published with Release/Acquire ordering; `stream` is
        // a valid host output stream per CLAP `[main-thread]` contract.
        if let Some(save) = unsafe { (*inner_state).save } {
            // SAFETY: Delegating directly to nih-plug's state `save` with the original
            // `plugin` and `stream` pointers.
            unsafe { save(plugin, stream) }
        } else {
            false
        }
    }

    unsafe extern "C" fn clap_state_load(
        plugin: *const clap_plugin,
        stream: *const c_void,
    ) -> bool {
        if plugin.is_null() || stream.is_null() {
            return false;
        }
        // SAFETY: `plugin` is a live `ClapGainReductionBox` from `clap_create_plugin`.
        let boxed = unsafe { &*(plugin as *const ClapGainReductionBox) };
        let inner_state = boxed.inner_state.load(Ordering::Acquire);
        if inner_state.is_null() {
            return false;
        }
        // SAFETY: `inner_state` is a non-null static `ClapPluginState` from nih-plug.
        let Some(load) = (unsafe { (*inner_state).load }) else {
            return false;
        };

        // SAFETY: Delegating to nih-plug's `[main-thread]` `clap.state::load` callback
        // with the valid `plugin` and `stream` pointers supplied by the host.
        let loaded = unsafe { load(plugin, stream) };
        if loaded {
            // Ensure transient metering resets even if the plugin has not been activated yet.
            boxed.telemetry.clear_lifecycle_telemetry();
            boxed.telemetry.reset_peaks();

            if !boxed.rescanning_state.swap(true, Ordering::AcqRel) {
                if !boxed.host.is_null() {
                    // SAFETY: `boxed.host` outlives the plugin instance per CLAP contract,
                    // and `clap_state_load` runs on `[main-thread]`, where querying
                    // `clap.params` and calling `rescan` are permitted.
                    unsafe {
                        if let Some(get_host_ext) = (*boxed.host).get_extension {
                            let host_params = get_host_ext(boxed.host, CLAP_EXT_PARAMS.as_ptr())
                                as *const ClapHostParams;
                            if !host_params.is_null() {
                                if let Some(rescan) = (*host_params).rescan {
                                    rescan(boxed.host, CLAP_PARAM_RESCAN_VALUES);
                                }
                            }
                        }
                    }
                }
                boxed.rescanning_state.store(false, Ordering::Release);
            }
        }
        loaded
    }

    unsafe extern "C" fn clap_destroy(plugin: *const clap_plugin) {
        if plugin.is_null() {
            return;
        }
        // Forward the full-provenance `plugin` pointer to `inner_destroy` before
        // reclaiming exclusive ownership with `Box::from_raw`, matching all other
        // proxy callbacks and avoiding an active `Unique` borrow during `inner_destroy`.
        // SAFETY: Per CLAP `[main-thread]` lifecycle contract, `destroy` is called once
        // as the final operation on `plugin`. `plugin` has full allocation provenance
        // from `Box::into_raw` in `clap_create_plugin`. `inner_destroy` reclaims the
        // `Arc<ClapWrapper<OmorePunch>>` stored in `plugin.plugin_data`, after which
        // `Box::from_raw` frees the `ClapGainReductionBox` allocation itself.
        unsafe {
            let inner_destroy = (*(plugin as *const ClapGainReductionBox)).inner_destroy;
            if let Some(destroy) = inner_destroy {
                destroy(plugin);
            }
            drop(Box::from_raw(plugin as *mut ClapGainReductionBox));
        }
    }

    unsafe extern "C" fn clap_deactivate(plugin: *const clap_plugin) {
        if plugin.is_null() {
            return;
        }
        // SAFETY: `plugin` is a live `ClapGainReductionBox` from `clap_create_plugin`.
        let boxed = unsafe { &*(plugin as *const ClapGainReductionBox) };
        boxed.telemetry.clear_lifecycle_telemetry();
        if let Some(deactivate) = boxed.inner_deactivate {
            // SAFETY: Delegating `[main-thread]` `deactivate` to nih-plug with `plugin`.
            unsafe { deactivate(plugin) };
        }
    }

    unsafe extern "C" fn clap_stop_processing(plugin: *const clap_plugin) {
        if plugin.is_null() {
            return;
        }
        // SAFETY: `plugin` is a live `ClapGainReductionBox` from `clap_create_plugin`;
        // `clear_live_meters()` performs only lock-free atomic stores (`[audio-thread]`).
        let boxed = unsafe { &*(plugin as *const ClapGainReductionBox) };
        boxed.telemetry.clear_live_meters();
        if let Some(stop_processing) = boxed.inner_stop_processing {
            // SAFETY: Delegating `[audio-thread]` `stop_processing` to nih-plug.
            unsafe { stop_processing(plugin) };
        }
    }

    unsafe extern "C" fn clap_reset(plugin: *const clap_plugin) {
        if plugin.is_null() {
            return;
        }
        // SAFETY: `plugin` is a live `ClapGainReductionBox` from `clap_create_plugin`;
        // `clear_lifecycle_telemetry()` performs only lock-free atomic stores (`[audio-thread]`).
        let boxed = unsafe { &*(plugin as *const ClapGainReductionBox) };
        boxed.telemetry.clear_lifecycle_telemetry();
        if let Some(reset) = boxed.inner_reset {
            // SAFETY: Delegating `[audio-thread]` `reset` to nih-plug.
            unsafe { reset(plugin) };
        }
    }

    unsafe extern "C" fn clap_get_extension(
        plugin: *const clap_plugin,
        id: *const c_char,
    ) -> *const c_void {
        if plugin.is_null() || id.is_null() {
            return std::ptr::null();
        }

        // SAFETY: Per CLAP `[thread-safe]` contract, non-null `id` is a valid
        // NUL-terminated C string for the duration of this call.
        let requested = unsafe { CStr::from_ptr(id) };
        if requested == CLAP_EXT_GAIN_ADJUSTMENT_METERING {
            return &CLAP_GAIN_ADJUSTMENT_METERING as *const ClapPluginGainAdjustmentMetering
                as *const c_void;
        }

        // SAFETY: `plugin` is a live `ClapGainReductionBox` from `clap_create_plugin`.
        let boxed = unsafe { &*(plugin as *const ClapGainReductionBox) };
        let Some(get_extension) = boxed.inner_get_extension else {
            return std::ptr::null();
        };

        // SAFETY: Delegating `get_extension` to nih-plug with valid `plugin` and `id`.
        let inner_ext = unsafe { get_extension(plugin, id) };
        if requested == CLAP_EXT_STATE && !inner_ext.is_null() {
            boxed
                .inner_state
                .store(inner_ext as *mut ClapPluginState, Ordering::Release);
            return &CLAP_STATE as *const ClapPluginState as *const c_void;
        }

        inner_ext
    }

    unsafe extern "C" fn clap_get_plugin_count(_factory: *const clap_plugin_factory) -> u32 {
        1
    }

    unsafe extern "C" fn clap_get_plugin_descriptor(
        _factory: *const clap_plugin_factory,
        index: u32,
    ) -> *const clap_plugin_descriptor {
        if index == 0 {
            plugin_descriptor().clap_plugin_descriptor()
        } else {
            std::ptr::null()
        }
    }

    unsafe extern "C" fn clap_create_plugin(
        _factory: *const clap_plugin_factory,
        host: *const clap_host,
        plugin_id: *const c_char,
    ) -> *const clap_plugin {
        if host.is_null() || plugin_id.is_null() {
            return std::ptr::null();
        }

        // SAFETY: Non-null `plugin_id` is a valid NUL-terminated C string per CLAP contract.
        if unsafe { CStr::from_ptr(plugin_id) } != plugin_descriptor().clap_id() {
            return std::ptr::null();
        }

        // Clear any leftover entry on this thread before instantiating OmorePunch.
        let _ = take_last_created_telemetry();
        // SAFETY: `host` is non-null and valid for the plugin lifetime per CLAP contract.
        let wrapper = unsafe { ClapWrapper::<OmorePunch>::new(host) };
        let telemetry = take_created_telemetry_or_fallback("CLAP");

        let inner_ptr = wrapper.clap_plugin.as_ptr();
        // SAFETY: `wrapper` is alive with strong count 1 and owns a valid `clap_plugin`
        // table; nih-plug callbacks recover `wrapper` exclusively via `plugin_data`.
        let inner = unsafe { &*inner_ptr };

        let boxed = Box::new(ClapGainReductionBox {
            plugin: clap_plugin {
                desc: inner.desc,
                plugin_data: inner.plugin_data,
                init: inner.init,
                destroy: Some(clap_destroy),
                activate: inner.activate,
                deactivate: Some(clap_deactivate),
                start_processing: inner.start_processing,
                stop_processing: Some(clap_stop_processing),
                reset: Some(clap_reset),
                process: inner.process,
                get_extension: Some(clap_get_extension),
                on_main_thread: inner.on_main_thread,
            },
            host,
            inner_destroy: inner.destroy,
            inner_deactivate: inner.deactivate,
            inner_stop_processing: inner.stop_processing,
            inner_reset: inner.reset,
            inner_get_extension: inner.get_extension,
            inner_state: AtomicPtr::new(std::ptr::null_mut()),
            rescanning_state: AtomicBool::new(false),
            telemetry,
        });

        // Wrapper Arc ownership transfers into `plugin.plugin_data` (same raw pointer)
        // and is reclaimed via `Arc::from_raw` inside `inner_destroy` when `clap_destroy` runs.
        let _ = Arc::into_raw(wrapper);

        // Cast directly from Box::into_raw so the returned pointer preserves full
        // allocation provenance across ClapGainReductionBox for callbacks and Box::from_raw.
        Box::into_raw(boxed) as *const clap_plugin
    }

    static CLAP_FACTORY: clap_plugin_factory = clap_plugin_factory {
        get_plugin_count: Some(clap_get_plugin_count),
        get_plugin_descriptor: Some(clap_get_plugin_descriptor),
        create_plugin: Some(clap_create_plugin),
    };

    unsafe extern "C" fn clap_init(_plugin_path: *const c_char) -> bool {
        setup_logger();
        true
    }

    unsafe extern "C" fn clap_deinit() {}

    unsafe extern "C" fn clap_get_factory(factory_id: *const c_char) -> *const c_void {
        if factory_id.is_null() {
            return std::ptr::null();
        }
        // SAFETY: Non-null `factory_id` is a valid NUL-terminated C string per CLAP contract.
        if unsafe { CStr::from_ptr(factory_id) } == CLAP_PLUGIN_FACTORY_ID {
            &CLAP_FACTORY as *const clap_plugin_factory as *const c_void
        } else {
            std::ptr::null()
        }
    }

    #[no_mangle]
    #[used]
    pub static clap_entry: clap_plugin_entry = clap_plugin_entry {
        clap_version: CLAP_VERSION,
        init: Some(clap_init),
        deinit: Some(clap_deinit),
        get_factory: Some(clap_get_factory),
    };
}

mod vst3 {
    #![allow(non_snake_case)]
    #![warn(clippy::undocumented_unsafe_blocks)]

    use super::{
        take_created_telemetry_or_fallback, take_last_created_telemetry, MeterTelemetry, OmorePunch,
    };
    use nih_plug::wrapper::setup_logger;
    use nih_plug::wrapper::vst3::{vst3_sys, PluginInfo, Wrapper as Vst3Wrapper};
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex, OnceLock};
    use vst3_sys as vst3_com;
    use vst3_sys::base::{
        kInvalidArgument, kNoInterface, kResultOk, tresult, FIDString, IBStream, IPluginBase,
        IPluginFactory, IPluginFactory2, IPluginFactory3, IUnknown, PClassInfo, PClassInfo2,
        PClassInfoW, PFactoryInfo, TBool,
    };
    use vst3_sys::utils::SharedVstPtr;
    use vst3_sys::vst::{
        BusDirection, BusInfo, CtrlNumber, IAudioProcessor, IComponent, IComponentHandler,
        IEditController, IMidiMapping, INoteExpressionController, IProcessContextRequirements,
        IUnitInfo, IoMode, MediaType, NoteExpressionTypeInfo, ParamID, ParameterInfo,
        ProcessData, ProcessSetup, ProgramListInfo, RestartFlags, RoutingInfo, SpeakerArrangement,
        TChar, UnitInfo,
    };
    use vst3_sys::{com_interface, IID, VstPtr, VST3};

    struct ComponentHandlerPtr(VstPtr<dyn IComponentHandler>);
    // SAFETY: Mirrors nih-plug's Send/Sync wrapper around `VstPtr` (`wrapper/vst3/util.rs`).
    // Access is serialized by `Vst3GainReductionProxy::component_handler` (`Mutex`).
    // Active calls into the host (`restart_component`) occur only on UI/main-thread
    // `IComponent::set_state`, while clearing the slot in `terminate()` or `Drop`
    // (whichever host thread executes the final COM `release()`) only invokes
    // thread-safe COM `IUnknown::Release`. Never touched on the audio thread.
    unsafe impl Send for ComponentHandlerPtr {}
    // SAFETY: See `Send` impl above; shared references only touch the pointer under `Mutex`.
    unsafe impl Sync for ComponentHandlerPtr {}

    #[cfg(test)]
    thread_local! {
        static TEST_LAST_VST3_TELEMETRY: std::cell::RefCell<Option<Arc<MeterTelemetry>>> =
            const { std::cell::RefCell::new(None) };
    }

    #[cfg(test)]
    pub fn take_test_vst3_telemetry() -> Option<Arc<MeterTelemetry>> {
        TEST_LAST_VST3_TELEMETRY.with(|slot| slot.borrow_mut().take())
    }

    #[com_interface("8E3C292C-9592-4F9D-B259-0B1E100E4198")]
    pub trait IGainReductionInfo: IUnknown {
        unsafe fn get_gain_reduction_value_in_db(&self) -> f64;
    }

    // COM proxy wrapping nih-plug's `Vst3Wrapper<OmorePunch>` to expose
    // `PreSonus::IGainReductionInfo` and host resynchronization after `set_state`.
    // Invariants:
    // - `inner` holds the sole initial COM reference created via `Box::into_raw(Vst3Wrapper::new())`
    //   and stays non-null and valid until `Drop` calls `(*self.inner).release()`.
    // - `component_handler` is serialized by a `Mutex` (never touched on the audio thread),
    //   unlocked before calling `restart_component` on UI/main-thread `set_state`, and
    //   cleared in `terminate()` / `Drop` (relying on thread-safe COM `IUnknown::Release`).
    // - `telemetry` is lock-free and safe to read/write across audio, UI, and metering threads.
    #[VST3(implements(
        IComponent,
        IEditController,
        IAudioProcessor,
        IMidiMapping,
        INoteExpressionController,
        IProcessContextRequirements,
        IUnitInfo,
        IGainReductionInfo
    ))]
    struct Vst3GainReductionProxy {
        inner: *mut Vst3Wrapper<OmorePunch>,
        telemetry: Arc<MeterTelemetry>,
        component_handler: Mutex<Option<ComponentHandlerPtr>>,
        restarting_params: AtomicBool,
    }

    impl Vst3GainReductionProxy {
        fn clear_component_handler(&self) {
            if let Ok(mut guard) = self.component_handler.lock() {
                *guard = None;
            }
        }

        fn notify_param_values_changed(&self) {
            if self.restarting_params.swap(true, Ordering::AcqRel) {
                return;
            }
            let handler = self
                .component_handler
                .lock()
                .ok()
                .and_then(|guard| guard.as_ref().map(|entry| entry.0.clone()));
            if let Some(handler) = handler {
                // SAFETY: `handler` is an owned COM `VstPtr` cloned while holding the Mutex
                // and called after releasing the lock, on the UI/main thread (`IComponent::set_state`),
                // guarded against recursion by `restarting_params`.
                unsafe {
                    handler.restart_component(RestartFlags::kParamValuesChanged as i32);
                }
            }
            self.restarting_params.store(false, Ordering::Release);
        }
    }

    impl Drop for Vst3GainReductionProxy {
        fn drop(&mut self) {
            #[cfg(test)]
            assert_eq!(
                self.__refcnt.load(Ordering::Acquire),
                0,
                "Vst3GainReductionProxy dropped directly without IUnknown::release(); vst3-com vtables would leak"
            );
            self.clear_component_handler();
            // SAFETY: `self.inner` was created via `Box::into_raw(Vst3Wrapper::new())` with
            // COM refcount 1 and is owned exclusively by this proxy. Releasing once here
            // frees the inner wrapper and its vtables; nulling prevents any double release.
            unsafe {
                if !self.inner.is_null() {
                    (*self.inner).release();
                    self.inner = std::ptr::null_mut();
                }
            }
        }
    }

    // SAFETY (all COM forwarding impls below: `IPluginBase`, `IComponent`, `IEditController`,
    // `IAudioProcessor`, `IMidiMapping`, `INoteExpressionController`,
    // `IProcessContextRequirements`, `IUnitInfo`):
    // `self.inner` is non-null and points to a live `Vst3Wrapper<OmorePunch>` for the entire
    // COM lifetime of `Vst3GainReductionProxy` (released only inside `Drop`). Each method
    // forwards host pointers and VST3 thread contracts 1:1 to `self.inner`; telemetry updates
    // are lock-free atomics, and `component_handler` / `restart_component` run only on UI/main
    // thread lifecycle methods (`set_component_handler`, `set_state`, `terminate`).
    impl IPluginBase for Vst3GainReductionProxy {
        unsafe fn initialize(&self, context: *mut c_void) -> tresult {
            (*self.inner).initialize(context)
        }

        unsafe fn terminate(&self) -> tresult {
            self.telemetry.clear_lifecycle_telemetry();
            self.clear_component_handler();
            (*self.inner).terminate()
        }
    }

    impl IComponent for Vst3GainReductionProxy {
        unsafe fn get_controller_class_id(&self, tuid: *mut IID) -> tresult {
            (*self.inner).get_controller_class_id(tuid)
        }

        unsafe fn set_io_mode(&self, mode: IoMode) -> tresult {
            (*self.inner).set_io_mode(mode)
        }

        unsafe fn get_bus_count(&self, type_: MediaType, dir: BusDirection) -> i32 {
            (*self.inner).get_bus_count(type_, dir)
        }

        unsafe fn get_bus_info(
            &self,
            type_: MediaType,
            dir: BusDirection,
            index: i32,
            info: *mut BusInfo,
        ) -> tresult {
            (*self.inner).get_bus_info(type_, dir, index, info)
        }

        unsafe fn get_routing_info(
            &self,
            in_info: *mut RoutingInfo,
            out_info: *mut RoutingInfo,
        ) -> tresult {
            (*self.inner).get_routing_info(in_info, out_info)
        }

        unsafe fn activate_bus(
            &self,
            type_: MediaType,
            dir: BusDirection,
            index: i32,
            state: TBool,
        ) -> tresult {
            (*self.inner).activate_bus(type_, dir, index, state)
        }

        unsafe fn set_active(&self, state: TBool) -> tresult {
            if state == 0 {
                self.telemetry.clear_lifecycle_telemetry();
            }
            (*self.inner).set_active(state)
        }

        unsafe fn set_state(&self, state: SharedVstPtr<dyn IBStream>) -> tresult {
            let result = <Vst3Wrapper<OmorePunch> as IComponent>::set_state(&*self.inner, state);
            if result == kResultOk {
                // Ensure transient metering resets even when loaded before activation.
                self.telemetry.clear_lifecycle_telemetry();
                self.telemetry.reset_peaks();
                self.notify_param_values_changed();
            }
            result
        }

        unsafe fn get_state(&self, state: SharedVstPtr<dyn IBStream>) -> tresult {
            <Vst3Wrapper<OmorePunch> as IComponent>::get_state(&*self.inner, state)
        }
    }

    impl IEditController for Vst3GainReductionProxy {
        unsafe fn set_component_state(&self, state: SharedVstPtr<dyn IBStream>) -> tresult {
            (*self.inner).set_component_state(state)
        }

        unsafe fn set_state(&self, state: SharedVstPtr<dyn IBStream>) -> tresult {
            <Vst3Wrapper<OmorePunch> as IEditController>::set_state(&*self.inner, state)
        }

        unsafe fn get_state(&self, state: SharedVstPtr<dyn IBStream>) -> tresult {
            <Vst3Wrapper<OmorePunch> as IEditController>::get_state(&*self.inner, state)
        }

        unsafe fn get_parameter_count(&self) -> i32 {
            (*self.inner).get_parameter_count()
        }

        unsafe fn get_parameter_info(
            &self,
            param_index: i32,
            info: *mut ParameterInfo,
        ) -> tresult {
            (*self.inner).get_parameter_info(param_index, info)
        }

        unsafe fn get_param_string_by_value(
            &self,
            id: u32,
            value_normalized: f64,
            string: *mut TChar,
        ) -> tresult {
            (*self.inner).get_param_string_by_value(id, value_normalized, string)
        }

        unsafe fn get_param_value_by_string(
            &self,
            id: u32,
            string: *const TChar,
            value_normalized: *mut f64,
        ) -> tresult {
            (*self.inner).get_param_value_by_string(id, string, value_normalized)
        }

        unsafe fn normalized_param_to_plain(&self, id: u32, value_normalized: f64) -> f64 {
            (*self.inner).normalized_param_to_plain(id, value_normalized)
        }

        unsafe fn plain_param_to_normalized(&self, id: u32, plain_value: f64) -> f64 {
            (*self.inner).plain_param_to_normalized(id, plain_value)
        }

        unsafe fn get_param_normalized(&self, id: u32) -> f64 {
            (*self.inner).get_param_normalized(id)
        }

        unsafe fn set_param_normalized(&self, id: u32, value: f64) -> tresult {
            (*self.inner).set_param_normalized(id, value)
        }

        unsafe fn set_component_handler(
            &self,
            handler: SharedVstPtr<dyn IComponentHandler>,
        ) -> tresult {
            let upgraded = handler.upgrade().map(ComponentHandlerPtr);
            if let Ok(mut guard) = self.component_handler.lock() {
                *guard = upgraded;
            }
            (*self.inner).set_component_handler(handler)
        }

        unsafe fn create_view(&self, name: FIDString) -> *mut c_void {
            (*self.inner).create_view(name)
        }
    }

    impl IAudioProcessor for Vst3GainReductionProxy {
        unsafe fn set_bus_arrangements(
            &self,
            inputs: *mut SpeakerArrangement,
            num_ins: i32,
            outputs: *mut SpeakerArrangement,
            num_outs: i32,
        ) -> tresult {
            (*self.inner).set_bus_arrangements(inputs, num_ins, outputs, num_outs)
        }

        unsafe fn get_bus_arrangement(
            &self,
            dir: BusDirection,
            index: i32,
            arr: *mut SpeakerArrangement,
        ) -> tresult {
            (*self.inner).get_bus_arrangement(dir, index, arr)
        }

        unsafe fn can_process_sample_size(&self, symbolic_sample_size: i32) -> tresult {
            (*self.inner).can_process_sample_size(symbolic_sample_size)
        }

        unsafe fn get_latency_samples(&self) -> u32 {
            (*self.inner).get_latency_samples()
        }

        unsafe fn setup_processing(&self, setup: *const ProcessSetup) -> tresult {
            (*self.inner).setup_processing(setup)
        }

        unsafe fn set_processing(&self, state: TBool) -> tresult {
            if state == 0 {
                self.telemetry.clear_live_meters();
            }
            (*self.inner).set_processing(state)
        }

        unsafe fn process(&self, data: *mut ProcessData) -> tresult {
            (*self.inner).process(data)
        }

        unsafe fn get_tail_samples(&self) -> u32 {
            (*self.inner).get_tail_samples()
        }
    }

    impl IMidiMapping for Vst3GainReductionProxy {
        unsafe fn get_midi_controller_assignment(
            &self,
            bus_index: i32,
            channel: i16,
            midi_cc_number: CtrlNumber,
            param_id: *mut ParamID,
        ) -> tresult {
            (*self.inner).get_midi_controller_assignment(bus_index, channel, midi_cc_number, param_id)
        }
    }

    impl INoteExpressionController for Vst3GainReductionProxy {
        unsafe fn get_note_expression_count(&self, bus_idx: i32, channel: i16) -> i32 {
            (*self.inner).get_note_expression_count(bus_idx, channel)
        }

        unsafe fn get_note_expression_info(
            &self,
            bus_idx: i32,
            channel: i16,
            note_expression_idx: i32,
            info: *mut NoteExpressionTypeInfo,
        ) -> tresult {
            (*self.inner).get_note_expression_info(bus_idx, channel, note_expression_idx, info)
        }

        unsafe fn get_note_expression_string_by_value(
            &self,
            bus_idx: i32,
            channel: i16,
            id: u32,
            value: f64,
            string: *mut TChar,
        ) -> tresult {
            (*self.inner).get_note_expression_string_by_value(bus_idx, channel, id, value, string)
        }

        unsafe fn get_note_expression_value_by_string(
            &self,
            bus_idx: i32,
            channel: i16,
            id: u32,
            string: *const TChar,
            value: *mut f64,
        ) -> tresult {
            (*self.inner).get_note_expression_value_by_string(bus_idx, channel, id, string, value)
        }
    }

    impl IProcessContextRequirements for Vst3GainReductionProxy {
        unsafe fn get_process_context_requirements(&self) -> u32 {
            (*self.inner).get_process_context_requirements()
        }
    }

    impl IUnitInfo for Vst3GainReductionProxy {
        unsafe fn get_unit_count(&self) -> i32 {
            (*self.inner).get_unit_count()
        }

        unsafe fn get_unit_info(&self, unit_index: i32, info: *mut UnitInfo) -> tresult {
            (*self.inner).get_unit_info(unit_index, info)
        }

        unsafe fn get_program_list_count(&self) -> i32 {
            (*self.inner).get_program_list_count()
        }

        unsafe fn get_program_list_info(
            &self,
            list_index: i32,
            info: *mut ProgramListInfo,
        ) -> tresult {
            (*self.inner).get_program_list_info(list_index, info)
        }

        unsafe fn get_program_name(
            &self,
            list_id: i32,
            program_index: i32,
            name: *mut u16,
        ) -> tresult {
            (*self.inner).get_program_name(list_id, program_index, name)
        }

        unsafe fn get_program_info(
            &self,
            list_id: i32,
            program_index: i32,
            attribute_id: *const u8,
            attribute_value: *mut u16,
        ) -> tresult {
            (*self.inner).get_program_info(list_id, program_index, attribute_id, attribute_value)
        }

        unsafe fn has_program_pitch_names(&self, id: i32, index: i32) -> tresult {
            (*self.inner).has_program_pitch_names(id, index)
        }

        unsafe fn get_program_pitch_name(
            &self,
            id: i32,
            index: i32,
            pitch: i16,
            name: *mut u16,
        ) -> tresult {
            (*self.inner).get_program_pitch_name(id, index, pitch, name)
        }

        unsafe fn get_selected_unit(&self) -> i32 {
            (*self.inner).get_selected_unit()
        }

        unsafe fn select_unit(&self, id: i32) -> tresult {
            (*self.inner).select_unit(id)
        }

        unsafe fn get_unit_by_bus(
            &self,
            type_: i32,
            dir: i32,
            bus_index: i32,
            channel: i32,
            unit_id: *mut i32,
        ) -> tresult {
            (*self.inner).get_unit_by_bus(type_, dir, bus_index, channel, unit_id)
        }

        unsafe fn set_unit_program_data(
            &self,
            list_or_unit: i32,
            program_idx: i32,
            data: SharedVstPtr<dyn IBStream>,
        ) -> tresult {
            (*self.inner).set_unit_program_data(list_or_unit, program_idx, data)
        }
    }

    impl IGainReductionInfo for Vst3GainReductionProxy {
        unsafe fn get_gain_reduction_value_in_db(&self) -> f64 {
            self.telemetry.host_gain_reduction_db()
        }
    }

    fn plugin_info() -> &'static PluginInfo {
        static INFO: OnceLock<PluginInfo> = OnceLock::new();
        INFO.get_or_init(PluginInfo::for_plugin::<OmorePunch>)
    }

    #[VST3(implements(IPluginFactory3))]
    struct Factory {
        info: &'static PluginInfo,
    }

    #[warn(unsafe_op_in_unsafe_fn)]
    impl IPluginFactory for Factory {
        unsafe fn get_factory_info(&self, info: *mut PFactoryInfo) -> tresult {
            if info.is_null() {
                return kInvalidArgument;
            }
            // SAFETY: Non-null `info` is writable for `PFactoryInfo` per VST3 contract.
            unsafe {
                *info = self.info.create_factory_info();
            }
            kResultOk
        }

        unsafe fn count_classes(&self) -> i32 {
            1
        }

        unsafe fn get_class_info(&self, index: i32, info: *mut PClassInfo) -> tresult {
            if index != 0 || info.is_null() {
                return kInvalidArgument;
            }
            // SAFETY: Non-null `info` is writable for `PClassInfo` per VST3 contract.
            unsafe {
                *info = self.info.create_class_info();
            }
            kResultOk
        }

        unsafe fn create_instance(
            &self,
            cid: *const IID,
            iid: *const IID,
            obj: *mut *mut c_void,
        ) -> tresult {
            if obj.is_null() {
                return kInvalidArgument;
            }
            // SAFETY: Non-null `obj` is a writable output pointer slot per VST3 contract.
            unsafe {
                *obj = std::ptr::null_mut();
            }

            if cid.is_null() || iid.is_null() {
                return kInvalidArgument;
            }
            // SAFETY: Non-null `cid` points to a readable `IID` per VST3 contract.
            if unsafe { (*cid).data } != *self.info.cid {
                return kNoInterface;
            }

            // Clear any unused entry on this thread before instantiating OmorePunch.
            let _ = take_last_created_telemetry();
            let inner = Box::into_raw(Vst3Wrapper::<OmorePunch>::new());
            let telemetry = take_created_telemetry_or_fallback("VST3");
            #[cfg(test)]
            let test_telemetry = telemetry.clone();

            // Transfer `Box` ownership to COM refcounting immediately via `Box::into_raw`
            // (`__refcnt == 1`). On success, `query_interface` bumps `__refcnt` to 2 and
            // `release()` brings it back to 1 (owned by `*obj`). On failure, `__refcnt`
            // stays 1 and `release()` decrements it to 0, freeing all 8 vst3-com vtables,
            // `self.inner` (via `Drop`), and the proxy allocation cleanly without leaving
            // a dangling `Box` on the stack.
            let proxy_ptr = Box::into_raw(Vst3GainReductionProxy::allocate(
                inner,
                telemetry,
                Mutex::new(None),
                AtomicBool::new(false),
            ));
            // SAFETY: `proxy_ptr` is freshly allocated (`__refcnt == 1`), `iid` and `obj`
            // were null-checked above, and `proxy_ptr` is never dereferenced after `release()`.
            let result = unsafe {
                let res = (*proxy_ptr).query_interface(&*iid, obj);
                (*proxy_ptr).release();
                res
            };
            if result == kResultOk {
                #[cfg(test)]
                TEST_LAST_VST3_TELEMETRY.with(|slot| {
                    *slot.borrow_mut() = Some(test_telemetry);
                });
                kResultOk
            } else {
                // SAFETY: Non-null `obj` remains writable; guarantee null output on failure.
                unsafe {
                    *obj = std::ptr::null_mut();
                }
                result
            }
        }
    }

    #[warn(unsafe_op_in_unsafe_fn)]
    impl IPluginFactory2 for Factory {
        unsafe fn get_class_info2(&self, index: i32, info: *mut PClassInfo2) -> tresult {
            if index != 0 || info.is_null() {
                return kInvalidArgument;
            }
            // SAFETY: Non-null `info` is writable for `PClassInfo2` per VST3 contract.
            unsafe {
                *info = self.info.create_class_info_2();
            }
            kResultOk
        }
    }

    #[warn(unsafe_op_in_unsafe_fn)]
    impl IPluginFactory3 for Factory {
        unsafe fn get_class_info_unicode(&self, index: i32, info: *mut PClassInfoW) -> tresult {
            if index != 0 || info.is_null() {
                return kInvalidArgument;
            }
            // SAFETY: Non-null `info` is writable for `PClassInfoW` per VST3 contract.
            unsafe {
                *info = self.info.create_class_info_unicode();
            }
            kResultOk
        }

        unsafe fn set_host_context(&self, _context: *mut c_void) -> tresult {
            kResultOk
        }
    }

    // Each call allocates a new COM `Factory` with refcount 1; ownership transfers to the
    // VST3 host via `Box::into_raw`, which frees it through `IUnknown::release()`.
    #[no_mangle]
    pub extern "system" fn GetPluginFactory() -> *mut c_void {
        Box::into_raw(Factory::allocate(plugin_info())) as *mut c_void
    }

    #[cfg(all(target_family = "unix", not(target_os = "macos")))]
    #[no_mangle]
    pub extern "C" fn ModuleEntry(_lib_handle: *mut c_void) -> bool {
        setup_logger();
        true
    }

    #[cfg(all(target_family = "unix", not(target_os = "macos")))]
    #[no_mangle]
    pub extern "C" fn ModuleExit() -> bool {
        true
    }

    #[cfg(target_os = "macos")]
    #[no_mangle]
    pub extern "C" fn bundleEntry(_bundle_ref: *mut c_void) -> bool {
        setup_logger();
        true
    }

    #[cfg(target_os = "macos")]
    #[no_mangle]
    pub extern "C" fn bundleExit() -> bool {
        true
    }

    #[cfg(target_os = "windows")]
    #[no_mangle]
    pub extern "system" fn InitDll() -> bool {
        setup_logger();
        true
    }

    #[cfg(target_os = "windows")]
    #[no_mangle]
    pub extern "system" fn ExitDll() -> bool {
        true
    }
}

// ============================================================================
// UNIT TESTS (cargo test)
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_compressor_stereo_linked_reduction() {
        let mut dsp = StereoPunchDsp::new(48000.0);
        let cfg = DspConfig {
            input_db: 0.0,
            threshold_db: -20.0,
            ratio: 4.0,
            attack_ms: 3.0,
            release_ms: 80.0,
            release_mode: ReleaseMode::Manual,
            sc_hpf_hz: 20.0,
            auto_makeup: false,
            makeup_db: 0.0,
            eq_low_cut_hz: 20.0,
            eq_mid_cut_db: 0.0,
            eq_high_shelf_db: 0.0,
            clipper_mode: ClipperMode::Bypass,
            oversampling: Oversampling::Off,
            ceiling_db: 0.0,
            mix_pct: 100.0,
            gain_match: false,
            bypass: false,
        };

        // Left channel is at 0.5 (-6.0206 dBFS), Right channel is at 0.1 (-20.0 dBFS).
        // Expected target GR = (-6.0206 - (-20.0)) * (1.0 - 0.25) = 10.48455 dB.
        let in_l = 0.5_f32;
        let in_r = 0.1_f32;
        let mut last = SampleOutput {
            out_l: 0.0,
            out_r: 0.0,
            gr_db: 0.0,
            clipped: false,
            gain_match_db: 0.0,
        };

        for _ in 0..4000 {
            last = dsp.process_sample(in_l, in_r, &cfg);
        }

        let expected_gr_db = (20.0 * in_l.log10() - cfg.threshold_db) * (1.0 - 1.0 / cfg.ratio);
        assert!(
            (last.gr_db - expected_gr_db).abs() < 0.05,
            "Expected GR ~ {:.3} dB, got {:.3} dB",
            expected_gr_db,
            last.gr_db
        );

        // Verify Stereo Link: L and R must be attenuated by the exact same linear gain factor
        let gain_l = last.out_l / in_l;
        let gain_r = last.out_r / in_r;
        assert!(
            (gain_l - gain_r).abs() < 1.0e-6,
            "Stereo link mismatch: gain_l={} vs gain_r={}",
            gain_l,
            gain_r
        );
        assert!(gain_l < 0.35, "Expected significant attenuation on both channels");
    }

    #[test]
    fn test_sidechain_hpf_kick_immunity() {
        let sample_rate = 48000.0_f32;
        let kick_freq_hz = 50.0_f32;
        let kick_amp = 0.8_f32;

        let mut dsp_unfiltered = StereoPunchDsp::new(sample_rate);
        let mut dsp_filtered = StereoPunchDsp::new(sample_rate);

        let cfg_unfiltered = DspConfig {
            input_db: 0.0,
            threshold_db: -18.0,
            ratio: 4.0,
            attack_ms: 3.0,
            release_ms: 80.0,
            release_mode: ReleaseMode::Manual,
            sc_hpf_hz: 20.0,
            auto_makeup: false,
            makeup_db: 0.0,
            eq_low_cut_hz: 20.0,
            eq_mid_cut_db: 0.0,
            eq_high_shelf_db: 0.0,
            clipper_mode: ClipperMode::Bypass,
            oversampling: Oversampling::Off,
            ceiling_db: 0.0,
            mix_pct: 100.0,
            gain_match: false,
            bypass: false,
        };

        let cfg_filtered = DspConfig {
            sc_hpf_hz: 150.0,
            ..cfg_unfiltered
        };

        let mut gr_unfiltered = 0.0_f32;
        let mut gr_filtered = 0.0_f32;
        let mut peak_out_unfiltered = 0.0_f32;
        let mut peak_out_filtered = 0.0_f32;

        let total_samples = 24000;
        for n in 0..total_samples {
            let phase = 2.0 * std::f32::consts::PI * kick_freq_hz * (n as f32) / sample_rate;
            let s = kick_amp * phase.sin();

            let out_u = dsp_unfiltered.process_sample(s, s, &cfg_unfiltered);
            let out_f = dsp_filtered.process_sample(s, s, &cfg_filtered);

            if n > total_samples / 2 {
                gr_unfiltered = gr_unfiltered.max(out_u.gr_db);
                gr_filtered = gr_filtered.max(out_f.gr_db);
                peak_out_unfiltered = peak_out_unfiltered.max(out_u.out_l.abs());
                peak_out_filtered = peak_out_filtered.max(out_f.out_l.abs());
            }
        }

        assert!(
            gr_filtered < gr_unfiltered - 4.0,
            "Expected SC HPF @ 150 Hz to significantly reduce Kick GR: gr_filtered={:.2} dB vs gr_unfiltered={:.2} dB",
            gr_filtered,
            gr_unfiltered
        );
        assert!(
            peak_out_filtered > peak_out_unfiltered * 1.5,
            "Expected SC HPF @ 150 Hz to preserve much more sub-bass amplitude in main audio path: peak_out_filtered={:.3} vs peak_out_unfiltered={:.3}",
            peak_out_filtered,
            peak_out_unfiltered
        );
    }

    #[test]
    fn test_sidechain_hpf_snare_safe_200hz() {
        let sample_rate = 48000.0_f32;
        let snare_body_freq_hz = 100.0_f32;
        let snare_amp = 0.8_f32;

        let mut dsp_unfiltered = StereoPunchDsp::new(sample_rate);
        let mut dsp_snare_safe = StereoPunchDsp::new(sample_rate);

        let cfg_unfiltered = DspConfig {
            input_db: 0.0,
            threshold_db: -18.0,
            ratio: 4.0,
            attack_ms: 3.0,
            release_ms: 80.0,
            release_mode: ReleaseMode::Manual,
            sc_hpf_hz: 20.0,
            auto_makeup: false,
            makeup_db: 0.0,
            eq_low_cut_hz: 20.0,
            eq_mid_cut_db: 0.0,
            eq_high_shelf_db: 0.0,
            clipper_mode: ClipperMode::Bypass,
            oversampling: Oversampling::Off,
            ceiling_db: 0.0,
            mix_pct: 100.0,
            gain_match: false,
            bypass: false,
        };

        let cfg_snare_safe = DspConfig {
            sc_hpf_hz: 200.0,
            ..cfg_unfiltered
        };

        let mut gr_unfiltered = 0.0_f32;
        let mut gr_snare_safe = 0.0_f32;
        let mut peak_out_unfiltered = 0.0_f32;
        let mut peak_out_snare_safe = 0.0_f32;

        let total_samples = 24000;
        for n in 0..total_samples {
            let phase =
                2.0 * std::f32::consts::PI * snare_body_freq_hz * (n as f32) / sample_rate;
            let s = snare_amp * phase.sin();

            let out_u = dsp_unfiltered.process_sample(s, s, &cfg_unfiltered);
            let out_s = dsp_snare_safe.process_sample(s, s, &cfg_snare_safe);

            if n > total_samples / 2 {
                gr_unfiltered = gr_unfiltered.max(out_u.gr_db);
                gr_snare_safe = gr_snare_safe.max(out_s.gr_db);
                peak_out_unfiltered = peak_out_unfiltered.max(out_u.out_l.abs());
                peak_out_snare_safe = peak_out_snare_safe.max(out_s.out_l.abs());
            }
        }

        assert!(
            gr_snare_safe < gr_unfiltered - 4.0,
            "Expected SC HPF @ 200 Hz (Snare Safe) to significantly reduce low-mid GR: gr_snare_safe={:.2} dB vs gr_unfiltered={:.2} dB",
            gr_snare_safe,
            gr_unfiltered
        );
        assert!(
            peak_out_snare_safe > peak_out_unfiltered * 1.5,
            "Expected SC HPF @ 200 Hz (Snare Safe) to preserve much more body amplitude in main audio path: peak_out_snare_safe={:.3} vs peak_out_unfiltered={:.3}",
            peak_out_snare_safe,
            peak_out_unfiltered
        );
    }

    #[test]
    fn test_clipper_strict_ceiling() {
        let mut dsp = StereoPunchDsp::new(48000.0);
        let ceiling_db = -3.0_f32;
        let ceiling_lin = db_to_lin(ceiling_db);

        for mode in [ClipperMode::SoftClip, ClipperMode::HardClip] {
            let cfg = DspConfig {
                input_db: 6.0,
                threshold_db: 0.0, // Compressor inactive
                ratio: 1.0,
                attack_ms: 3.0,
                release_ms: 80.0,
                release_mode: ReleaseMode::Manual,
                sc_hpf_hz: 20.0,
                auto_makeup: false,
                makeup_db: 0.0,
                eq_low_cut_hz: 20.0,
                eq_mid_cut_db: 0.0,
                eq_high_shelf_db: 0.0,
                clipper_mode: mode,
                oversampling: Oversampling::Off,
                ceiling_db,
                mix_pct: 100.0,
                gain_match: false,
                bypass: false,
            };

            let out = dsp.process_sample(1.2, -1.8, &cfg);
            assert!(
                out.out_l.abs() <= ceiling_lin + 1.0e-6,
                "Mode {:?}: Left output {} exceeded ceiling {}",
                mode,
                out.out_l,
                ceiling_lin
            );
            assert!(
                out.out_r.abs() <= ceiling_lin + 1.0e-6,
                "Mode {:?}: Right output {} exceeded ceiling {}",
                mode,
                out.out_r,
                ceiling_lin
            );
            assert!(out.clipped, "Mode {:?}: Should flag clipping activity", mode);
        }

        // Verify SoftClip preserves unity gain at low levels (below 50% of ceiling)
        let soft_cfg = DspConfig {
            input_db: 0.0,
            threshold_db: 0.0,
            ratio: 1.0,
            auto_makeup: false,
            clipper_mode: ClipperMode::SoftClip,
            ceiling_db: 0.0,
            mix_pct: 100.0,
            ..DspConfig::default()
        };
        let low_out = dsp.process_sample(0.25, -0.25, &soft_cfg);
        assert!((low_out.out_l - 0.25).abs() < 1.0e-6);
        assert!((low_out.out_r + 0.25).abs() < 1.0e-6);
    }

    #[test]
    fn test_auto_makeup_and_clipper_mode_switch_no_clicks() {
        let base_cfg = DspConfig {
            input_db: 0.0,
            threshold_db: 0.0,
            ratio: 1.0,
            attack_ms: 3.0,
            release_ms: 80.0,
            auto_makeup: false,
            makeup_db: 0.0,
            clipper_mode: ClipperMode::Bypass,
            ceiling_db: 0.0,
            mix_pct: 100.0,
            ..DspConfig::default()
        };

        for &sr in &[44100.0_f32, 48000.0, 96000.0, 192000.0] {
            let freq_hz = 60.0_f32;
            let w = 2.0 * std::f32::consts::PI * freq_hz / sr;
            let period_samples = (sr / freq_hz).round() as usize;
            let settle_makeup = ((0.025 * sr).round() as usize).max(1);
            let settle_clip = ((0.020 * sr).round() as usize).max(1);

            // 1. Auto Makeup OFF <-> ON switches at (-20 dB, 4:1) and (-40 dB, 20:1)
            let amp_mk = 0.5_f32; // -6 dBFS
            for &(thr_db, ratio) in &[(-20.0_f32, 4.0_f32), (-40.0_f32, 20.0_f32)] {
                let expected_auto_db = (-thr_db) * (1.0 - 1.0 / ratio) * 0.35;
                for &(start_on, end_on) in &[(false, true), (true, false)] {
                    let start_cfg = DspConfig {
                        threshold_db: thr_db,
                        ratio,
                        auto_makeup: start_on,
                        ..base_cfg
                    };
                    let end_cfg = DspConfig {
                        auto_makeup: end_on,
                        ..start_cfg
                    };

                    for phase_idx in 0..8_usize {
                        let warmup = ((0.150 * sr) as usize) + (period_samples * phase_idx) / 8;
                        let mut dsp = StereoPunchDsp::new(sr);
                        let mut prev_l = 0.0_f32;
                        let mut prev_r = 0.0_f32;
                        let mut pre_steady_slope = 0.0_f32;

                        for n in 0..warmup {
                            let s = amp_mk * (w * (n as f32)).sin();
                            let out = dsp.process_sample(s, -s, &start_cfg);
                            if n > warmup / 2 {
                                pre_steady_slope = pre_steady_slope
                                    .max((out.out_l - prev_l).abs())
                                    .max((out.out_r - prev_r).abs());
                            }
                            prev_l = out.out_l;
                            prev_r = out.out_r;
                        }

                        // Measure post-switch steady natural slope on an independent reference
                        let mut ref_dsp = StereoPunchDsp::new(sr);
                        let mut ref_prev = 0.0_f32;
                        let mut post_steady_slope = 0.0_f32;
                        for n in 0..warmup {
                            let s = amp_mk * (w * (n as f32)).sin();
                            let out = ref_dsp.process_sample(s, -s, &end_cfg);
                            if n > warmup / 2 {
                                post_steady_slope =
                                    post_steady_slope.max((out.out_l - ref_prev).abs());
                            }
                            ref_prev = out.out_l;
                        }
                        let limit = 1.5 * pre_steady_slope.max(post_steady_slope);
                        let mut max_step = 0.0_f32;

                        for k in 0..settle_makeup {
                            let idx = warmup + k;
                            let s = amp_mk * (w * (idx as f32)).sin();
                            let out = dsp.process_sample(s, -s, &end_cfg);
                            assert!(out.out_l.is_finite() && out.out_r.is_finite());
                            max_step = max_step
                                .max((out.out_l - prev_l).abs())
                                .max((out.out_r - prev_r).abs());
                            prev_l = out.out_l;
                            prev_r = out.out_r;
                        }

                        assert!(
                            max_step <= limit,
                            "sr={sr} auto_makeup {start_on}->{end_on} ({thr_db}dB/{ratio}:1) phase={phase_idx}: step {max_step:.6} > limit {limit:.6}"
                        );
                        let expected_phase = if end_on { 1.0_f32 } else { 0.0_f32 };
                        assert_eq!(
                            dsp.auto_makeup_phase, expected_phase,
                            "sr={sr} auto_makeup did not settle to exact {expected_phase}"
                        );

                        // Static accuracy once settled matches exact formula
                        let probe_idx = warmup + settle_makeup;
                        let probe_s = amp_mk * (w * (probe_idx as f32)).sin();
                        let out = dsp.process_sample(probe_s, -probe_s, &end_cfg);
                        let expected_db = if end_on { expected_auto_db } else { 0.0 };
                        let expected_gain = 10.0_f32.powf((-dsp.env_gr_db + expected_db) * 0.05);
                        assert!(
                            (out.out_l - probe_s * expected_gain).abs() < 1.0e-5,
                            "sr={sr} settled auto_makeup gain mismatch"
                        );
                    }
                }
            }

            // Auto Makeup mid-ramp reversal (OFF -> ON for 7 ms -> OFF)
            {
                let cfg_off = DspConfig {
                    threshold_db: -40.0,
                    ratio: 20.0,
                    auto_makeup: false,
                    ..base_cfg
                };
                let cfg_on = DspConfig {
                    auto_makeup: true,
                    ..cfg_off
                };
                let mut dsp = StereoPunchDsp::new(sr);
                let mut ref_on = StereoPunchDsp::new(sr);
                let mut prev = 0.0_f32;
                let mut ref_prev = 0.0_f32;
                let mut on_slope = 0.0_f32;
                let warmup = (0.150 * sr) as usize;
                for n in 0..warmup {
                    let s = amp_mk * (w * (n as f32)).sin();
                    prev = dsp.process_sample(s, s, &cfg_off).out_l;
                    let ro = ref_on.process_sample(s, s, &cfg_on).out_l;
                    if n > warmup / 2 {
                        on_slope = on_slope.max((ro - ref_prev).abs());
                    }
                    ref_prev = ro;
                }
                let mut rev_max = 0.0_f32;
                let mut idx = warmup;
                for _ in 0..((0.007 * sr) as usize) {
                    let s = amp_mk * (w * (idx as f32)).sin();
                    let o = dsp.process_sample(s, s, &cfg_on).out_l;
                    rev_max = rev_max.max((o - prev).abs());
                    prev = o;
                    idx += 1;
                }
                assert!(dsp.auto_makeup_phase > 0.1 && dsp.auto_makeup_phase < 0.9);
                for _ in 0..settle_makeup {
                    let s = amp_mk * (w * (idx as f32)).sin();
                    let o = dsp.process_sample(s, s, &cfg_off).out_l;
                    rev_max = rev_max.max((o - prev).abs());
                    prev = o;
                    idx += 1;
                }
                assert!(
                    rev_max <= 1.5 * on_slope,
                    "sr={sr} auto_makeup mid-ramp reversal step {rev_max:.6} > limit"
                );
                assert_eq!(dsp.auto_makeup_phase, 0.0);
            }

            // 2. Clipper Mode transitions: all 6 directed pairs at +6 dB over ceiling
            let amp_clip = 1.0_f32;
            let ceil_db = -6.0_f32;
            let ceil_lin = db_to_lin(ceil_db);
            let max_dry_slope = amp_clip * w;
            let modes = [ClipperMode::SoftClip, ClipperMode::HardClip, ClipperMode::Bypass];

            for &from_mode in &modes {
                for &to_mode in &modes {
                    if from_mode == to_mode {
                        continue;
                    }
                    let start_cfg = DspConfig {
                        clipper_mode: from_mode,
                        ceiling_db: ceil_db,
                        ..base_cfg
                    };
                    let end_cfg = DspConfig {
                        clipper_mode: to_mode,
                        ..start_cfg
                    };

                    for phase_idx in 0..12_usize {
                        let warmup = ((0.050 * sr) as usize) + (period_samples * phase_idx) / 12;
                        let mut dsp = StereoPunchDsp::new(sr);
                        let mut prev_l = 0.0_f32;
                        let mut prev_r = 0.0_f32;

                        for n in 0..warmup {
                            let s = amp_clip * (w * (n as f32)).sin();
                            let out = dsp.process_sample(s, -s, &start_cfg);
                            prev_l = out.out_l;
                            prev_r = out.out_r;
                        }

                        let mut max_step = 0.0_f32;
                        for k in 0..settle_clip {
                            let idx = warmup + k;
                            let s = amp_clip * (w * (idx as f32)).sin();
                            let out = dsp.process_sample(s, -s, &end_cfg);
                            assert!(out.out_l.is_finite() && out.out_r.is_finite());
                            max_step = max_step
                                .max((out.out_l - prev_l).abs())
                                .max((out.out_r - prev_r).abs());
                            if from_mode != ClipperMode::Bypass && to_mode != ClipperMode::Bypass {
                                assert!(
                                    out.out_l.abs() <= ceil_lin && out.out_r.abs() <= ceil_lin,
                                    "sr={sr} {from_mode:?}->{to_mode:?} exceeded ceiling {ceil_lin}"
                                );
                            } else {
                                // During Bypass <-> Soft/Hard crossfades, output stays strictly
                                // bounded by the unclipped input magnitude (no overshoot).
                                assert!(
                                    out.out_l.abs() <= s.abs() + 1.0e-5
                                        && out.out_r.abs() <= s.abs() + 1.0e-5,
                                    "sr={sr} {from_mode:?}->{to_mode:?} overshot input magnitude"
                                );
                            }
                            let any_clip_active = dsp.clipper_phases[ClipperMode::SoftClip.index()]
                                > 0.0
                                || dsp.clipper_phases[ClipperMode::HardClip.index()] > 0.0;
                            let expected_clipped = any_clip_active && s.abs() > ceil_lin;
                            assert_eq!(
                                out.clipped, expected_clipped,
                                "sr={sr} {from_mode:?}->{to_mode:?} phase={phase_idx} k={k}: clipped flag mismatch"
                            );
                            prev_l = out.out_l;
                            prev_r = out.out_r;
                        }

                        assert!(
                            max_step <= 1.5 * max_dry_slope,
                            "sr={sr} clipper {from_mode:?}->{to_mode:?} phase={phase_idx}: step {max_step:.6} > 1.5x slope {:.6}",
                            1.5 * max_dry_slope
                        );

                        // Once settled, phases must be an exact unit vector, output bit-exact,
                        // and ceiling strictly enforced when targeting SoftClip or HardClip.
                        for (i, &p) in dsp.clipper_phases.iter().enumerate() {
                            let expected_p = if i == to_mode.index() { 1.0 } else { 0.0 };
                            assert_eq!(p, expected_p);
                        }
                        let mut ref_dsp = StereoPunchDsp::new(sr);
                        let ref_out = ref_dsp.process_sample(0.9, -0.9, &end_cfg);
                        let settled_out = dsp.process_sample(0.9, -0.9, &end_cfg);
                        assert_eq!(settled_out.out_l.to_bits(), ref_out.out_l.to_bits());
                        assert_eq!(settled_out.out_r.to_bits(), ref_out.out_r.to_bits());
                        if to_mode != ClipperMode::Bypass {
                            assert!(
                                settled_out.out_l.abs() <= ceil_lin
                                    && settled_out.out_r.abs() <= ceil_lin
                                    && settled_out.clipped,
                                "sr={sr} {from_mode:?}->{to_mode:?}: ceiling not strictly enforced once settled"
                            );
                        } else {
                            assert!(!settled_out.clipped);
                        }
                    }
                }
            }

            // 3. Clipper mid-ramp reversal (Soft -> Bypass -> Soft) and rapid 3-mode switch (Soft -> Bypass -> Hard)
            for &third_mode in &[ClipperMode::SoftClip, ClipperMode::HardClip] {
                let cfg_soft = DspConfig {
                    clipper_mode: ClipperMode::SoftClip,
                    ceiling_db: ceil_db,
                    ..base_cfg
                };
                let cfg_byp = DspConfig {
                    clipper_mode: ClipperMode::Bypass,
                    ..cfg_soft
                };
                let cfg_third = DspConfig {
                    clipper_mode: third_mode,
                    ..cfg_soft
                };

                let mut dsp = StereoPunchDsp::new(sr);
                let mut prev = 0.0_f32;
                let mut idx = 0_usize;
                for _ in 0..((0.050 * sr) as usize) {
                    let s = amp_clip * (w * (idx as f32)).sin();
                    prev = dsp.process_sample(s, s, &cfg_soft).out_l;
                    idx += 1;
                }
                let mut max_step = 0.0_f32;
                for _ in 0..((0.004 * sr) as usize) {
                    let s = amp_clip * (w * (idx as f32)).sin();
                    let o = dsp.process_sample(s, s, &cfg_byp).out_l;
                    max_step = max_step.max((o - prev).abs());
                    prev = o;
                    idx += 1;
                }
                assert!(dsp.clipper_phases[ClipperMode::SoftClip.index()] > 0.1);
                assert!(dsp.clipper_phases[ClipperMode::Bypass.index()] > 0.1);
                for _ in 0..settle_clip {
                    let s = amp_clip * (w * (idx as f32)).sin();
                    let o = dsp.process_sample(s, s, &cfg_third).out_l;
                    max_step = max_step.max((o - prev).abs());
                    prev = o;
                    idx += 1;
                }
                assert!(
                    max_step <= 1.5 * max_dry_slope,
                    "sr={sr} clipper Soft->Bypass->{third_mode:?} step {max_step:.6} > limit"
                );
                assert_eq!(dsp.clipper_phases[third_mode.index()], 1.0);
            }
        }
    }

    #[test]
    fn test_parallel_mix_dry_wet() {
        let dry_l = 0.623456_f32;
        let dry_r = -0.412345_f32;

        // 1. Test 0% Mix: Must restore Dry signal bit-for-bit even with heavy settings
        let mut dsp_dry = StereoPunchDsp::new(48000.0);
        let cfg_zero_mix = DspConfig {
            input_db: 9.0,
            threshold_db: -30.0,
            ratio: 12.0,
            attack_ms: 1.0,
            release_ms: 50.0,
            release_mode: ReleaseMode::Manual,
            sc_hpf_hz: 90.0,
            auto_makeup: true,
            makeup_db: 6.0,
            eq_low_cut_hz: 20.0,
            eq_mid_cut_db: 0.0,
            eq_high_shelf_db: 0.0,
            clipper_mode: ClipperMode::HardClip,
            oversampling: Oversampling::Off,
            ceiling_db: -4.0,
            mix_pct: 0.0,
            gain_match: false,
            bypass: false,
        };
        let out_zero = dsp_dry.process_sample(dry_l, dry_r, &cfg_zero_mix);
        assert_eq!(
            out_zero.out_l.to_bits(),
            dry_l.to_bits(),
            "0% Mix must be bit-identical to Dry on Left channel"
        );
        assert_eq!(
            out_zero.out_r.to_bits(),
            dry_r.to_bits(),
            "0% Mix must be bit-identical to Dry on Right channel"
        );

        // 2. Test 50% Mix: Must equal 0.5 * Dry + 0.5 * Wet
        let mut dsp_wet = StereoPunchDsp::new(48000.0);
        let mut dsp_half = StereoPunchDsp::new(48000.0);

        let cfg_wet = DspConfig {
            mix_pct: 100.0,
            ..cfg_zero_mix
        };
        let cfg_half = DspConfig {
            mix_pct: 50.0,
            ..cfg_zero_mix
        };

        let out_wet = dsp_wet.process_sample(dry_l, dry_r, &cfg_wet);
        let out_half = dsp_half.process_sample(dry_l, dry_r, &cfg_half);

        let expected_half_l = 0.5 * dry_l + 0.5 * out_wet.out_l;
        let expected_half_r = 0.5 * dry_r + 0.5 * out_wet.out_r;

        assert!((out_half.out_l - expected_half_l).abs() < 1.0e-6);
        assert!((out_half.out_r - expected_half_r).abs() < 1.0e-6);
    }

    #[test]
    fn test_nan_inf_and_safety_clamp() {
        assert_eq!(DspConfig::default().release_mode, ReleaseMode::Manual);
        assert_eq!(
            OmorePunchParams::default().release_mode.value(),
            ReleaseMode::Manual
        );

        // Subnormals, threshold-floor values, and -0.0 must flush to exact +0.0
        for &sub_or_zero in &[
            1.0e-39_f32,
            -1.0e-39_f32,
            DENORMAL_FLUSH_THRESHOLD,
            -DENORMAL_FLUSH_THRESHOLD,
            f32::from_bits(1),
            -f32::from_bits(1),
            -0.0_f32,
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
        ] {
            assert_eq!(
                sanitize_sample(sub_or_zero).to_bits(),
                0.0_f32.to_bits(),
                "sanitize_sample({:?}) must flush to exact +0.0",
                sub_or_zero
            );
        }
        assert_eq!(sanitize_sample(0.25_f32).to_bits(), 0.25_f32.to_bits());
        assert_eq!(sanitize_sample(-0.25_f32).to_bits(), (-0.25_f32).to_bits());
        assert_eq!(sanitize_sample(10.0_f32), SAFETY_CLAMP_LIMIT);
        assert_eq!(sanitize_sample(-10.0_f32), -SAFETY_CLAMP_LIMIT);

        let sr = 48000.0_f32;
        let pathological_inputs = [
            (f32::NAN, f32::NAN),
            (f32::INFINITY, f32::NEG_INFINITY),
            (1.0e30, -1.0e30),
            (0.5, -0.5),
            (1.0e-39, -1.0e-39),
        ];

        for mode in [
            ReleaseMode::Manual,
            ReleaseMode::AutoTight,
            ReleaseMode::AutoPunch,
            ReleaseMode::AutoGlue,
        ] {
            for gain_match in [false, true] {
                let mut dsp = StereoPunchDsp::new(sr);
                let cfg = DspConfig {
                    input_db: 12.0,
                    threshold_db: -24.0,
                    ratio: 8.0,
                    attack_ms: 3.0,
                    release_ms: 80.0,
                    release_mode: mode,
                    sc_hpf_hz: 90.0,
                    auto_makeup: true,
                    makeup_db: 24.0,
                    eq_low_cut_hz: 120.0,
                    eq_mid_cut_db: -9.0,
                    eq_high_shelf_db: 12.0,
                    clipper_mode: ClipperMode::Bypass,
                    oversampling: Oversampling::Off,
                    ceiling_db: 0.0,
                    mix_pct: 100.0,
                    gain_match,
                    bypass: false,
                };

                for (in_l, in_r) in pathological_inputs {
                    let out = dsp.process_sample(in_l, in_r, &cfg);
                    assert!(
                        out.out_l.is_finite(),
                        "[{:?}] Left output is not finite: {}",
                        mode,
                        out.out_l
                    );
                    assert!(
                        out.out_r.is_finite(),
                        "[{:?}] Right output is not finite: {}",
                        mode,
                        out.out_r
                    );
                    assert!(
                        out.out_l >= -SAFETY_CLAMP_LIMIT && out.out_l <= SAFETY_CLAMP_LIMIT,
                        "[{:?}] Left output {} out of [-4.0, 4.0] safety bounds",
                        mode,
                        out.out_l
                    );
                    assert!(
                        out.out_r >= -SAFETY_CLAMP_LIMIT && out.out_r <= SAFETY_CLAMP_LIMIT,
                        "[{:?}] Right output {} out of [-4.0, 4.0] safety bounds",
                        mode,
                        out.out_r
                    );
                    assert!(
                        (out.out_l == 0.0 || out.out_l.is_normal())
                            && (out.out_r == 0.0 || out.out_r.is_normal()),
                        "[{:?}] Subnormal output leaked: L={} R={}",
                        mode,
                        out.out_l,
                        out.out_r
                    );
                    for (sc_name, sc_val) in [
                        ("sc_prev_in_l", dsp.sc_prev_in_l),
                        ("sc_prev_in_r", dsp.sc_prev_in_r),
                        ("sc_prev_out_l", dsp.sc_prev_out_l),
                        ("sc_prev_out_r", dsp.sc_prev_out_r),
                    ] {
                        assert!(
                            sc_val.is_finite() && (sc_val == 0.0 || sc_val.is_normal()),
                            "[{:?}] Sidechain HPF state {} invalid/subnormal: {}",
                            mode,
                            sc_name,
                            sc_val
                        );
                    }
                    assert!(
                        dsp.env_gr_db.is_finite()
                            && (dsp.env_gr_db == 0.0 || dsp.env_gr_db.is_normal()),
                        "[{:?}] Internal env_gr_db invalid/subnormal: {}",
                        mode,
                        dsp.env_gr_db
                    );
                    assert!(
                        dsp.auto_slow_gr_db.is_finite()
                            && (dsp.auto_slow_gr_db == 0.0 || dsp.auto_slow_gr_db.is_normal()),
                        "[{:?}] Internal auto_slow_gr_db invalid/subnormal: {}",
                        mode,
                        dsp.auto_slow_gr_db
                    );
                    for (gm_name, gm_val) in [
                        ("gm_in_ms", dsp.gm_in_ms),
                        ("gm_post_ms", dsp.gm_post_ms),
                        ("gm_presence_ms", dsp.gm_presence_ms),
                        ("gm_gain_db", dsp.gm_gain_db),
                    ] {
                        assert!(
                            gm_val.is_finite() && (gm_val == 0.0 || gm_val.is_normal()),
                            "[{:?} gm={}] Internal {} invalid/subnormal: {}",
                            mode,
                            gain_match,
                            gm_name,
                            gm_val
                        );
                    }
                    for (name, biquad) in [
                        ("eq_low_cut", &dsp.eq_low_cut),
                        ("eq_mid_cut", &dsp.eq_mid_cut),
                        ("eq_high_shelf", &dsp.eq_high_shelf),
                    ] {
                        assert!(
                            biquad.z1_l.is_finite()
                                && biquad.z2_l.is_finite()
                                && biquad.z1_r.is_finite()
                                && biquad.z2_r.is_finite(),
                            "[{:?}] Internal EQ biquad states for {} became non-finite",
                            mode,
                            name
                        );
                    }
                }

                // Long silence tail flushes both envelope stages cleanly to exact 0.0 (no denormals)
                for _ in 0..(60.0 * sr) as usize {
                    let out = dsp.process_sample(0.0, 0.0, &cfg);
                    assert!(
                        dsp.env_gr_db == 0.0 || dsp.env_gr_db.is_normal(),
                        "[{:?}] Subnormal env_gr_db during silence: {}",
                        mode,
                        dsp.env_gr_db
                    );
                    assert!(
                        dsp.auto_slow_gr_db == 0.0 || dsp.auto_slow_gr_db.is_normal(),
                        "[{:?}] Subnormal auto_slow_gr_db during silence: {}",
                        mode,
                        dsp.auto_slow_gr_db
                    );
                    assert!(
                        dsp.gm_presence_ms == 0.0 || dsp.gm_presence_ms.is_normal(),
                        "[{:?}] Subnormal gm_presence_ms during silence: {}",
                        mode,
                        dsp.gm_presence_ms
                    );
                    assert!(out.out_l.is_finite() && out.out_r.is_finite());
                }
                assert_eq!(
                    dsp.env_gr_db, 0.0,
                    "[{:?}] env_gr_db failed to flush to 0.0 on silence",
                    mode
                );
                assert_eq!(
                    dsp.auto_slow_gr_db, 0.0,
                    "[{:?}] auto_slow_gr_db failed to flush to 0.0 on silence",
                    mode
                );
                assert_eq!(
                    dsp.gm_presence_ms, 0.0,
                    "[{:?}] gm_presence_ms failed to flush to 0.0 on silence",
                    mode
                );
            }
        }

        // Fresh DSP receiving pure subnormals must flush both sc_prev_in_* and output (active & bypass)
        for bypass in [false, true] {
            let mut sub_dsp = StereoPunchDsp::new(sr);
            sub_dsp.sync_bypass_state(bypass);
            let sub_cfg = DspConfig {
                input_db: 12.0,
                sc_hpf_hz: 90.0,
                bypass,
                ..DspConfig::default()
            };
            let out = sub_dsp.process_sample(1.0e-39, -1.0e-39, &sub_cfg);
            assert_eq!(out.out_l.to_bits(), 0.0_f32.to_bits());
            assert_eq!(out.out_r.to_bits(), 0.0_f32.to_bits());
            assert_eq!(sub_dsp.sc_prev_in_l.to_bits(), 0.0_f32.to_bits());
            assert_eq!(sub_dsp.sc_prev_in_r.to_bits(), 0.0_f32.to_bits());
            assert_eq!(sub_dsp.sc_prev_out_l.to_bits(), 0.0_f32.to_bits());
            assert_eq!(sub_dsp.sc_prev_out_r.to_bits(), 0.0_f32.to_bits());
        }
    }

    fn measure_steady_sine_rms(
        sample_rate: f32,
        cfg: &DspConfig,
        freq_hz: f32,
        amp_l: f32,
        amp_r: f32,
    ) -> (f32, f32) {
        let mut dsp = StereoPunchDsp::new(sample_rate);
        let total_samples = sample_rate.round() as usize;
        let warmup_samples = total_samples / 2;
        let mut sum_sq_l = 0.0_f64;
        let mut sum_sq_r = 0.0_f64;
        let mut count = 0_usize;

        for n in 0..total_samples {
            let phase = 2.0 * std::f32::consts::PI * freq_hz * (n as f32) / sample_rate;
            let s = phase.sin();
            let out = dsp.process_sample(amp_l * s, amp_r * s, cfg);
            assert!(out.out_l.is_finite() && out.out_r.is_finite());
            if n >= warmup_samples {
                sum_sq_l += (out.out_l as f64) * (out.out_l as f64);
                sum_sq_r += (out.out_r as f64) * (out.out_r as f64);
                count += 1;
            }
        }

        let inv_n = 1.0 / (count as f64);
        ((sum_sq_l * inv_n).sqrt() as f32, (sum_sq_r * inv_n).sqrt() as f32)
    }

    #[test]
    fn test_eq_neutral_bypass_transparency() {
        let mut dsp = StereoPunchDsp::new(48000.0);
        let neutral_cfg = DspConfig {
            ratio: 1.0,
            auto_makeup: false,
            eq_low_cut_hz: 20.0,
            eq_mid_cut_db: 0.0,
            eq_high_shelf_db: 0.0,
            clipper_mode: ClipperMode::Bypass,
            ..DspConfig::default()
        };

        for n in 0..512 {
            let t = (n as f32) / 48000.0;
            let in_l = 0.3 * (2.0 * std::f32::consts::PI * 50.0 * t).sin()
                + 0.25 * (2.0 * std::f32::consts::PI * 500.0 * t).sin();
            let in_r = -0.2 * (2.0 * std::f32::consts::PI * 12000.0 * t).sin()
                + 0.35 * (2.0 * std::f32::consts::PI * 500.0 * t).sin();
            let out = dsp.process_sample(in_l, in_r, &neutral_cfg);
            assert_eq!(out.out_l.to_bits(), in_l.to_bits());
            assert_eq!(out.out_r.to_bits(), in_r.to_bits());
        }

        // Verify engaging EQ then returning to neutral (including 20.5 Hz threshold)
        // settles cleanly to zero biquad states and restores bit-exact transparency.
        let active_cfg = DspConfig {
            eq_low_cut_hz: 120.0,
            eq_mid_cut_db: -9.0,
            eq_high_shelf_db: 9.0,
            ..neutral_cfg
        };
        for _ in 0..128 {
            dsp.process_sample(0.4, -0.3, &active_cfg);
        }

        let boundary_neutral_cfg = DspConfig {
            eq_low_cut_hz: 20.5,
            ..neutral_cfg
        };
        // Allow Low Cut 15 ms crossfade and 500 Hz / 10 kHz unity ring-out (~30 ms) to settle.
        for n in 0..2400 {
            let t = (n as f32) / 48000.0;
            let s_l = 0.4 * (2.0 * std::f32::consts::PI * 60.0 * t).sin();
            let s_r = -0.3 * (2.0 * std::f32::consts::PI * 500.0 * t).sin();
            dsp.process_sample(s_l, s_r, &boundary_neutral_cfg);
        }
        let out_after_settle = dsp.process_sample(0.42, -0.17, &boundary_neutral_cfg);
        assert_eq!(out_after_settle.out_l.to_bits(), 0.42_f32.to_bits());
        assert_eq!(out_after_settle.out_r.to_bits(), (-0.17_f32).to_bits());
        assert_eq!(dsp.eq_low_cut_wet, 0.0);
        assert_eq!(dsp.eq_low_cut.z1_l, 0.0);
        assert_eq!(dsp.eq_low_cut.z2_l, 0.0);
        assert_eq!(dsp.eq_low_cut.z1_r, 0.0);
        assert_eq!(dsp.eq_low_cut.z2_r, 0.0);
        assert_eq!(dsp.eq_mid_cut.z1_l, 0.0);
        assert_eq!(dsp.eq_mid_cut.z2_l, 0.0);
        assert_eq!(dsp.eq_mid_cut.z1_r, 0.0);
        assert_eq!(dsp.eq_mid_cut.z2_r, 0.0);
        assert_eq!(dsp.eq_high_shelf.z1_l, 0.0);
        assert_eq!(dsp.eq_high_shelf.z2_l, 0.0);
        assert_eq!(dsp.eq_high_shelf.z1_r, 0.0);
        assert_eq!(dsp.eq_high_shelf.z2_r, 0.0);
    }

    #[test]
    fn test_eq_return_to_neutral_no_clicks() {
        let base_cfg = DspConfig {
            ratio: 1.0,
            auto_makeup: false,
            clipper_mode: ClipperMode::Bypass,
            mix_pct: 100.0,
            ..DspConfig::default()
        };

        for &sr in &[44100.0_f32, 48000.0, 96000.0, 192000.0] {
            let ramp_5ms = ((0.005 * sr).round() as usize).max(1);
            let settle_samples = ((0.050 * sr).round() as usize).max(1);
            let amp = 0.5_f32; // -6 dBFS peak

            // Helper: run steady active tone, ramp or jump EQ to target, verify smooth step,
            // tone-canceling 2nd-order notch residual, and exact zero-state neutral convergence.
            let check_transition = |label: &str,
                                    freq_hz: f32,
                                    start_cfg: DspConfig,
                                    end_cfg: DspConfig,
                                    ramp_len: usize,
                                    notch_limit_post_ramp: Option<f32>| {
                let period_samples = (sr / freq_hz).round() as usize;
                let w = 2.0 * std::f32::consts::PI * freq_hz / sr;
                let two_cos_w = 2.0 * w.cos();
                let max_dry_slope = amp * w;

                for phase_idx in 0..8_usize {
                    let warmup = ((0.100 * sr) as usize) + (period_samples * phase_idx) / 8;
                    let mut dsp = StereoPunchDsp::new(sr);
                    let mut prev_l = 0.0_f32;
                    let mut prev_r = 0.0_f32;
                    let mut prev2_l = 0.0_f32;
                    let mut prev2_r = 0.0_f32;
                    let mut steady_max_step = 0.0_f32;

                    for n in 0..warmup {
                        let s = amp * (w * (n as f32)).sin();
                        let out = dsp.process_sample(s, -s, &start_cfg);
                        if n > warmup / 2 {
                            steady_max_step = steady_max_step
                                .max((out.out_l - prev_l).abs())
                                .max((out.out_r - prev_r).abs());
                        }
                        prev2_l = prev_l;
                        prev2_r = prev_r;
                        prev_l = out.out_l;
                        prev_r = out.out_r;
                    }

                    let baseline_slope = max_dry_slope.max(steady_max_step);
                    let limit = 1.5 * baseline_slope;
                    let mut max_step = 0.0_f32;
                    let mut max_notch_post_ramp = 0.0_f32;

                    for k in 0..(ramp_len + settle_samples) {
                        let idx = warmup + k;
                        let s = amp * (w * (idx as f32)).sin();
                        let alpha = if ramp_len == 0 {
                            1.0_f32
                        } else {
                            (((k + 1) as f32) / (ramp_len as f32)).min(1.0)
                        };
                        let cfg = DspConfig {
                            eq_low_cut_hz: start_cfg.eq_low_cut_hz
                                + (end_cfg.eq_low_cut_hz - start_cfg.eq_low_cut_hz) * alpha,
                            eq_mid_cut_db: start_cfg.eq_mid_cut_db
                                + (end_cfg.eq_mid_cut_db - start_cfg.eq_mid_cut_db) * alpha,
                            eq_high_shelf_db: start_cfg.eq_high_shelf_db
                                + (end_cfg.eq_high_shelf_db - start_cfg.eq_high_shelf_db) * alpha,
                            ..end_cfg
                        };
                        let out = dsp.process_sample(s, -s, &cfg);
                        assert!(
                            out.out_l.is_finite() && out.out_r.is_finite(),
                            "sr={sr} {label} phase={phase_idx}: non-finite output"
                        );
                        for state in [
                            dsp.eq_low_cut.z1_l,
                            dsp.eq_low_cut.z2_l,
                            dsp.eq_low_cut.z1_r,
                            dsp.eq_low_cut.z2_r,
                            dsp.eq_mid_cut.z1_l,
                            dsp.eq_mid_cut.z2_l,
                            dsp.eq_mid_cut.z1_r,
                            dsp.eq_mid_cut.z2_r,
                            dsp.eq_high_shelf.z1_l,
                            dsp.eq_high_shelf.z2_l,
                            dsp.eq_high_shelf.z1_r,
                            dsp.eq_high_shelf.z2_r,
                        ] {
                            assert!(
                                state == 0.0 || state.is_normal(),
                                "sr={sr} {label} phase={phase_idx}: subnormal/non-finite EQ state {state:e}"
                            );
                        }
                        max_step = max_step
                            .max((out.out_l - prev_l).abs())
                            .max((out.out_r - prev_r).abs());
                        if k + 1 >= ramp_len {
                            // 2nd-order resonant predictor: zero on a pure tone of frequency freq_hz,
                            // spikes immediately on any click/reset step even at high frequencies
                            // (including k = ramp_len - 1 where alpha first reaches 1.0).
                            let res_l = (out.out_l - two_cos_w * prev_l + prev2_l).abs();
                            let res_r = (out.out_r - two_cos_w * prev_r + prev2_r).abs();
                            max_notch_post_ramp = max_notch_post_ramp.max(res_l).max(res_r);
                        }
                        prev2_l = prev_l;
                        prev2_r = prev_r;
                        prev_l = out.out_l;
                        prev_r = out.out_r;
                    }

                    assert!(
                        max_step <= limit,
                        "sr={sr} {label} phase={phase_idx}: click step {max_step:.6} exceeded 1.5x baseline {limit:.6}"
                    );
                    if let Some(notch_limit) = notch_limit_post_ramp {
                        assert!(
                            max_notch_post_ramp <= notch_limit,
                            "sr={sr} {label} phase={phase_idx}: post-ramp notch residual {max_notch_post_ramp:.6} exceeded {notch_limit:.6}"
                        );
                    }

                    // Returning to full neutral must converge to exact zero state (no limit cycle)
                    // and bit-exact passthrough on both silence and non-zero probes.
                    if end_cfg.eq_low_cut_hz <= 20.5
                        && end_cfg.eq_mid_cut_db.abs() < 1.0e-3
                        && end_cfg.eq_high_shelf_db.abs() < 1.0e-3
                    {
                        assert!(
                            dsp.eq_low_cut.is_state_zero(),
                            "sr={sr} {label} phase={phase_idx}: eq_low_cut state not zero: {:?}",
                            dsp.eq_low_cut
                        );
                        assert!(
                            dsp.eq_mid_cut.is_state_zero(),
                            "sr={sr} {label} phase={phase_idx}: eq_mid_cut state not zero: {:?}",
                            dsp.eq_mid_cut
                        );
                        assert!(
                            dsp.eq_high_shelf.is_state_zero(),
                            "sr={sr} {label} phase={phase_idx}: eq_high_shelf state not zero: {:?}",
                            dsp.eq_high_shelf
                        );
                        let zero_out = dsp.process_sample(0.0, 0.0, &end_cfg);
                        assert_eq!(
                            zero_out.out_l.to_bits(),
                            0.0_f32.to_bits(),
                            "sr={sr} {label} phase={phase_idx}: silence probe exposed residual L {:e}",
                            zero_out.out_l
                        );
                        assert_eq!(
                            zero_out.out_r.to_bits(),
                            0.0_f32.to_bits(),
                            "sr={sr} {label} phase={phase_idx}: silence probe exposed residual R {:e}",
                            zero_out.out_r
                        );
                        let check_out = dsp.process_sample(0.3125, -0.1875, &end_cfg);
                        assert_eq!(
                            check_out.out_l.to_bits(),
                            0.3125_f32.to_bits(),
                            "sr={sr} {label}: did not settle to bit-exact L"
                        );
                        assert_eq!(
                            check_out.out_r.to_bits(),
                            (-0.1875_f32).to_bits(),
                            "sr={sr} {label}: did not settle to bit-exact R"
                        );
                    }
                }
            };

            // Low Cut return-to-neutral ramps (5 ms) and instant preset jumps
            for start_hz in [160.0_f32, 80.0, 40.0, 21.0] {
                let start_cfg = DspConfig {
                    eq_low_cut_hz: start_hz,
                    ..base_cfg
                };
                check_transition(
                    "low_cut_ramp_to_20hz",
                    60.0,
                    start_cfg,
                    base_cfg,
                    ramp_5ms,
                    None,
                );
            }
            check_transition(
                "low_cut_instant_160_to_20hz",
                60.0,
                DspConfig {
                    eq_low_cut_hz: 160.0,
                    ..base_cfg
                },
                base_cfg,
                0,
                None,
            );
            check_transition(
                "low_cut_instant_20_to_160hz",
                60.0,
                base_cfg,
                DspConfig {
                    eq_low_cut_hz: 160.0,
                    ..base_cfg
                },
                0,
                None,
            );

            // 500Hz Cut return-to-neutral ramps at 60 Hz and 500 Hz
            let mid_start = DspConfig {
                eq_mid_cut_db: -6.0,
                ..base_cfg
            };
            check_transition("mid_cut_60hz", 60.0, mid_start, base_cfg, ramp_5ms, None);
            check_transition(
                "mid_cut_500hz",
                500.0,
                mid_start,
                base_cfg,
                ramp_5ms,
                Some(0.005),
            );

            // High Shelf return-to-neutral ramps (+12 dB, +6 dB, -6 dB):
            // 10 kHz checked with 2nd-order sine-canceling notch residual (< 0.008, ~ -42 dBFS)
            // because 1st-order slope at 10 kHz is too large to reveal small clicks.
            for shelf_db in [12.0_f32, 6.0, -6.0] {
                let shelf_start = DspConfig {
                    eq_high_shelf_db: shelf_db,
                    ..base_cfg
                };
                check_transition(
                    "high_shelf_10khz",
                    10000.0,
                    shelf_start,
                    base_cfg,
                    ramp_5ms,
                    Some(0.008),
                );
            }

            // Verify Low Cut mid-fade reversal and re-engagement after full fade-out
            let mut dsp = StereoPunchDsp::new(sr);
            let lc_80 = DspConfig {
                eq_low_cut_hz: 80.0,
                ..base_cfg
            };
            let max_slope_60 = amp * 2.0 * std::f32::consts::PI * 60.0 / sr;
            let mut prev = 0.0_f32;
            let mut idx = 0_usize;
            for _ in 0..((0.100 * sr) as usize) {
                let s = amp * (2.0 * std::f32::consts::PI * 60.0 * (idx as f32) / sr).sin();
                prev = dsp.process_sample(s, s, &lc_80).out_l;
                idx += 1;
            }
            // Start fading out for 7 ms (mid-ramp), then reverse immediately back to 80 Hz
            let mut reversal_max_step = 0.0_f32;
            for _ in 0..((0.007 * sr) as usize) {
                let s = amp * (2.0 * std::f32::consts::PI * 60.0 * (idx as f32) / sr).sin();
                let out = dsp.process_sample(s, s, &base_cfg);
                reversal_max_step = reversal_max_step.max((out.out_l - prev).abs());
                prev = out.out_l;
                idx += 1;
            }
            assert!(
                dsp.eq_low_cut_wet > 0.1 && dsp.eq_low_cut_wet < 0.9,
                "sr={sr}: expected mid-ramp eq_low_cut_wet, got {}",
                dsp.eq_low_cut_wet
            );
            for _ in 0..settle_samples {
                let s = amp * (2.0 * std::f32::consts::PI * 60.0 * (idx as f32) / sr).sin();
                let out = dsp.process_sample(s, s, &lc_80);
                reversal_max_step = reversal_max_step.max((out.out_l - prev).abs());
                prev = out.out_l;
                idx += 1;
            }
            assert!(
                reversal_max_step <= 1.5 * max_slope_60,
                "sr={sr}: mid-ramp reversal step {reversal_max_step:.6} exceeded limit"
            );
            assert_eq!(dsp.eq_low_cut_wet, 1.0);

            // Full fade-out to neutral followed by re-engaging the exact same 80 Hz cutoff
            // must recompute active HPF coeffs (cache coherence check).
            for _ in 0..settle_samples {
                let s = amp * (2.0 * std::f32::consts::PI * 60.0 * (idx as f32) / sr).sin();
                dsp.process_sample(s, s, &base_cfg);
                idx += 1;
            }
            assert_eq!(dsp.eq_low_cut_wet, 0.0);
            assert!(dsp.eq_low_cut.coeffs.neutral);
            for _ in 0..((0.150 * sr) as usize) {
                let s = amp * (2.0 * std::f32::consts::PI * 60.0 * (idx as f32) / sr).sin();
                dsp.process_sample(s, s, &lc_80);
                idx += 1;
            }
            assert!(!dsp.eq_low_cut.coeffs.neutral);
            assert_eq!(dsp.eq_low_cut_wet, 1.0);
            // Measure attenuated RMS of 40 Hz with re-engaged 80 Hz Low Cut (~ -12 dB)
            let mut sum_sq = 0.0_f64;
            let meas = (0.100 * sr) as usize;
            for k in 0..(2 * meas) {
                let s = amp * (2.0 * std::f32::consts::PI * 40.0 * (k as f32) / sr).sin();
                let out = dsp.process_sample(s, s, &lc_80);
                if k >= meas {
                    sum_sq += (out.out_l as f64) * (out.out_l as f64);
                }
            }
            let rms = (sum_sq / (meas as f64)).sqrt() as f32;
            let att_db = 20.0 * (rms / (amp / std::f32::consts::SQRT_2)).log10();
            assert!(
                att_db < -10.0 && att_db > -15.0,
                "sr={sr}: re-engaged 80 Hz Low Cut expected ~ -12 dB @ 40 Hz, got {att_db:.2} dB"
            );
        }
    }

    #[test]
    fn test_eq_f64_precision_snr_and_cutoff_at_high_sample_rates() {
        let base_cfg = DspConfig {
            ratio: 1.0,
            auto_makeup: false,
            clipper_mode: ClipperMode::Bypass,
            mix_pct: 100.0,
            ..DspConfig::default()
        };

        let biquad_mag_sq = |c: &BiquadCoeffs, freq_hz: f64, sr: f64| -> f64 {
            let w = 2.0 * std::f64::consts::PI * freq_hz / sr;
            let cos_w = w.cos();
            let sin_w = w.sin();
            let cos_2w = (2.0 * w).cos();
            let sin_2w = (2.0 * w).sin();
            let num_re = c.b0 + c.b1 * cos_w + c.b2 * cos_2w;
            let num_im = -(c.b1 * sin_w + c.b2 * sin_2w);
            let den_re = 1.0 + c.a1 * cos_w + c.a2 * cos_2w;
            let den_im = -(c.a1 * sin_w + c.a2 * sin_2w);
            (num_re * num_re + num_im * num_im) / (den_re * den_re + den_im * den_im)
        };

        // 1. SNR >= 120 dB on a 1 kHz tone at -20 dBFS across 48 / 96 / 192 kHz
        // (Previously fell to 72.8 dB @ 48 kHz and 54.6 dB @ 192 kHz for 21 Hz Low Cut in f32.)
        let snr_cases: [(&str, DspConfig); 4] = [
            (
                "low_cut_21hz",
                DspConfig {
                    eq_low_cut_hz: 21.0,
                    ..base_cfg
                },
            ),
            (
                "low_cut_40hz",
                DspConfig {
                    eq_low_cut_hz: 40.0,
                    ..base_cfg
                },
            ),
            (
                "mid_cut_neg12db",
                DspConfig {
                    eq_mid_cut_db: -12.0,
                    ..base_cfg
                },
            ),
            (
                "high_shelf_pos12db",
                DspConfig {
                    eq_high_shelf_db: 12.0,
                    ..base_cfg
                },
            ),
        ];

        for &sr in &[48000.0_f32, 96000.0, 192000.0] {
            let sr_f64 = sr as f64;
            let w = 2.0 * std::f64::consts::PI * 1000.0 / sr_f64;
            let amp = 0.1_f64; // -20 dBFS
            let warmup = (0.5 * sr_f64) as usize;
            let meas = (0.1 * sr_f64) as usize; // Exact 100 periods of 1 kHz

            for (label, cfg) in &snr_cases {
                let mut dsp = StereoPunchDsp::new(sr);
                for n in 0..warmup {
                    let s = (amp * (w * (n as f64)).sin()) as f32;
                    dsp.process_sample(s, -s, cfg);
                }

                let mut captured = Vec::with_capacity(meas);
                let mut sum_cos_l = 0.0_f64;
                let mut sum_sin_l = 0.0_f64;
                let mut sum_cos_r = 0.0_f64;
                let mut sum_sin_r = 0.0_f64;
                for k in 0..meas {
                    let idx = warmup + k;
                    let theta = w * (idx as f64);
                    let s = (amp * theta.sin()) as f32;
                    let out = dsp.process_sample(s, -s, cfg);
                    let yl = out.out_l as f64;
                    let yr = out.out_r as f64;
                    captured.push((theta, yl, yr));
                    let ct = theta.cos();
                    let st = theta.sin();
                    sum_cos_l += yl * ct;
                    sum_sin_l += yl * st;
                    sum_cos_r += yr * ct;
                    sum_sin_r += yr * st;
                }

                let scale = 2.0 / (meas as f64);
                let c_cos_l = sum_cos_l * scale;
                let c_sin_l = sum_sin_l * scale;
                let p_sig_l = 0.5 * (c_cos_l * c_cos_l + c_sin_l * c_sin_l);
                let c_cos_r = sum_cos_r * scale;
                let c_sin_r = sum_sin_r * scale;
                let p_sig_r = 0.5 * (c_cos_r * c_cos_r + c_sin_r * c_sin_r);

                let mut err_sq_l = 0.0_f64;
                let mut err_sq_r = 0.0_f64;
                for &(theta, yl, yr) in &captured {
                    let ct = theta.cos();
                    let st = theta.sin();
                    let err_l = yl - (c_cos_l * ct + c_sin_l * st);
                    let err_r = yr - (c_cos_r * ct + c_sin_r * st);
                    err_sq_l += err_l * err_l;
                    err_sq_r += err_r * err_r;
                }
                let p_noise_l = (err_sq_l / (meas as f64)).max(1.0e-30);
                let p_noise_r = (err_sq_r / (meas as f64)).max(1.0e-30);
                let snr_l_db = 10.0 * (p_sig_l / p_noise_l).log10();
                let snr_r_db = 10.0 * (p_sig_r / p_noise_r).log10();
                assert!(
                    snr_l_db >= 120.0 && snr_r_db >= 120.0,
                    "sr={sr} {label}: expected stereo SNR >= 120.0 dB, got L={snr_l_db:.2} dB R={snr_r_db:.2} dB"
                );
            }
        }

        // 2. Low Cut -3 dB cutoff accuracy within +/-0.5% across 44.1 to 192 kHz
        for &sr in &[44100.0_f32, 48000.0, 96000.0, 192000.0] {
            let sr_f64 = sr as f64;
            for &fc in &[21.0_f32, 40.0, 80.0, 160.0] {
                let c = StereoPunchDsp::calc_low_cut_coeffs(sr, fc);
                let fc_f64 = fc as f64;
                let mag_lo = biquad_mag_sq(&c, fc_f64 * 0.995, sr_f64);
                let mag_nom = biquad_mag_sq(&c, fc_f64, sr_f64);
                let mag_hi = biquad_mag_sq(&c, fc_f64 * 1.005, sr_f64);
                assert!(
                    mag_lo < 0.5 && mag_hi > 0.5,
                    "sr={sr} fc={fc} Hz: -3 dB cutoff drifted beyond +/-0.5% (|H(-0.5%)|^2={mag_lo:.6}, |H(+0.5%)|^2={mag_hi:.6})"
                );
                let db_nom = 10.0 * mag_nom.log10();
                assert!(
                    (db_nom - (-3.0103)).abs() < 0.05,
                    "sr={sr} fc={fc} Hz: expected -3.01 dB at nominal cutoff, got {db_nom:.4} dB"
                );
            }
        }

        // 3. End-to-end time-domain verification at 192 kHz for 40 Hz Low Cut:
        // -3.01 dB at 40 Hz and -12.30 dB at 20 Hz (was -10.8 dB in f32).
        let cfg_40 = DspConfig {
            eq_low_cut_hz: 40.0,
            ..base_cfg
        };
        let (base_40, _) = measure_steady_sine_rms(192000.0, &base_cfg, 40.0, 0.5, 0.5);
        let (cut_40, _) = measure_steady_sine_rms(192000.0, &cfg_40, 40.0, 0.5, 0.5);
        let gain_40_db = 20.0 * (cut_40 / base_40).log10();
        assert!(
            (gain_40_db - (-3.01)).abs() < 0.15,
            "192 kHz Low Cut 40 Hz: expected -3.01 +/- 0.15 dB @ 40 Hz, got {gain_40_db:.3} dB"
        );

        let (base_20, _) = measure_steady_sine_rms(192000.0, &base_cfg, 20.0, 0.5, 0.6);
        let (cut_20, _) = measure_steady_sine_rms(192000.0, &cfg_40, 20.0, 0.5, 0.6);
        let gain_20_db = 20.0 * (cut_20 / base_20).log10();
        assert!(
            (gain_20_db - (-12.30)).abs() < 0.15,
            "192 kHz Low Cut 40 Hz: expected -12.30 +/- 0.15 dB @ 20 Hz, got {gain_20_db:.3} dB"
        );
    }

    #[test]
    fn test_eq_low_cut_sub_attenuation() {
        let base_cfg = DspConfig {
            ratio: 1.0,
            auto_makeup: false,
            clipper_mode: ClipperMode::Bypass,
            ..DspConfig::default()
        };
        let cut_cfg = DspConfig {
            eq_low_cut_hz: 120.0,
            ..base_cfg
        };

        for sample_rate in [44100.0_f32, 48000.0_f32, 96000.0_f32] {
            let (base_sub_l, base_sub_r) =
                measure_steady_sine_rms(sample_rate, &base_cfg, 40.0, 0.5, 0.35);
            let (cut_sub_l, cut_sub_r) =
                measure_steady_sine_rms(sample_rate, &cut_cfg, 40.0, 0.5, 0.35);

            let sub_att_db_l = 20.0 * (cut_sub_l / base_sub_l).log10();
            let sub_att_db_r = 20.0 * (cut_sub_r / base_sub_r).log10();
            assert!(
                sub_att_db_l < -16.0 && sub_att_db_l > -21.0,
                "sr={}: expected ~ -19 dB @ 40 Hz with 120 Hz Low Cut, got {:.2} dB",
                sample_rate,
                sub_att_db_l
            );
            assert!(
                (sub_att_db_l - sub_att_db_r).abs() < 1.0e-3,
                "sr={}: stereo Low Cut mismatch L={:.4} dB vs R={:.4} dB",
                sample_rate,
                sub_att_db_l,
                sub_att_db_r
            );

            let (base_mid_l, _) = measure_steady_sine_rms(sample_rate, &base_cfg, 1000.0, 0.5, 0.5);
            let (cut_mid_l, _) = measure_steady_sine_rms(sample_rate, &cut_cfg, 1000.0, 0.5, 0.5);
            let mid_diff_db = 20.0 * (cut_mid_l / base_mid_l).log10();
            assert!(
                mid_diff_db.abs() < 0.1,
                "sr={}: expected 1 kHz preserved by 120 Hz Low Cut, got {:.3} dB",
                sample_rate,
                mid_diff_db
            );
        }

        // Verify set_sample_rate() invalidates and recalculates EQ filter tuning accurately
        let mut dsp = StereoPunchDsp::new(44100.0);
        dsp.process_sample(0.1, 0.1, &cut_cfg);
        dsp.set_sample_rate(96000.0);
        let mut sum_sq = 0.0_f64;
        let total = 96000_usize;
        for n in 0..total {
            let phase = 2.0 * std::f32::consts::PI * 40.0 * (n as f32) / 96000.0;
            let out = dsp.process_sample(0.5 * phase.sin(), 0.5 * phase.sin(), &cut_cfg);
            if n >= total / 2 {
                sum_sq += (out.out_l as f64) * (out.out_l as f64);
            }
        }
        let rms_after_sr_change = (sum_sq / ((total / 2) as f64)).sqrt() as f32;
        let db_after_sr_change = 20.0 * (rms_after_sr_change / (0.5 / std::f32::consts::SQRT_2)).log10();
        assert!(
            db_after_sr_change < -16.0 && db_after_sr_change > -21.0,
            "After set_sample_rate(96000), expected ~ -19 dB @ 40 Hz, got {:.2} dB",
            db_after_sr_change
        );
    }

    #[test]
    fn test_eq_500hz_cut_attenuation() {
        let base_cfg = DspConfig {
            ratio: 1.0,
            auto_makeup: false,
            clipper_mode: ClipperMode::Bypass,
            ..DspConfig::default()
        };
        let cut_12_cfg = DspConfig {
            eq_mid_cut_db: -12.0,
            ..base_cfg
        };
        let cut_6_cfg = DspConfig {
            eq_mid_cut_db: -6.0,
            ..base_cfg
        };

        for sr in [44100.0_f32, 48000.0_f32, 96000.0_f32] {
            let (base_500_l, base_500_r) =
                measure_steady_sine_rms(sr, &base_cfg, 500.0, 0.5, 0.25);
            let (cut12_500_l, cut12_500_r) =
                measure_steady_sine_rms(sr, &cut_12_cfg, 500.0, 0.5, 0.25);
            let (cut6_500_l, _) = measure_steady_sine_rms(sr, &cut_6_cfg, 500.0, 0.5, 0.25);

            let att12_l = 20.0 * (cut12_500_l / base_500_l).log10();
            let att12_r = 20.0 * (cut12_500_r / base_500_r).log10();
            let att6_l = 20.0 * (cut6_500_l / base_500_l).log10();

            assert!(
                (att12_l - (-12.0)).abs() < 0.35,
                "sr={}: expected -12.0 dB +/- 0.35 dB @ 500 Hz, got {:.3} dB",
                sr,
                att12_l
            );
            assert!(
                (att12_l - att12_r).abs() < 1.0e-3,
                "sr={}: stereo 500 Hz Cut mismatch L={:.4} dB vs R={:.4} dB",
                sr,
                att12_l,
                att12_r
            );
            assert!(
                (att6_l - (-6.0)).abs() < 0.35,
                "sr={}: expected -6.0 dB +/- 0.35 dB @ 500 Hz, got {:.3} dB",
                sr,
                att6_l
            );

            // Unrelated frequency bands (60 Hz and 8 kHz) remain nearly intact
            for freq in [60.0_f32, 8000.0_f32] {
                let (base_other, _) = measure_steady_sine_rms(sr, &base_cfg, freq, 0.5, 0.5);
                let (cut_other, _) = measure_steady_sine_rms(sr, &cut_12_cfg, freq, 0.5, 0.5);
                let diff_db = 20.0 * (cut_other / base_other).log10();
                assert!(
                    diff_db.abs() < 0.5,
                    "sr={}: expected {} Hz untouched by 500 Hz Cut, got {:.3} dB",
                    sr,
                    freq,
                    diff_db
                );
            }
        }
    }

    #[test]
    fn test_eq_high_shelf_boost_and_cut() {
        let base_cfg = DspConfig {
            ratio: 1.0,
            auto_makeup: false,
            clipper_mode: ClipperMode::Bypass,
            ..DspConfig::default()
        };
        let boost_cfg = DspConfig {
            eq_high_shelf_db: 12.0,
            ..base_cfg
        };
        let cut_cfg = DspConfig {
            eq_high_shelf_db: -6.0,
            ..base_cfg
        };

        for sr in [44100.0_f32, 48000.0_f32, 96000.0_f32] {
            let (base_hi_l, base_hi_r) =
                measure_steady_sine_rms(sr, &base_cfg, 12000.0, 0.2, 0.15);
            let (boost_hi_l, boost_hi_r) =
                measure_steady_sine_rms(sr, &boost_cfg, 12000.0, 0.2, 0.15);
            let (cut_hi_l, cut_hi_r) =
                measure_steady_sine_rms(sr, &cut_cfg, 12000.0, 0.2, 0.15);

            let boost_db_l = 20.0 * (boost_hi_l / base_hi_l).log10();
            let boost_db_r = 20.0 * (boost_hi_r / base_hi_r).log10();
            let cut_db_l = 20.0 * (cut_hi_l / base_hi_l).log10();
            let cut_db_r = 20.0 * (cut_hi_r / base_hi_r).log10();

            assert!(
                boost_db_l > 6.5 && boost_db_l < 12.2,
                "sr={}: expected strong +12 dB High Shelf boost @ 12 kHz, got {:.2} dB",
                sr,
                boost_db_l
            );
            assert!(
                (boost_db_l - boost_db_r).abs() < 1.0e-3,
                "sr={}: stereo High Shelf boost mismatch",
                sr
            );
            assert!(
                cut_db_l < -3.0 && cut_db_l > -6.2,
                "sr={}: expected clear -6 dB High Shelf cut @ 12 kHz, got {:.2} dB",
                sr,
                cut_db_l
            );
            assert!(
                (cut_db_l - cut_db_r).abs() < 1.0e-3,
                "sr={}: stereo High Shelf cut mismatch",
                sr
            );

            // Low frequency (100 Hz) must stay unaffected by 10 kHz High Shelf
            let (base_lo, _) = measure_steady_sine_rms(sr, &base_cfg, 100.0, 0.5, 0.5);
            let (boost_lo, _) = measure_steady_sine_rms(sr, &boost_cfg, 100.0, 0.5, 0.5);
            let lo_diff_db = 20.0 * (boost_lo / base_lo).log10();
            assert!(
                lo_diff_db.abs() < 0.25,
                "sr={}: expected 100 Hz untouched by 10 kHz High Shelf, got {:.3} dB",
                sr,
                lo_diff_db
            );
        }

        // Post-EQ clipper ceiling enforcement with +12 dB High Shelf boost
        let sr = 48000.0_f32;
        let ceiling_db = -3.0_f32;
        let ceiling_lin = db_to_lin(ceiling_db);
        for mode in [ClipperMode::SoftClip, ClipperMode::HardClip] {
            let mut dsp = StereoPunchDsp::new(sr);
            let clipped_cfg = DspConfig {
                clipper_mode: mode,
                ceiling_db,
                ..boost_cfg
            };
            let mut any_clipped = false;
            for n in 0..4096 {
                let phase = 2.0 * std::f32::consts::PI * 12000.0 * (n as f32) / sr;
                let s = 0.7 * phase.sin();
                let out = dsp.process_sample(s, -s, &clipped_cfg);
                assert!(
                    out.out_l.abs() <= ceiling_lin + 1.0e-6,
                    "Mode {:?}: post-EQ Left {} exceeded ceiling {}",
                    mode,
                    out.out_l,
                    ceiling_lin
                );
                assert!(
                    out.out_r.abs() <= ceiling_lin + 1.0e-6,
                    "Mode {:?}: post-EQ Right {} exceeded ceiling {}",
                    mode,
                    out.out_r,
                    ceiling_lin
                );
                if out.clipped {
                    any_clipped = true;
                }
            }
            assert!(
                any_clipped,
                "Mode {:?}: expected +12 dB High Shelf peaks to engage post-EQ clipper",
                mode
            );
        }

        // 0% Parallel Mix remains bit-exact to dry input even with extreme EQ settings
        let mut dsp_dry = StereoPunchDsp::new(sr);
        let dry_mix_cfg = DspConfig {
            eq_low_cut_hz: 160.0,
            eq_mid_cut_db: -12.0,
            eq_high_shelf_db: 12.0,
            clipper_mode: ClipperMode::HardClip,
            ceiling_db: -6.0,
            mix_pct: 0.0,
            ..DspConfig::default()
        };
        let dry_out = dsp_dry.process_sample(0.6123, -0.4567, &dry_mix_cfg);
        assert_eq!(dry_out.out_l.to_bits(), 0.6123_f32.to_bits());
        assert_eq!(dry_out.out_r.to_bits(), (-0.4567_f32).to_bits());
    }

    #[test]
    fn test_ui_layout_column_widths_fit_window() {
        // CentralPanel inner margins (8.0 px left + 8.0 px right)
        let central_panel_margins = 16.0_f32;
        let total_columns_width =
            UI_LEFT_COL_WIDTH + UI_COL_GAP + UI_RIGHT_COL_WIDTH + central_panel_margins;
        assert!(
            total_columns_width <= UI_WINDOW_WIDTH as f32,
            "Total columns width ({}) exceeds window width ({})",
            total_columns_width,
            UI_WINDOW_WIDTH
        );

        // 4 SSL knob cells per row inside Group 1 + 3 grid gaps + group margins (12 px)
        let group_margins_px = 12.0_f32;
        let knob_row_width = (UI_KNOB_COLS_MAX as f32) * UI_KNOB_CELL_WIDTH
            + ((UI_KNOB_COLS_MAX - 1) as f32) * UI_KNOB_GRID_SPACING_X
            + group_margins_px;
        assert!(
            knob_row_width <= UI_LEFT_COL_WIDTH,
            "Knob row width ({}) overflows left column width ({})",
            knob_row_width,
            UI_LEFT_COL_WIDTH
        );

        // Compact button row ('-', '+', 'Reset') fits inside each knob cell
        let cell_buttons_width =
            2.0 * UI_KNOB_STEP_BTN_WIDTH + UI_KNOB_RESET_BTN_WIDTH + 2.0 * 3.0;
        assert!(
            cell_buttons_width <= UI_KNOB_CELL_WIDTH,
            "Cell compact buttons width ({}) overflow knob cell width ({})",
            cell_buttons_width,
            UI_KNOB_CELL_WIDTH
        );

        // Combined left-column sections (Section 1: 2 knob rows + Release Mode row + quick
        // preset row; Section 2: clipper mode row + 1 knob row; Section 3: 1 EQ knob row;
        // group headers, separators, margins and gaps) fit within CentralPanel height
        // (UI_WINDOW_HEIGHT - header_and_panel_margins_px = 602.0 px).
        let header_and_panel_margins_px = 48.0_f32;
        let available_left_col_height =
            UI_WINDOW_HEIGHT as f32 - header_and_panel_margins_px;
        let group_header_and_margins_px = 36.0_f32;
        let action_row_height_px = 24.0_f32;
        let section1_height = group_header_and_margins_px
            + 2.0 * UI_KNOB_CELL_HEIGHT
            + UI_KNOB_GRID_SPACING_Y
            + 2.0
            + action_row_height_px
            + 2.0
            + action_row_height_px;
        let section2_height =
            group_header_and_margins_px + action_row_height_px + 2.0 + UI_KNOB_CELL_HEIGHT;
        let section3_height = group_header_and_margins_px + UI_KNOB_CELL_HEIGHT;
        let inter_section_gap_px = 6.0_f32;
        let total_left_col_height = section1_height
            + inter_section_gap_px
            + section2_height
            + inter_section_gap_px
            + section3_height;

        assert!(
            total_left_col_height <= available_left_col_height,
            "Left column height ({}) overflows available panel height ({})",
            total_left_col_height,
            available_left_col_height
        );

        // Empirically verify rendered egui layout fits within 820x650 px in both Manual and
        // AutoTight worst-case ("AUTO (500.0 ms)") readout configurations.
        struct DummyGuiContext;
        impl GuiContext for DummyGuiContext {
            fn plugin_api(&self) -> PluginApi {
                PluginApi::Standalone
            }
            fn request_resize(&self) -> bool {
                false
            }
            unsafe fn raw_begin_set_parameter(&self, _param: ParamPtr) {}
            unsafe fn raw_set_parameter_normalized(&self, _param: ParamPtr, _normalized: f32) {}
            unsafe fn raw_end_set_parameter(&self, _param: ParamPtr) {}
            fn get_state(&self) -> PluginState {
                PluginState {
                    version: String::new(),
                    params: std::collections::BTreeMap::new(),
                    fields: std::collections::BTreeMap::new(),
                }
            }
            fn set_state(&self, _state: PluginState) {}
        }

        let assert_ui_fits = |label: &str, params: Arc<OmorePunchParams>, gain_match_db: f32| {
            let ctx = egui::Context::default();
            let telemetry = Arc::new(MeterTelemetry::default());
            store_f32_relaxed(&telemetry.gain_match_db, gain_match_db);
            let dummy_gui = DummyGuiContext;
            let setter = ParamSetter::new(&dummy_gui);
            let raw_input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(UI_WINDOW_WIDTH as f32, UI_WINDOW_HEIGHT as f32),
                )),
                ..Default::default()
            };

            let mut final_output = None;
            for _ in 0..2 {
                final_output = Some(ctx.run(raw_input.clone(), |ctx| {
                    draw_omore_punch_ui(ctx, &setter, &params, &telemetry);
                }));
            }
            let used = ctx.used_rect();
            let shapes = final_output.expect("egui frame output missing").shapes;
            let max_shape_bottom = shapes
                .iter()
                .map(|clipped| clipped.shape.visual_bounding_rect().bottom())
                .fold(0.0_f32, f32::max);
            let max_inner_bottom = shapes
                .iter()
                .filter_map(|clipped| {
                    let rect = clipped.shape.visual_bounding_rect();
                    (rect.width() < UI_WINDOW_WIDTH as f32 - 1.0).then_some(rect.bottom())
                })
                .fold(0.0_f32, f32::max);
            let max_inner_right = shapes
                .iter()
                .filter_map(|clipped| {
                    let rect = clipped.shape.visual_bounding_rect();
                    (rect.width() < UI_WINDOW_WIDTH as f32 - 1.0).then_some(rect.right())
                })
                .fold(0.0_f32, f32::max);
            assert!(
                used.width() <= UI_WINDOW_WIDTH as f32,
                "[{}] Rendered egui width ({}) exceeds window width ({})",
                label,
                used.width(),
                UI_WINDOW_WIDTH
            );
            assert!(
                used.height() <= UI_WINDOW_HEIGHT as f32,
                "[{}] Rendered egui height ({}) exceeds window height ({})",
                label,
                used.height(),
                UI_WINDOW_HEIGHT
            );
            assert!(
                max_shape_bottom <= UI_WINDOW_HEIGHT as f32,
                "[{}] Painted egui widgets bottom ({}) overflows window height ({})",
                label,
                max_shape_bottom,
                UI_WINDOW_HEIGHT
            );
            assert!(
                max_inner_bottom <= UI_WINDOW_HEIGHT as f32 - 6.0,
                "[{}] Inner widgets bottom ({}) exceeds padded window height ({})",
                label,
                max_inner_bottom,
                UI_WINDOW_HEIGHT as f32 - 6.0
            );
            assert!(
                max_inner_right <= UI_WINDOW_WIDTH as f32 - 6.0,
                "[{}] Inner widgets right ({}) exceeds padded window width ({})",
                label,
                max_inner_right,
                UI_WINDOW_WIDTH as f32 - 6.0
            );
        };

        let manual_params = Arc::new(OmorePunchParams::default());
        assert_ui_fits("manual_default", manual_params, 0.0);

        let auto_params = OmorePunchParams {
            release_mode: EnumParam::new("Release Mode", ReleaseMode::AutoTight),
            release_ms: make_release_ms_param(500.0),
            ..OmorePunchParams::default()
        };
        assert_eq!(auto_params.release_mode.value(), ReleaseMode::AutoTight);
        assert_eq!(auto_params.release_ms.value(), 500.0);
        assert_ui_fits("auto_tight_500ms", Arc::new(auto_params), 0.0);

        let gain_match_params = OmorePunchParams {
            gain_match: BoolParam::new("Gain Match", true),
            ..OmorePunchParams::default()
        };
        assert_ui_fits("gain_match_on_extreme", Arc::new(gain_match_params), -24.0);

        let bypass_params = OmorePunchParams {
            bypass: BoolParam::new("Bypass", true).make_bypass(),
            gain_match: BoolParam::new("Gain Match", true),
            ..OmorePunchParams::default()
        };
        assert_ui_fits("bypass_on_with_gain_match", Arc::new(bypass_params), -12.0);

        for (label, os_mode) in [
            ("oversampling_2x", Oversampling::X2),
            ("oversampling_4x", Oversampling::X4),
        ] {
            let os_params = OmorePunchParams {
                oversampling: EnumParam::new("Oversampling", os_mode),
                ..OmorePunchParams::default()
            };
            assert_ui_fits(label, Arc::new(os_params), 0.0);
        }
    }

    #[test]
    fn test_ui_bypass_button_and_controls_remain_editable() {
        use std::sync::Mutex;

        fn find_text_rect(shape: &egui::epaint::Shape, needle: &str) -> Option<egui::Rect> {
            match shape {
                egui::epaint::Shape::Text(text_shape) => {
                    if text_shape.galley.text().contains(needle) {
                        Some(text_shape.visual_bounding_rect())
                    } else {
                        None
                    }
                }
                egui::epaint::Shape::Vec(items) => {
                    items.iter().find_map(|item| find_text_rect(item, needle))
                }
                _ => None,
            }
        }

        struct TrackingGuiContext {
            calls: Mutex<Vec<(ParamPtr, f32)>>,
        }
        impl GuiContext for TrackingGuiContext {
            fn plugin_api(&self) -> PluginApi {
                PluginApi::Standalone
            }
            fn request_resize(&self) -> bool {
                false
            }
            unsafe fn raw_begin_set_parameter(&self, _param: ParamPtr) {}
            unsafe fn raw_set_parameter_normalized(&self, param: ParamPtr, normalized: f32) {
                self.calls.lock().unwrap().push((param, normalized));
            }
            unsafe fn raw_end_set_parameter(&self, _param: ParamPtr) {}
            fn get_state(&self) -> PluginState {
                PluginState {
                    version: String::new(),
                    params: std::collections::BTreeMap::new(),
                    fields: std::collections::BTreeMap::new(),
                }
            }
            fn set_state(&self, _state: PluginState) {}
        }

        let telemetry = Arc::new(MeterTelemetry::default());
        let base_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(UI_WINDOW_WIDTH as f32, UI_WINDOW_HEIGHT as f32),
            )),
            ..Default::default()
        };

        // Phase A: bypass=false -> clicking [BYPASS: OFF] invokes setter for params.bypass -> true
        let params_off = Arc::new(OmorePunchParams::default());
        let gui_off = TrackingGuiContext {
            calls: Mutex::new(Vec::new()),
        };
        let setter_off = ParamSetter::new(&gui_off);
        let ctx_off = egui::Context::default();
        let render_off = |events: Vec<egui::Event>| {
            let mut input = base_input.clone();
            input.events = events;
            ctx_off.run(input, |ctx| {
                draw_omore_punch_ui(ctx, &setter_off, &params_off, &telemetry);
            })
        };

        let _ = render_off(vec![]);
        let out_off = render_off(vec![]);
        let bypass_pos = out_off
            .shapes
            .iter()
            .find_map(|c| find_text_rect(&c.shape, "[BYPASS: OFF]"))
            .expect("[BYPASS: OFF] button must be painted in header")
            .center();

        let _ = render_off(vec![
            egui::Event::PointerMoved(bypass_pos),
            egui::Event::PointerButton {
                pos: bypass_pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        let _ = render_off(vec![egui::Event::PointerButton {
            pos: bypass_pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        let off_calls = gui_off.calls.lock().unwrap();
        assert!(
            off_calls
                .iter()
                .any(|&(ptr, norm)| ptr == params_off.bypass.as_ptr() && norm >= 0.5),
            "Clicking [BYPASS: OFF] must set bypass=true, got {:?}",
            *off_calls
        );
        drop(off_calls);

        // Verify Oversampling selector ([1x], [2x], [4x]) and Latency readout are painted and interactive
        assert!(
            out_off
                .shapes
                .iter()
                .any(|c| find_text_rect(&c.shape, "Latency: 0 spl").is_some()),
            "Expected default 'Latency: 0 spl' readout in Section 2"
        );
        let os_4x_pos = out_off
            .shapes
            .iter()
            .find_map(|c| find_text_rect(&c.shape, "[4x]"))
            .expect("[4x] oversampling button must be painted in Section 2")
            .center();
        let _ = render_off(vec![
            egui::Event::PointerMoved(os_4x_pos),
            egui::Event::PointerButton {
                pos: os_4x_pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        let _ = render_off(vec![egui::Event::PointerButton {
            pos: os_4x_pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        let os_calls = gui_off.calls.lock().unwrap();
        assert!(
            os_calls
                .iter()
                .any(|&(ptr, norm)| ptr == params_off.oversampling.as_ptr() && (norm - 1.0).abs() < 1e-6),
            "Clicking [4x] must set oversampling=X4 (norm 1.0), got {:?}",
            *os_calls
        );

        // Phase B: bypass=true -> [BYPASS: ON] shown, controls remain editable under opacity 0.55
        let params_on = Arc::new(OmorePunchParams {
            bypass: BoolParam::new("Bypass", true).make_bypass(),
            ..OmorePunchParams::default()
        });
        let gui_on = TrackingGuiContext {
            calls: Mutex::new(Vec::new()),
        };
        let setter_on = ParamSetter::new(&gui_on);
        let ctx_on = egui::Context::default();
        let render_on = |events: Vec<egui::Event>| {
            let mut input = base_input.clone();
            input.events = events;
            ctx_on.run(input, |ctx| {
                draw_omore_punch_ui(ctx, &setter_on, &params_on, &telemetry);
            })
        };

        let _ = render_on(vec![]);
        let out_on = render_on(vec![]);
        assert!(
            out_on
                .shapes
                .iter()
                .any(|c| find_text_rect(&c.shape, "[BYPASS: ON]").is_some()),
            "Header must show [BYPASS: ON] when bypass is enabled"
        );

        // Click [Hard Clip] in left column and [Gain Match: OFF] in right column while bypassed
        let hard_clip_pos = out_on
            .shapes
            .iter()
            .find_map(|c| find_text_rect(&c.shape, "[Hard Clip]"))
            .expect("[Hard Clip] control must remain visible when bypassed")
            .center();
        let _ = render_on(vec![
            egui::Event::PointerMoved(hard_clip_pos),
            egui::Event::PointerButton {
                pos: hard_clip_pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        let _ = render_on(vec![egui::Event::PointerButton {
            pos: hard_clip_pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }]);

        let gm_pos = out_on
            .shapes
            .iter()
            .find_map(|c| find_text_rect(&c.shape, "[Gain Match: OFF]"))
            .expect("[Gain Match: OFF] button must remain visible when bypassed")
            .center();
        let _ = render_on(vec![
            egui::Event::PointerMoved(gm_pos),
            egui::Event::PointerButton {
                pos: gm_pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        let _ = render_on(vec![egui::Event::PointerButton {
            pos: gm_pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }]);

        let on_calls = gui_on.calls.lock().unwrap();
        assert!(
            on_calls
                .iter()
                .any(|&(ptr, _)| ptr == params_on.clipper_mode.as_ptr()),
            "Left-column controls must remain editable under opacity 0.55 while bypassed"
        );
        assert!(
            on_calls
                .iter()
                .any(|&(ptr, norm)| ptr == params_on.gain_match.as_ptr() && norm >= 0.5),
            "Gain Match button must remain editable under opacity 0.55 while bypassed"
        );
    }

    #[test]
    fn test_parse_display_version_variants() {
        assert_eq!(parse_display_version("0.2.1-dev"), ("0.2.1", true));
        assert_eq!(parse_display_version("0.2.1"), ("0.2.1", false));
        assert_eq!(parse_display_version("0.3.0-rc.1"), ("0.3.0-rc.1", false));
        assert_eq!(parse_display_version("1.0.0-alpha"), ("1.0.0-alpha", false));
        assert_eq!(parse_display_version("-dev"), ("-dev", false));
        assert_eq!(parse_display_version(""), ("", false));
    }

    #[test]
    fn test_format_dev_badge_label_variants() {
        assert_eq!(format_dev_badge_label("1d2c5b9"), "[DEV 1d2c5b9]");
        assert_eq!(
            format_dev_badge_label("1d2c5b9-dirty"),
            "[DEV 1d2c5b9-dirty]"
        );
        assert_eq!(format_dev_badge_label("  1d2c5b9  "), "[DEV 1d2c5b9]");
        assert_eq!(format_dev_badge_label(""), "[DEV]");
        assert_eq!(format_dev_badge_label("   "), "[DEV]");
        assert_eq!(format_dev_badge_label("bad\u{00e9}"), "[DEV]");
    }

    #[test]
    fn test_host_version_matches_cargo_pkg_version() {
        assert_eq!(OmorePunch::VERSION, env!("CARGO_PKG_VERSION"));
        let (base_version, is_dev) = parse_display_version(OmorePunch::VERSION);
        assert!(!base_version.is_empty());
        assert_eq!(is_dev, env!("CARGO_PKG_VERSION").ends_with("-dev"));
        if is_dev {
            assert!(!base_version.ends_with("-dev"));
        }
    }

    #[test]
    fn test_ui_header_fits_window_with_dev_badge() {
        // Empirical egui render of worst-case header:
        // "[DEV 1d2c5b9-dirty]" on the left + "[BYPASS: OFF]" + "[CLIP: ACTIVE - CLICK TO RESET]" on the right
        struct NoopGuiContext;
        impl GuiContext for NoopGuiContext {
            fn plugin_api(&self) -> PluginApi {
                PluginApi::Standalone
            }
            fn request_resize(&self) -> bool {
                false
            }
            unsafe fn raw_begin_set_parameter(&self, _param: ParamPtr) {}
            unsafe fn raw_set_parameter_normalized(&self, _param: ParamPtr, _normalized: f32) {}
            unsafe fn raw_end_set_parameter(&self, _param: ParamPtr) {}
            fn get_state(&self) -> PluginState {
                PluginState {
                    version: String::new(),
                    params: std::collections::BTreeMap::new(),
                    fields: std::collections::BTreeMap::new(),
                }
            }
            fn set_state(&self, _state: PluginState) {}
        }

        fn find_text_rect_header(
            shape: &egui::epaint::Shape,
            needle: &str,
        ) -> Option<egui::Rect> {
            match shape {
                egui::epaint::Shape::Text(text_shape) => {
                    if text_shape.galley.text().contains(needle) {
                        Some(text_shape.visual_bounding_rect())
                    } else {
                        None
                    }
                }
                egui::epaint::Shape::Vec(items) => items
                    .iter()
                    .find_map(|item| find_text_rect_header(item, needle)),
                _ => None,
            }
        }

        for bypass_state in [false, true] {
            let ctx = egui::Context::default();
            let telemetry = MeterTelemetry::default();
            telemetry.clip_latched.store(true, Ordering::Relaxed);
            let params = OmorePunchParams {
                bypass: BoolParam::new("Bypass", bypass_state).make_bypass(),
                ..OmorePunchParams::default()
            };
            let noop_gui = NoopGuiContext;
            let setter = ParamSetter::new(&noop_gui);
            let raw_input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(UI_WINDOW_WIDTH as f32, UI_WINDOW_HEIGHT as f32),
                )),
                ..Default::default()
            };

            let mut final_output = None;
            for _ in 0..2 {
                final_output = Some(ctx.run(raw_input.clone(), |ctx| {
                    apply_omore_dark_theme(ctx);
                    draw_header_bar(
                        ctx,
                        &setter,
                        &params,
                        &telemetry,
                        "0.2.1-dev",
                        "1d2c5b9-dirty",
                    );
                    egui::CentralPanel::default().show(ctx, |_| {});
                }));
            }
            let used = ctx.used_rect();
            assert!(
                used.width() <= UI_WINDOW_WIDTH as f32,
                "Rendered egui width ({}) with [DEV 1d2c5b9-dirty] + bypass + latched clip exceeds window width ({})",
                used.width(),
                UI_WINDOW_WIDTH
            );
            let shapes = final_output.expect("egui frame output missing").shapes;
            let max_inner_right = shapes
                .iter()
                .filter_map(|clipped| {
                    let rect = clipped.shape.visual_bounding_rect();
                    (rect.width() < UI_WINDOW_WIDTH as f32 - 1.0).then_some(rect.right())
                })
                .fold(0.0_f32, f32::max);
            assert!(
                max_inner_right <= UI_WINDOW_WIDTH as f32 - 6.0,
                "Inner widgets right ({}) with [DEV 1d2c5b9-dirty] + bypass + latched clip exceeds padded window width ({})",
                max_inner_right,
                UI_WINDOW_WIDTH as f32 - 6.0
            );

            // Preserve constitutional labels intact and ensure single-line non-overlapping header
            let subtitle_rect = shapes
                .iter()
                .find_map(|c| find_text_rect_header(&c.shape, "STEREO DRUM BUS COMPRESSOR & CLIPPER"))
                .expect("Constitutional header subtitle missing");
            let clip_rect = shapes
                .iter()
                .find_map(|c| find_text_rect_header(&c.shape, "[CLIP: ACTIVE - CLICK TO RESET]"))
                .expect("Constitutional clip reset button missing");
            let bypass_label = if bypass_state {
                "[BYPASS: ON]"
            } else {
                "[BYPASS: OFF]"
            };
            let bypass_rect = shapes
                .iter()
                .find_map(|c| find_text_rect_header(&c.shape, bypass_label))
                .expect("Header bypass button missing");

            assert!(
                subtitle_rect.right() < bypass_rect.left(),
                "Header left subtitle ({}) overlaps bypass button ({})",
                subtitle_rect.right(),
                bypass_rect.left()
            );
            assert!(
                bypass_rect.right() < clip_rect.left(),
                "Header bypass button ({}) overlaps clip button ({})",
                bypass_rect.right(),
                clip_rect.left()
            );
            assert!(
                subtitle_rect.bottom().max(bypass_rect.bottom()).max(clip_rect.bottom()) <= 36.0,
                "Header widgets wrapped unexpectedly onto multiple lines"
            );
        }
    }

    #[test]
    fn test_editor_size_ignores_legacy_persisted_editor_state() {
        let plugin = OmorePunch::default();
        assert_eq!(
            plugin.editor_state.size(),
            (UI_WINDOW_WIDTH, UI_WINDOW_HEIGHT)
        );

        // Serialized params must not persist fixed window dimensions across plugin upgrades
        assert!(
            !plugin.params.serialize_fields().contains_key("editor-state"),
            "Fixed-size editor_state must not be persisted in DAW params state"
        );

        // Restoring a legacy DAW state (e.g. v0.2.0 820x560 or v0.3.x 820x650) must keep current dimensions
        for legacy_json in [
            r#"{"size":[820,650]}"#,
            r#"{"size":[820,560]}"#,
            r#"{"size":[820,480]}"#,
        ] {
            let mut legacy_fields = std::collections::BTreeMap::new();
            legacy_fields.insert("editor-state".to_string(), legacy_json.to_string());
            plugin.params.deserialize_fields(&legacy_fields);
            assert_eq!(
                plugin.editor_state.size(),
                (UI_WINDOW_WIDTH, UI_WINDOW_HEIGHT),
                "Legacy editor-state '{}' must not shrink window below {}x{}",
                legacy_json,
                UI_WINDOW_WIDTH,
                UI_WINDOW_HEIGHT
            );
        }
    }

    fn measure_recovery_samples_to_90pct(
        sample_rate: f32,
        mode: ReleaseMode,
        burst_ms: f32,
    ) -> (usize, f32) {
        let mut dsp = StereoPunchDsp::new(sample_rate);
        let cfg = DspConfig {
            input_db: 0.0,
            threshold_db: -24.0,
            ratio: 8.0,
            attack_ms: 1.0,
            release_ms: 80.0,
            release_mode: mode,
            sc_hpf_hz: 20.0,
            auto_makeup: false,
            clipper_mode: ClipperMode::Bypass,
            ..DspConfig::default()
        };

        let burst_samples = ((burst_ms * 0.001) * sample_rate).round() as usize;
        let mut peak_gr = 0.0_f32;
        for n in 0..burst_samples {
            let phase = 2.0 * std::f32::consts::PI * 1000.0 * (n as f32) / sample_rate;
            let s = 0.8_f32 * phase.sin();
            let out = dsp.process_sample(s, s, &cfg);
            peak_gr = peak_gr.max(out.gr_db);
        }

        let target_recovered_gr = peak_gr * 0.10;
        let max_release_samples = (6.0 * sample_rate).round() as usize;
        for n in 1..=max_release_samples {
            let out = dsp.process_sample(0.0, 0.0, &cfg);
            if out.gr_db <= target_recovered_gr {
                return (n, peak_gr);
            }
        }

        (max_release_samples, peak_gr)
    }

    #[test]
    fn test_auto_release_transient_vs_sustained_recovery() {
        for mode in [
            ReleaseMode::AutoTight,
            ReleaseMode::AutoPunch,
            ReleaseMode::AutoGlue,
        ] {
            let mut short_ms_per_sr = Vec::new();
            let mut long_ms_per_sr = Vec::new();

            for sr in [44100.0_f32, 48000.0_f32, 96000.0_f32] {
                let (short_samples, short_peak) =
                    measure_recovery_samples_to_90pct(sr, mode, 15.0);
                let (long_samples, long_peak) =
                    measure_recovery_samples_to_90pct(sr, mode, 400.0);

                assert!(
                    short_peak > 8.0 && long_peak > 8.0,
                    "Mode {:?} sr={}: expected > 8 dB GR (short={:.2}, long={:.2})",
                    mode,
                    sr,
                    short_peak,
                    long_peak
                );
                assert!(
                    (long_samples as f32) >= (short_samples as f32) * 2.0,
                    "Mode {:?} sr={}: expected short burst recovery ({} samp) >= 2x faster than sustained ({} samp)",
                    mode,
                    sr,
                    short_samples,
                    long_samples
                );

                short_ms_per_sr.push((short_samples as f32) * 1000.0 / sr);
                long_ms_per_sr.push((long_samples as f32) * 1000.0 / sr);
            }

            let short_spread = short_ms_per_sr
                .iter()
                .copied()
                .fold(0.0_f32, f32::max)
                - short_ms_per_sr
                    .iter()
                    .copied()
                    .fold(f32::INFINITY, f32::min);
            let long_spread = long_ms_per_sr
                .iter()
                .copied()
                .fold(0.0_f32, f32::max)
                - long_ms_per_sr
                    .iter()
                    .copied()
                    .fold(f32::INFINITY, f32::min);
            assert!(
                short_spread < 10.0,
                "Mode {:?}: short recovery time spread across 44.1/48/96k too large ({:.2} ms)",
                mode,
                short_spread
            );
            assert!(
                long_spread < 25.0,
                "Mode {:?}: sustained recovery time spread across 44.1/48/96k too large ({:.2} ms)",
                mode,
                long_spread
            );
        }
    }

    #[test]
    fn test_auto_release_profile_ordering() {
        let sr = 48000.0_f32;
        let (tight_short, _) = measure_recovery_samples_to_90pct(sr, ReleaseMode::AutoTight, 15.0);
        let (punch_short, _) = measure_recovery_samples_to_90pct(sr, ReleaseMode::AutoPunch, 15.0);
        let (glue_short, _) = measure_recovery_samples_to_90pct(sr, ReleaseMode::AutoGlue, 15.0);
        assert!(
            tight_short < punch_short && punch_short < glue_short,
            "Short burst recovery must order AutoTight ({}) < AutoPunch ({}) < AutoGlue ({})",
            tight_short,
            punch_short,
            glue_short
        );

        let (tight_long, _) = measure_recovery_samples_to_90pct(sr, ReleaseMode::AutoTight, 400.0);
        let (punch_long, _) = measure_recovery_samples_to_90pct(sr, ReleaseMode::AutoPunch, 400.0);
        let (glue_long, _) = measure_recovery_samples_to_90pct(sr, ReleaseMode::AutoGlue, 400.0);
        assert!(
            tight_long < punch_long && punch_long < glue_long,
            "Sustained recovery must order AutoTight ({}) < AutoPunch ({}) < AutoGlue ({})",
            tight_long,
            punch_long,
            glue_long
        );
    }

    #[test]
    fn test_auto_release_manual_bit_exact_compatibility() {
        let sr = 48000.0_f32;

        // 1. In Manual mode, manual release_ms controls recovery directly via single exponential stage
        let (manual_fast, _) =
            measure_recovery_samples_to_90pct(sr, ReleaseMode::Manual, 400.0);
        let mut dsp_manual_slow = StereoPunchDsp::new(sr);
        let cfg_manual_slow = DspConfig {
            input_db: 0.0,
            threshold_db: -24.0,
            ratio: 8.0,
            attack_ms: 1.0,
            release_ms: 320.0,
            release_mode: ReleaseMode::Manual,
            sc_hpf_hz: 20.0,
            auto_makeup: false,
            clipper_mode: ClipperMode::Bypass,
            ..DspConfig::default()
        };
        let burst = (0.4 * sr) as usize;
        let mut peak = 0.0_f32;
        for n in 0..burst {
            let phase = 2.0 * std::f32::consts::PI * 1000.0 * (n as f32) / sr;
            let s = 0.8_f32 * phase.sin();
            peak = peak.max(dsp_manual_slow.process_sample(s, s, &cfg_manual_slow).gr_db);
        }
        let mut manual_slow = 0_usize;
        for n in 1..=(6.0 * sr) as usize {
            if dsp_manual_slow
                .process_sample(0.0, 0.0, &cfg_manual_slow)
                .gr_db
                <= peak * 0.10
            {
                manual_slow = n;
                break;
            }
        }
        assert!(
            manual_slow > manual_fast * 3,
            "Manual mode must scale with manual release_ms (80ms={} vs 320ms={})",
            manual_fast,
            manual_slow
        );

        // Verify Manual release follows single-stage exponential decay from steady GR
        let mut dsp_exp = StereoPunchDsp::new(sr);
        let cfg_manual_80 = DspConfig {
            release_ms: 80.0,
            ..cfg_manual_slow
        };
        for _ in 0..2000 {
            dsp_exp.process_sample(0.8, 0.8, &cfg_manual_80);
        }
        let gr_start = dsp_exp.env_gr_db;
        let coeff = (-1.0_f32 / (0.080 * sr)).exp();
        for step in 1..=2000 {
            let out = dsp_exp.process_sample(0.0, 0.0, &cfg_manual_80);
            let expected = gr_start * coeff.powi(step);
            assert!(
                (out.gr_db - expected).abs() < 1.0e-4,
                "Manual release step {} deviated from single-stage exponential: got {} expected {}",
                step,
                out.gr_db,
                expected
            );
        }

        // 2. In every Auto-Release mode, manual release_ms has zero effect on output or GR
        for mode in [
            ReleaseMode::AutoTight,
            ReleaseMode::AutoPunch,
            ReleaseMode::AutoGlue,
        ] {
            let mut dsp_a = StereoPunchDsp::new(sr);
            let mut dsp_b = StereoPunchDsp::new(sr);
            let cfg_a = DspConfig {
                release_ms: 10.0,
                release_mode: mode,
                ..cfg_manual_slow
            };
            let cfg_b = DspConfig {
                release_ms: 500.0,
                release_mode: mode,
                ..cfg_manual_slow
            };

            for n in 0..20000 {
                let s = if n < 4800 {
                    let phase = 2.0 * std::f32::consts::PI * 1000.0 * (n as f32) / sr;
                    0.8 * phase.sin()
                } else {
                    0.0
                };
                let out_a = dsp_a.process_sample(s, -s * 0.7, &cfg_a);
                let out_b = dsp_b.process_sample(s, -s * 0.7, &cfg_b);
                assert_eq!(out_a.out_l.to_bits(), out_b.out_l.to_bits());
                assert_eq!(out_a.out_r.to_bits(), out_b.out_r.to_bits());
                assert_eq!(out_a.gr_db.to_bits(), out_b.gr_db.to_bits());
            }
        }
    }

    #[test]
    fn test_auto_release_mode_switch_continuity_and_stereo_link() {
        let sr = 48000.0_f32;
        let mut dsp = StereoPunchDsp::new(sr);
        let schedule = [
            ReleaseMode::Manual,
            ReleaseMode::AutoTight,
            ReleaseMode::AutoPunch,
            ReleaseMode::AutoGlue,
            ReleaseMode::Manual,
        ];

        let mut cfg = DspConfig {
            input_db: 0.0,
            threshold_db: -24.0,
            ratio: 8.0,
            attack_ms: 1.0,
            release_ms: 80.0,
            release_mode: ReleaseMode::Manual,
            sc_hpf_hz: 20.0,
            auto_makeup: false,
            clipper_mode: ClipperMode::Bypass,
            ..DspConfig::default()
        };

        let mut prev_gr_db = 0.0_f32;
        let mut max_gr_jump_db = 0.0_f32;

        // Exercise transitions both during active sustained compression and during release
        for phase_idx in 0..2 {
            for (seg_idx, &mode) in schedule.iter().enumerate() {
                cfg.release_mode = mode;
                let seg_len = 2400_usize;
                for n in 0..seg_len {
                    let global_n = (phase_idx * schedule.len() + seg_idx) * seg_len + n;
                    let amp = if phase_idx == 0 || (seg_idx % 2 == 0) {
                        0.8_f32
                    } else {
                        0.05_f32
                    };
                    let phase = 2.0 * std::f32::consts::PI * 1000.0 * (global_n as f32) / sr;
                    let s = phase.sin();
                    let in_l = amp * s;
                    let in_r = (amp * 0.25) * s;

                    let out = dsp.process_sample(in_l, in_r, &cfg);
                    assert!(out.out_l.is_finite() && out.out_r.is_finite());
                    assert!(out.gr_db.is_finite());

                    if global_n > 0 {
                        let jump = (out.gr_db - prev_gr_db).abs();
                        max_gr_jump_db = max_gr_jump_db.max(jump);
                    }
                    prev_gr_db = out.gr_db;

                    // Stereo-linked detector must apply identical gain to L and R despite 12 dB offset
                    assert!(
                        (out.out_r - 0.25 * out.out_l).abs() < 1.0e-5,
                        "Stereo link imbalance at mode {:?} sample {}: L={}, R={}",
                        mode,
                        global_n,
                        out.out_l,
                        out.out_r
                    );
                }
            }
        }

        assert!(
            max_gr_jump_db <= 1.0,
            "Sample-to-sample GR jump {} dB exceeded 1.0 dB threshold during mode switches",
            max_gr_jump_db
        );
    }

    #[test]
    fn test_plugin_metadata_and_daw_compat_ids() {
        assert_eq!(OmorePunch::NAME, "Omore Punch");
        assert_eq!(OmorePunch::VENDOR, "Omore");
        assert_eq!(OmorePunch::VERSION, env!("CARGO_PKG_VERSION"));
        assert_eq!(OmorePunch::VST3_CLASS_ID, *b"OmorePunchBusV01");
        assert_eq!(OmorePunch::CLAP_ID, "local.omore-audio.omore-punch");
        assert_eq!(
            OmorePunch::VST3_SUBCATEGORIES,
            &[
                Vst3SubCategory::Fx,
                Vst3SubCategory::Dynamics,
                Vst3SubCategory::Distortion,
                Vst3SubCategory::Stereo,
            ]
        );
    }

    fn measure_gain_match_rms_db(
        sr: f32,
        cfg: &DspConfig,
        freq_hz: f32,
        amp_l: f32,
        amp_r: f32,
        settle_sec: f32,
        measure_sec: f32,
    ) -> (f32, f32, f32, f32, f32) {
        let mut dsp = StereoPunchDsp::new(sr);
        let settle_samples = (settle_sec * sr).round() as usize;
        let measure_samples = (measure_sec * sr).round() as usize;

        let mut in_sq_l = 0.0_f64;
        let mut in_sq_r = 0.0_f64;
        let mut out_sq_l = 0.0_f64;
        let mut out_sq_r = 0.0_f64;

        for n in 0..(settle_samples + measure_samples) {
            let phase = 2.0 * std::f32::consts::PI * freq_hz * (n as f32) / sr;
            let s = phase.sin();
            let in_l = amp_l * s;
            let in_r = amp_r * s;
            let out = dsp.process_sample(in_l, in_r, cfg);
            assert!(out.out_l.is_finite() && out.out_r.is_finite());

            if n >= settle_samples {
                in_sq_l += (in_l as f64) * (in_l as f64);
                in_sq_r += (in_r as f64) * (in_r as f64);
                out_sq_l += (out.out_l as f64) * (out.out_l as f64);
                out_sq_r += (out.out_r as f64) * (out.out_r as f64);
            }
        }

        let inv_n = 1.0 / (measure_samples as f64);
        let in_rms_l = (in_sq_l * inv_n).sqrt() as f32;
        let in_rms_r = (in_sq_r * inv_n).sqrt() as f32;
        let out_rms_l = (out_sq_l * inv_n).sqrt() as f32;
        let out_rms_r = (out_sq_r * inv_n).sqrt() as f32;

        let in_total_rms = (0.5 * (in_sq_l + in_sq_r) * inv_n).sqrt() as f32;
        let out_total_rms = (0.5 * (out_sq_l + out_sq_r) * inv_n).sqrt() as f32;
        let diff_db = 20.0 * (out_total_rms / in_total_rms.max(1.0e-12)).log10();

        (diff_db, in_rms_l, in_rms_r, out_rms_l, out_rms_r)
    }

    #[test]
    fn test_gain_match_post_processing_convergence_and_stereo_balance() {
        let scenarios = [
            (
                "heavy_comp_no_makeup",
                DspConfig {
                    input_db: 0.0,
                    threshold_db: -24.0,
                    ratio: 8.0,
                    auto_makeup: false,
                    makeup_db: 0.0,
                    clipper_mode: ClipperMode::Bypass,
                    gain_match: true,
                    ..DspConfig::default()
                },
                1000.0_f32,
                0.4_f32,
                0.4_f32,
            ),
            (
                "eq_auto_makeup_drive_soft_clip",
                DspConfig {
                    input_db: 3.0,
                    threshold_db: -18.0,
                    ratio: 4.0,
                    auto_makeup: true,
                    makeup_db: 6.0,
                    eq_high_shelf_db: 9.0,
                    clipper_mode: ClipperMode::SoftClip,
                    ceiling_db: -3.0,
                    gain_match: true,
                    ..DspConfig::default()
                },
                8000.0_f32,
                0.3_f32,
                0.3_f32,
            ),
            (
                "hard_clip_low_ceiling_post_clipper",
                DspConfig {
                    input_db: 6.0,
                    threshold_db: 0.0,
                    ratio: 1.0,
                    auto_makeup: false,
                    makeup_db: 0.0,
                    clipper_mode: ClipperMode::HardClip,
                    ceiling_db: -6.0,
                    gain_match: true,
                    ..DspConfig::default()
                },
                500.0_f32,
                0.5_f32,
                0.5_f32,
            ),
            (
                "eq_500hz_cut",
                DspConfig {
                    threshold_db: 0.0,
                    ratio: 1.0,
                    auto_makeup: false,
                    eq_mid_cut_db: -9.0,
                    clipper_mode: ClipperMode::Bypass,
                    gain_match: true,
                    ..DspConfig::default()
                },
                500.0_f32,
                0.35_f32,
                0.35_f32,
            ),
        ];

        for sr in [44100.0_f32, 48000.0_f32, 96000.0_f32] {
            for (name, cfg, freq_hz, amp_l, amp_r) in &scenarios {
                let (diff_db, _, _, _, _) =
                    measure_gain_match_rms_db(sr, cfg, *freq_hz, *amp_l, *amp_r, 2.5, 0.5);
                assert!(
                    diff_db.abs() <= 0.5,
                    "sr={} scenario '{}': RMS mismatch {:.3} dB exceeded 0.5 dB",
                    sr,
                    name,
                    diff_db
                );
            }
        }

        // Stereo balance must remain identical (0.0 dB shift) with asymmetric L/R signal
        let asym_cfg = DspConfig {
            threshold_db: -20.0,
            ratio: 4.0,
            auto_makeup: true,
            makeup_db: 3.0,
            eq_high_shelf_db: 6.0,
            clipper_mode: ClipperMode::Bypass,
            gain_match: true,
            ..DspConfig::default()
        };
        let (diff_db, in_l, in_r, out_l, out_r) =
            measure_gain_match_rms_db(48000.0, &asym_cfg, 1000.0, 0.5, 0.15, 2.5, 0.5);
        assert!(diff_db.abs() <= 0.5);
        let in_lr_db = 20.0 * (in_l / in_r).log10();
        let out_lr_db = 20.0 * (out_l / out_r).log10();
        assert!(
            (in_lr_db - out_lr_db).abs() < 1.0e-3,
            "Gain Match altered L/R stereo balance: in={:.4} dB vs out={:.4} dB",
            in_lr_db,
            out_lr_db
        );

        // Compensation bounds [-24, +24] dB and final safety clamp [-4.0, 4.0]
        let mut dsp_extreme = StereoPunchDsp::new(48000.0);
        let extreme_drop_cfg = DspConfig {
            input_db: -12.0,
            threshold_db: -40.0,
            ratio: 20.0,
            auto_makeup: false,
            makeup_db: -12.0,
            clipper_mode: ClipperMode::HardClip,
            ceiling_db: -6.0,
            gain_match: true,
            ..DspConfig::default()
        };
        let mut max_observed_trim = 0.0_f32;
        for n in 0..192000 {
            let phase = 2.0 * std::f32::consts::PI * 1000.0 * (n as f32) / 48000.0;
            let s = 0.9 * phase.sin();
            let out = dsp_extreme.process_sample(s, s, &extreme_drop_cfg);
            assert!(out.out_l.abs() <= SAFETY_CLAMP_LIMIT);
            assert!(out.out_r.abs() <= SAFETY_CLAMP_LIMIT);
            assert!(
                out.gain_match_db >= GAIN_MATCH_MIN_DB && out.gain_match_db <= GAIN_MATCH_MAX_DB
            );
            max_observed_trim = max_observed_trim.max(out.gain_match_db);
        }
        assert!(
            (max_observed_trim - GAIN_MATCH_MAX_DB).abs() < 0.1,
            "Expected positive trim to saturate cleanly at +24.0 dB, got {:.3} dB",
            max_observed_trim
        );
    }

    #[test]
    fn test_gain_match_smooth_toggle_and_defaults() {
        assert!(!DspConfig::default().gain_match);
        assert!(!OmorePunchParams::default().gain_match.value());

        let sr = 48000.0_f32;
        let mut dsp = StereoPunchDsp::new(sr);
        let mut cfg = DspConfig {
            threshold_db: 0.0,
            ratio: 1.0,
            auto_makeup: false,
            makeup_db: 6.0,
            clipper_mode: ClipperMode::Bypass,
            gain_match: false,
            ..DspConfig::default()
        };

        // Phase 1: Gain Match OFF -> trim stays strictly 0.0
        let mut prev_trim_db = 0.0_f32;
        let mut max_step_db = 0.0_f32;
        for n in 0..24000 {
            let phase = 2.0 * std::f32::consts::PI * 1000.0 * (n as f32) / sr;
            let s = 0.25 * phase.sin();
            let out = dsp.process_sample(s, s, &cfg);
            assert_eq!(out.gain_match_db, 0.0);
        }

        // Phase 2: Toggle ON -> smooth convergence toward -6.0 dB with no abrupt jumps
        cfg.gain_match = true;
        for n in 0..72000 {
            let phase = 2.0 * std::f32::consts::PI * 1000.0 * (n as f32) / sr;
            let s = 0.25 * phase.sin();
            let out = dsp.process_sample(s, s, &cfg);
            max_step_db = max_step_db.max((out.gain_match_db - prev_trim_db).abs());
            prev_trim_db = out.gain_match_db;
        }
        assert!(
            (prev_trim_db + 6.0).abs() < 0.25,
            "Expected convergence near -6.0 dB after toggle ON, got {:.3} dB",
            prev_trim_db
        );

        // Phase 3: Toggle OFF -> smooth return to exact 0.0 dB
        cfg.gain_match = false;
        for n in 0..48000 {
            let phase = 2.0 * std::f32::consts::PI * 1000.0 * (n as f32) / sr;
            let s = 0.25 * phase.sin();
            let out = dsp.process_sample(s, s, &cfg);
            max_step_db = max_step_db.max((out.gain_match_db - prev_trim_db).abs());
            prev_trim_db = out.gain_match_db;
        }
        assert_eq!(
            prev_trim_db, 0.0,
            "Expected exact 0.0 dB once settled after toggle OFF"
        );
        assert!(
            max_step_db < 0.01,
            "Sample-to-sample trim step ({:.5} dB) too steep during ON/OFF transitions",
            max_step_db
        );

        // Verify Gain Match flags out.clipped if final matched output exceeds 0 dBFS (> 1.0)
        // even with ClipperMode::Bypass
        let mut dsp_clip = StereoPunchDsp::new(sr);
        let clip_flag_cfg = DspConfig {
            input_db: 0.0,
            threshold_db: 0.0,
            ratio: 1.0,
            auto_makeup: false,
            makeup_db: -12.0,
            clipper_mode: ClipperMode::Bypass,
            gain_match: true,
            ..DspConfig::default()
        };
        let mut saw_over_zero_dbfs = false;
        let mut saw_clipped_flag = false;
        for n in 0..72000 {
            let phase = 2.0 * std::f32::consts::PI * 500.0 * (n as f32) / sr;
            let s = 1.5 * phase.sin();
            let out = dsp_clip.process_sample(s, s, &clip_flag_cfg);
            if out.out_l.abs() > 1.0 || out.out_r.abs() > 1.0 {
                saw_over_zero_dbfs = true;
                if out.clipped {
                    saw_clipped_flag = true;
                }
            }
        }
        assert!(saw_over_zero_dbfs && saw_clipped_flag);
    }

    #[test]
    fn test_gain_match_silence_hold_and_transient_preservation() {
        let sr = 48000.0_f32;

        // 1. Cold-start silence / sub-threshold noise (-70 dBFS) stays strictly at 0.0 dB
        let mut dsp_cold = StereoPunchDsp::new(sr);
        let cold_cfg = DspConfig {
            threshold_db: 0.0,
            ratio: 1.0,
            auto_makeup: false,
            makeup_db: -12.0,
            clipper_mode: ClipperMode::Bypass,
            gain_match: true,
            ..DspConfig::default()
        };
        let noise_amp_70dbfs = db_to_lin(-70.0);
        for n in 0..96000 {
            let phase = 2.0 * std::f32::consts::PI * 1000.0 * (n as f32) / sr;
            let s = noise_amp_70dbfs * phase.sin();
            let out = dsp_cold.process_sample(s, s, &cold_cfg);
            assert_eq!(
                out.gain_match_db, 0.0,
                "Cold-start -70 dBFS noise must not trigger Gain Match boost (sample {})",
                n
            );
        }

        // 2. Mid-stream silence holds last valid trim without drifting toward +24 dB
        let mut dsp_hold = StereoPunchDsp::new(sr);
        let active_cfg = DspConfig {
            threshold_db: 0.0,
            ratio: 1.0,
            auto_makeup: false,
            makeup_db: 8.0,
            clipper_mode: ClipperMode::Bypass,
            gain_match: true,
            ..DspConfig::default()
        };
        for n in 0..96000 {
            let phase = 2.0 * std::f32::consts::PI * 1000.0 * (n as f32) / sr;
            let s = 0.25 * phase.sin();
            dsp_hold.process_sample(s, s, &active_cfg);
        }
        let converged_trim = dsp_hold.gm_gain_db;
        assert!(
            (converged_trim + 8.0).abs() < 0.25,
            "Expected ~ -8.0 dB trim before break, got {:.3} dB",
            converged_trim
        );

        // Feed 3 seconds of -70 dBFS noise / silence: trim must hold near converged_trim
        for n in 0..144000 {
            let phase = 2.0 * std::f32::consts::PI * 1000.0 * (n as f32) / sr;
            let s = if n < 72000 {
                noise_amp_70dbfs * phase.sin()
            } else {
                0.0
            };
            let out = dsp_hold.process_sample(s, s, &active_cfg);
            assert!(
                (out.gain_match_db - converged_trim).abs() < 0.1,
                "Hold drifted during silence at sample {}: got {:.3} dB vs {:.3} dB",
                n,
                out.gain_match_db,
                converged_trim
            );
        }

        // First active sample on resume uses held trim immediately
        let resume_out = dsp_hold.process_sample(0.25, 0.25, &active_cfg);
        assert!((resume_out.gain_match_db - converged_trim).abs() < 0.1);

        // 3. Percussive drum bursts preserve transient punch without rapid pumping
        let mut dsp_drums = StereoPunchDsp::new(sr);
        let drum_cfg = DspConfig {
            threshold_db: -20.0,
            ratio: 4.0,
            attack_ms: 5.0,
            release_ms: 80.0,
            auto_makeup: false,
            makeup_db: 0.0,
            clipper_mode: ClipperMode::SoftClip,
            ceiling_db: 0.0,
            gain_match: true,
            ..DspConfig::default()
        };
        let period = (0.4 * sr) as usize;
        let hit_len = (0.015 * sr) as usize;
        let mut attack_trim_span = 0.0_f32;
        for beat in 0..12 {
            let mut min_hit_trim = f32::INFINITY;
            let mut max_hit_trim = f32::NEG_INFINITY;
            for idx in 0..period {
                let amp = if idx < hit_len { 0.6 } else { 0.025 };
                let phase =
                    2.0 * std::f32::consts::PI * 180.0 * ((beat * period + idx) as f32) / sr;
                let s = amp * phase.sin();
                let out = dsp_drums.process_sample(s, s, &drum_cfg);
                if beat >= 8 && idx < hit_len {
                    min_hit_trim = min_hit_trim.min(out.gain_match_db);
                    max_hit_trim = max_hit_trim.max(out.gain_match_db);
                }
            }
            if beat >= 8 {
                attack_trim_span = attack_trim_span.max(max_hit_trim - min_hit_trim);
            }
        }
        assert!(
            attack_trim_span < 0.25,
            "Gain Match modulated too rapidly across 15 ms drum hit ({:.3} dB)",
            attack_trim_span
        );
    }

    #[repr(C)]
    struct TestClapAudioBuffer {
        data32: *mut *mut f32,
        data64: *mut *mut f64,
        channel_count: u32,
        latency: u32,
        constant_mask: u64,
    }

    #[repr(C)]
    struct TestClapInputEvents {
        ctx: *mut std::ffi::c_void,
        size: Option<unsafe extern "C" fn(list: *const TestClapInputEvents) -> u32>,
        get: Option<
            unsafe extern "C" fn(
                list: *const TestClapInputEvents,
                index: u32,
            ) -> *const std::ffi::c_void,
        >,
    }

    #[repr(C)]
    struct TestClapOutputEvents {
        ctx: *mut std::ffi::c_void,
        try_push: Option<
            unsafe extern "C" fn(
                list: *const TestClapOutputEvents,
                event: *const std::ffi::c_void,
            ) -> bool,
        >,
    }

    #[repr(C)]
    struct TestClapProcess {
        steady_time: i64,
        frames_count: u32,
        transport: *const std::ffi::c_void,
        audio_inputs: *const TestClapAudioBuffer,
        audio_outputs: *mut TestClapAudioBuffer,
        audio_inputs_count: u32,
        audio_outputs_count: u32,
        in_events: *const TestClapInputEvents,
        out_events: *const TestClapOutputEvents,
    }

    #[repr(C)]
    struct TestClapParamInfo {
        id: u32,
        flags: u32,
        cookie: *mut std::ffi::c_void,
        name: [std::ffi::c_char; 256],
        module: [std::ffi::c_char; 1024],
        min_value: f64,
        max_value: f64,
        default_value: f64,
    }

    #[repr(C)]
    struct TestClapPluginParams {
        count: Option<
            unsafe extern "C" fn(plugin: *const nih_plug::wrapper::clap::clap_plugin) -> u32,
        >,
        get_info: Option<
            unsafe extern "C" fn(
                plugin: *const nih_plug::wrapper::clap::clap_plugin,
                param_index: u32,
                param_info: *mut TestClapParamInfo,
            ) -> bool,
        >,
        get_value: Option<
            unsafe extern "C" fn(
                plugin: *const nih_plug::wrapper::clap::clap_plugin,
                param_id: u32,
                out_value: *mut f64,
            ) -> bool,
        >,
        value_to_text: Option<
            unsafe extern "C" fn(
                plugin: *const nih_plug::wrapper::clap::clap_plugin,
                param_id: u32,
                value: f64,
                out_buffer: *mut std::ffi::c_char,
                out_buffer_capacity: u32,
            ) -> bool,
        >,
        text_to_value: Option<
            unsafe extern "C" fn(
                plugin: *const nih_plug::wrapper::clap::clap_plugin,
                param_id: u32,
                param_value_text: *const std::ffi::c_char,
                out_value: *mut f64,
            ) -> bool,
        >,
        flush: Option<
            unsafe extern "C" fn(
                plugin: *const nih_plug::wrapper::clap::clap_plugin,
                in_: *const TestClapInputEvents,
                out: *const TestClapOutputEvents,
            ),
        >,
    }

    unsafe extern "C" fn test_clap_host_get_extension(
        _host: *const nih_plug::wrapper::clap::clap_host,
        _extension_id: *const std::ffi::c_char,
    ) -> *const std::ffi::c_void {
        std::ptr::null()
    }

    unsafe extern "C" fn test_clap_host_noop(_host: *const nih_plug::wrapper::clap::clap_host) {}

    unsafe extern "C" fn test_clap_in_events_size(_list: *const TestClapInputEvents) -> u32 {
        0
    }

    unsafe extern "C" fn test_clap_in_events_get(
        _list: *const TestClapInputEvents,
        _index: u32,
    ) -> *const std::ffi::c_void {
        std::ptr::null()
    }

    unsafe extern "C" fn test_clap_out_events_push(
        _list: *const TestClapOutputEvents,
        _event: *const std::ffi::c_void,
    ) -> bool {
        true
    }

    fn process_clap_stereo_block(
        plugin: *const nih_plug::wrapper::clap::clap_plugin,
        sample_rate: f64,
        steady_time: i64,
        left: &[f32],
        right: &[f32],
    ) {
        assert_eq!(left.len(), right.len());
        let frames = left.len();
        let mut in_l = left.to_vec();
        let mut in_r = right.to_vec();
        let mut out_l = vec![0.0_f32; frames];
        let mut out_r = vec![0.0_f32; frames];

        let mut in_ptrs = [in_l.as_mut_ptr(), in_r.as_mut_ptr()];
        let mut out_ptrs = [out_l.as_mut_ptr(), out_r.as_mut_ptr()];

        let in_buf = TestClapAudioBuffer {
            data32: in_ptrs.as_mut_ptr(),
            data64: std::ptr::null_mut(),
            channel_count: 2,
            latency: 0,
            constant_mask: 0,
        };
        let mut out_buf = TestClapAudioBuffer {
            data32: out_ptrs.as_mut_ptr(),
            data64: std::ptr::null_mut(),
            channel_count: 2,
            latency: 0,
            constant_mask: 0,
        };

        let in_events = TestClapInputEvents {
            ctx: std::ptr::null_mut(),
            size: Some(test_clap_in_events_size),
            get: Some(test_clap_in_events_get),
        };
        let out_events = TestClapOutputEvents {
            ctx: std::ptr::null_mut(),
            try_push: Some(test_clap_out_events_push),
        };

        let proc_data = TestClapProcess {
            steady_time,
            frames_count: frames as u32,
            transport: std::ptr::null(),
            audio_inputs: &in_buf,
            audio_outputs: &mut out_buf,
            audio_inputs_count: 1,
            audio_outputs_count: 1,
            in_events: &in_events,
            out_events: &out_events,
        };

        unsafe {
            let process_fn = (*plugin).process.expect("CLAP process callback missing");
            let status = process_fn(
                plugin,
                &proc_data as *const TestClapProcess as *const _,
            );
            assert!(
                status >= 1,
                "Expected valid CLAP process status at {} Hz, got {}",
                sample_rate,
                status
            );
        }
    }

    #[test]
    fn test_clap_gain_adjustment_metering_abi_and_closed_ui() {
        use nih_plug::wrapper::clap::{
            clap_host, clap_plugin_factory, CLAP_PLUGIN_FACTORY_ID, CLAP_VERSION,
        };
        use std::ffi::CStr;

        let host_name = b"ReaperTestHost\0";
        let host_vendor = b"CockosTest\0";
        let host_url = b"https://example.invalid\0";
        let host_ver = b"7.0\0";

        let host = clap_host {
            clap_version: CLAP_VERSION,
            host_data: std::ptr::null_mut(),
            name: host_name.as_ptr() as *const std::ffi::c_char,
            vendor: host_vendor.as_ptr() as *const std::ffi::c_char,
            url: host_url.as_ptr() as *const std::ffi::c_char,
            version: host_ver.as_ptr() as *const std::ffi::c_char,
            get_extension: Some(test_clap_host_get_extension),
            request_restart: Some(test_clap_host_noop),
            request_process: Some(test_clap_host_noop),
            request_callback: Some(test_clap_host_noop),
        };

        unsafe {
            let init_fn = super::clap::clap_entry.init.expect("clap init missing");
            assert!(init_fn(std::ptr::null()));

            let get_factory_fn = super::clap::clap_entry
                .get_factory
                .expect("clap get_factory missing");
            let factory = get_factory_fn(CLAP_PLUGIN_FACTORY_ID.as_ptr())
                as *const clap_plugin_factory;
            assert!(!factory.is_null(), "CLAP factory must not be null");

            let count_fn = (*factory).get_plugin_count.unwrap();
            assert_eq!(count_fn(factory), 1);

            let desc_fn = (*factory).get_plugin_descriptor.unwrap();
            let desc = desc_fn(factory, 0);
            assert!(!desc.is_null());
            assert_eq!(
                CStr::from_ptr((*desc).id).to_str().unwrap(),
                OmorePunch::CLAP_ID
            );

            let create_fn = (*factory).create_plugin.unwrap();
            let plugin_a = create_fn(factory, &host, (*desc).id);
            let plugin_b = create_fn(factory, &host, (*desc).id);
            assert!(!plugin_a.is_null() && !plugin_b.is_null());

            assert!(((*plugin_a).init.unwrap())(plugin_a));
            assert!(((*plugin_b).init.unwrap())(plugin_b));

            let get_ext_a = (*plugin_a).get_extension.unwrap();
            let get_ext_b = (*plugin_b).get_extension.unwrap();
            let gr_ext_id = c"clap.gain-adjustment-metering/0";
            let ext_a = get_ext_a(plugin_a, gr_ext_id.as_ptr())
                as *const super::clap::ClapPluginGainAdjustmentMetering;
            let ext_b = get_ext_b(plugin_b, gr_ext_id.as_ptr())
                as *const super::clap::ClapPluginGainAdjustmentMetering;
            assert!(!ext_a.is_null() && !ext_b.is_null());
            let get_gr_a = (*ext_a).get.expect("clap GR get callback missing");
            let get_gr_b = (*ext_b).get.expect("clap GR get callback missing");

            // Never call gui extension: UI stays closed throughout the entire test.
            assert!(((*plugin_a).activate.unwrap())(plugin_a, 48000.0, 64, 512));
            assert!(((*plugin_b).activate.unwrap())(plugin_b, 48000.0, 64, 512));
            assert!(((*plugin_a).start_processing.unwrap())(plugin_a));
            assert!(((*plugin_b).start_processing.unwrap())(plugin_b));

            // Initial idle state must read exact +0.0 dB.
            let idle_a = get_gr_a(plugin_a);
            let idle_b = get_gr_b(plugin_b);
            assert_eq!(idle_a.to_bits(), 0.0_f64.to_bits());
            assert_eq!(idle_b.to_bits(), 0.0_f64.to_bits());

            // Below default 0 dB threshold must keep GR at exact +0.0 dB.
            let frames = 512;
            let below_thresh: Vec<f32> = (0..frames)
                .map(|i| {
                    let phase = 2.0 * std::f32::consts::PI * 1000.0 * (i as f32) / 48000.0;
                    0.5 * phase.sin()
                })
                .collect();
            process_clap_stereo_block(plugin_a, 48000.0, 0, &below_thresh, &below_thresh);
            assert_eq!(get_gr_a(plugin_a).to_bits(), 0.0_f64.to_bits());

            // Drive >0 dBFS signal ONLY into instance A; instance B receives silence.
            let mut hot = vec![0.0_f32; frames];
            for (i, s) in hot.iter_mut().enumerate() {
                let phase = 2.0 * std::f32::consts::PI * 1000.0 * (i as f32) / 48000.0;
                *s = 2.5 * phase.sin();
            }
            let silence = vec![0.0_f32; frames];

            for block in 0..8 {
                process_clap_stereo_block(plugin_a, 48000.0, (block * frames) as i64, &hot, &hot);
                process_clap_stereo_block(
                    plugin_b,
                    48000.0,
                    (block * frames) as i64,
                    &silence,
                    &silence,
                );
            }

            let active_a = get_gr_a(plugin_a);
            let active_b = get_gr_b(plugin_b);
            assert!(
                (-MAX_GR_METER_DB as f64..=-0.5).contains(&active_a),
                "Expected active CLAP GR in [-24.0, -0.5] dB with UI closed, got {}",
                active_a
            );
            assert_eq!(
                active_b.to_bits(),
                0.0_f64.to_bits(),
                "Silent second CLAP instance must remain isolated at 0.0 dB"
            );

            // Lifecycle resets must return GR to 0.0 dB.
            ((*plugin_a).stop_processing.unwrap())(plugin_a);
            assert_eq!(get_gr_a(plugin_a).to_bits(), 0.0_f64.to_bits());

            assert!(((*plugin_a).start_processing.unwrap())(plugin_a));
            process_clap_stereo_block(plugin_a, 48000.0, 0, &hot, &hot);
            assert!(get_gr_a(plugin_a) < -0.5);
            ((*plugin_a).deactivate.unwrap())(plugin_a);
            assert_eq!(get_gr_a(plugin_a).to_bits(), 0.0_f64.to_bits());

            assert!(((*plugin_a).activate.unwrap())(plugin_a, 48000.0, 64, 512));
            assert!(((*plugin_a).start_processing.unwrap())(plugin_a));
            process_clap_stereo_block(plugin_a, 48000.0, 0, &hot, &hot);
            assert!(get_gr_a(plugin_a) < -0.5);
            ((*plugin_a).reset.unwrap())(plugin_a);
            assert_eq!(get_gr_a(plugin_a).to_bits(), 0.0_f64.to_bits());

            ((*plugin_a).deactivate.unwrap())(plugin_a);
            ((*plugin_b).stop_processing.unwrap())(plugin_b);
            ((*plugin_b).deactivate.unwrap())(plugin_b);
            ((*plugin_a).destroy.unwrap())(plugin_a);
            ((*plugin_b).destroy.unwrap())(plugin_b);

            if let Some(deinit_fn) = super::clap::clap_entry.deinit {
                deinit_fn();
            }
        }
    }

    fn process_vst3_stereo_block(
        proc_if: &nih_plug::wrapper::vst3::vst3_sys::VstPtr<
            dyn nih_plug::wrapper::vst3::vst3_sys::vst::IAudioProcessor,
        >,
        left: &[f32],
        right: &[f32],
    ) {
        let _ = process_vst3_stereo_block_out(proc_if, left, right);
    }

    fn process_vst3_stereo_block_out(
        proc_if: &nih_plug::wrapper::vst3::vst3_sys::VstPtr<
            dyn nih_plug::wrapper::vst3::vst3_sys::vst::IAudioProcessor,
        >,
        left: &[f32],
        right: &[f32],
    ) -> (Vec<f32>, Vec<f32>) {
        use nih_plug::wrapper::vst3::vst3_sys::base::kResultOk;
        use nih_plug::wrapper::vst3::vst3_sys::vst::{
            AudioBusBuffers, IAudioProcessor, ProcessData, ProcessModes, SymbolicSampleSizes,
        };
        use std::ffi::c_void;

        assert_eq!(left.len(), right.len());
        let frames = left.len();
        let mut in_l = left.to_vec();
        let mut in_r = right.to_vec();
        let mut out_l = vec![0.0_f32; frames];
        let mut out_r = vec![0.0_f32; frames];

        let mut in_ptrs = [
            in_l.as_mut_ptr() as *mut c_void,
            in_r.as_mut_ptr() as *mut c_void,
        ];
        let mut out_ptrs = [
            out_l.as_mut_ptr() as *mut c_void,
            out_r.as_mut_ptr() as *mut c_void,
        ];

        let mut in_bus = AudioBusBuffers {
            num_channels: 2,
            silence_flags: 0,
            buffers: in_ptrs.as_mut_ptr(),
        };
        let mut out_bus = AudioBusBuffers {
            num_channels: 2,
            silence_flags: 0,
            buffers: out_ptrs.as_mut_ptr(),
        };

        unsafe {
            let mut data: ProcessData = std::mem::zeroed();
            data.process_mode = ProcessModes::kRealtime as i32;
            data.symbolic_sample_size = SymbolicSampleSizes::kSample32 as i32;
            data.num_samples = frames as i32;
            data.num_inputs = 1;
            data.num_outputs = 1;
            data.inputs = &mut in_bus;
            data.outputs = &mut out_bus;

            assert_eq!(proc_if.process(&mut data), kResultOk);
        }

        (out_l, out_r)
    }

    #[test]
    fn test_vst3_gain_reduction_info_abi_and_closed_ui() {
        use super::vst3::IGainReductionInfo;
        use nih_plug::prelude::Vst3Plugin;
        use nih_plug::wrapper::vst3::vst3_sys::base::{
            kResultOk, IPluginBase, IPluginFactory, IPluginFactory2, IPluginFactory3, PClassInfo2,
        };
        use nih_plug::wrapper::vst3::vst3_sys::vst::{
            BusDirections, IAudioProcessor, IComponent, IEditController, MediaTypes, ProcessModes,
            ProcessSetup, SymbolicSampleSizes,
        };
        use nih_plug::wrapper::vst3::vst3_sys::{ComInterface, VstPtr, IID};

        unsafe {
            let factory_raw = super::vst3::GetPluginFactory();
            assert!(!factory_raw.is_null());
            let factory = VstPtr::<dyn IPluginFactory>::owned(factory_raw as *mut *mut _)
                .expect("Failed to wrap VST3 factory");

            assert_eq!(factory.count_classes(), 1);
            let factory2 = factory
                .cast::<dyn IPluginFactory2>()
                .expect("IPluginFactory2 missing");
            let _factory3 = factory
                .cast::<dyn IPluginFactory3>()
                .expect("IPluginFactory3 missing");

            let mut info2: PClassInfo2 = std::mem::zeroed();
            assert_eq!(factory2.get_class_info2(0, &mut info2), kResultOk);
            assert_eq!(info2.cid.data, OmorePunch::PLATFORM_VST3_CLASS_ID);

            let cid = IID {
                data: OmorePunch::PLATFORM_VST3_CLASS_ID,
            };

            let mut raw_a = std::ptr::null_mut();
            let mut raw_b = std::ptr::null_mut();
            assert_eq!(
                factory.create_instance(&cid, &<dyn IComponent>::IID, &mut raw_a),
                kResultOk
            );
            assert_eq!(
                factory.create_instance(&cid, &<dyn IComponent>::IID, &mut raw_b),
                kResultOk
            );

            let comp_a = VstPtr::<dyn IComponent>::owned(raw_a as *mut *mut _).unwrap();
            let comp_b = VstPtr::<dyn IComponent>::owned(raw_b as *mut *mut _).unwrap();

            // IGainReductionInfo must be queryable from both IComponent and IEditController.
            let gr_a = comp_a
                .cast::<dyn super::vst3::IGainReductionInfo>()
                .expect("IGainReductionInfo missing on IComponent");
            let edit_a = comp_a
                .cast::<dyn IEditController>()
                .expect("IEditController missing");
            let _gr_a_via_edit = edit_a
                .cast::<dyn super::vst3::IGainReductionInfo>()
                .expect("IGainReductionInfo missing on IEditController");

            let gr_b = comp_b
                .cast::<dyn super::vst3::IGainReductionInfo>()
                .expect("IGainReductionInfo missing on second instance");

            let proc_a = comp_a.cast::<dyn IAudioProcessor>().unwrap();
            let proc_b = comp_b.cast::<dyn IAudioProcessor>().unwrap();

            assert_eq!(comp_a.initialize(std::ptr::null_mut()), kResultOk);
            assert_eq!(comp_b.initialize(std::ptr::null_mut()), kResultOk);

            for comp in [&comp_a, &comp_b] {
                assert_eq!(
                    comp.activate_bus(MediaTypes::kAudio as i32, BusDirections::kInput as i32, 0, 1),
                    kResultOk
                );
                assert_eq!(
                    comp.activate_bus(
                        MediaTypes::kAudio as i32,
                        BusDirections::kOutput as i32,
                        0,
                        1
                    ),
                    kResultOk
                );
            }

            let mut arr_in_a: u64 = 3;
            let mut arr_out_a: u64 = 3;
            let mut arr_in_b: u64 = 3;
            let mut arr_out_b: u64 = 3;
            assert_eq!(
                proc_a.set_bus_arrangements(&mut arr_in_a, 1, &mut arr_out_a, 1),
                kResultOk
            );
            assert_eq!(
                proc_b.set_bus_arrangements(&mut arr_in_b, 1, &mut arr_out_b, 1),
                kResultOk
            );

            let setup = ProcessSetup {
                process_mode: ProcessModes::kRealtime as i32,
                symbolic_sample_size: SymbolicSampleSizes::kSample32 as i32,
                max_samples_per_block: 512,
                sample_rate: 48000.0,
            };
            assert_eq!(proc_a.setup_processing(&setup), kResultOk);
            assert_eq!(proc_b.setup_processing(&setup), kResultOk);
            assert_eq!(comp_a.set_active(1), kResultOk);
            assert_eq!(comp_b.set_active(1), kResultOk);
            assert_eq!(proc_a.set_processing(1), kResultOk);
            assert_eq!(proc_b.set_processing(1), kResultOk);

            // Idle initial state must be exact +0.0 dB without opening create_view().
            assert_eq!(gr_a.get_gain_reduction_value_in_db().to_bits(), 0.0_f64.to_bits());
            assert_eq!(gr_b.get_gain_reduction_value_in_db().to_bits(), 0.0_f64.to_bits());

            // Below default 0 dB threshold must stay at exact +0.0 dB.
            let frames = 512;
            let below_thresh: Vec<f32> = (0..frames)
                .map(|i| {
                    let phase = 2.0 * std::f32::consts::PI * 1000.0 * (i as f32) / 48000.0;
                    0.5 * phase.sin()
                })
                .collect();
            process_vst3_stereo_block(&proc_a, &below_thresh, &below_thresh);
            assert_eq!(gr_a.get_gain_reduction_value_in_db().to_bits(), 0.0_f64.to_bits());

            let mut hot = vec![0.0_f32; frames];
            for (i, s) in hot.iter_mut().enumerate() {
                let phase = 2.0 * std::f32::consts::PI * 1000.0 * (i as f32) / 48000.0;
                *s = 2.5 * phase.sin();
            }
            let silence = vec![0.0_f32; frames];

            for _ in 0..8 {
                process_vst3_stereo_block(&proc_a, &hot, &hot);
                process_vst3_stereo_block(&proc_b, &silence, &silence);
            }

            let active_a = gr_a.get_gain_reduction_value_in_db();
            let active_b = gr_b.get_gain_reduction_value_in_db();
            assert!(
                (-MAX_GR_METER_DB as f64..=-0.5).contains(&active_a),
                "Expected VST3 IGainReductionInfo in [-24.0, -0.5] dB with UI closed, got {}",
                active_a
            );
            assert_eq!(
                active_b.to_bits(),
                0.0_f64.to_bits(),
                "Silent second VST3 instance must remain at 0.0 dB"
            );

            // Lifecycle clears: set_processing(0), set_active(0), terminate()
            assert_eq!(proc_a.set_processing(0), kResultOk);
            assert_eq!(gr_a.get_gain_reduction_value_in_db().to_bits(), 0.0_f64.to_bits());

            assert_eq!(proc_a.set_processing(1), kResultOk);
            process_vst3_stereo_block(&proc_a, &hot, &hot);
            assert!(gr_a.get_gain_reduction_value_in_db() < -0.5);
            assert_eq!(comp_a.set_active(0), kResultOk);
            assert_eq!(gr_a.get_gain_reduction_value_in_db().to_bits(), 0.0_f64.to_bits());

            assert_eq!(comp_a.set_active(1), kResultOk);
            process_vst3_stereo_block(&proc_a, &hot, &hot);
            assert!(gr_a.get_gain_reduction_value_in_db() < -0.5);
            assert_eq!(comp_a.terminate(), kResultOk);
            assert_eq!(gr_a.get_gain_reduction_value_in_db().to_bits(), 0.0_f64.to_bits());
            assert_eq!(comp_b.terminate(), kResultOk);
        }
    }

    #[test]
    fn test_no_exposed_gr_parameter_in_daw_formats() {
        use nih_plug::prelude::{Params, Vst3Plugin};
        use nih_plug::wrapper::clap::{
            clap_host, clap_plugin_factory, CLAP_PLUGIN_FACTORY_ID, CLAP_VERSION,
        };
        use nih_plug::wrapper::vst3::vst3_sys::base::{kResultOk, IPluginFactory};
        use nih_plug::wrapper::vst3::vst3_sys::vst::{IComponent, IEditController, ParameterInfo};
        use nih_plug::wrapper::vst3::vst3_sys::{ComInterface, VstPtr, IID};
        use std::ffi::CStr;

        // 1. Check nih-plug parameter map directly
        let params = OmorePunchParams::default();
        let param_map = params.param_map();
        for (id, ptr, _) in &param_map {
            let name = unsafe { ptr.name() };
            assert_ne!(id, "gr_meter_db", "gr_meter_db must not be exposed");
            assert!(
                !name.to_ascii_lowercase().contains("gain reduction"),
                "Unexpected GR parameter in param_map: {} ({})",
                name,
                id
            );
        }

        // 2. Check CLAP clap.params extension
        let host_name = b"ParamCheckHost\0";
        let host = clap_host {
            clap_version: CLAP_VERSION,
            host_data: std::ptr::null_mut(),
            name: host_name.as_ptr() as *const std::ffi::c_char,
            vendor: std::ptr::null(),
            url: std::ptr::null(),
            version: std::ptr::null(),
            get_extension: Some(test_clap_host_get_extension),
            request_restart: Some(test_clap_host_noop),
            request_process: Some(test_clap_host_noop),
            request_callback: Some(test_clap_host_noop),
        };
        unsafe {
            assert!((super::clap::clap_entry.init.unwrap())(std::ptr::null()));
            let factory = (super::clap::clap_entry.get_factory.unwrap())(
                CLAP_PLUGIN_FACTORY_ID.as_ptr(),
            ) as *const clap_plugin_factory;
            let desc = ((*factory).get_plugin_descriptor.unwrap())(factory, 0);
            let plugin = ((*factory).create_plugin.unwrap())(factory, &host, (*desc).id);
            assert!(((*plugin).init.unwrap())(plugin));

            let clap_params = ((*plugin).get_extension.unwrap())(
                plugin,
                c"clap.params".as_ptr(),
            ) as *const TestClapPluginParams;
            assert!(!clap_params.is_null());

            let count = ((*clap_params).count.unwrap())(plugin);
            assert_eq!(count as usize, param_map.len());
            let get_info = (*clap_params).get_info.unwrap();
            for idx in 0..count {
                let mut info: TestClapParamInfo = std::mem::zeroed();
                assert!(get_info(plugin, idx, &mut info));
                let name = CStr::from_ptr(info.name.as_ptr())
                    .to_string_lossy()
                    .into_owned();
                assert!(
                    !name.to_ascii_lowercase().contains("gain reduction"),
                    "Unexpected CLAP GR parameter exposed: {}",
                    name
                );
            }

            ((*plugin).destroy.unwrap())(plugin);
        }

        // 3. Check VST3 IEditController parameter list
        unsafe {
            let factory =
                VstPtr::<dyn IPluginFactory>::owned(super::vst3::GetPluginFactory() as *mut *mut _)
                    .unwrap();
            let cid = IID {
                data: OmorePunch::PLATFORM_VST3_CLASS_ID,
            };
            let mut raw = std::ptr::null_mut();
            assert_eq!(
                factory.create_instance(&cid, &<dyn IComponent>::IID, &mut raw),
                kResultOk
            );
            let comp = VstPtr::<dyn IComponent>::owned(raw as *mut *mut _).unwrap();
            let edit = comp.cast::<dyn IEditController>().unwrap();
            let count = edit.get_parameter_count();
            assert_eq!(count as usize, param_map.len());
            for idx in 0..count {
                let mut info: ParameterInfo = std::mem::zeroed();
                assert_eq!(edit.get_parameter_info(idx, &mut info), kResultOk);
                let end = info.title.iter().position(|&c| c == 0).unwrap_or(128);
                let utf16: Vec<u16> = info.title[..end].iter().map(|&c| c as u16).collect();
                let title = String::from_utf16_lossy(&utf16);
                assert!(
                    !title.to_ascii_lowercase().contains("gain reduction"),
                    "Unexpected VST3 GR parameter exposed: {}",
                    title
                );
            }
        }
    }

    #[test]
    fn test_host_gr_telemetry_parity_clamp_and_independence() {
        // 1. Parity, normalization, clamping, and peak-reset isolation on MeterTelemetry
        let telemetry = MeterTelemetry::default();
        assert_eq!(telemetry.host_gain_reduction_db().to_bits(), 0.0_f64.to_bits());

        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -0.0_f32, -2.5_f32, 0.0_f32] {
            telemetry.current_gr_db.store(bad.to_bits(), Ordering::Relaxed);
            assert_eq!(
                telemetry.host_gain_reduction_db().to_bits(),
                0.0_f64.to_bits(),
                "Expected exact +0.0 for raw telemetry value {:?}",
                bad
            );
        }

        telemetry.current_gr_db.store(7.25_f32.to_bits(), Ordering::Relaxed);
        telemetry.max_gr_db.store(12.5_f32.to_bits(), Ordering::Relaxed);
        telemetry.clip_latched.store(true, Ordering::Relaxed);
        assert!((telemetry.host_gain_reduction_db() + 7.25).abs() < 1e-6);

        // User clicking UI Reset Peak must NOT clear live host current GR.
        telemetry.reset_peaks();
        assert!((telemetry.host_gain_reduction_db() + 7.25).abs() < 1e-6);
        assert_eq!(
            f32::from_bits(telemetry.max_gr_db.load(Ordering::Relaxed)),
            0.0
        );
        assert!(!telemetry.clip_latched.load(Ordering::Relaxed));

        // Explicit lifecycle clear resets current GR to exact +0.0.
        telemetry.clear_gain_reduction();
        assert_eq!(telemetry.host_gain_reduction_db().to_bits(), 0.0_f64.to_bits());

        // Extreme reduction > MAX_GR_METER_DB clamps strictly to -24.0 dB.
        telemetry.current_gr_db.store(38.0_f32.to_bits(), Ordering::Relaxed);
        assert_eq!(telemetry.host_gain_reduction_db(), -(MAX_GR_METER_DB as f64));

        // 2. Parity with internal compressor envelope and independence from mix, makeup, clipper, EQ, gain match
        let sr = 48000.0_f32;
        let base_cfg = DspConfig {
            threshold_db: -24.0,
            ratio: 8.0,
            attack_ms: 1.0,
            release_ms: 80.0,
            sc_hpf_hz: 20.0,
            auto_makeup: false,
            makeup_db: 0.0,
            clipper_mode: ClipperMode::Bypass,
            ceiling_db: 0.0,
            mix_pct: 100.0,
            gain_match: false,
            ..DspConfig::default()
        };
        let variant_cfg = DspConfig {
            auto_makeup: true,
            makeup_db: 9.5,
            eq_low_cut_hz: 80.0,
            eq_mid_cut_db: -4.0,
            eq_high_shelf_db: 4.5,
            clipper_mode: ClipperMode::HardClip,
            ceiling_db: -6.0,
            mix_pct: 25.0,
            gain_match: true,
            ..base_cfg
        };
        let zero_mix_cfg = DspConfig {
            mix_pct: 0.0,
            ..base_cfg
        };

        let mut dsp_base = StereoPunchDsp::new(sr);
        let mut dsp_var = StereoPunchDsp::new(sr);
        let mut dsp_dry = StereoPunchDsp::new(sr);
        let tel_base = MeterTelemetry::default();

        for n in 0..4096 {
            let phase = 2.0 * std::f32::consts::PI * 500.0 * (n as f32) / sr;
            let s = 0.7 * phase.sin();
            dsp_base.process_sample(s, s, &base_cfg);
            dsp_var.process_sample(s, s, &variant_cfg);
            dsp_dry.process_sample(s, s, &zero_mix_cfg);

            tel_base
                .current_gr_db
                .store(dsp_base.env_gr_db.to_bits(), Ordering::Relaxed);
            let host_gr = tel_base.host_gain_reduction_db();
            let ui_gr = -(dsp_base.env_gr_db.clamp(0.0, MAX_GR_METER_DB) as f64);

            assert!(
                (host_gr - ui_gr).abs() < 0.01,
                "Host/UI GR diverged at sample {}: host={} ui={}",
                n,
                host_gr,
                ui_gr
            );
            assert!(
                (dsp_base.env_gr_db - dsp_var.env_gr_db).abs() < 1e-5
                    && (dsp_base.env_gr_db - dsp_dry.env_gr_db).abs() < 1e-5,
                "Post-compressor stages must not alter detector GR: base={} var={} dry={}",
                dsp_base.env_gr_db,
                dsp_var.env_gr_db,
                dsp_dry.env_gr_db
            );
        }

        // 3. Consistency across supported sample rates & block sizes + below-threshold silence return to 0.0
        for &rate in &[44100.0_f64, 48000.0, 96000.0, 192000.0] {
            for &block_size in &[32_usize, 128, 512, 2048] {
                let mut plugin = OmorePunch::default();
                let layout = AudioIOLayout::default();
                let mut ctx = NoopInitContext;
                let cfg = BufferConfig {
                    sample_rate: rate as f32,
                    min_buffer_size: Some(32),
                    max_buffer_size: block_size as u32,
                    process_mode: ProcessMode::Realtime,
                };
                assert!(plugin.initialize(&layout, &cfg, &mut ctx));

                let mut dsp = StereoPunchDsp::new(rate as f32);
                let total = ((0.06 * rate) as usize).max(block_size);
                let mut processed = 0;
                while processed < total {
                    let count = (total - processed).min(block_size);
                    for i in 0..count {
                        let phase = 2.0 * std::f32::consts::PI * 1000.0 * ((processed + i) as f32)
                            / (rate as f32);
                        let s = 0.85 * phase.sin();
                        dsp.process_sample(s, s, &base_cfg);
                    }
                    plugin
                        .telemetry
                        .current_gr_db
                        .store(dsp.env_gr_db.to_bits(), Ordering::Relaxed);
                    processed += count;
                }

                let active_gr = plugin.current_gain_adjustment_db();
                assert!(
                    (-MAX_GR_METER_DB as f64..=-1.0).contains(&active_gr),
                    "Unexpected GR at {} Hz / {} frames: {}",
                    rate,
                    block_size,
                    active_gr
                );

                // Plugin::reset() must clear host GR to 0.0 dB immediately.
                plugin.reset();
                assert_eq!(
                    plugin.current_gain_adjustment_db().to_bits(),
                    0.0_f64.to_bits()
                );

                // Extreme input produces <= -24.0 clamped safely at -24.0.
                let mut extreme = StereoPunchDsp::new(rate as f32);
                let crush_cfg = DspConfig {
                    threshold_db: -40.0,
                    ratio: 20.0,
                    attack_ms: 0.1,
                    ..base_cfg
                };
                for _ in 0..512 {
                    extreme.process_sample(4.0, 4.0, &crush_cfg);
                }
                plugin
                    .telemetry
                    .current_gr_db
                    .store(extreme.env_gr_db.to_bits(), Ordering::Relaxed);
                assert_eq!(plugin.current_gain_adjustment_db(), -(MAX_GR_METER_DB as f64));

                // Re-initializing plugin clears telemetry cleanly.
                assert!(plugin.initialize(&layout, &cfg, &mut ctx));
                assert_eq!(
                    plugin.current_gain_adjustment_db().to_bits(),
                    0.0_f64.to_bits()
                );
            }
        }
    }

    #[test]
    fn test_bypass_transparency_and_safety_clamp() {
        assert!(!DspConfig::default().bypass);

        for sr in [44100.0_f32, 48000.0_f32, 96000.0_f32] {
            let mut dsp = StereoPunchDsp::new(sr);
            let mut cfg = DspConfig {
                input_db: 6.0,
                threshold_db: -24.0,
                ratio: 8.0,
                attack_ms: 1.0,
                release_ms: 50.0,
                auto_makeup: true,
                makeup_db: 4.0,
                eq_low_cut_hz: 120.0,
                eq_mid_cut_db: -9.0,
                eq_high_shelf_db: 9.0,
                clipper_mode: ClipperMode::HardClip,
                ceiling_db: -6.0,
                mix_pct: 100.0,
                gain_match: false,
                bypass: false,
                ..DspConfig::default()
            };

            // Warm up compressor and filters
            for n in 0..2048 {
                let phase = 2.0 * std::f32::consts::PI * 300.0 * (n as f32) / sr;
                dsp.process_sample(0.6 * phase.sin(), -0.4 * phase.cos(), &cfg);
            }

            // Enable bypass and let ramp settle within <= 20 ms
            cfg.bypass = true;
            let settle_samples = ((0.020 * sr).ceil() as usize).max(1);
            for n in 0..settle_samples {
                let phase = 2.0 * std::f32::consts::PI * 300.0 * (n as f32) / sr;
                dsp.process_sample(0.6 * phase.sin(), -0.4 * phase.cos(), &cfg);
            }

            // After ramp settles, bypass must be bit-exact within [-4.0, 4.0] (< -120 dBFS)
            for n in 0..1024 {
                let phase = 2.0 * std::f32::consts::PI * 440.0 * (n as f32) / sr;
                let in_l = 0.65 * phase.sin();
                let in_r = -0.35 * phase.cos();
                let out = dsp.process_sample(in_l, in_r, &cfg);
                assert_eq!(
                    out.out_l.to_bits(),
                    in_l.to_bits(),
                    "sr={}: bypassed Left output must be bit-identical at sample {}",
                    sr,
                    n
                );
                assert_eq!(
                    out.out_r.to_bits(),
                    in_r.to_bits(),
                    "sr={}: bypassed Right output must be bit-identical at sample {}",
                    sr,
                    n
                );
                assert_eq!(out.gr_db, 0.0);
                assert!(!out.clipped);
            }

            // Pathological inputs must still be sanitized & clamped to [-4.0, 4.0] in bypass
            for &(bad_l, bad_r) in &[
                (f32::NAN, f32::INFINITY),
                (f32::NEG_INFINITY, 1.0e20),
                (-9.5, 12.0),
            ] {
                let out = dsp.process_sample(bad_l, bad_r, &cfg);
                assert!(out.out_l.is_finite() && out.out_l.abs() <= SAFETY_CLAMP_LIMIT);
                assert!(out.out_r.is_finite() && out.out_r.abs() <= SAFETY_CLAMP_LIMIT);
            }
            let nan_out = dsp.process_sample(f32::NAN, f32::NEG_INFINITY, &cfg);
            assert_eq!(nan_out.out_l, 0.0);
            assert_eq!(nan_out.out_r, 0.0);

            // Initialized already bypassed: bit-identical from the very first sample
            let mut pre_bypassed = StereoPunchDsp::new(sr);
            pre_bypassed.sync_bypass_state(true);
            let first = pre_bypassed.process_sample(0.3125, -0.625, &cfg);
            assert_eq!(first.out_l.to_bits(), 0.3125_f32.to_bits());
            assert_eq!(first.out_r.to_bits(), (-0.625_f32).to_bits());
        }
    }

    #[test]
    fn test_bypass_smooth_transition_no_clicks() {
        let sr = 48000.0_f32;
        let freq_hz = 250.0_f32;
        let mut dsp = StereoPunchDsp::new(sr);
        let mut cfg = DspConfig {
            input_db: 6.0,
            threshold_db: -20.0,
            ratio: 8.0,
            attack_ms: 1.0,
            release_ms: 80.0,
            auto_makeup: false,
            makeup_db: 0.0,
            eq_low_cut_hz: 120.0,
            clipper_mode: ClipperMode::HardClip,
            ceiling_db: -6.0,
            mix_pct: 100.0,
            bypass: false,
            ..DspConfig::default()
        };

        let mut prev_l = 0.0_f32;
        let mut prev_r = 0.0_f32;
        for n in 0..4800 {
            let s = 0.5 * (2.0 * std::f32::consts::PI * freq_hz * (n as f32) / sr).sin();
            let out = dsp.process_sample(s, -s, &cfg);
            prev_l = out.out_l;
            prev_r = out.out_r;
        }

        // Toggle ON -> OFF -> ON and verify smooth sample-to-sample steps (< 0.05) and < 20 ms settle
        let ramp_window = (0.020 * sr) as usize; // 20 ms
        let mut max_step_to_bypass = 0.0_f32;
        cfg.bypass = true;
        for n in 0..ramp_window {
            let s = 0.5 * (2.0 * std::f32::consts::PI * freq_hz * ((4800 + n) as f32) / sr).sin();
            let out = dsp.process_sample(s, -s, &cfg);
            max_step_to_bypass = max_step_to_bypass
                .max((out.out_l - prev_l).abs())
                .max((out.out_r - prev_r).abs());
            prev_l = out.out_l;
            prev_r = out.out_r;
        }
        assert!(
            max_step_to_bypass < 0.05,
            "Bypass activation produced click-like step: {}",
            max_step_to_bypass
        );

        let check_s =
            0.5 * (2.0 * std::f32::consts::PI * freq_hz * ((4800 + ramp_window) as f32) / sr).sin();
        let settled = dsp.process_sample(check_s, -check_s, &cfg);
        assert!(
            (settled.out_l - check_s).abs() < 1.0e-6,
            "Bypass did not reach full transparency within 20 ms: diff={}",
            (settled.out_l - check_s).abs()
        );
        prev_l = settled.out_l;
        prev_r = settled.out_r;

        let mut max_step_to_active = 0.0_f32;
        cfg.bypass = false;
        for n in 0..ramp_window {
            let idx = 4800 + ramp_window + 1 + n;
            let s = 0.5 * (2.0 * std::f32::consts::PI * freq_hz * (idx as f32) / sr).sin();
            let out = dsp.process_sample(s, -s, &cfg);
            max_step_to_active = max_step_to_active
                .max((out.out_l - prev_l).abs())
                .max((out.out_r - prev_r).abs());
            prev_l = out.out_l;
            prev_r = out.out_r;
        }
        assert!(
            max_step_to_active < 0.05,
            "Bypass deactivation produced click-like step: {}",
            max_step_to_active
        );

        // Rapid toggles every 100 samples (~2 ms) remain bounded and smooth
        let mut max_rapid_step = 0.0_f32;
        for n in 0..2000 {
            if n % 100 == 0 {
                cfg.bypass = !cfg.bypass;
            }
            let idx = 4800 + 2 * ramp_window + 1 + n;
            let s = 0.5 * (2.0 * std::f32::consts::PI * freq_hz * (idx as f32) / sr).sin();
            let out = dsp.process_sample(s, -s, &cfg);
            assert!(out.out_l.is_finite() && out.out_l.abs() <= SAFETY_CLAMP_LIMIT);
            assert!(out.out_r.is_finite() && out.out_r.abs() <= SAFETY_CLAMP_LIMIT);
            max_rapid_step = max_rapid_step
                .max((out.out_l - prev_l).abs())
                .max((out.out_r - prev_r).abs());
            prev_l = out.out_l;
            prev_r = out.out_r;
        }
        assert!(
            max_rapid_step < 0.05,
            "Rapid bypass toggles produced discontinuous step: {}",
            max_rapid_step
        );
    }

    #[test]
    fn test_unbypass_slow_attack_no_level_burst() {
        for &sr in &[44100.0_f32, 48000.0, 96000.0, 192000.0] {
            let freq_hz = 60.0_f32;
            let amp = 0.5_f32; // -6 dBFS
            let w = 2.0 * std::f32::consts::PI * freq_hz / sr;
            let ramp_10ms = ((BYPASS_RAMP_MS * 0.001 * sr).ceil() as usize).max(1) + 2;
            let window_100ms = (0.100 * sr) as usize;
            let half_sec = (0.5 * sr) as usize;

            // 1. Exact D5 reproduction: slow 30 ms attack, -40 dB threshold, 20:1, Auto Makeup ON
            let mut dsp = StereoPunchDsp::new(sr);
            let mut cfg = DspConfig {
                input_db: 0.0,
                threshold_db: -40.0,
                ratio: 20.0,
                attack_ms: 30.0,
                release_ms: 80.0,
                release_mode: ReleaseMode::Manual,
                sc_hpf_hz: 20.0,
                auto_makeup: true,
                makeup_db: 0.0,
                clipper_mode: ClipperMode::Bypass,
                mix_pct: 100.0,
                gain_match: false,
                bypass: false,
                ..DspConfig::default()
            };

            let mut steady_peak_l = 0.0_f32;
            let mut steady_peak_r = 0.0_f32;
            let mut idx = 0_usize;
            for n in 0..half_sec {
                let s = amp * (w * (idx as f32)).sin();
                let out = dsp.process_sample(s, -s, &cfg);
                if n >= half_sec / 2 {
                    steady_peak_l = steady_peak_l.max(out.out_l.abs());
                    steady_peak_r = steady_peak_r.max(out.out_r.abs());
                }
                idx += 1;
            }
            assert!(steady_peak_l > 0.02 && steady_peak_l < 0.15);

            // Engage bypass for 0.5 s: bit-exact passthrough, gr_db == 0.0, !clipped
            cfg.bypass = true;
            let settle_20ms = (0.020 * sr) as usize;
            for n in 0..half_sec {
                let s = amp * (w * (idx as f32)).sin();
                let out = dsp.process_sample(s, -s, &cfg);
                assert_eq!(out.gr_db, 0.0);
                assert!(!out.clipped);
                if n >= settle_20ms {
                    assert_eq!(out.out_l.to_bits(), sanitize_sample(s).to_bits());
                    assert_eq!(out.out_r.to_bits(), sanitize_sample(-s).to_bits());
                }
                idx += 1;
            }

            // Disengage bypass: ramp stays <= dry peak, and [10 ms..110 ms] stays within +0.5 dB of steady state
            cfg.bypass = false;
            let mut ramp_peak_l = 0.0_f32;
            let mut ramp_peak_r = 0.0_f32;
            for _ in 0..ramp_10ms {
                let s = amp * (w * (idx as f32)).sin();
                let out = dsp.process_sample(s, -s, &cfg);
                ramp_peak_l = ramp_peak_l.max(out.out_l.abs());
                ramp_peak_r = ramp_peak_r.max(out.out_r.abs());
                idx += 1;
            }
            assert!(
                ramp_peak_l <= amp + 1.0e-3 && ramp_peak_r <= amp + 1.0e-3,
                "sr={sr}: unbypass 10 ms ramp overshot dry peak {amp}: L={ramp_peak_l} R={ramp_peak_r}"
            );

            let mut post_ramp_peak_l = 0.0_f32;
            let mut post_ramp_peak_r = 0.0_f32;
            for _ in 0..window_100ms {
                let s = amp * (w * (idx as f32)).sin();
                let out = dsp.process_sample(s, -s, &cfg);
                post_ramp_peak_l = post_ramp_peak_l.max(out.out_l.abs());
                post_ramp_peak_r = post_ramp_peak_r.max(out.out_r.abs());
                idx += 1;
            }
            let excess_l_db = 20.0 * (post_ramp_peak_l / steady_peak_l).log10();
            let excess_r_db = 20.0 * (post_ramp_peak_r / steady_peak_r).log10();
            assert!(
                excess_l_db <= 0.5 && excess_r_db <= 0.5,
                "sr={sr}: unbypass burst exceeded +0.5 dB above steady state: L=+{excess_l_db:.2} dB R=+{excess_r_db:.2} dB"
            );

            // 2. Dynamic scenario: loud -> bypass -> silence (0.5 s) -> unbypass on quiet tone (no stale-GR dip)
            cfg.bypass = true;
            for _ in 0..half_sec {
                let out = dsp.process_sample(0.0, 0.0, &cfg);
                assert_eq!(out.out_l.to_bits(), 0.0_f32.to_bits());
                assert_eq!(out.out_r.to_bits(), 0.0_f32.to_bits());
                assert_eq!(out.gr_db, 0.0);
                assert!(!out.clipped);
            }
            assert!(
                dsp.env_gr_db < 0.5 && dsp.auto_slow_gr_db < 0.5,
                "sr={sr}: envelope stayed stale during silence in bypass (env={} dB, slow={} dB)",
                dsp.env_gr_db,
                dsp.auto_slow_gr_db
            );
            let quiet_amp = 0.003162_f32; // -50 dBFS, below -40 dB threshold
            let cfg_quiet = DspConfig {
                auto_makeup: false,
                bypass: false,
                ..cfg
            };
            let mut q_idx = 0_usize;
            for _ in 0..ramp_10ms {
                let s = quiet_amp * (w * (q_idx as f32)).sin();
                dsp.process_sample(s, -s, &cfg_quiet);
                q_idx += 1;
            }
            let mut quiet_peak_l = 0.0_f32;
            let mut quiet_peak_r = 0.0_f32;
            for _ in 0..window_100ms {
                let s = quiet_amp * (w * (q_idx as f32)).sin();
                let out = dsp.process_sample(s, -s, &cfg_quiet);
                quiet_peak_l = quiet_peak_l.max(out.out_l.abs());
                quiet_peak_r = quiet_peak_r.max(out.out_r.abs());
                q_idx += 1;
            }
            assert!(
                quiet_peak_l >= 0.94 * quiet_amp && quiet_peak_r >= 0.94 * quiet_amp,
                "sr={sr}: quiet unbypass dipped below unity: L={quiet_peak_l} R={quiet_peak_r} (expected ~{quiet_amp})"
            );

            // 3. Started already bypassed (sync_bypass_state(true)) + loud audio in bypass -> no burst on first unbypass
            let mut pre_byp = StereoPunchDsp::new(sr);
            pre_byp.sync_bypass_state(true);
            assert!(pre_byp.bypass_settled);
            cfg.bypass = true;
            let mut idx2 = 0_usize;
            for _ in 0..half_sec {
                let s = amp * (w * (idx2 as f32)).sin();
                let out = pre_byp.process_sample(s, -s, &cfg);
                assert_eq!(out.out_l.to_bits(), sanitize_sample(s).to_bits());
                assert_eq!(out.out_r.to_bits(), sanitize_sample(-s).to_bits());
                assert_eq!(out.gr_db, 0.0);
                assert!(!out.clipped);
                idx2 += 1;
            }
            cfg.bypass = false;
            for _ in 0..ramp_10ms {
                let s = amp * (w * (idx2 as f32)).sin();
                pre_byp.process_sample(s, -s, &cfg);
                idx2 += 1;
            }
            assert!(!pre_byp.bypass_settled);
            let mut pre_post_peak = 0.0_f32;
            for _ in 0..window_100ms {
                let s = amp * (w * (idx2 as f32)).sin();
                let out = pre_byp.process_sample(s, -s, &cfg);
                pre_post_peak = pre_post_peak.max(out.out_l.abs()).max(out.out_r.abs());
                idx2 += 1;
            }
            let pre_excess_db = 20.0 * (pre_post_peak / steady_peak_l).log10();
            assert!(
                pre_excess_db <= 0.5,
                "sr={sr}: pre-bypassed unbypass burst exceeded +0.5 dB: +{pre_excess_db:.2} dB"
            );

            // 4. AutoPunch + SC HPF 120 Hz + EQ changed while bypassed:
            // verify one-shot stage reset (bypass_settled), sample-by-sample crossfade fidelity
            // and click-free residual across the EQ update, and level match against a
            // never-bypassed reference with identical target EQ (120 Hz).
            let mut dsp_auto = StereoPunchDsp::new(sr);
            let mut ref_auto = StereoPunchDsp::new(sr);
            let mut cfg_auto = DspConfig {
                release_mode: ReleaseMode::AutoPunch,
                sc_hpf_hz: 120.0,
                eq_low_cut_hz: 20.0,
                eq_mid_cut_db: -12.0,
                ..cfg
            };
            let cfg_ref = DspConfig {
                eq_low_cut_hz: 120.0,
                eq_mid_cut_db: 0.0,
                bypass: false,
                ..cfg_auto
            };
            let w_500 = 2.0 * std::f32::consts::PI * 500.0 / sr;
            for n in 0..half_sec {
                let s = amp * (w_500 * (n as f32)).sin();
                dsp_auto.process_sample(s, -s, &cfg_auto);
                ref_auto.process_sample(s, -s, &cfg_ref);
            }
            assert!(!dsp_auto.bypass_settled);

            cfg_auto.bypass = true;
            cfg_auto.eq_low_cut_hz = 120.0; // Changed neutral -> active while bypassed
            cfg_auto.eq_mid_cut_db = 0.0; // Changed active (-12 dB) -> neutral while bypassed
            let mut verified_one_shot_reset = false;
            for n in 0..half_sec {
                let s = amp * (w_500 * ((half_sec + n) as f32)).sin();
                ref_auto.process_sample(s, -s, &cfg_ref);
                if n == settle_20ms + 1 {
                    // Prove reset_bypassed_audio_stage_state() does not re-run once settled
                    assert!(dsp_auto.bypass_settled);
                    assert_eq!(dsp_auto.eq_low_cut.z1_l, 0.0);
                    assert_eq!(dsp_auto.eq_mid_cut.z1_l, 0.0);
                    dsp_auto.eq_low_cut.z1_l = 1.25e-6;
                }
                let out = dsp_auto.process_sample(s, -s, &cfg_auto);
                if n == settle_20ms + 1 {
                    assert_eq!(
                        dsp_auto.eq_low_cut.z1_l, 1.25e-6,
                        "sr={sr}: settled bypass re-ran audio-stage reset unnecessarily"
                    );
                    dsp_auto.eq_low_cut.z1_l = 0.0;
                    verified_one_shot_reset = true;
                }
                assert_eq!(out.gr_db, 0.0);
                assert!(!out.clipped);
                if n >= settle_20ms {
                    assert!(dsp_auto.bypass_settled);
                    assert_eq!(out.out_l.to_bits(), sanitize_sample(s).to_bits());
                    assert_eq!(out.out_r.to_bits(), sanitize_sample(-s).to_bits());
                }
            }
            assert!(verified_one_shot_reset);

            cfg_auto.bypass = false;
            let mut idx3 = 2 * half_sec;
            let mut prev_err_l = 0.0_f32;
            let mut prev_err_r = 0.0_f32;
            let mut max_ideal_err = 0.0_f32;
            let mut max_err_step = 0.0_f32;
            let mut auto_ramp_peak_l = 0.0_f32;
            let mut auto_ramp_peak_r = 0.0_f32;
            for _ in 0..ramp_10ms {
                let s = amp * (w_500 * (idx3 as f32)).sin();
                let dry_l = sanitize_sample(s);
                let dry_r = sanitize_sample(-s);
                let r_out = ref_auto.process_sample(s, -s, &cfg_ref);
                let out = dsp_auto.process_sample(s, -s, &cfg_auto);
                let wet = dsp_auto.bypass_wet;
                let ideal_l = dry_l * (1.0 - wet) + r_out.out_l * wet;
                let ideal_r = dry_r * (1.0 - wet) + r_out.out_r * wet;
                let err_l = out.out_l - ideal_l;
                let err_r = out.out_r - ideal_r;
                max_ideal_err = max_ideal_err.max(err_l.abs()).max(err_r.abs());
                max_err_step = max_err_step
                    .max((err_l - prev_err_l).abs())
                    .max((err_r - prev_err_r).abs());
                prev_err_l = err_l;
                prev_err_r = err_r;
                auto_ramp_peak_l = auto_ramp_peak_l.max(out.out_l.abs());
                auto_ramp_peak_r = auto_ramp_peak_r.max(out.out_r.abs());
                idx3 += 1;
            }
            assert!(!dsp_auto.bypass_settled);
            assert!(
                max_ideal_err <= 2.0e-3,
                "sr={sr}: unbypass ramp diverged from ideal dry/ref crossfade: max_ideal_err={max_ideal_err:.6}"
            );
            assert!(
                max_err_step <= 5.0e-4,
                "sr={sr}: unbypass with EQ update produced click in crossfade residual: max_err_step={max_err_step:.6}"
            );
            assert!(
                auto_ramp_peak_l <= amp + 1.0e-3 && auto_ramp_peak_r <= amp + 1.0e-3,
                "sr={sr}: AutoPunch unbypass ramp overshot dry peak {amp}: L={auto_ramp_peak_l} R={auto_ramp_peak_r}"
            );

            let mut auto_post_peak_l = 0.0_f32;
            let mut auto_post_peak_r = 0.0_f32;
            let mut ref_post_peak_l = 0.0_f32;
            let mut ref_post_peak_r = 0.0_f32;
            for _ in 0..window_100ms {
                let s = amp * (w_500 * (idx3 as f32)).sin();
                let r_out = ref_auto.process_sample(s, -s, &cfg_ref);
                let out = dsp_auto.process_sample(s, -s, &cfg_auto);
                ref_post_peak_l = ref_post_peak_l.max(r_out.out_l.abs());
                ref_post_peak_r = ref_post_peak_r.max(r_out.out_r.abs());
                auto_post_peak_l = auto_post_peak_l.max(out.out_l.abs());
                auto_post_peak_r = auto_post_peak_r.max(out.out_r.abs());
                idx3 += 1;
            }
            let auto_diff_l_db = 20.0 * (auto_post_peak_l / ref_post_peak_l).log10();
            let auto_diff_r_db = 20.0 * (auto_post_peak_r / ref_post_peak_r).log10();
            assert!(
                auto_diff_l_db.abs() <= 0.5 && auto_diff_r_db.abs() <= 0.5,
                "sr={sr}: AutoPunch+SCHPF+EQ120 unbypass diverged from never-bypassed reference by > 0.5 dB: L={auto_diff_l_db:+.2} dB R={auto_diff_r_db:+.2} dB"
            );
            assert!(!dsp_auto.eq_low_cut.coeffs.neutral);
            assert_eq!(dsp_auto.eq_low_cut_wet, 1.0);
        }
    }

    #[test]
    fn test_bypass_parameter_daw_integration_and_compat() {
        use nih_plug::prelude::{ParamFlags, Params, Vst3Plugin};
        use nih_plug::wrapper::clap::{
            clap_host, clap_plugin_factory, CLAP_PLUGIN_FACTORY_ID, CLAP_VERSION,
        };
        use nih_plug::wrapper::vst3::vst3_sys::base::{kResultOk, IPluginBase, IPluginFactory};
        use nih_plug::wrapper::vst3::vst3_sys::vst::{
            IAudioProcessor, IComponent, IEditController, ParameterFlags, ParameterInfo,
            ProcessModes, ProcessSetup, SymbolicSampleSizes,
        };
        use nih_plug::wrapper::vst3::vst3_sys::{ComInterface, VstPtr, IID};
        use std::ffi::{c_void, CStr};

        const TEST_CLAP_PARAM_IS_BYPASS: u32 = 1 << 4;
        const TEST_CLAP_PARAM_IS_AUTOMATABLE: u32 = 1 << 5;

        #[repr(C)]
        struct TestClapOStream {
            ctx: *mut c_void,
            write: Option<unsafe extern "C" fn(*const TestClapOStream, *const c_void, u64) -> i64>,
        }
        #[repr(C)]
        struct TestClapIStream {
            ctx: *mut c_void,
            read: Option<unsafe extern "C" fn(*const TestClapIStream, *mut c_void, u64) -> i64>,
        }
        #[repr(C)]
        struct TestClapPluginState {
            save: Option<
                unsafe extern "C" fn(
                    plugin: *const nih_plug::wrapper::clap::clap_plugin,
                    stream: *const TestClapOStream,
                ) -> bool,
            >,
            load: Option<
                unsafe extern "C" fn(
                    plugin: *const nih_plug::wrapper::clap::clap_plugin,
                    stream: *const TestClapIStream,
                ) -> bool,
            >,
        }
        struct VecReadCtx<'a> {
            data: &'a [u8],
            pos: usize,
        }
        unsafe extern "C" fn test_clap_ostream_write(
            stream: *const TestClapOStream,
            buffer: *const c_void,
            size: u64,
        ) -> i64 {
            let buf = &mut *((*stream).ctx as *mut Vec<u8>);
            let slice = std::slice::from_raw_parts(buffer as *const u8, size as usize);
            buf.extend_from_slice(slice);
            size as i64
        }
        unsafe extern "C" fn test_clap_istream_read(
            stream: *const TestClapIStream,
            buffer: *mut c_void,
            size: u64,
        ) -> i64 {
            let ctx = &mut *((*stream).ctx as *mut VecReadCtx);
            let remaining = ctx.data.len().saturating_sub(ctx.pos);
            let to_read = remaining.min(size as usize);
            if to_read > 0 {
                std::ptr::copy_nonoverlapping(
                    ctx.data.as_ptr().add(ctx.pos),
                    buffer as *mut u8,
                    to_read,
                );
                ctx.pos += to_read;
            }
            to_read as i64
        }

        // 1. Default false, unique ParamFlags::BYPASS on "bypass"
        let params = OmorePunchParams::default();
        assert!(!params.bypass.value(), "Bypass must default to OFF (false)");

        let param_map = params.param_map();
        let bypass_entries: Vec<_> = param_map
            .iter()
            .filter(|(_, ptr, _)| unsafe { ptr.flags() }.contains(ParamFlags::BYPASS))
            .collect();
        assert_eq!(
            bypass_entries.len(),
            1,
            "Exactly one parameter must carry ParamFlags::BYPASS"
        );
        assert_eq!(bypass_entries[0].0, "bypass");

        // 2. CLAP exposition + state persistence + legacy backward compatibility (no "bypass" key)
        let host_name = b"BypassClapCheck\0";
        let host = clap_host {
            clap_version: CLAP_VERSION,
            host_data: std::ptr::null_mut(),
            name: host_name.as_ptr() as *const std::ffi::c_char,
            vendor: std::ptr::null(),
            url: std::ptr::null(),
            version: std::ptr::null(),
            get_extension: Some(test_clap_host_get_extension),
            request_restart: Some(test_clap_host_noop),
            request_process: Some(test_clap_host_noop),
            request_callback: Some(test_clap_host_noop),
        };
        unsafe {
            assert!((super::clap::clap_entry.init.unwrap())(std::ptr::null()));
            let factory = (super::clap::clap_entry.get_factory.unwrap())(
                CLAP_PLUGIN_FACTORY_ID.as_ptr(),
            ) as *const clap_plugin_factory;
            let desc = ((*factory).get_plugin_descriptor.unwrap())(factory, 0);
            let plugin = ((*factory).create_plugin.unwrap())(factory, &host, (*desc).id);
            assert!(((*plugin).init.unwrap())(plugin));

            let clap_params = ((*plugin).get_extension.unwrap())(
                plugin,
                c"clap.params".as_ptr(),
            ) as *const TestClapPluginParams;
            assert!(!clap_params.is_null());

            let count = ((*clap_params).count.unwrap())(plugin);
            let get_info = (*clap_params).get_info.unwrap();
            let mut clap_bypass_count = 0_usize;
            let mut clap_bypass_id = 0_u32;
            for idx in 0..count {
                let mut info: TestClapParamInfo = std::mem::zeroed();
                assert!(get_info(plugin, idx, &mut info));
                if (info.flags & TEST_CLAP_PARAM_IS_BYPASS) != 0 {
                    clap_bypass_count += 1;
                    clap_bypass_id = info.id;
                    let name = CStr::from_ptr(info.name.as_ptr())
                        .to_string_lossy()
                        .into_owned();
                    assert_eq!(name, "Bypass");
                    assert_ne!(
                        info.flags & TEST_CLAP_PARAM_IS_AUTOMATABLE,
                        0,
                        "CLAP bypass parameter must remain automatable"
                    );
                    assert_eq!(info.default_value, 0.0);
                }
            }
            assert_eq!(clap_bypass_count, 1);

            // Save default state -> remove "bypass" entry -> load legacy state -> verify OFF
            let clap_state = ((*plugin).get_extension.unwrap())(
                plugin,
                c"clap.state".as_ptr(),
            ) as *const TestClapPluginState;
            assert!(!clap_state.is_null());

            let mut saved_bytes = Vec::<u8>::new();
            let ostream = TestClapOStream {
                ctx: (&mut saved_bytes as *mut Vec<u8>).cast(),
                write: Some(test_clap_ostream_write),
            };
            assert!(((*clap_state).save.unwrap())(plugin, &ostream));
            assert!(saved_bytes.len() > 8);
            let state_len = u64::from_le_bytes(saved_bytes[..8].try_into().unwrap()) as usize;
            assert_eq!(state_len + 8, saved_bytes.len());
            let state_str = std::str::from_utf8(&saved_bytes[8..]).unwrap().to_string();
            assert!(
                state_str.contains("\"bypass\":{\"bool\":false}"),
                "Saved DAW state must serialize bypass=false parameter: {}",
                state_str
            );

            let encode_clap_state = |json: &str| -> Vec<u8> {
                let mut out = Vec::with_capacity(8 + json.len());
                out.extend_from_slice(&(json.len() as u64).to_le_bytes());
                out.extend_from_slice(json.as_bytes());
                out
            };

            // Strip `"bypass":{"bool":false}` to simulate pre-bypass session
            let legacy_str = state_str
                .replace("\"bypass\":{\"bool\":false},", "")
                .replace(",\"bypass\":{\"bool\":false}", "");
            assert!(!legacy_str.contains("\"bypass\""));
            let legacy_bytes = encode_clap_state(&legacy_str);
            let mut legacy_ctx = VecReadCtx {
                data: &legacy_bytes,
                pos: 0,
            };
            let legacy_istream = TestClapIStream {
                ctx: (&mut legacy_ctx as *mut VecReadCtx).cast(),
                read: Some(test_clap_istream_read),
            };
            assert!(((*clap_state).load.unwrap())(plugin, &legacy_istream));
            let mut val = -1.0_f64;
            assert!(((*clap_params).get_value.unwrap())(
                plugin,
                clap_bypass_id,
                &mut val
            ));
            assert_eq!(val, 0.0, "Legacy state without bypass key must default to OFF");

            // Load a session with `"bypass":{"bool":true}` and confirm restored value == 1.0
            let on_str = state_str.replace(
                "\"bypass\":{\"bool\":false}",
                "\"bypass\":{\"bool\":true}",
            );
            let on_bytes = encode_clap_state(&on_str);
            let mut on_ctx = VecReadCtx {
                data: &on_bytes,
                pos: 0,
            };
            let on_istream = TestClapIStream {
                ctx: (&mut on_ctx as *mut VecReadCtx).cast(),
                read: Some(test_clap_istream_read),
            };
            assert!(((*clap_state).load.unwrap())(plugin, &on_istream));
            let mut val_on = -1.0_f64;
            assert!(((*clap_params).get_value.unwrap())(
                plugin,
                clap_bypass_id,
                &mut val_on
            ));
            assert_eq!(val_on, 1.0, "Restored bypass=true state must read 1.0");

            ((*plugin).destroy.unwrap())(plugin);
        }

        // 3. VST3 exposition: ParameterFlags::kIsBypass | kCanAutomate + pre-bypassed init
        unsafe {
            let factory =
                VstPtr::<dyn IPluginFactory>::owned(super::vst3::GetPluginFactory() as *mut *mut _)
                    .unwrap();
            let cid = IID {
                data: OmorePunch::PLATFORM_VST3_CLASS_ID,
            };
            let mut raw = std::ptr::null_mut();
            assert_eq!(
                factory.create_instance(&cid, &<dyn IComponent>::IID, &mut raw),
                kResultOk
            );
            let comp = VstPtr::<dyn IComponent>::owned(raw as *mut *mut _).unwrap();
            let edit = comp.cast::<dyn IEditController>().unwrap();
            let proc_if = comp.cast::<dyn IAudioProcessor>().unwrap();

            let count = edit.get_parameter_count();
            let mut vst3_bypass_id = None;
            let mut threshold_id = None;
            for idx in 0..count {
                let mut info: ParameterInfo = std::mem::zeroed();
                assert_eq!(edit.get_parameter_info(idx, &mut info), kResultOk);
                let end = info.title.iter().position(|&c| c == 0).unwrap_or(128);
                let utf16: Vec<u16> = info.title[..end].iter().map(|&c| c as u16).collect();
                let title = String::from_utf16_lossy(&utf16);
                if (info.flags & (ParameterFlags::kIsBypass as i32)) != 0 {
                    assert!(vst3_bypass_id.is_none(), "Duplicate VST3 kIsBypass param");
                    assert_eq!(title, "Bypass");
                    assert_ne!(info.flags & (ParameterFlags::kCanAutomate as i32), 0);
                    assert_eq!(info.default_normalized_value, 0.0);
                    vst3_bypass_id = Some(info.id);
                }
                if title == "Threshold" {
                    threshold_id = Some(info.id);
                }
            }
            let bypass_id = vst3_bypass_id.expect("VST3 kIsBypass parameter missing");
            let thresh_id = threshold_id.expect("Threshold parameter missing");

            // Initialize session already bypassed (loaded with bypass = true) and verify
            // bit-exact passthrough from the very first sample even with heavy threshold
            assert_eq!(edit.set_param_normalized(thresh_id, 0.0), kResultOk);
            assert_eq!(edit.set_param_normalized(bypass_id, 1.0), kResultOk);

            let mut arr_in: u64 = 3;
            let mut arr_out: u64 = 3;
            assert_eq!(
                proc_if.set_bus_arrangements(&mut arr_in, 1, &mut arr_out, 1),
                kResultOk
            );
            let setup = ProcessSetup {
                process_mode: ProcessModes::kRealtime as i32,
                symbolic_sample_size: SymbolicSampleSizes::kSample32 as i32,
                max_samples_per_block: 128,
                sample_rate: 48000.0,
            };
            assert_eq!(proc_if.setup_processing(&setup), kResultOk);
            assert_eq!(comp.set_active(1), kResultOk);
            assert_eq!(proc_if.set_processing(1), kResultOk);

            let in_l: Vec<f32> = (0..128).map(|i| 0.7 * ((i as f32) * 0.1).sin()).collect();
            let in_r: Vec<f32> = (0..128).map(|i| -0.5 * ((i as f32) * 0.13).cos()).collect();
            let (out_l, out_r) = process_vst3_stereo_block_out(&proc_if, &in_l, &in_r);
            for i in 0..128 {
                assert_eq!(
                    out_l[i].to_bits(),
                    in_l[i].to_bits(),
                    "Pre-bypassed session altered first block Left sample {}",
                    i
                );
                assert_eq!(
                    out_r[i].to_bits(),
                    in_r[i].to_bits(),
                    "Pre-bypassed session altered first block Right sample {}",
                    i
                );
            }
            assert_eq!(comp.terminate(), kResultOk);
        }
    }

    #[test]
    fn test_bypass_freezes_gain_match_and_clears_gr_and_clip() {
        use super::vst3::IGainReductionInfo;
        use nih_plug::prelude::Vst3Plugin;
        use nih_plug::wrapper::vst3::vst3_sys::base::{kResultOk, IPluginBase, IPluginFactory};
        use nih_plug::wrapper::vst3::vst3_sys::vst::{
            IAudioProcessor, IComponent, IEditController, ParameterInfo, ProcessModes,
            ProcessSetup, SymbolicSampleSizes,
        };
        use nih_plug::wrapper::vst3::vst3_sys::{ComInterface, VstPtr, IID};

        // 1. DSP-level check: Gain Match trim is strictly frozen across bypass, GR=0, clipped=false
        let sr = 48000.0_f32;
        let mut dsp = StereoPunchDsp::new(sr);
        let mut cfg = DspConfig {
            input_db: 0.0,
            threshold_db: -20.0,
            ratio: 8.0,
            attack_ms: 1.0,
            release_ms: 80.0,
            auto_makeup: false,
            makeup_db: 6.0,
            clipper_mode: ClipperMode::SoftClip,
            ceiling_db: -3.0,
            mix_pct: 100.0,
            gain_match: true,
            bypass: false,
            ..DspConfig::default()
        };

        for n in 0..96000 {
            let phase = 2.0 * std::f32::consts::PI * 1000.0 * (n as f32) / sr;
            let s = 0.6 * phase.sin();
            dsp.process_sample(s, s, &cfg);
        }
        let frozen_trim = dsp.gm_gain_db;
        assert!(
            frozen_trim.abs() > 1.0,
            "Expected meaningful Gain Match trim before bypass, got {}",
            frozen_trim
        );

        // Engage bypass and run both hot clipped signals and silence for 1 second
        cfg.bypass = true;
        for n in 0..48000 {
            let phase = 2.0 * std::f32::consts::PI * 1000.0 * (n as f32) / sr;
            let s = if n < 24000 { 2.5 * phase.sin() } else { 0.0 };
            let out = dsp.process_sample(s, s, &cfg);
            assert_eq!(
                out.gr_db, 0.0,
                "Instantaneous GR must read 0.0 dB while bypassed (sample {})",
                n
            );
            assert!(
                !out.clipped,
                "Clipper must not signal internal clipping while bypassed (sample {})",
                n
            );
            assert_eq!(
                out.gain_match_db.to_bits(),
                frozen_trim.to_bits(),
                "Gain Match trim changed during bypass at sample {}",
                n
            );
        }

        // Disengage bypass: Gain Match resumes from frozen_trim without level jump or reset
        cfg.bypass = false;
        let first_return = dsp.process_sample(0.6, 0.6, &cfg);
        assert!(
            (first_return.gain_match_db - frozen_trim).abs() < 0.05,
            "Gain Match jumped on bypass exit: before={} after={}",
            frozen_trim,
            first_return.gain_match_db
        );

        // 2. Full OmorePunch::process + MeterTelemetry + IGainReductionInfo check via VST3
        unsafe {
            let _ = take_last_inspectable_telemetry();
            let factory =
                VstPtr::<dyn IPluginFactory>::owned(super::vst3::GetPluginFactory() as *mut *mut _)
                    .unwrap();
            let cid = IID {
                data: OmorePunch::PLATFORM_VST3_CLASS_ID,
            };
            let mut raw = std::ptr::null_mut();
            assert_eq!(
                factory.create_instance(&cid, &<dyn IComponent>::IID, &mut raw),
                kResultOk
            );
            let telemetry = take_last_inspectable_telemetry()
                .expect("Expected MeterTelemetry captured from new VST3 instance");
            let comp = VstPtr::<dyn IComponent>::owned(raw as *mut *mut _).unwrap();
            let edit = comp.cast::<dyn IEditController>().unwrap();
            let proc_if = comp.cast::<dyn IAudioProcessor>().unwrap();
            let gr_if = comp.cast::<dyn IGainReductionInfo>().unwrap();

            let mut bypass_id = None;
            let mut threshold_id = None;
            for idx in 0..edit.get_parameter_count() {
                let mut info: ParameterInfo = std::mem::zeroed();
                assert_eq!(edit.get_parameter_info(idx, &mut info), kResultOk);
                let end = info.title.iter().position(|&c| c == 0).unwrap_or(128);
                let utf16: Vec<u16> = info.title[..end].iter().map(|&c| c as u16).collect();
                let title = String::from_utf16_lossy(&utf16);
                if title == "Bypass" {
                    bypass_id = Some(info.id);
                } else if title == "Threshold" {
                    threshold_id = Some(info.id);
                }
            }
            let bypass_id = bypass_id.unwrap();
            let threshold_id = threshold_id.unwrap();

            assert_eq!(edit.set_param_normalized(threshold_id, 0.25), kResultOk);
            let mut arr_in: u64 = 3;
            let mut arr_out: u64 = 3;
            assert_eq!(
                proc_if.set_bus_arrangements(&mut arr_in, 1, &mut arr_out, 1),
                kResultOk
            );
            let setup = ProcessSetup {
                process_mode: ProcessModes::kRealtime as i32,
                symbolic_sample_size: SymbolicSampleSizes::kSample32 as i32,
                max_samples_per_block: 512,
                sample_rate: 48000.0,
            };
            assert_eq!(proc_if.setup_processing(&setup), kResultOk);
            assert_eq!(comp.set_active(1), kResultOk);
            assert_eq!(proc_if.set_processing(1), kResultOk);

            let hot: Vec<f32> = (0..512)
                .map(|i| 2.5 * (2.0 * std::f32::consts::PI * 1000.0 * (i as f32) / 48000.0).sin())
                .collect();
            for _ in 0..6 {
                process_vst3_stereo_block(&proc_if, &hot, &hot);
            }

            let held_max_before = load_f32_relaxed(&telemetry.max_gr_db);
            assert!(held_max_before > 1.0, "Expected recorded Max GR before bypass");
            assert!(
                telemetry.clip_latched.load(Ordering::Relaxed),
                "Expected pre-existing clip latch before bypass"
            );
            assert!(gr_if.get_gain_reduction_value_in_db() < -0.5);

            // Engage bypass via VST3 host: current GR drops to 0.0 dB, Max GR & Clip stay frozen
            assert_eq!(proc_if.set_processing(0), kResultOk);
            assert_eq!(edit.set_param_normalized(bypass_id, 1.0), kResultOk);
            assert_eq!(proc_if.set_processing(1), kResultOk);

            for _ in 0..4 {
                process_vst3_stereo_block(&proc_if, &hot, &hot);
            }
            assert_eq!(
                load_f32_relaxed(&telemetry.current_gr_db).to_bits(),
                0.0_f32.to_bits(),
                "UI current_gr_db must drop to 0.0 while bypassed"
            );
            assert_eq!(
                gr_if.get_gain_reduction_value_in_db().to_bits(),
                0.0_f64.to_bits(),
                "Host GR meter must drop to 0.0 dB while bypassed"
            );
            assert_eq!(
                load_f32_relaxed(&telemetry.max_gr_db).to_bits(),
                held_max_before.to_bits(),
                "Max GR hold must remain frozen while bypassed"
            );
            assert!(
                telemetry.clip_latched.load(Ordering::Relaxed),
                "Pre-existing clip latch must stay visible until manually acknowledged"
            );

            // Reset clip latch while bypassed, feed > 0 dBFS signal (< safety clamp): must NOT re-latch
            telemetry.clip_latched.store(false, Ordering::Relaxed);
            let over_ceiling: Vec<f32> = (0..512)
                .map(|i| 2.0 * (2.0 * std::f32::consts::PI * 1000.0 * (i as f32) / 48000.0).sin())
                .collect();
            for _ in 0..4 {
                process_vst3_stereo_block(&proc_if, &over_ceiling, &over_ceiling);
            }
            assert!(
                !telemetry.clip_latched.load(Ordering::Relaxed),
                "Bypassed clipper must not trigger clip indicator"
            );

            assert_eq!(comp.terminate(), kResultOk);
        }
    }

    struct NoopInitContext;
    impl InitContext<OmorePunch> for NoopInitContext {
        fn plugin_api(&self) -> PluginApi {
            PluginApi::Clap
        }

        fn execute(&self, _task: <OmorePunch as Plugin>::BackgroundTask) {}

        fn set_latency_samples(&self, _samples: u32) {}

        fn set_current_voice_capacity(&self, _capacity: u32) {}
    }

    const PRESET_A_JSON: &str = concat!(
        r#"{"version":"0.3.1-dev","params":{"#,
        r#""attack_ms":{"f32":12.5},"#,
        r#""auto_makeup":{"bool":false},"#,
        r#""bypass":{"bool":true},"#,
        r#""ceiling_db":{"f32":-1.5},"#,
        r#""clipper_mode":{"string":"hard_clip"},"#,
        r#""eq_high_shelf_db":{"f32":4.5},"#,
        r#""eq_low_cut_hz":{"f32":75.0},"#,
        r#""eq_mid_cut_db":{"f32":-3.5},"#,
        r#""gain_match":{"bool":true},"#,
        r#""input_db":{"f32":3.25},"#,
        r#""makeup_db":{"f32":6.0},"#,
        r#""mix_pct":{"f32":65.0},"#,
        r#""ratio":{"f32":8.0},"#,
        r#""release_mode":{"string":"auto_punch"},"#,
        r#""release_ms":{"f32":145.0},"#,
        r#""sc_hpf_hz":{"f32":200.0},"#,
        r#""threshold_db":{"f32":-18.5}"#,
        r#"},"fields":{}}"#
    );

    const PRESET_B_JSON: &str = concat!(
        r#"{"version":"0.3.1-dev","params":{"#,
        r#""attack_ms":{"f32":0.5},"#,
        r#""auto_makeup":{"bool":true},"#,
        r#""bypass":{"bool":false},"#,
        r#""ceiling_db":{"f32":-4.0},"#,
        r#""clipper_mode":{"string":"bypass_clip"},"#,
        r#""eq_high_shelf_db":{"f32":-2.5},"#,
        r#""eq_low_cut_hz":{"f32":35.0},"#,
        r#""eq_mid_cut_db":{"f32":-8.0},"#,
        r#""gain_match":{"bool":false},"#,
        r#""input_db":{"f32":-4.0},"#,
        r#""makeup_db":{"f32":2.0},"#,
        r#""mix_pct":{"f32":35.0},"#,
        r#""ratio":{"f32":2.5},"#,
        r#""release_mode":{"string":"auto_glue"},"#,
        r#""release_ms":{"f32":320.0},"#,
        r#""sc_hpf_hz":{"f32":60.0},"#,
        r#""threshold_db":{"f32":-8.0}"#,
        r#"},"fields":{}}"#
    );

    const LEGACY_V02_PRESET_JSON: &str = concat!(
        r#"{"version":"0.2.0","params":{"#,
        r#""input_db":{"f32":2.0},"#,
        r#""threshold_db":{"f32":-16.0},"#,
        r#""ratio":{"f32":6.0},"#,
        r#""attack_ms":{"f32":5.0},"#,
        r#""release_ms":{"f32":110.0},"#,
        r#""sc_hpf_hz":{"f32":120.0},"#,
        r#""auto_makeup":{"bool":false},"#,
        r#""makeup_db":{"f32":3.0},"#,
        r#""clipper_mode":{"string":"hard_clip"},"#,
        r#""ceiling_db":{"f32":-2.0},"#,
        r#""mix_pct":{"f32":70.0}"#,
        r#"},"fields":{"editor-state":"{\"size\":[820,480]}"}}"#
    );

    fn encode_clap_state_chunk(json: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + json.len());
        out.extend_from_slice(&(json.len() as u64).to_le_bytes());
        out.extend_from_slice(json);
        out
    }

    #[repr(C)]
    struct TestClapOStream {
        ctx: *mut std::ffi::c_void,
        write: Option<
            unsafe extern "C" fn(
                stream: *const TestClapOStream,
                buffer: *const std::ffi::c_void,
                size: u64,
            ) -> i64,
        >,
    }

    #[repr(C)]
    struct TestClapIStream {
        ctx: *mut std::ffi::c_void,
        read: Option<
            unsafe extern "C" fn(
                stream: *const TestClapIStream,
                buffer: *mut std::ffi::c_void,
                size: u64,
            ) -> i64,
        >,
    }

    struct ClapWriteBuffer {
        bytes: Vec<u8>,
    }

    struct ClapReadCursor<'a> {
        bytes: &'a [u8],
        pos: usize,
    }

    unsafe extern "C" fn test_clap_ostream_write(
        stream: *const TestClapOStream,
        buffer: *const std::ffi::c_void,
        size: u64,
    ) -> i64 {
        if stream.is_null() || buffer.is_null() {
            return -1;
        }
        let sink = &mut *((*stream).ctx as *mut ClapWriteBuffer);
        let slice = std::slice::from_raw_parts(buffer as *const u8, size as usize);
        sink.bytes.extend_from_slice(slice);
        size as i64
    }

    unsafe extern "C" fn test_clap_istream_read(
        stream: *const TestClapIStream,
        buffer: *mut std::ffi::c_void,
        size: u64,
    ) -> i64 {
        if stream.is_null() || buffer.is_null() {
            return -1;
        }
        let cursor = &mut *((*stream).ctx as *mut ClapReadCursor<'_>);
        let remaining = cursor.bytes.len().saturating_sub(cursor.pos);
        let count = remaining.min(size as usize);
        if count > 0 {
            std::ptr::copy_nonoverlapping(
                cursor.bytes.as_ptr().add(cursor.pos),
                buffer as *mut u8,
                count,
            );
            cursor.pos += count;
        }
        count as i64
    }

    struct ClapHostRescanTracker {
        rescan_calls: AtomicU32,
        last_rescan_flags: AtomicU32,
    }

    unsafe extern "C" fn test_clap_host_params_rescan(
        host: *const nih_plug::wrapper::clap::clap_host,
        flags: u32,
    ) {
        if host.is_null() || (*host).host_data.is_null() {
            return;
        }
        let tracker = &*((*host).host_data as *const ClapHostRescanTracker);
        tracker.rescan_calls.fetch_add(1, Ordering::SeqCst);
        tracker.last_rescan_flags.store(flags, Ordering::SeqCst);
    }

    unsafe extern "C" fn test_clap_host_params_clear(
        _host: *const nih_plug::wrapper::clap::clap_host,
        _param_id: u32,
        _flags: u32,
    ) {
    }

    static TEST_CLAP_HOST_PARAMS_EXT: super::clap::ClapHostParams = super::clap::ClapHostParams {
        rescan: Some(test_clap_host_params_rescan),
        clear: Some(test_clap_host_params_clear),
        request_flush: Some(test_clap_host_noop),
    };

    unsafe extern "C" fn test_clap_host_get_extension_with_params(
        _host: *const nih_plug::wrapper::clap::clap_host,
        extension_id: *const std::ffi::c_char,
    ) -> *const std::ffi::c_void {
        if extension_id.is_null() {
            return std::ptr::null();
        }
        if std::ffi::CStr::from_ptr(extension_id) == c"clap.params" {
            &TEST_CLAP_HOST_PARAMS_EXT as *const super::clap::ClapHostParams
                as *const std::ffi::c_void
        } else {
            std::ptr::null()
        }
    }

    mod vst3_test_mocks {
        use nih_plug::wrapper::vst3::vst3_sys;
        use std::ffi::c_void;
        use std::sync::atomic::{AtomicI32, AtomicU32, Ordering};
        use std::sync::Mutex;
        use vst3_sys as vst3_com;
        use vst3_sys::base::{
            kIBSeekCur, kIBSeekEnd, kIBSeekSet, kInvalidArgument, kResultOk, tresult, IBStream,
            IUnknown,
        };
        use vst3_sys::utils::SharedVstPtr;
        use vst3_sys::vst::{IComponentHandler, ParamID, ParamValue};
        use vst3_sys::{ComInterface, VstPtr, VST3};

        #[VST3(implements(IBStream))]
        pub struct MockVst3Stream {
            buf: Mutex<(Vec<u8>, usize)>,
        }

        impl MockVst3Stream {
            pub fn new_empty() -> VstPtr<dyn IBStream> {
                Self::from_bytes(Vec::new())
            }

            pub fn from_bytes(bytes: Vec<u8>) -> VstPtr<dyn IBStream> {
                let raw_box = Self::allocate(Mutex::new((bytes, 0)));
                let mut obj = std::ptr::null_mut();
                unsafe {
                    assert_eq!(raw_box.query_interface(&<dyn IBStream>::IID, &mut obj), kResultOk);
                    raw_box.release();
                    std::mem::forget(raw_box);
                    VstPtr::<dyn IBStream>::owned(obj as *mut *mut _).unwrap()
                }
            }

            pub fn rewind(stream: &VstPtr<dyn IBStream>) {
                unsafe {
                    assert_eq!(stream.seek(0, kIBSeekSet, std::ptr::null_mut()), kResultOk);
                }
            }
        }

        impl IBStream for MockVst3Stream {
            unsafe fn read(
                &self,
                buffer: *mut c_void,
                num_bytes: i32,
                num_bytes_read: *mut i32,
            ) -> tresult {
                if buffer.is_null() || num_bytes < 0 {
                    return kInvalidArgument;
                }
                let mut guard = self.buf.lock().unwrap();
                let (ref data, ref mut pos) = *guard;
                let available = data.len().saturating_sub(*pos);
                let count = available.min(num_bytes as usize);
                if count > 0 {
                    std::ptr::copy_nonoverlapping(
                        data.as_ptr().add(*pos),
                        buffer as *mut u8,
                        count,
                    );
                    *pos += count;
                }
                if !num_bytes_read.is_null() {
                    *num_bytes_read = count as i32;
                }
                kResultOk
            }

            unsafe fn write(
                &self,
                buffer: *const c_void,
                num_bytes: i32,
                num_bytes_written: *mut i32,
            ) -> tresult {
                if buffer.is_null() || num_bytes < 0 {
                    return kInvalidArgument;
                }
                let mut guard = self.buf.lock().unwrap();
                let (ref mut data, ref mut pos) = *guard;
                let slice = std::slice::from_raw_parts(buffer as *const u8, num_bytes as usize);
                let end = *pos + slice.len();
                if end > data.len() {
                    data.resize(end, 0);
                }
                data[*pos..end].copy_from_slice(slice);
                *pos = end;
                if !num_bytes_written.is_null() {
                    *num_bytes_written = slice.len() as i32;
                }
                kResultOk
            }

            unsafe fn seek(&self, pos: i64, mode: i32, result: *mut i64) -> tresult {
                let mut guard = self.buf.lock().unwrap();
                let (ref data, ref mut cursor) = *guard;
                let base: i64 = match mode {
                    x if x == kIBSeekSet => 0,
                    x if x == kIBSeekCur => *cursor as i64,
                    x if x == kIBSeekEnd => data.len() as i64,
                    _ => return kInvalidArgument,
                };
                let next = base + pos;
                if next < 0 {
                    return kInvalidArgument;
                }
                *cursor = (next as usize).min(data.len());
                if !result.is_null() {
                    *result = *cursor as i64;
                }
                kResultOk
            }

            unsafe fn tell(&self, pos: *mut i64) -> tresult {
                if pos.is_null() {
                    return kInvalidArgument;
                }
                let guard = self.buf.lock().unwrap();
                *pos = guard.1 as i64;
                kResultOk
            }
        }

        pub fn stream_to_bytes(stream: &VstPtr<dyn IBStream>) -> Vec<u8> {
            unsafe {
                let mut end_pos = 0_i64;
                assert_eq!(stream.seek(0, kIBSeekEnd, &mut end_pos), kResultOk);
                assert_eq!(stream.seek(0, kIBSeekSet, std::ptr::null_mut()), kResultOk);
                let mut out = vec![0_u8; end_pos as usize];
                let mut read_len = 0_i32;
                assert_eq!(
                    stream.read(out.as_mut_ptr() as *mut c_void, end_pos as i32, &mut read_len),
                    kResultOk
                );
                out.truncate(read_len as usize);
                out
            }
        }

        pub unsafe fn to_shared_stream(
            stream: &VstPtr<dyn IBStream>,
        ) -> SharedVstPtr<dyn IBStream> {
            std::mem::transmute(stream.as_ptr())
        }

        #[VST3(implements(IComponentHandler))]
        pub struct MockComponentHandler {
            pub restart_calls: std::sync::Arc<AtomicU32>,
            pub last_restart_flags: std::sync::Arc<AtomicI32>,
        }

        impl MockComponentHandler {
            pub fn new_shared(
                restart_calls: std::sync::Arc<AtomicU32>,
                last_restart_flags: std::sync::Arc<AtomicI32>,
            ) -> (VstPtr<dyn IComponentHandler>, SharedVstPtr<dyn IComponentHandler>) {
                let raw_box = Self::allocate(restart_calls, last_restart_flags);
                let mut obj = std::ptr::null_mut();
                unsafe {
                    assert_eq!(
                        raw_box.query_interface(&<dyn IComponentHandler>::IID, &mut obj),
                        kResultOk
                    );
                    raw_box.release();
                    std::mem::forget(raw_box);
                    let ptr = VstPtr::<dyn IComponentHandler>::owned(obj as *mut *mut _).unwrap();
                    let shared = std::mem::transmute(ptr.as_ptr());
                    (ptr, shared)
                }
            }
        }

        impl IComponentHandler for MockComponentHandler {
            unsafe fn begin_edit(&self, _id: ParamID) -> tresult {
                kResultOk
            }
            unsafe fn perform_edit(&self, _id: ParamID, _value_normalized: ParamValue) -> tresult {
                kResultOk
            }
            unsafe fn end_edit(&self, _id: ParamID) -> tresult {
                kResultOk
            }
            unsafe fn restart_component(&self, flags: i32) -> tresult {
                self.restart_calls.fetch_add(1, Ordering::SeqCst);
                self.last_restart_flags.store(flags, Ordering::SeqCst);
                kResultOk
            }
        }
    }

    #[test]
    fn test_filter_state_fills_missing_legacy_params() {
        use nih_plug::wrapper::state::ParamValue;
        use std::collections::BTreeMap;

        let mut legacy_params = BTreeMap::new();
        legacy_params.insert("threshold_db".to_string(), ParamValue::F32(-14.0));
        legacy_params.insert("ratio".to_string(), ParamValue::F32(6.0));
        legacy_params.insert("auto_makeup".to_string(), ParamValue::Bool(false));
        legacy_params.insert(
            "clipper_mode".to_string(),
            ParamValue::String("hard_clip".to_string()),
        );

        let mut fields = BTreeMap::new();
        fields.insert(
            "editor-state".to_string(),
            r#"{"size":[820,480]}"#.to_string(),
        );

        let mut state = PluginState {
            version: "0.2.0".to_string(),
            params: legacy_params,
            fields,
        };
        OmorePunch::filter_state(&mut state);

        assert_eq!(state.params.len(), 18);
        assert!(!state.fields.contains_key("editor-state"));

        // Preserved legacy fields
        assert!(matches!(state.params.get("threshold_db"), Some(ParamValue::F32(v)) if (*v - -14.0).abs() < 1e-6));
        assert!(matches!(state.params.get("ratio"), Some(ParamValue::F32(v)) if (*v - 6.0).abs() < 1e-6));
        assert!(matches!(state.params.get("auto_makeup"), Some(ParamValue::Bool(false))));
        assert!(matches!(state.params.get("clipper_mode"), Some(ParamValue::String(s)) if s == "hard_clip"));

        // Missing parameters filled with documented defaults
        assert!(matches!(state.params.get("input_db"), Some(ParamValue::F32(v)) if *v == 0.0));
        assert!(matches!(state.params.get("attack_ms"), Some(ParamValue::F32(v)) if *v == 3.0));
        assert!(matches!(state.params.get("release_ms"), Some(ParamValue::F32(v)) if *v == 80.0));
        assert!(matches!(state.params.get("release_mode"), Some(ParamValue::String(s)) if s == "manual"));
        assert!(matches!(state.params.get("sc_hpf_hz"), Some(ParamValue::F32(v)) if *v == 20.0));
        assert!(matches!(state.params.get("makeup_db"), Some(ParamValue::F32(v)) if *v == 0.0));
        assert!(matches!(state.params.get("eq_low_cut_hz"), Some(ParamValue::F32(v)) if *v == 20.0));
        assert!(matches!(state.params.get("eq_mid_cut_db"), Some(ParamValue::F32(v)) if *v == 0.0));
        assert!(matches!(state.params.get("eq_high_shelf_db"), Some(ParamValue::F32(v)) if *v == 0.0));
        assert!(matches!(state.params.get("oversampling"), Some(ParamValue::String(s)) if s == "1x"));
        assert!(matches!(state.params.get("ceiling_db"), Some(ParamValue::F32(v)) if *v == 0.0));
        assert!(matches!(state.params.get("mix_pct"), Some(ParamValue::F32(v)) if *v == 100.0));
        assert!(matches!(state.params.get("gain_match"), Some(ParamValue::Bool(false))));
        assert!(matches!(state.params.get("bypass"), Some(ParamValue::Bool(false))));
    }

    #[test]
    fn test_filter_state_clamps_out_of_range_and_nan() {
        use nih_plug::wrapper::state::ParamValue;
        use std::collections::BTreeMap;

        let mut params = BTreeMap::new();
        params.insert("input_db".to_string(), ParamValue::F32(999.0));
        params.insert("threshold_db".to_string(), ParamValue::F32(-120.0));
        params.insert("ratio".to_string(), ParamValue::F32(f32::NAN));
        params.insert("attack_ms".to_string(), ParamValue::F32(0.0));
        params.insert("release_ms".to_string(), ParamValue::F32(f32::INFINITY));
        params.insert("sc_hpf_hz".to_string(), ParamValue::F32(1000.0));
        params.insert("makeup_db".to_string(), ParamValue::F32(-50.0));
        params.insert("eq_low_cut_hz".to_string(), ParamValue::F32(-10.0));
        params.insert("eq_mid_cut_db".to_string(), ParamValue::F32(5.0));
        params.insert("eq_high_shelf_db".to_string(), ParamValue::F32(f32::NEG_INFINITY));
        params.insert("ceiling_db".to_string(), ParamValue::F32(3.0));
        params.insert("mix_pct".to_string(), ParamValue::F32(150.0));

        let mut state = PluginState {
            version: "0.3.1-dev".to_string(),
            params,
            fields: BTreeMap::new(),
        };
        sanitize_plugin_state(&mut state);

        assert!(matches!(state.params.get("input_db"), Some(ParamValue::F32(v)) if *v == 12.0));
        assert!(matches!(state.params.get("threshold_db"), Some(ParamValue::F32(v)) if *v == -40.0));
        assert!(matches!(state.params.get("ratio"), Some(ParamValue::F32(v)) if *v == 4.0));
        assert!(matches!(state.params.get("attack_ms"), Some(ParamValue::F32(v)) if *v == 0.1));
        assert!(matches!(state.params.get("release_ms"), Some(ParamValue::F32(v)) if *v == 80.0));
        assert!(matches!(state.params.get("sc_hpf_hz"), Some(ParamValue::F32(v)) if *v == 250.0));
        assert!(matches!(state.params.get("makeup_db"), Some(ParamValue::F32(v)) if *v == -12.0));
        assert!(matches!(state.params.get("eq_low_cut_hz"), Some(ParamValue::F32(v)) if *v == 20.0));
        assert!(matches!(state.params.get("eq_mid_cut_db"), Some(ParamValue::F32(v)) if *v == 0.0));
        assert!(matches!(state.params.get("eq_high_shelf_db"), Some(ParamValue::F32(v)) if *v == 0.0));
        assert!(matches!(state.params.get("ceiling_db"), Some(ParamValue::F32(v)) if *v == 0.0));
        assert!(matches!(state.params.get("mix_pct"), Some(ParamValue::F32(v)) if *v == 100.0));
    }

    #[test]
    fn test_filter_state_normalizes_enums_and_strips_unknowns() {
        use nih_plug::wrapper::state::ParamValue;
        use std::collections::BTreeMap;

        let mut params = BTreeMap::new();
        params.insert("release_mode".to_string(), ParamValue::I32(2));
        params.insert(
            "clipper_mode".to_string(),
            ParamValue::String("invalid_clip_mode".to_string()),
        );
        params.insert(
            "oversampling".to_string(),
            ParamValue::String("8x".to_string()),
        );
        params.insert("auto_makeup".to_string(), ParamValue::I32(99));
        params.insert("gain_match".to_string(), ParamValue::F32(1.0));
        params.insert("gr_meter_db".to_string(), ParamValue::F32(-5.0));
        params.insert("unknown_future_param".to_string(), ParamValue::Bool(true));

        let mut state = PluginState {
            version: "0.3.0".to_string(),
            params,
            fields: BTreeMap::new(),
        };
        sanitize_plugin_state(&mut state);

        assert!(!state.params.contains_key("gr_meter_db"));
        assert!(!state.params.contains_key("unknown_future_param"));
        assert!(matches!(
            state.params.get("release_mode"),
            Some(ParamValue::String(s)) if s == "auto_punch"
        ));
        assert!(matches!(
            state.params.get("clipper_mode"),
            Some(ParamValue::String(s)) if s == "soft_clip"
        ));
        assert!(matches!(
            state.params.get("oversampling"),
            Some(ParamValue::String(s)) if s == "1x"
        ));
        assert!(matches!(state.params.get("auto_makeup"), Some(ParamValue::Bool(true))));
        assert!(matches!(state.params.get("gain_match"), Some(ParamValue::Bool(false))));

        // Valid integer enum index maps to variant id; out-of-bounds falls back safely to default.
        let mut idx_state = PluginState {
            version: String::new(),
            params: BTreeMap::from([
                ("release_mode".to_string(), ParamValue::I32(42)),
                ("oversampling".to_string(), ParamValue::I32(2)),
            ]),
            fields: BTreeMap::new(),
        };
        sanitize_plugin_state(&mut idx_state);
        assert!(matches!(
            idx_state.params.get("release_mode"),
            Some(ParamValue::String(s)) if s == "manual"
        ));
        assert!(matches!(
            idx_state.params.get("oversampling"),
            Some(ParamValue::String(s)) if s == "4x"
        ));

        let mut bad_os_idx = PluginState {
            version: String::new(),
            params: BTreeMap::from([("oversampling".to_string(), ParamValue::I32(99))]),
            fields: BTreeMap::new(),
        };
        sanitize_plugin_state(&mut bad_os_idx);
        assert!(matches!(
            bad_os_idx.params.get("oversampling"),
            Some(ParamValue::String(s)) if s == "1x"
        ));
    }

    #[test]
    fn test_clap_wrapper_state_roundtrip_and_host_sync() {
        use nih_plug::prelude::Params;
        use nih_plug::wrapper::clap::{
            clap_host, clap_plugin_factory, CLAP_PLUGIN_FACTORY_ID, CLAP_VERSION,
        };

        let tracker = ClapHostRescanTracker {
            rescan_calls: AtomicU32::new(0),
            last_rescan_flags: AtomicU32::new(0),
        };
        let host_name = b"ReaperPresetHost\0";
        let host = clap_host {
            clap_version: CLAP_VERSION,
            host_data: &tracker as *const ClapHostRescanTracker as *mut std::ffi::c_void,
            name: host_name.as_ptr() as *const std::ffi::c_char,
            vendor: std::ptr::null(),
            url: std::ptr::null(),
            version: std::ptr::null(),
            get_extension: Some(test_clap_host_get_extension_with_params),
            request_restart: Some(test_clap_host_noop),
            request_process: Some(test_clap_host_noop),
            request_callback: Some(test_clap_host_noop),
        };

        let default_params = OmorePunchParams::default();
        let default_map = default_params.param_map();

        unsafe {
            assert!((super::clap::clap_entry.init.unwrap())(std::ptr::null()));
            let factory = (super::clap::clap_entry.get_factory.unwrap())(
                CLAP_PLUGIN_FACTORY_ID.as_ptr(),
            ) as *const clap_plugin_factory;
            let desc = ((*factory).get_plugin_descriptor.unwrap())(factory, 0);

            let plugin_a = ((*factory).create_plugin.unwrap())(factory, &host, (*desc).id);
            let plugin_b = ((*factory).create_plugin.unwrap())(factory, &host, (*desc).id);
            assert!(((*plugin_a).init.unwrap())(plugin_a));
            assert!(((*plugin_b).init.unwrap())(plugin_b));

            let params_ext_a = ((*plugin_a).get_extension.unwrap())(
                plugin_a,
                c"clap.params".as_ptr(),
            ) as *const TestClapPluginParams;
            let params_ext_b = ((*plugin_b).get_extension.unwrap())(
                plugin_b,
                c"clap.params".as_ptr(),
            ) as *const TestClapPluginParams;
            let state_ext_a = ((*plugin_a).get_extension.unwrap())(
                plugin_a,
                c"clap.state".as_ptr(),
            ) as *const super::clap::ClapPluginState;
            let state_ext_b = ((*plugin_b).get_extension.unwrap())(
                plugin_b,
                c"clap.state".as_ptr(),
            ) as *const super::clap::ClapPluginState;
            assert!(!params_ext_a.is_null() && !params_ext_b.is_null());
            assert!(!state_ext_a.is_null() && !state_ext_b.is_null());

            // 1. Verify CLAP default_value matches OmorePunchParams::default() for all 16 params.
            let count = ((*params_ext_b).count.unwrap())(plugin_b);
            assert_eq!(count as usize, default_map.len());
            let mut param_ids = Vec::with_capacity(count as usize);
            for (idx, (_, ptr, _)) in default_map.iter().enumerate() {
                let mut info: TestClapParamInfo = std::mem::zeroed();
                assert!(((*params_ext_b).get_info.unwrap())(plugin_b, idx as u32, &mut info));
                let expected_default =
                    ptr.default_normalized_value() as f64 * ptr.step_count().unwrap_or(1) as f64;
                assert!(
                    (info.default_value - expected_default).abs() < 1e-6,
                    "CLAP default_value mismatch at index {}: got {}, expected {}",
                    idx,
                    info.default_value,
                    expected_default
                );
                param_ids.push(info.id);
            }

            // 2. Load Preset A into plugin_a and save via clap_plugin_state::save.
            let preset_a_chunk = encode_clap_state_chunk(PRESET_A_JSON.as_bytes());
            let mut cursor_a = ClapReadCursor {
                bytes: &preset_a_chunk,
                pos: 0,
            };
            let istream_a = TestClapIStream {
                ctx: &mut cursor_a as *mut ClapReadCursor<'_> as *mut std::ffi::c_void,
                read: Some(test_clap_istream_read),
            };
            assert!(((*state_ext_a).load.unwrap())(
                plugin_a,
                &istream_a as *const TestClapIStream as *const std::ffi::c_void
            ));

            let mut saved_sink = ClapWriteBuffer { bytes: Vec::new() };
            let ostream_a = TestClapOStream {
                ctx: &mut saved_sink as *mut ClapWriteBuffer as *mut std::ffi::c_void,
                write: Some(test_clap_ostream_write),
            };
            assert!(((*state_ext_a).save.unwrap())(
                plugin_a,
                &ostream_a as *const TestClapOStream as *const std::ffi::c_void
            ));

            // 3. Load Preset B into inactive plugin_b first, seed stale telemetry latches,
            //    then recall Preset A chunk and verify full parameter fidelity, host rescan,
            //    and automatic latch reset (FR-008).
            let preset_b_chunk = encode_clap_state_chunk(PRESET_B_JSON.as_bytes());
            let mut cursor_b1 = ClapReadCursor {
                bytes: &preset_b_chunk,
                pos: 0,
            };
            let istream_b1 = TestClapIStream {
                ctx: &mut cursor_b1 as *mut ClapReadCursor<'_> as *mut std::ffi::c_void,
                read: Some(test_clap_istream_read),
            };
            assert!(((*state_ext_b).load.unwrap())(
                plugin_b,
                &istream_b1 as *const TestClapIStream as *const std::ffi::c_void
            ));

            let tel_b = super::clap::test_telemetry(plugin_b);
            store_f32_relaxed(&tel_b.current_gr_db, 5.5);
            store_f32_relaxed(&tel_b.max_gr_db, 14.2);
            tel_b.clip_latched.store(true, Ordering::Relaxed);
            store_f32_relaxed(&tel_b.in_peak_l, 0.7);
            store_f32_relaxed(&tel_b.in_peak_r, 0.6);
            store_f32_relaxed(&tel_b.out_peak_l, 0.5);
            store_f32_relaxed(&tel_b.out_peak_r, 0.4);
            store_f32_relaxed(&tel_b.gain_match_db, -2.75);

            let prev_rescans = tracker.rescan_calls.load(Ordering::SeqCst);
            let mut cursor_b2 = ClapReadCursor {
                bytes: &saved_sink.bytes,
                pos: 0,
            };
            let istream_b2 = TestClapIStream {
                ctx: &mut cursor_b2 as *mut ClapReadCursor<'_> as *mut std::ffi::c_void,
                read: Some(test_clap_istream_read),
            };
            assert!(((*state_ext_b).load.unwrap())(
                plugin_b,
                &istream_b2 as *const TestClapIStream as *const std::ffi::c_void
            ));

            assert_eq!(tracker.rescan_calls.load(Ordering::SeqCst), prev_rescans + 1);
            assert_eq!(tracker.last_rescan_flags.load(Ordering::SeqCst), 1);

            assert_eq!(load_f32_relaxed(&tel_b.current_gr_db), 0.0);
            assert_eq!(load_f32_relaxed(&tel_b.max_gr_db), 0.0);
            assert!(!tel_b.clip_latched.load(Ordering::Relaxed));
            // State load also clears live In/Out meters and the Gain Match trim readout
            for v in [
                load_f32_relaxed(&tel_b.in_peak_l),
                load_f32_relaxed(&tel_b.in_peak_r),
                load_f32_relaxed(&tel_b.out_peak_l),
                load_f32_relaxed(&tel_b.out_peak_r),
                load_f32_relaxed(&tel_b.gain_match_db),
            ] {
                assert_eq!(v.to_bits(), 0.0_f32.to_bits());
            }

            for &param_id in &param_ids {
                let mut val_a = 0.0_f64;
                let mut val_b = 0.0_f64;
                assert!(((*params_ext_a).get_value.unwrap())(plugin_a, param_id, &mut val_a));
                assert!(((*params_ext_b).get_value.unwrap())(plugin_b, param_id, &mut val_b));
                assert!(
                    (val_a - val_b).abs() < 1e-6,
                    "CLAP param {} mismatch after recall: A={} B={}",
                    param_id,
                    val_a,
                    val_b
                );
            }

            // 4. Malformed / truncated stream must return false cleanly without altering state.
            let bad_chunk = encode_clap_state_chunk(b"{not-valid-json");
            let mut bad_cursor = ClapReadCursor {
                bytes: &bad_chunk,
                pos: 0,
            };
            let bad_istream = TestClapIStream {
                ctx: &mut bad_cursor as *mut ClapReadCursor<'_> as *mut std::ffi::c_void,
                read: Some(test_clap_istream_read),
            };
            assert!(!((*state_ext_b).load.unwrap())(
                plugin_b,
                &bad_istream as *const TestClapIStream as *const std::ffi::c_void
            ));
            let empty_bytes: [u8; 0] = [];
            let mut empty_cursor = ClapReadCursor {
                bytes: &empty_bytes,
                pos: 0,
            };
            let empty_istream = TestClapIStream {
                ctx: &mut empty_cursor as *mut ClapReadCursor<'_> as *mut std::ffi::c_void,
                read: Some(test_clap_istream_read),
            };
            assert!(!((*state_ext_b).load.unwrap())(
                plugin_b,
                &empty_istream as *const TestClapIStream as *const std::ffi::c_void
            ));

            ((*plugin_a).destroy.unwrap())(plugin_a);
            ((*plugin_b).destroy.unwrap())(plugin_b);
        }
    }

    #[test]
    fn test_vst3_proxy_state_roundtrip_and_host_sync() {
        use nih_plug::prelude::{Params, Vst3Plugin};
        use nih_plug::wrapper::vst3::vst3_sys::base::{
            kResultFalse, kResultOk, IPluginBase, IPluginFactory,
        };
        use nih_plug::wrapper::vst3::vst3_sys::vst::{
            IComponent, IEditController, ParameterInfo, RestartFlags,
        };
        use nih_plug::wrapper::vst3::vst3_sys::{ComInterface, VstPtr, IID};
        use vst3_test_mocks::{
            stream_to_bytes, to_shared_stream, MockComponentHandler, MockVst3Stream,
        };

        let default_params = OmorePunchParams::default();
        let default_map = default_params.param_map();

        unsafe {
            let factory =
                VstPtr::<dyn IPluginFactory>::owned(super::vst3::GetPluginFactory() as *mut *mut _)
                    .unwrap();
            let cid = IID {
                data: OmorePunch::PLATFORM_VST3_CLASS_ID,
            };

            let mut raw_a = std::ptr::null_mut();
            let mut raw_b = std::ptr::null_mut();
            let _ = super::vst3::take_test_vst3_telemetry();
            assert_eq!(
                factory.create_instance(&cid, &<dyn IComponent>::IID, &mut raw_a),
                kResultOk
            );
            let _tel_a = super::vst3::take_test_vst3_telemetry().expect("tel_a missing");
            assert_eq!(
                factory.create_instance(&cid, &<dyn IComponent>::IID, &mut raw_b),
                kResultOk
            );
            let tel_b = super::vst3::take_test_vst3_telemetry().expect("tel_b missing");

            let comp_a = VstPtr::<dyn IComponent>::owned(raw_a as *mut *mut _).unwrap();
            let comp_b = VstPtr::<dyn IComponent>::owned(raw_b as *mut *mut _).unwrap();
            let edit_a = comp_a.cast::<dyn IEditController>().unwrap();
            let edit_b = comp_b.cast::<dyn IEditController>().unwrap();

            assert_eq!(comp_a.initialize(std::ptr::null_mut()), kResultOk);
            assert_eq!(comp_b.initialize(std::ptr::null_mut()), kResultOk);

            let restart_calls = Arc::new(std::sync::atomic::AtomicU32::new(0));
            let last_restart_flags = Arc::new(std::sync::atomic::AtomicI32::new(0));
            let (_handler_keepalive, handler_shared) =
                MockComponentHandler::new_shared(restart_calls.clone(), last_restart_flags.clone());
            assert_eq!(edit_b.set_component_handler(handler_shared), kResultOk);

            // 1. Verify VST3 ParameterInfo default_normalized_value matches OmorePunchParams::default().
            let count = edit_b.get_parameter_count();
            assert_eq!(count as usize, default_map.len());
            let mut param_infos = Vec::with_capacity(count as usize);
            for (idx, (_, ptr, _)) in default_map.iter().enumerate() {
                let mut info: ParameterInfo = std::mem::zeroed();
                assert_eq!(edit_b.get_parameter_info(idx as i32, &mut info), kResultOk);
                let expected_norm = ptr.default_normalized_value() as f64;
                assert!(
                    (info.default_normalized_value - expected_norm).abs() < 1e-6,
                    "VST3 default_normalized_value mismatch at index {}: got {}, expected {}",
                    idx,
                    info.default_normalized_value,
                    expected_norm
                );
                param_infos.push(info);
            }

            // 2. Load Preset A into comp_a and serialize via IComponent::get_state.
            let stream_a_in = MockVst3Stream::from_bytes(PRESET_A_JSON.as_bytes().to_vec());
            assert_eq!(comp_a.set_state(to_shared_stream(&stream_a_in)), kResultOk);

            let stream_a_out = MockVst3Stream::new_empty();
            assert_eq!(comp_a.get_state(to_shared_stream(&stream_a_out)), kResultOk);
            MockVst3Stream::rewind(&stream_a_out);

            // 3. Load Preset B into never-activated comp_b, seed stale latches, then recall A.
            let stream_b_in = MockVst3Stream::from_bytes(PRESET_B_JSON.as_bytes().to_vec());
            assert_eq!(comp_b.set_state(to_shared_stream(&stream_b_in)), kResultOk);

            store_f32_relaxed(&tel_b.current_gr_db, 4.25);
            store_f32_relaxed(&tel_b.max_gr_db, 16.0);
            tel_b.clip_latched.store(true, Ordering::Relaxed);
            store_f32_relaxed(&tel_b.in_peak_l, 0.7);
            store_f32_relaxed(&tel_b.in_peak_r, 0.6);
            store_f32_relaxed(&tel_b.out_peak_l, 0.5);
            store_f32_relaxed(&tel_b.out_peak_r, 0.4);
            store_f32_relaxed(&tel_b.gain_match_db, -2.75);

            // Reusing stream_a_out verifies exact IComponent::get_state -> set_state round-trip.
            let prev_restarts = restart_calls.load(Ordering::SeqCst);
            let saved_bytes = stream_to_bytes(&stream_a_out);
            let stream_recall = MockVst3Stream::from_bytes(saved_bytes);
            assert_eq!(comp_b.set_state(to_shared_stream(&stream_recall)), kResultOk);

            // Verify IComponentHandler::restart_component(kParamValuesChanged) was invoked.
            assert_eq!(restart_calls.load(Ordering::SeqCst), prev_restarts + 1);
            assert_eq!(
                last_restart_flags.load(Ordering::SeqCst),
                RestartFlags::kParamValuesChanged as i32
            );
            assert_eq!(load_f32_relaxed(&tel_b.current_gr_db), 0.0);
            assert_eq!(load_f32_relaxed(&tel_b.max_gr_db), 0.0);
            assert!(!tel_b.clip_latched.load(Ordering::Relaxed));
            // State load also clears live In/Out meters and the Gain Match trim readout
            for v in [
                load_f32_relaxed(&tel_b.in_peak_l),
                load_f32_relaxed(&tel_b.in_peak_r),
                load_f32_relaxed(&tel_b.out_peak_l),
                load_f32_relaxed(&tel_b.out_peak_r),
                load_f32_relaxed(&tel_b.gain_match_db),
            ] {
                assert_eq!(v.to_bits(), 0.0_f32.to_bits());
            }

            for info in &param_infos {
                let norm_a = edit_a.get_param_normalized(info.id);
                let norm_b = edit_b.get_param_normalized(info.id);
                assert!(
                    (norm_a - norm_b).abs() < 1e-6,
                    "VST3 param id {} mismatch after recall: A={} B={}",
                    info.id,
                    norm_a,
                    norm_b
                );
            }

            // 4. Verify Reaper-style reset-to-default via set_param_normalized restores exact defaults.
            for info in &param_infos {
                assert_eq!(
                    edit_b.set_param_normalized(info.id, info.default_normalized_value),
                    kResultOk
                );
                let cur = edit_b.get_param_normalized(info.id);
                assert!(
                    (cur - info.default_normalized_value).abs() < 1e-6,
                    "VST3 reset to default mismatch for param id {}: got {}, expected {}",
                    info.id,
                    cur,
                    info.default_normalized_value
                );
            }

            // 5. Malformed and empty streams must fail gracefully with kResultFalse.
            let bad_stream = MockVst3Stream::from_bytes(b"{corrupt-preset".to_vec());
            assert_eq!(comp_b.set_state(to_shared_stream(&bad_stream)), kResultFalse);
            let empty_stream = MockVst3Stream::new_empty();
            assert_eq!(comp_b.set_state(to_shared_stream(&empty_stream)), kResultFalse);

            // Verify handler flag constants match VST3 RestartFlags::kParamValuesChanged (1 << 2).
            assert_eq!(RestartFlags::kParamValuesChanged as i32, 1 << 2);

            assert_eq!(comp_a.terminate(), kResultOk);
            assert_eq!(comp_b.terminate(), kResultOk);
        }
    }

    #[test]
    fn test_live_preset_switching_stability() {
        use nih_plug::prelude::Vst3Plugin;
        use nih_plug::wrapper::vst3::vst3_sys::base::{kResultOk, IPluginBase, IPluginFactory};
        use nih_plug::wrapper::vst3::vst3_sys::vst::{
            BusDirections, IAudioProcessor, IComponent, IEditController, MediaTypes, ProcessModes,
            ProcessSetup, SymbolicSampleSizes,
        };
        use nih_plug::wrapper::vst3::vst3_sys::{ComInterface, VstPtr, IID};
        use vst3_test_mocks::{to_shared_stream, MockVst3Stream};

        let frames = 256_usize;
        let drum_like_l: Vec<f32> = (0..frames)
            .map(|i| {
                let t = i as f32 / 48000.0;
                1.4 * (2.0 * std::f32::consts::PI * 95.0 * t).sin() * (-18.0 * t).exp()
                    + 0.4 * (2.0 * std::f32::consts::PI * 1800.0 * t).sin()
            })
            .collect();
        let drum_like_r: Vec<f32> = drum_like_l.iter().map(|x| x * 0.95).collect();

        let default_json = concat!(
            r#"{"version":"0.3.1-dev","params":{"#,
            r#""attack_ms":{"f32":3.0},"auto_makeup":{"bool":true},"bypass":{"bool":false},"#,
            r#""ceiling_db":{"f32":0.0},"clipper_mode":{"string":"soft_clip"},"#,
            r#""eq_high_shelf_db":{"f32":0.0},"eq_low_cut_hz":{"f32":20.0},"#,
            r#""eq_mid_cut_db":{"f32":0.0},"gain_match":{"bool":false},"#,
            r#""input_db":{"f32":0.0},"makeup_db":{"f32":0.0},"#,
            r#""mix_pct":{"f32":100.0},"ratio":{"f32":4.0},"#,
            r#""release_mode":{"string":"manual"},"release_ms":{"f32":80.0},"#,
            r#""sc_hpf_hz":{"f32":20.0},"threshold_db":{"f32":0.0}"#,
            r#"},"fields":{}}"#
        );

        unsafe {
            let factory =
                VstPtr::<dyn IPluginFactory>::owned(super::vst3::GetPluginFactory() as *mut *mut _)
                    .unwrap();
            let cid = IID {
                data: OmorePunch::PLATFORM_VST3_CLASS_ID,
            };
            let mut raw = std::ptr::null_mut();
            let _ = super::vst3::take_test_vst3_telemetry();
            assert_eq!(
                factory.create_instance(&cid, &<dyn IComponent>::IID, &mut raw),
                kResultOk
            );
            let tel = super::vst3::take_test_vst3_telemetry().expect("telemetry missing");
            let comp = VstPtr::<dyn IComponent>::owned(raw as *mut *mut _).unwrap();
            let edit = comp.cast::<dyn IEditController>().unwrap();
            let proc_if = comp.cast::<dyn IAudioProcessor>().unwrap();

            assert_eq!(comp.initialize(std::ptr::null_mut()), kResultOk);
            assert_eq!(
                comp.activate_bus(MediaTypes::kAudio as i32, BusDirections::kInput as i32, 0, 1),
                kResultOk
            );
            assert_eq!(
                comp.activate_bus(MediaTypes::kAudio as i32, BusDirections::kOutput as i32, 0, 1),
                kResultOk
            );
            let mut arr_in: u64 = 3;
            let mut arr_out: u64 = 3;
            assert_eq!(
                proc_if.set_bus_arrangements(&mut arr_in, 1, &mut arr_out, 1),
                kResultOk
            );
            let setup = ProcessSetup {
                process_mode: ProcessModes::kRealtime as i32,
                symbolic_sample_size: SymbolicSampleSizes::kSample32 as i32,
                max_samples_per_block: frames as i32,
                sample_rate: 48000.0,
            };
            assert_eq!(proc_if.setup_processing(&setup), kResultOk);
            assert_eq!(comp.set_active(1), kResultOk);
            assert_eq!(proc_if.set_processing(1), kResultOk);

            let presets = [PRESET_A_JSON, PRESET_B_JSON, default_json];
            for step in 0..10 {
                let json = presets[step % presets.len()];
                let stream = MockVst3Stream::from_bytes(json.as_bytes().to_vec());
                assert_eq!(comp.set_state(to_shared_stream(&stream)), kResultOk);
                assert_eq!(load_f32_relaxed(&tel.max_gr_db), 0.0);
                assert!(!tel.clip_latched.load(Ordering::Relaxed));

                process_vst3_stereo_block(&proc_if, &drum_like_l, &drum_like_r);
            }

            // Finish on default preset and verify all parameters match documented defaults.
            let stream_def = MockVst3Stream::from_bytes(default_json.as_bytes().to_vec());
            assert_eq!(comp.set_state(to_shared_stream(&stream_def)), kResultOk);
            for idx in 0..edit.get_parameter_count() {
                let mut info = std::mem::zeroed();
                assert_eq!(edit.get_parameter_info(idx, &mut info), kResultOk);
                let val = edit.get_param_normalized(info.id);
                assert!(
                    (val - info.default_normalized_value).abs() < 1e-6,
                    "Default preset param {} drifted: {} != {}",
                    idx,
                    val,
                    info.default_normalized_value
                );
            }

            assert_eq!(proc_if.set_processing(0), kResultOk);
            assert_eq!(comp.set_active(0), kResultOk);
            assert_eq!(comp.terminate(), kResultOk);
        }

        // Also verify direct DSP switching across 10 cycles stays finite and within safety bounds.
        let mut dsp = StereoPunchDsp::new(48000.0);
        let cfg_a = DspConfig {
            input_db: 3.25,
            threshold_db: -18.5,
            ratio: 8.0,
            attack_ms: 12.5,
            release_ms: 145.0,
            release_mode: ReleaseMode::AutoPunch,
            sc_hpf_hz: 200.0,
            auto_makeup: false,
            makeup_db: 6.0,
            eq_low_cut_hz: 75.0,
            eq_mid_cut_db: -3.5,
            eq_high_shelf_db: 4.5,
            clipper_mode: ClipperMode::HardClip,
            oversampling: Oversampling::Off,
            ceiling_db: -1.5,
            mix_pct: 65.0,
            gain_match: true,
            bypass: false,
        };
        let cfg_b = DspConfig {
            threshold_db: -8.0,
            ratio: 2.5,
            release_mode: ReleaseMode::AutoGlue,
            clipper_mode: ClipperMode::Bypass,
            ..DspConfig::default()
        };
        let cfg_default = DspConfig::default();
        let cfgs = [cfg_a, cfg_b, cfg_default];
        for step in 0..10 {
            dsp.reset();
            let cfg = &cfgs[step % cfgs.len()];
            for i in 0..frames {
                let out = dsp.process_sample(drum_like_l[i], drum_like_r[i], cfg);
                assert!(out.out_l.is_finite() && out.out_r.is_finite());
                assert!(out.out_l.abs() <= SAFETY_CLAMP_LIMIT);
                assert!(out.out_r.abs() <= SAFETY_CLAMP_LIMIT);
            }
        }
    }

    #[test]
    fn test_preset_json_portability_and_backward_compat() {
        use nih_plug::prelude::Vst3Plugin;
        use nih_plug::wrapper::vst3::vst3_sys::base::{kResultOk, IPluginBase, IPluginFactory};
        use nih_plug::wrapper::vst3::vst3_sys::vst::{IComponent, IEditController};
        use nih_plug::wrapper::vst3::vst3_sys::{ComInterface, VstPtr, IID};
        use vst3_test_mocks::{stream_to_bytes, to_shared_stream, MockVst3Stream};

        unsafe {
            let factory =
                VstPtr::<dyn IPluginFactory>::owned(super::vst3::GetPluginFactory() as *mut *mut _)
                    .unwrap();
            let cid = IID {
                data: OmorePunch::PLATFORM_VST3_CLASS_ID,
            };
            let mut raw = std::ptr::null_mut();
            assert_eq!(
                factory.create_instance(&cid, &<dyn IComponent>::IID, &mut raw),
                kResultOk
            );
            let comp = VstPtr::<dyn IComponent>::owned(raw as *mut *mut _).unwrap();
            let edit = comp.cast::<dyn IEditController>().unwrap();
            assert_eq!(comp.initialize(std::ptr::null_mut()), kResultOk);

            // First load Preset A (non-default EQ/AutoRelease/GainMatch), then load legacy v0.2.0
            // state missing those fields + containing legacy editor-state.
            let stream_a = MockVst3Stream::from_bytes(PRESET_A_JSON.as_bytes().to_vec());
            assert_eq!(comp.set_state(to_shared_stream(&stream_a)), kResultOk);

            let stream_legacy =
                MockVst3Stream::from_bytes(LEGACY_V02_PRESET_JSON.as_bytes().to_vec());
            assert_eq!(comp.set_state(to_shared_stream(&stream_legacy)), kResultOk);

            let out_stream = MockVst3Stream::new_empty();
            assert_eq!(comp.get_state(to_shared_stream(&out_stream)), kResultOk);
            let json_bytes = stream_to_bytes(&out_stream);
            let json_str = std::str::from_utf8(&json_bytes).expect("State must be UTF-8 JSON");

            // Must not persist OS/editor window state and must contain sanitized defaults for new params.
            assert!(!json_str.contains("editor-state"));
            assert!(json_str.contains("\"eq_low_cut_hz\":{\"f32\":20.0}"));
            assert!(json_str.contains("\"eq_mid_cut_db\":{\"f32\":0.0}"));
            assert!(json_str.contains("\"eq_high_shelf_db\":{\"f32\":0.0}"));
            assert!(json_str.contains("\"release_mode\":{\"string\":\"manual\"}"));
            assert!(json_str.contains("\"oversampling\":{\"string\":\"1x\"}"));
            assert!(json_str.contains("\"gain_match\":{\"bool\":false}"));
            assert!(json_str.contains("\"bypass\":{\"bool\":false}"));
            // Preserved legacy threshold (-16 dB) and ratio (6.0).
            assert!(json_str.contains("\"threshold_db\":{\"f32\":-16.0}"));
            assert!(json_str.contains("\"ratio\":{\"f32\":6.0}"));

            // Exporting and importing into a second fresh instance produces identical JSON.
            let mut raw_b = std::ptr::null_mut();
            assert_eq!(
                factory.create_instance(&cid, &<dyn IComponent>::IID, &mut raw_b),
                kResultOk
            );
            let comp_b = VstPtr::<dyn IComponent>::owned(raw_b as *mut *mut _).unwrap();
            let edit_b = comp_b.cast::<dyn IEditController>().unwrap();
            assert_eq!(comp_b.initialize(std::ptr::null_mut()), kResultOk);

            let import_stream = MockVst3Stream::from_bytes(json_bytes.clone());
            assert_eq!(
                comp_b.set_state(to_shared_stream(&import_stream)),
                kResultOk
            );
            let out_stream_b = MockVst3Stream::new_empty();
            assert_eq!(comp_b.get_state(to_shared_stream(&out_stream_b)), kResultOk);
            assert_eq!(stream_to_bytes(&out_stream_b), json_bytes);

            for idx in 0..edit.get_parameter_count() {
                let mut info = std::mem::zeroed();
                assert_eq!(edit.get_parameter_info(idx, &mut info), kResultOk);
                assert!(
                    (edit.get_param_normalized(info.id) - edit_b.get_param_normalized(info.id))
                        .abs()
                        < 1e-6
                );
            }

            assert_eq!(comp.terminate(), kResultOk);
            assert_eq!(comp_b.terminate(), kResultOk);
        }
    }

    #[test]
    fn test_sample_rate_change_updates_all_coeffs_and_guards_non_finite() {
        let cfg = DspConfig {
            threshold_db: -24.0,
            ratio: 8.0,
            attack_ms: 4.5,
            release_ms: 120.0,
            release_mode: ReleaseMode::AutoPunch,
            sc_hpf_hz: 90.0,
            eq_low_cut_hz: 80.0,
            eq_mid_cut_db: -3.5,
            eq_high_shelf_db: 2.5,
            gain_match: true,
            ..DspConfig::default()
        };

        let mut reference = StereoPunchDsp::new(96000.0);
        reference.process_sample(0.5, -0.5, &cfg);

        // 1. Sample rate change triggered through every public entry point must match fresh 96 kHz
        for entry in ["set_sample_rate", "update_ballistics", "update_sidechain_hpf", "update_eq"] {
            let mut dsp = StereoPunchDsp::default();
            // Warm up auto_slow_gr_db at 48 kHz first to verify reset on sample-rate change
            for _ in 0..256 {
                dsp.process_sample(0.8, 0.8, &cfg);
            }
            assert!(
                dsp.auto_slow_gr_db > 0.1,
                "[{entry}] expected non-zero auto_slow_gr_db before SR change"
            );

            match entry {
                "set_sample_rate" => dsp.set_sample_rate(96000.0),
                "update_ballistics" => {
                    dsp.update_ballistics(96000.0, cfg.attack_ms, cfg.release_ms, cfg.release_mode);
                }
                "update_sidechain_hpf" => {
                    dsp.update_sidechain_hpf(96000.0, cfg.sc_hpf_hz);
                }
                "update_eq" => {
                    dsp.update_eq(
                        96000.0,
                        cfg.eq_low_cut_hz,
                        cfg.eq_mid_cut_db,
                        cfg.eq_high_shelf_db,
                    );
                }
                _ => unreachable!(),
            }

            assert_eq!(
                dsp.auto_slow_gr_db.to_bits(),
                0.0_f32.to_bits(),
                "[{entry}] auto_slow_gr_db must reset to 0.0 on sample rate change"
            );
            assert_eq!(
                dsp.gm_rms_coeff.to_bits(),
                reference.gm_rms_coeff.to_bits(),
                "[{entry}] gm_rms_coeff stale after SR change"
            );
            assert_eq!(
                dsp.gm_presence_coeff.to_bits(),
                reference.gm_presence_coeff.to_bits(),
                "[{entry}] gm_presence_coeff stale after SR change"
            );
            assert_eq!(
                dsp.gm_slew_coeff.to_bits(),
                reference.gm_slew_coeff.to_bits(),
                "[{entry}] gm_slew_coeff stale after SR change"
            );
            assert_eq!(
                dsp.gm_off_slew_coeff.to_bits(),
                reference.gm_off_slew_coeff.to_bits(),
                "[{entry}] gm_off_slew_coeff stale after SR change"
            );
            assert_eq!(
                dsp.bypass_step.to_bits(),
                reference.bypass_step.to_bits(),
                "[{entry}] bypass_step stale after SR change"
            );
            assert_eq!(
                dsp.eq_low_cut_ramp_step.to_bits(),
                reference.eq_low_cut_ramp_step.to_bits(),
                "[{entry}] eq_low_cut_ramp_step stale after SR change"
            );
            assert_eq!(
                dsp.auto_makeup_ramp_step.to_bits(),
                reference.auto_makeup_ramp_step.to_bits(),
                "[{entry}] auto_makeup_ramp_step stale after SR change"
            );
            assert_eq!(
                dsp.clipper_xfade_step.to_bits(),
                reference.clipper_xfade_step.to_bits(),
                "[{entry}] clipper_xfade_step stale after SR change"
            );

            // Subsequent set_sample_rate(96000.0) + process_sample must produce identical coefficients
            dsp.set_sample_rate(96000.0);
            dsp.process_sample(0.5, -0.5, &cfg);
            assert_eq!(dsp.attack_coeff.to_bits(), reference.attack_coeff.to_bits());
            assert_eq!(dsp.release_coeff.to_bits(), reference.release_coeff.to_bits());
            assert_eq!(
                dsp.auto_fast_release_coeff.to_bits(),
                reference.auto_fast_release_coeff.to_bits()
            );
            assert_eq!(
                dsp.auto_slow_release_coeff.to_bits(),
                reference.auto_slow_release_coeff.to_bits()
            );
            assert_eq!(
                dsp.auto_slow_charge_coeff.to_bits(),
                reference.auto_slow_charge_coeff.to_bits()
            );
            assert_eq!(dsp.sc_hpf_coeff.to_bits(), reference.sc_hpf_coeff.to_bits());
            assert_eq!(
                dsp.eq_low_cut.coeffs.b0.to_bits(),
                reference.eq_low_cut.coeffs.b0.to_bits()
            );
            assert_eq!(
                dsp.eq_mid_cut.coeffs.b0.to_bits(),
                reference.eq_mid_cut.coeffs.b0.to_bits()
            );
            assert_eq!(
                dsp.eq_high_shelf.coeffs.b0.to_bits(),
                reference.eq_high_shelf.coeffs.b0.to_bits()
            );
        }

        // 2. Non-finite sample_rate / sc_hpf_hz / attack_ms / release_ms must never corrupt state
        let mut guard_dsp = StereoPunchDsp::new(96000.0);
        for bad_sr in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            guard_dsp.set_sample_rate(bad_sr);
            guard_dsp.update_ballistics(bad_sr, f32::NAN, f32::INFINITY, ReleaseMode::AutoTight);
            guard_dsp.update_sidechain_hpf(bad_sr, f32::NAN);
            guard_dsp.update_eq(bad_sr, f32::NAN, f32::INFINITY, f32::NEG_INFINITY);
        }
        guard_dsp.update_sidechain_hpf(44100.0, f32::NAN);
        guard_dsp.update_ballistics(44100.0, f32::NAN, f32::NEG_INFINITY, ReleaseMode::AutoGlue);

        for (name, val) in [
            ("sample_rate", guard_dsp.sample_rate),
            ("attack_coeff", guard_dsp.attack_coeff),
            ("release_coeff", guard_dsp.release_coeff),
            ("auto_fast_release_coeff", guard_dsp.auto_fast_release_coeff),
            ("auto_slow_release_coeff", guard_dsp.auto_slow_release_coeff),
            ("auto_slow_charge_coeff", guard_dsp.auto_slow_charge_coeff),
            ("sc_hpf_coeff", guard_dsp.sc_hpf_coeff),
            ("gm_rms_coeff", guard_dsp.gm_rms_coeff),
            ("gm_presence_coeff", guard_dsp.gm_presence_coeff),
            ("gm_slew_coeff", guard_dsp.gm_slew_coeff),
            ("gm_off_slew_coeff", guard_dsp.gm_off_slew_coeff),
            ("bypass_step", guard_dsp.bypass_step),
            ("eq_low_cut_ramp_step", guard_dsp.eq_low_cut_ramp_step),
            ("auto_makeup_ramp_step", guard_dsp.auto_makeup_ramp_step),
            ("clipper_xfade_step", guard_dsp.clipper_xfade_step),
        ] {
            assert!(val.is_finite(), "Non-finite coefficient {name}: {val}");
        }
        for (band, coeffs) in [
            ("eq_low_cut", &guard_dsp.eq_low_cut.coeffs),
            ("eq_mid_cut", &guard_dsp.eq_mid_cut.coeffs),
            ("eq_high_shelf", &guard_dsp.eq_high_shelf.coeffs),
        ] {
            for (field, val) in [
                ("b0", coeffs.b0),
                ("b1", coeffs.b1),
                ("b2", coeffs.b2),
                ("a1", coeffs.a1),
                ("a2", coeffs.a2),
            ] {
                assert!(
                    val.is_finite(),
                    "Non-finite f64 biquad coefficient {band}.{field}: {val}"
                );
            }
        }
        let out = guard_dsp.process_sample(0.4, -0.4, &cfg);
        assert!(out.out_l.is_finite() && out.out_r.is_finite());
    }

    #[test]
    fn test_peak_meter_ballistics_block_peak_and_segmentation_invariance() {
        for &sr in &[44100.0_f32, 48000.0, 96000.0, 192000.0] {
            let tau_samples = METER_PEAK_RELEASE_MS * 0.001 * sr;

            // Test signal: transients at varied positions (block starts, middles, ends)
            let total = (0.25 * sr) as usize;
            let mut sig = vec![0.0_f32; total];
            for (k, pos) in [0_usize, 511, 1000, 2047, 3001, 7777, 9000].iter().enumerate() {
                if *pos < total {
                    sig[*pos] = if k % 2 == 0 { 0.9 } else { -0.55 };
                }
            }

            // Single-sample reference envelope
            let mut reference = PeakMeterBallistics::new(sr);
            let mut ref_env = Vec::with_capacity(total);
            let mut scratch = [0.0_f32; 4];
            for &s in &sig {
                reference.tick([s, s, s, s], &mut scratch);
                ref_env.push(reference.env[0]);
            }

            let schedules: &[&[usize]] =
                &[&[1], &[32], &[64], &[512], &[2048], &[17, 113, 3, 512, 29, 256, 61]];
            for &pattern in schedules {
                let mut meters = PeakMeterBallistics::new(sr);
                let mut offset = 0_usize;
                let mut step = 0_usize;
                while offset < total {
                    let len = pattern[step % pattern.len()].min(total - offset);
                    let mut block_max = [0.0_f32; 4];
                    for n in offset..offset + len {
                        let s = sig[n];
                        meters.tick([s, s, s, s], &mut block_max);
                    }
                    // Published value is the true block peak of the envelope ...
                    let expected = ref_env[offset..offset + len]
                        .iter()
                        .fold(0.0_f32, |acc, v| acc.max(*v));
                    assert_eq!(block_max[0].to_bits(), expected.to_bits(), "sr={sr} {pattern:?}");
                    // ... and never under-reports any input sample of the block.
                    let raw_peak = sig[offset..offset + len]
                        .iter()
                        .fold(0.0_f32, |acc, v| acc.max(v.abs()));
                    assert!(block_max[0] >= raw_peak, "sr={sr} {pattern:?}");
                    offset += len;
                    step += 1;
                }
                // Internal envelope is bit-identical whatever the segmentation
                assert_eq!(meters.env[0].to_bits(), ref_env[total - 1].to_bits());
            }

            // Release calibrated in physical time: amp / e after one time constant
            let mut decay = PeakMeterBallistics::new(sr);
            let mut scratch = [0.0_f32; 4];
            decay.tick([0.8; 4], &mut scratch);
            for _ in 0..tau_samples.round() as usize {
                decay.tick([0.0; 4], &mut scratch);
            }
            let expected = 0.8 * (-(tau_samples.round() / tau_samples)).exp();
            assert!((decay.env[0] - expected).abs() < 1.0e-3, "sr={sr}: {}", decay.env[0]);

            // Flush from the safety clamp ceiling to exact +0.0 within a bound derived
            // from the constants, never passing through a subnormal value.
            let mut flush = PeakMeterBallistics::new(sr);
            flush.tick([SAFETY_CLAMP_LIMIT; 4], &mut scratch);
            let bound = (tau_samples * (SAFETY_CLAMP_LIMIT / DENORMAL_FLUSH_THRESHOLD).ln() * 1.01)
                .ceil() as usize
                + 1;
            let mut steps = 0_usize;
            while flush.env[0] != 0.0 {
                flush.tick([0.0; 4], &mut scratch);
                assert!(flush.env[0] == 0.0 || flush.env[0].is_normal());
                steps += 1;
                assert!(steps <= bound, "sr={sr}: flush exceeded {bound} samples");
            }
            assert_eq!(flush.env, [0.0; 4]);
        }
    }

    #[test]
    fn test_meter_decay_buffer_size_invariance_and_lifecycle_reset() {
        use nih_plug::wrapper::clap::{
            clap_host, clap_plugin_factory, CLAP_PLUGIN_FACTORY_ID, CLAP_VERSION,
        };
        use nih_plug::wrapper::vst3::vst3_sys::base::{kResultOk, IPluginBase, IPluginFactory};
        use nih_plug::wrapper::vst3::vst3_sys::vst::{IAudioProcessor, IComponent};
        use nih_plug::wrapper::vst3::vst3_sys::{ComInterface, VstPtr, IID};

        // 1. Direct MeterTelemetry semantics: reset_peaks vs clear_live_meters vs clear_lifecycle_telemetry
        let tel = MeterTelemetry::default();
        let seed_telemetry = |t: &MeterTelemetry| {
            store_f32_relaxed(&t.in_peak_l, 0.8);
            store_f32_relaxed(&t.in_peak_r, 0.7);
            store_f32_relaxed(&t.out_peak_l, 0.6);
            store_f32_relaxed(&t.out_peak_r, 0.5);
            store_f32_relaxed(&t.current_gr_db, 4.5);
            store_f32_relaxed(&t.max_gr_db, 9.2);
            store_f32_relaxed(&t.gain_match_db, 3.25);
            t.clip_latched.store(true, Ordering::Relaxed);
        };

        seed_telemetry(&tel);
        tel.reset_peaks();
        assert_eq!(load_f32_relaxed(&tel.max_gr_db).to_bits(), 0.0_f32.to_bits());
        assert!(!tel.clip_latched.load(Ordering::Relaxed));
        assert_eq!(load_f32_relaxed(&tel.current_gr_db), 4.5);
        assert_eq!(load_f32_relaxed(&tel.in_peak_l), 0.8);
        assert_eq!(load_f32_relaxed(&tel.out_peak_r), 0.5);
        assert_eq!(load_f32_relaxed(&tel.gain_match_db), 3.25);

        seed_telemetry(&tel);
        tel.clear_live_meters();
        for v in [
            load_f32_relaxed(&tel.current_gr_db),
            load_f32_relaxed(&tel.in_peak_l),
            load_f32_relaxed(&tel.in_peak_r),
            load_f32_relaxed(&tel.out_peak_l),
            load_f32_relaxed(&tel.out_peak_r),
        ] {
            assert_eq!(v.to_bits(), 0.0_f32.to_bits());
        }
        assert_eq!(load_f32_relaxed(&tel.gain_match_db), 3.25);

        seed_telemetry(&tel);
        tel.clear_lifecycle_telemetry();
        for v in [
            load_f32_relaxed(&tel.current_gr_db),
            load_f32_relaxed(&tel.in_peak_l),
            load_f32_relaxed(&tel.in_peak_r),
            load_f32_relaxed(&tel.out_peak_l),
            load_f32_relaxed(&tel.out_peak_r),
            load_f32_relaxed(&tel.gain_match_db),
        ] {
            assert_eq!(v.to_bits(), 0.0_f32.to_bits());
        }

        // OmorePunch::reset() and initialize() must clear live meters and gain_match_db
        let mut plugin = OmorePunch::default();
        let layout = AudioIOLayout::default();
        let mut ctx = NoopInitContext;
        let buf_cfg = BufferConfig {
            sample_rate: 48000.0,
            min_buffer_size: Some(32),
            max_buffer_size: 2048,
            process_mode: ProcessMode::Realtime,
        };
        assert!(plugin.initialize(&layout, &buf_cfg, &mut ctx));
        seed_telemetry(&plugin.telemetry);
        plugin.meters.env = [0.9; 4];
        plugin.reset();
        assert_eq!(plugin.meters.env, [0.0; 4]);
        for v in [
            load_f32_relaxed(&plugin.telemetry.current_gr_db),
            load_f32_relaxed(&plugin.telemetry.in_peak_l),
            load_f32_relaxed(&plugin.telemetry.in_peak_r),
            load_f32_relaxed(&plugin.telemetry.out_peak_l),
            load_f32_relaxed(&plugin.telemetry.out_peak_r),
            load_f32_relaxed(&plugin.telemetry.gain_match_db),
        ] {
            assert_eq!(v.to_bits(), 0.0_f32.to_bits());
        }
        // Simple reset keeps max_gr_db/clip_latched intact; initialize clears them too.
        assert_eq!(load_f32_relaxed(&plugin.telemetry.max_gr_db), 9.2);
        assert!(plugin.telemetry.clip_latched.load(Ordering::Relaxed));
        seed_telemetry(&plugin.telemetry);
        assert!(plugin.initialize(&layout, &buf_cfg, &mut ctx));
        for v in [
            load_f32_relaxed(&plugin.telemetry.current_gr_db),
            load_f32_relaxed(&plugin.telemetry.in_peak_l),
            load_f32_relaxed(&plugin.telemetry.in_peak_r),
            load_f32_relaxed(&plugin.telemetry.out_peak_l),
            load_f32_relaxed(&plugin.telemetry.out_peak_r),
            load_f32_relaxed(&plugin.telemetry.gain_match_db),
            load_f32_relaxed(&plugin.telemetry.max_gr_db),
        ] {
            assert_eq!(v.to_bits(), 0.0_f32.to_bits());
        }
        assert!(!plugin.telemetry.clip_latched.load(Ordering::Relaxed));

        // 2. Buffer-size and sample-rate invariance of meter decay via CLAP process + lifecycle checks
        let host_name = b"MeterTestHost\0";
        let host_vendor = b"OmoreTest\0";
        let host_url = b"https://example.invalid\0";
        let host_ver = b"1.0\0";
        let host = clap_host {
            clap_version: CLAP_VERSION,
            host_data: std::ptr::null_mut(),
            name: host_name.as_ptr() as *const std::ffi::c_char,
            vendor: host_vendor.as_ptr() as *const std::ffi::c_char,
            url: host_url.as_ptr() as *const std::ffi::c_char,
            version: host_ver.as_ptr() as *const std::ffi::c_char,
            get_extension: Some(test_clap_host_get_extension),
            request_restart: Some(test_clap_host_noop),
            request_process: Some(test_clap_host_noop),
            request_callback: Some(test_clap_host_noop),
        };

        unsafe {
            assert!((super::clap::clap_entry.init.unwrap())(std::ptr::null()));
            let factory = (super::clap::clap_entry.get_factory.unwrap())(
                CLAP_PLUGIN_FACTORY_ID.as_ptr(),
            ) as *const clap_plugin_factory;
            assert!(!factory.is_null());
            let desc = ((*factory).get_plugin_descriptor.unwrap())(factory, 0);
            assert!(!desc.is_null());

            let amp_l = 0.45_f32;
            let amp_r = 0.35_f32;

            let schedules: &[(&str, &[usize])] = &[
                ("fixed_64", &[64]),
                ("fixed_512", &[512]),
                ("fixed_2048", &[2048]),
                ("mixed", &[17, 113, 3, 512, 29, 256, 61]),
            ];

            for &sr in &[48000.0_f64, 96000.0_f64] {
                let total_samples = (0.1 * sr) as usize;
                let mut sig_l = vec![0.0_f32; total_samples];
                let mut sig_r = vec![0.0_f32; total_samples];
                sig_l[0] = amp_l;
                sig_r[0] = -amp_r;

                // Reference envelope after the last sample, computed sample by sample
                let mut reference = PeakMeterBallistics::new(sr as f32);
                let mut scratch = [0.0_f32; 4];
                for n in 0..total_samples {
                    reference.tick([sig_l[n], sig_r[n], sig_l[n], sig_r[n]], &mut scratch);
                }
                let expected_end_l = reference.env[0];
                let expected_end_r = reference.env[1];
                // Calibrated in physical time: amp * exp(-elapsed / tau)
                let tau_samples = (METER_PEAK_RELEASE_MS as f64) * 0.001 * sr;
                let elapsed = (total_samples - 1) as f64;
                let physical_l = (amp_l as f64) * (-elapsed / tau_samples).exp();
                assert!(
                    ((expected_end_l as f64) - physical_l).abs() < 1.0e-4,
                    "sr={sr}: reference envelope {expected_end_l} != physical {physical_l}"
                );

                let mut baseline: Option<[f32; 4]> = None;

                for &(label, pattern) in schedules {
                    let clap_plug = ((*factory).create_plugin.unwrap())(factory, &host, (*desc).id);
                    assert!(!clap_plug.is_null());
                    assert!(((*clap_plug).init.unwrap())(clap_plug));
                    assert!(((*clap_plug).activate.unwrap())(clap_plug, sr, 1, 2048));
                    assert!(((*clap_plug).start_processing.unwrap())(clap_plug));
                    let t = super::clap::test_telemetry(clap_plug);

                    // All samples but the last follow the schedule; a final 1-frame block then
                    // publishes exactly the envelope value at the last sample.
                    let mut offset = 0_usize;
                    let mut step_idx = 0_usize;
                    while offset < total_samples - 1 {
                        let block_len =
                            pattern[step_idx % pattern.len()].min(total_samples - 1 - offset);
                        process_clap_stereo_block(
                            clap_plug,
                            sr,
                            offset as i64,
                            &sig_l[offset..offset + block_len],
                            &sig_r[offset..offset + block_len],
                        );
                        if offset == 0 {
                            // Transient at the very start of a block must be shown at full level
                            // (regression: end-of-block publication lost -4.4 dB at 2048 frames).
                            let first = [
                                load_f32_relaxed(&t.in_peak_l),
                                load_f32_relaxed(&t.in_peak_r),
                                load_f32_relaxed(&t.out_peak_l),
                                load_f32_relaxed(&t.out_peak_r),
                            ];
                            assert_eq!(first[0].to_bits(), amp_l.to_bits(), "sr={sr} [{label}]");
                            assert_eq!(first[1].to_bits(), amp_r.to_bits(), "sr={sr} [{label}]");
                            assert!(
                                (first[2] - amp_l).abs() < 1.0e-6 && (first[3] - amp_r).abs() < 1.0e-6,
                                "sr={sr} [{label}]: first-block out peaks {first:?}"
                            );
                        }
                        offset += block_len;
                        step_idx += 1;
                    }
                    let last = total_samples - 1;
                    process_clap_stereo_block(
                        clap_plug,
                        sr,
                        last as i64,
                        &sig_l[last..],
                        &sig_r[last..],
                    );

                    let published = [
                        load_f32_relaxed(&t.in_peak_l),
                        load_f32_relaxed(&t.in_peak_r),
                        load_f32_relaxed(&t.out_peak_l),
                        load_f32_relaxed(&t.out_peak_r),
                    ];
                    assert_eq!(
                        published[0].to_bits(),
                        expected_end_l.to_bits(),
                        "sr={sr} [{label}]: in L decay diverged from reference"
                    );
                    assert_eq!(
                        published[1].to_bits(),
                        expected_end_r.to_bits(),
                        "sr={sr} [{label}]: in R decay diverged from reference"
                    );
                    assert!(
                        (published[2] - expected_end_l).abs() < 1.0e-6
                            && (published[3] - expected_end_r).abs() < 1.0e-6,
                        "sr={sr} [{label}]: out decay diverged: {published:?}"
                    );
                    if let Some(base) = baseline {
                        for idx in 0..4 {
                            assert_eq!(
                                published[idx].to_bits(),
                                base[idx].to_bits(),
                                "sr={sr} [{label}]: meter decay diverged across buffer sizes"
                            );
                        }
                    } else {
                        baseline = Some(published);
                    }

                    // Long silence tail must flush meter peaks to exact +0.0 without subnormals.
                    // The bound is derived from the constants, not hard-coded.
                    if sr == 48000.0 && label == "fixed_512" {
                        let silence = vec![0.0_f32; 512];
                        let flush_bound = (tau_samples
                            * ((SAFETY_CLAMP_LIMIT / DENORMAL_FLUSH_THRESHOLD) as f64).ln()
                            * 1.01)
                            .ceil() as usize
                            + 512;
                        let mut processed = 0_usize;
                        while processed < flush_bound {
                            process_clap_stereo_block(
                                clap_plug,
                                sr,
                                (total_samples + processed) as i64,
                                &silence,
                                &silence,
                            );
                            processed += 512;
                            for v in [
                                load_f32_relaxed(&t.in_peak_l),
                                load_f32_relaxed(&t.in_peak_r),
                                load_f32_relaxed(&t.out_peak_l),
                                load_f32_relaxed(&t.out_peak_r),
                            ] {
                                assert!(v == 0.0 || v.is_normal(), "subnormal meter peak: {v}");
                            }
                        }
                        for (name, val) in [
                            ("in_peak_l", load_f32_relaxed(&t.in_peak_l)),
                            ("in_peak_r", load_f32_relaxed(&t.in_peak_r)),
                            ("out_peak_l", load_f32_relaxed(&t.out_peak_l)),
                            ("out_peak_r", load_f32_relaxed(&t.out_peak_r)),
                        ] {
                            assert_eq!(
                                val.to_bits(),
                                0.0_f32.to_bits(),
                                "{name} failed to flush to +0.0 after silence: {val}"
                            );
                        }

                        // Transient in the middle of a large block is reported at full level
                        let mut mid = vec![0.0_f32; 2048];
                        mid[700] = 0.6;
                        process_clap_stereo_block(clap_plug, sr, 0, &mid, &mid);
                        assert_eq!(load_f32_relaxed(&t.in_peak_l).to_bits(), 0.6_f32.to_bits());
                        assert_eq!(load_f32_relaxed(&t.in_peak_r).to_bits(), 0.6_f32.to_bits());

                        // Verify CLAP stop_processing vs reset/deactivate telemetry clearing
                        seed_telemetry(&t);
                        ((*clap_plug).stop_processing.unwrap())(clap_plug);
                        assert_eq!(load_f32_relaxed(&t.in_peak_l).to_bits(), 0.0_f32.to_bits());
                        assert_eq!(load_f32_relaxed(&t.out_peak_r).to_bits(), 0.0_f32.to_bits());
                        assert_eq!(load_f32_relaxed(&t.gain_match_db), 3.25);

                        // Restarting audio invokes Plugin::reset() via nih-plug, so internal
                        // ballistics restart from silence instead of resurrecting the pre-stop peak.
                        assert!(((*clap_plug).start_processing.unwrap())(clap_plug));
                        let quiet = vec![0.0_f32; 64];
                        process_clap_stereo_block(clap_plug, sr, 0, &quiet, &quiet);
                        assert_eq!(load_f32_relaxed(&t.in_peak_l).to_bits(), 0.0_f32.to_bits());
                        assert_eq!(load_f32_relaxed(&t.out_peak_l).to_bits(), 0.0_f32.to_bits());

                        seed_telemetry(&t);
                        ((*clap_plug).reset.unwrap())(clap_plug);
                        assert_eq!(load_f32_relaxed(&t.in_peak_l).to_bits(), 0.0_f32.to_bits());
                        assert_eq!(load_f32_relaxed(&t.gain_match_db).to_bits(), 0.0_f32.to_bits());

                        seed_telemetry(&t);
                        ((*clap_plug).deactivate.unwrap())(clap_plug);
                        assert_eq!(load_f32_relaxed(&t.out_peak_l).to_bits(), 0.0_f32.to_bits());
                        assert_eq!(load_f32_relaxed(&t.gain_match_db).to_bits(), 0.0_f32.to_bits());
                    } else {
                        ((*clap_plug).stop_processing.unwrap())(clap_plug);
                        ((*clap_plug).deactivate.unwrap())(clap_plug);
                    }
                    ((*clap_plug).destroy.unwrap())(clap_plug);
                }
            }

            // 3. Verify VST3 set_processing(0) vs set_active(0) / terminate telemetry clearing
            let raw_factory = super::vst3::GetPluginFactory();
            let vst_factory =
                VstPtr::<dyn IPluginFactory>::owned(raw_factory as *mut *mut _).unwrap();
            let cid = IID {
                data: OmorePunch::PLATFORM_VST3_CLASS_ID,
            };
            let mut raw_comp: *mut std::ffi::c_void = std::ptr::null_mut();
            assert_eq!(
                vst_factory.create_instance(&cid, &<dyn IComponent>::IID, &mut raw_comp),
                kResultOk
            );
            let comp = VstPtr::<dyn IComponent>::owned(raw_comp as *mut *mut _).unwrap();
            let proc_if = comp.cast::<dyn IAudioProcessor>().unwrap();
            let vst_tel = super::vst3::take_test_vst3_telemetry().expect("VST3 telemetry missing");
            assert_eq!(comp.initialize(std::ptr::null_mut()), kResultOk);

            seed_telemetry(&vst_tel);
            assert_eq!(proc_if.set_processing(0), kResultOk);
            assert_eq!(load_f32_relaxed(&vst_tel.in_peak_l).to_bits(), 0.0_f32.to_bits());
            assert_eq!(load_f32_relaxed(&vst_tel.out_peak_r).to_bits(), 0.0_f32.to_bits());
            assert_eq!(load_f32_relaxed(&vst_tel.gain_match_db), 3.25);

            seed_telemetry(&vst_tel);
            assert_eq!(comp.set_active(0), kResultOk);
            assert_eq!(load_f32_relaxed(&vst_tel.in_peak_l).to_bits(), 0.0_f32.to_bits());
            assert_eq!(load_f32_relaxed(&vst_tel.gain_match_db).to_bits(), 0.0_f32.to_bits());

            seed_telemetry(&vst_tel);
            assert_eq!(comp.terminate(), kResultOk);
            assert_eq!(load_f32_relaxed(&vst_tel.out_peak_l).to_bits(), 0.0_f32.to_bits());
            assert_eq!(load_f32_relaxed(&vst_tel.gain_match_db).to_bits(), 0.0_f32.to_bits());
        }
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct TestClapEventHeader {
        size: u32,
        time: u32,
        space_id: u16,
        type_: u16,
        flags: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct TestClapEventParamValue {
        header: TestClapEventHeader,
        param_id: u32,
        cookie: *mut std::ffi::c_void,
        note_id: i32,
        port_index: i16,
        channel: i16,
        key: i16,
        value: f64,
    }

    struct TestClapParamEventSlice {
        ptr: *const TestClapEventParamValue,
        len: usize,
    }

    unsafe extern "C" fn test_clap_param_events_size(list: *const TestClapInputEvents) -> u32 {
        if list.is_null() || (*list).ctx.is_null() {
            return 0;
        }
        let slice = &*((*list).ctx as *const TestClapParamEventSlice);
        slice.len as u32
    }

    unsafe extern "C" fn test_clap_param_events_get(
        list: *const TestClapInputEvents,
        index: u32,
    ) -> *const std::ffi::c_void {
        if list.is_null() || (*list).ctx.is_null() {
            return std::ptr::null();
        }
        let slice = &*((*list).ctx as *const TestClapParamEventSlice);
        if (index as usize) >= slice.len {
            return std::ptr::null();
        }
        slice.ptr.add(index as usize) as *const std::ffi::c_void
    }

    fn make_clap_param_event(time: u32, param_id: u32, value: f64) -> TestClapEventParamValue {
        const CLAP_CORE_EVENT_SPACE_ID: u16 = 0;
        const CLAP_EVENT_PARAM_VALUE: u16 = 5;
        TestClapEventParamValue {
            header: TestClapEventHeader {
                size: std::mem::size_of::<TestClapEventParamValue>() as u32,
                time,
                space_id: CLAP_CORE_EVENT_SPACE_ID,
                type_: CLAP_EVENT_PARAM_VALUE,
                flags: 0,
            },
            param_id,
            cookie: std::ptr::null_mut(),
            note_id: -1,
            port_index: -1,
            channel: -1,
            key: -1,
            value,
        }
    }

    fn process_clap_stereo_block_with_events(
        plugin: *const nih_plug::wrapper::clap::clap_plugin,
        sample_rate: f64,
        steady_time: i64,
        left: &[f32],
        right: &[f32],
        events: &[TestClapEventParamValue],
    ) -> (Vec<f32>, Vec<f32>) {
        assert_eq!(left.len(), right.len());
        let frames = left.len();
        let mut in_l = left.to_vec();
        let mut in_r = right.to_vec();
        let mut out_l = vec![0.0_f32; frames];
        let mut out_r = vec![0.0_f32; frames];

        let mut in_ptrs = [in_l.as_mut_ptr(), in_r.as_mut_ptr()];
        let mut out_ptrs = [out_l.as_mut_ptr(), out_r.as_mut_ptr()];

        let in_buf = TestClapAudioBuffer {
            data32: in_ptrs.as_mut_ptr(),
            data64: std::ptr::null_mut(),
            channel_count: 2,
            latency: 0,
            constant_mask: 0,
        };
        let mut out_buf = TestClapAudioBuffer {
            data32: out_ptrs.as_mut_ptr(),
            data64: std::ptr::null_mut(),
            channel_count: 2,
            latency: 0,
            constant_mask: 0,
        };

        let event_slice = TestClapParamEventSlice {
            ptr: events.as_ptr(),
            len: events.len(),
        };
        let in_events = TestClapInputEvents {
            ctx: &event_slice as *const TestClapParamEventSlice as *mut std::ffi::c_void,
            size: Some(test_clap_param_events_size),
            get: Some(test_clap_param_events_get),
        };
        let out_events = TestClapOutputEvents {
            ctx: std::ptr::null_mut(),
            try_push: Some(test_clap_out_events_push),
        };

        let proc_data = TestClapProcess {
            steady_time,
            frames_count: frames as u32,
            transport: std::ptr::null(),
            audio_inputs: &in_buf,
            audio_outputs: &mut out_buf,
            audio_inputs_count: 1,
            audio_outputs_count: 1,
            in_events: &in_events,
            out_events: &out_events,
        };

        unsafe {
            let process_fn = (*plugin).process.expect("CLAP process callback missing");
            let status = process_fn(
                plugin,
                &proc_data as *const TestClapProcess as *const _,
            );
            assert!(
                status >= 1,
                "Expected valid CLAP process status at {} Hz, got {}",
                sample_rate,
                status
            );
        }

        (out_l, out_r)
    }

    #[test]
    fn test_clap_sample_accurate_automation_rt_safe() {
        use nih_plug::wrapper::clap::{
            clap_host, clap_plugin_factory, CLAP_PLUGIN_FACTORY_ID, CLAP_VERSION,
        };
        use std::collections::HashMap;
        use std::ffi::CStr;

        // Exercises SAMPLE_ACCURATE_AUTOMATION splitting, parameter smoothers,
        // and coefficient recalculation inside CLAP process() under nih-plug's
        // assert_process_allocs guard (active in debug builds).
        unsafe {
            let init_fn = super::clap::clap_entry.init.expect("clap_entry.init missing");
            assert!(init_fn(std::ptr::null()));

            let get_factory = super::clap::clap_entry
                .get_factory
                .expect("clap_entry.get_factory missing");
            let factory = get_factory(CLAP_PLUGIN_FACTORY_ID.as_ptr()) as *const clap_plugin_factory;
            assert!(!factory.is_null());

            let host = clap_host {
                clap_version: CLAP_VERSION,
                host_data: std::ptr::null_mut(),
                name: b"Omore Automation Test Host\0".as_ptr() as *const std::ffi::c_char,
                vendor: b"Omore\0".as_ptr() as *const std::ffi::c_char,
                url: b"https://example.invalid\0".as_ptr() as *const std::ffi::c_char,
                version: b"1.0.0\0".as_ptr() as *const std::ffi::c_char,
                get_extension: Some(test_clap_host_get_extension),
                request_restart: Some(test_clap_host_noop),
                request_process: Some(test_clap_host_noop),
                request_callback: Some(test_clap_host_noop),
            };

            let desc = ((*factory).get_plugin_descriptor.unwrap())(factory, 0);
            assert!(!desc.is_null());

            let plugin = ((*factory).create_plugin.unwrap())(factory, &host, (*desc).id);
            assert!(!plugin.is_null());
            assert!(((*plugin).init.unwrap())(plugin));

            let params_ext = ((*plugin).get_extension.unwrap())(
                plugin,
                c"clap.params".as_ptr(),
            ) as *const TestClapPluginParams;
            assert!(!params_ext.is_null());

            let gr_ext = ((*plugin).get_extension.unwrap())(
                plugin,
                c"clap.gain-adjustment-metering/0".as_ptr(),
            ) as *const super::clap::ClapPluginGainAdjustmentMetering;
            assert!(!gr_ext.is_null());
            let gr_get = (*gr_ext).get.expect("gain-adjustment-metering.get missing");

            let count = ((*params_ext).count.unwrap())(plugin);
            let get_info = (*params_ext).get_info.unwrap();
            let get_value = (*params_ext).get_value.unwrap();

            let mut params_by_name: HashMap<String, (u32, f64, f64)> = HashMap::new();
            for idx in 0..count {
                let mut info: TestClapParamInfo = std::mem::zeroed();
                assert!(get_info(plugin, idx, &mut info));
                let name = CStr::from_ptr(info.name.as_ptr())
                    .to_string_lossy()
                    .into_owned();
                params_by_name.insert(name, (info.id, info.min_value, info.max_value));
            }

            let param_id = |name: &str| -> u32 {
                params_by_name
                    .get(name)
                    .unwrap_or_else(|| panic!("Missing CLAP parameter: {}", name))
                    .0
            };

            let id_input = param_id("Input Trim");
            let id_threshold = param_id("Threshold");
            let id_ratio = param_id("Ratio");
            let id_attack = param_id("Attack");
            let id_release = param_id("Release");
            let id_release_mode = param_id("Release Mode");
            let id_sc_hpf = param_id("SC HPF");
            let id_auto_makeup = param_id("Auto Makeup");
            let id_makeup = param_id("Makeup Gain");
            let id_eq_low = param_id("EQ Low Cut");
            let id_eq_mid = param_id("EQ 500Hz Cut");
            let id_eq_high = param_id("EQ High Shelf");
            let id_clip_mode = param_id("Clipper Mode");
            let id_ceiling = param_id("Clip Ceiling");
            let id_mix = param_id("Mix Dry/Wet");
            let id_gain_match = param_id("Gain Match");
            let id_bypass = param_id("Bypass");

            let sr = 48000.0_f64;
            let frames = 512_usize;
            assert!(((*plugin).activate.unwrap())(plugin, sr, 1, frames as u32));
            assert!(((*plugin).start_processing.unwrap())(plugin));

            // Synthetic stereo drum-like test signal (low kick + mid snare + high cymbal content)
            let make_block_signal = |block_idx: usize| -> (Vec<f32>, Vec<f32>) {
                let mut l = Vec::with_capacity(frames);
                let mut r = Vec::with_capacity(frames);
                for i in 0..frames {
                    let n = (block_idx * frames + i) as f32;
                    let t = n / (sr as f32);
                    let sig_l = 0.45 * (2.0 * std::f32::consts::PI * 65.0 * t).sin()
                        + 0.30 * (2.0 * std::f32::consts::PI * 500.0 * t).sin()
                        + 0.15 * (2.0 * std::f32::consts::PI * 9500.0 * t).sin();
                    let sig_r = 0.40 * (2.0 * std::f32::consts::PI * 65.0 * t + 0.3).sin()
                        + 0.25 * (2.0 * std::f32::consts::PI * 500.0 * t + 0.7).sin()
                        + 0.18 * (2.0 * std::f32::consts::PI * 10500.0 * t).sin();
                    l.push(sig_l);
                    r.push(sig_r);
                }
                (l, r)
            };

            let check_output = |label: &str, out_l: &[f32], out_r: &[f32]| {
                for (&sl, &sr_sample) in out_l.iter().zip(out_r.iter()) {
                    assert!(
                        sl.is_finite() && sl.abs() <= SAFETY_CLAMP_LIMIT,
                        "{}: invalid L sample {}",
                        label,
                        sl
                    );
                    assert!(
                        sr_sample.is_finite() && sr_sample.abs() <= SAFETY_CLAMP_LIMIT,
                        "{}: invalid R sample {}",
                        label,
                        sr_sample
                    );
                    // Note: nih-plug enables hardware FTZ (ScopedFtz) inside process();
                    // these checks are basic output sanity guards, while software denormal
                    // flushing is directly tested without ScopedFtz in
                    // test_uniform_denormal_flush_across_all_dsp_states.
                    assert!(
                        sl == 0.0 || sl.is_normal(),
                        "{}: subnormal L sample {}",
                        label,
                        sl
                    );
                    assert!(
                        sr_sample == 0.0 || sr_sample.is_normal(),
                        "{}: subnormal R sample {}",
                        label,
                        sr_sample
                    );
                }
            };

            // Block 0: verify sample-accurate block splitting timing at offset 256.
            // With neutral defaults (0 dB threshold/input, bypassed EQ, linear soft-clip region),
            // a constant 0.1 signal must stay untouched across [0..256) and ramp to +6 dB after
            // offset 256; if events were applied at sample 0, the first half would fail.
            // Note: nih-plug's CLAP handle_in_events_until() always consumes event[0] before
            // checking the split predicate on event[1..], so we anchor sample 0 at 0.0 dB (0.5)
            // before scheduling +6.0 dB (0.75) at offset 256.
            let const_in = vec![0.1_f32; frames];
            let split_events = [
                make_clap_param_event(0, id_input, 0.5),   // 0.0 dB at sample 0
                make_clap_param_event(256, id_input, 0.75), // +6.0 dB at midpoint
            ];
            let (out_l, out_r) = process_clap_stereo_block_with_events(
                plugin,
                sr,
                0,
                &const_in,
                &const_in,
                &split_events,
            );
            check_output("block_0_sample_accurate_split", &out_l, &out_r);
            for i in 0..256 {
                assert!(
                    (out_l[i] - 0.1).abs() < 1.0e-6 && (out_r[i] - 0.1).abs() < 1.0e-6,
                    "Sample-accurate timing violated before offset 256 at sample {}: L={}, R={}",
                    i,
                    out_l[i],
                    out_r[i]
                );
            }
            assert!(
                out_l[270] > 0.102 && out_r[270] > 0.102,
                "Expected input gain ramp to start after offset 256, got L={}, R={} at 270",
                out_l[270],
                out_r[270]
            );
            let expected_boosted = 0.1_f32 * db_to_lin(6.0);
            assert!(
                (out_l[frames - 1] - expected_boosted).abs() < 1.0e-4
                    && (out_r[frames - 1] - expected_boosted).abs() < 1.0e-4,
                "Expected +6 dB ramp settled by block end ({}), got L={}, R={}",
                expected_boosted,
                out_l[frames - 1],
                out_r[frames - 1]
            );

            // Block 1: dense sample-accurate automation across compressor, SC HPF, EQ, clipper,
            // parallel mix, and Gain Match (events strictly sorted by sample offset)
            let block1_events = [
                make_clap_param_event(0, id_input, 0.75),
                make_clap_param_event(0, id_threshold, 0.35),
                make_clap_param_event(17, id_ratio, 0.70),
                make_clap_param_event(33, id_attack, 0.15),
                make_clap_param_event(64, id_release, 0.25),
                make_clap_param_event(96, id_release_mode, 2.0), // Auto Punch
                make_clap_param_event(128, id_sc_hpf, 0.65),
                make_clap_param_event(160, id_eq_low, 0.75),
                make_clap_param_event(193, id_eq_mid, 0.30),
                make_clap_param_event(224, id_eq_high, 0.80),
                make_clap_param_event(256, id_ceiling, 0.40),
                make_clap_param_event(300, id_mix, 0.75),
                make_clap_param_event(350, id_gain_match, 1.0),
                make_clap_param_event(410, id_makeup, 0.55),
                make_clap_param_event(499, id_auto_makeup, 0.0),
            ];
            let (in_l, in_r) = make_block_signal(1);
            let (out_l, out_r) = process_clap_stereo_block_with_events(
                plugin,
                sr,
                frames as i64,
                &in_l,
                &in_r,
                &block1_events,
            );
            check_output("block_1_automation", &out_l, &out_r);

            // Block 2: continue sweeping coefficients and cycling enum modes mid-block
            let block2_events = [
                make_clap_param_event(11, id_attack, 0.60),
                make_clap_param_event(45, id_release_mode, 3.0), // Auto Glue
                make_clap_param_event(88, id_sc_hpf, 0.25),
                make_clap_param_event(132, id_eq_low, 0.35),
                make_clap_param_event(180, id_eq_mid, 0.65),
                make_clap_param_event(240, id_eq_high, 0.20),
                make_clap_param_event(290, id_clip_mode, 1.0), // HardClip
                make_clap_param_event(360, id_ceiling, 0.25),
                make_clap_param_event(420, id_release_mode, 0.0), // Manual
                make_clap_param_event(470, id_release, 0.80),
            ];
            let (in_l, in_r) = make_block_signal(2);
            let (out_l, out_r) = process_clap_stereo_block_with_events(
                plugin,
                sr,
                (2 * frames) as i64,
                &in_l,
                &in_r,
                &block2_events,
            );
            check_output("block_2_sweeps", &out_l, &out_r);

            // Compression must have engaged under the automated threshold and input drive
            let gr_after_compression = gr_get(plugin);
            assert!(
                gr_after_compression < -0.5,
                "Expected audible GR after automated threshold/drive, got {} dB",
                gr_after_compression
            );

            // Block 3: toggle bypass ON mid-block, cycle clipper to Bypass, then toggle bypass OFF
            let block3_events = [
                make_clap_param_event(50, id_bypass, 1.0),
                make_clap_param_event(200, id_clip_mode, 2.0), // ClipperMode::Bypass
                make_clap_param_event(320, id_gain_match, 0.0),
                make_clap_param_event(400, id_bypass, 0.0),
                make_clap_param_event(450, id_clip_mode, 0.0), // SoftClip
            ];
            let (in_l, in_r) = make_block_signal(3);
            let (out_l, out_r) = process_clap_stereo_block_with_events(
                plugin,
                sr,
                (3 * frames) as i64,
                &in_l,
                &in_r,
                &block3_events,
            );
            check_output("block_3_bypass_and_modes", &out_l, &out_r);

            // Verify automated parameter values took effect in the CLAP parameter state
            let mut val = -1.0_f64;
            assert!(get_value(plugin, id_threshold, &mut val));
            assert!(
                (val - 0.35).abs() < 1.0e-6,
                "Expected automated threshold=0.35, got {}",
                val
            );
            assert!(get_value(plugin, id_eq_low, &mut val));
            assert!(
                (val - 0.35).abs() < 1.0e-6,
                "Expected automated eq_low=0.35, got {}",
                val
            );
            assert!(get_value(plugin, id_ceiling, &mut val));
            assert!(
                (val - 0.25).abs() < 1.0e-6,
                "Expected automated ceiling=0.25, got {}",
                val
            );
            assert!(get_value(plugin, id_bypass, &mut val));
            assert!(
                val.abs() < 1.0e-6,
                "Expected final bypass=0.0, got {}",
                val
            );

            ((*plugin).stop_processing.unwrap())(plugin);
            ((*plugin).deactivate.unwrap())(plugin);
            ((*plugin).destroy.unwrap())(plugin);
        }
    }

    #[test]
    fn test_cached_input_and_ceiling_gains_tracking_and_safety() {
        let mut dsp = StereoPunchDsp::new(48000.0);

        // 1. Verify cached input_gain matches direct db_to_lin across stationary & changing dB
        let mut cfg = DspConfig {
            input_db: 0.0,
            threshold_db: 0.0,
            ratio: 1.0,
            attack_ms: 3.0,
            release_ms: 80.0,
            release_mode: ReleaseMode::Manual,
            sc_hpf_hz: 20.0,
            auto_makeup: false,
            makeup_db: 0.0,
            eq_low_cut_hz: 20.0,
            eq_mid_cut_db: 0.0,
            eq_high_shelf_db: 0.0,
            clipper_mode: ClipperMode::Bypass,
            oversampling: Oversampling::Off,
            ceiling_db: 0.0,
            mix_pct: 100.0,
            gain_match: false,
            bypass: false,
        };

        for &db in &[-12.0_f32, -6.0, -0.0, 0.0, 3.5, 6.0, 12.0, -3.25] {
            cfg.input_db = db;
            let expected_l = 0.1_f32 * db_to_lin(db);
            let expected_r = -0.15_f32 * db_to_lin(db);
            // Run multiple stationary samples to exercise both cache miss and cache hits
            for sample_idx in 0..8 {
                let res = dsp.process_sample(0.1, -0.15, &cfg);
                assert!(
                    (res.out_l - expected_l).abs() < 1.0e-6
                        && (res.out_r - expected_r).abs() < 1.0e-6,
                    "input_db={} sample {}: got ({}, {}), expected ({}, {})",
                    db,
                    sample_idx,
                    res.out_l,
                    res.out_r,
                    expected_l,
                    expected_r
                );
            }
        }

        // 2. Verify cached ceiling_lin tracks dynamic changes and enforces 1.0e-4 minimum floor
        // Reset between mode switches so the 10 ms clipper mode crossfade starts primed on HardClip.
        dsp.reset();
        cfg.input_db = 0.0;
        cfg.clipper_mode = ClipperMode::HardClip;
        for &ceil_db in &[0.0_f32, -1.0, -3.0, -6.0, -100.0, -2.5] {
            cfg.ceiling_db = ceil_db;
            let expected_ceil = db_to_lin(ceil_db).max(1.0e-4);
            for sample_idx in 0..8 {
                let res = dsp.process_sample(1.5, -1.5, &cfg);
                assert!(
                    (res.out_l - expected_ceil).abs() < 1.0e-6
                        && (res.out_r + expected_ceil).abs() < 1.0e-6
                        && res.clipped,
                    "ceiling_db={} sample {}: got ({}, {}), expected +/-{}",
                    ceil_db,
                    sample_idx,
                    res.out_l,
                    res.out_r,
                    expected_ceil
                );
            }
        }

        // 3. Verify consistency across reset() and set_sample_rate() changes
        dsp.reset();
        dsp.set_sample_rate(96000.0);
        cfg.clipper_mode = ClipperMode::Bypass;
        cfg.input_db = 6.0;
        let after_sr = dsp.process_sample(0.2, -0.2, &cfg);
        assert!((after_sr.out_l - 0.2 * db_to_lin(6.0)).abs() < 1.0e-6);

        dsp.reset();
        dsp.set_sample_rate(44100.0);
        cfg.input_db = 0.0;
        cfg.clipper_mode = ClipperMode::HardClip;
        cfg.ceiling_db = -3.0;
        let after_sr2 = dsp.process_sample(1.0, -1.0, &cfg);
        assert!((after_sr2.out_l - db_to_lin(-3.0)).abs() < 1.0e-6);

        // 4. Verify non-finite input_db / ceiling_db fall back cleanly and recover immediately
        // Exercise both fixed-mode immediate cache recovery and single-instance cross-mode recovery.
        let mut dsp_in_stress = StereoPunchDsp::new(48000.0);
        let mut dsp_ceil_stress = StereoPunchDsp::new(48000.0);
        let settle_48k = ((0.012 * 48000.0) as usize).max(1);
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            cfg.clipper_mode = ClipperMode::Bypass;
            cfg.input_db = bad;
            let res_in = dsp_in_stress.process_sample(0.25, -0.25, &cfg);
            assert!(res_in.out_l.is_finite() && (res_in.out_l - 0.25).abs() < 1.0e-6);
            assert!(res_in.out_r.is_finite() && (res_in.out_r + 0.25).abs() < 1.0e-6);

            cfg.input_db = 0.0;
            cfg.clipper_mode = ClipperMode::HardClip;
            cfg.ceiling_db = bad;
            let res_ceil = dsp_ceil_stress.process_sample(1.5, -1.5, &cfg);
            assert!(res_ceil.out_l.is_finite() && (res_ceil.out_l - 1.0).abs() < 1.0e-6);
            assert!(res_ceil.out_r.is_finite() && (res_ceil.out_r + 1.0).abs() < 1.0e-6);

            // Single-instance stress switching between Bypass and HardClip with non-finite params
            cfg.clipper_mode = ClipperMode::Bypass;
            cfg.input_db = bad;
            cfg.ceiling_db = 0.0;
            let s_in = dsp.process_sample(0.25, -0.25, &cfg);
            assert!(s_in.out_l.is_finite() && s_in.out_r.is_finite());

            cfg.input_db = 0.0;
            cfg.clipper_mode = ClipperMode::HardClip;
            cfg.ceiling_db = bad;
            let s_ceil = dsp.process_sample(1.5, -1.5, &cfg);
            assert!(s_ceil.out_l.is_finite() && s_ceil.out_r.is_finite());
        }

        // Recovery to valid finite targets after non-finite stress (fixed-mode immediate)
        cfg.clipper_mode = ClipperMode::Bypass;
        cfg.input_db = -6.0;
        let rec_in = dsp_in_stress.process_sample(0.4, -0.4, &cfg);
        assert!((rec_in.out_l - 0.4 * db_to_lin(-6.0)).abs() < 1.0e-6);

        cfg.input_db = 0.0;
        cfg.clipper_mode = ClipperMode::HardClip;
        cfg.ceiling_db = -6.0;
        let rec_ceil = dsp_ceil_stress.process_sample(1.0, -1.0, &cfg);
        assert!((rec_ceil.out_l - db_to_lin(-6.0)).abs() < 1.0e-6);

        // Single-instance recovery across Bypass -> HardClip mode switches after 10 ms crossfade
        cfg.clipper_mode = ClipperMode::Bypass;
        cfg.input_db = -6.0;
        cfg.ceiling_db = 0.0;
        for _ in 0..settle_48k {
            let r = dsp.process_sample(0.4, -0.4, &cfg);
            assert!(r.out_l.is_finite() && r.out_r.is_finite());
        }
        let single_rec_in = dsp.process_sample(0.4, -0.4, &cfg);
        assert!((single_rec_in.out_l - 0.4 * db_to_lin(-6.0)).abs() < 1.0e-6);

        cfg.input_db = 0.0;
        cfg.clipper_mode = ClipperMode::HardClip;
        cfg.ceiling_db = -6.0;
        for _ in 0..settle_48k {
            let r = dsp.process_sample(1.0, -1.0, &cfg);
            assert!(r.out_l.is_finite() && r.out_r.is_finite());
        }
        let single_rec_ceil = dsp.process_sample(1.0, -1.0, &cfg);
        assert!((single_rec_ceil.out_l - db_to_lin(-6.0)).abs() < 1.0e-6);
    }

    #[test]
    fn test_uniform_denormal_flush_across_all_dsp_states() {
        let subnormal = f32::MIN_POSITIVE * 0.25;
        assert!(subnormal > 0.0 && !subnormal.is_normal());

        // 1. Direct helper contract: flush_denormal (signed) vs flush_non_negative_denormal
        for val in [
            0.0_f32,
            -0.0,
            subnormal,
            -subnormal,
            DENORMAL_FLUSH_THRESHOLD,
            -DENORMAL_FLUSH_THRESHOLD,
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
        ] {
            assert_eq!(flush_denormal(val).to_bits(), 0.0_f32.to_bits());
            assert_eq!(flush_non_negative_denormal(val).to_bits(), 0.0_f32.to_bits());
        }
        assert_eq!(flush_denormal(-1.0e-10), -1.0e-10);
        assert_eq!(flush_denormal(1.0e-10), 1.0e-10);
        assert_eq!(
            flush_non_negative_denormal(-1.0e-10).to_bits(),
            0.0_f32.to_bits()
        );
        assert_eq!(flush_non_negative_denormal(1.0e-10), 1.0e-10);

        // 2. StereoBiquad internal f64 states flush uniformly via flush_state_pair with zero subnormals
        let mut shelf_biquad = StereoBiquad::default();
        shelf_biquad.coeffs = StereoPunchDsp::calc_high_shelf_coeffs(48000.0, 6.0);
        let _ = shelf_biquad.process_sample(0.8, -0.7);
        for _ in 0..4096 {
            let (l, r) = shelf_biquad.process_sample(0.0, 0.0);
            assert!(l == 0.0 || l.is_normal());
            assert!(r == 0.0 || r.is_normal());
        }
        assert_eq!(shelf_biquad.z1_l.to_bits(), 0.0_f64.to_bits());
        assert_eq!(shelf_biquad.z2_l.to_bits(), 0.0_f64.to_bits());
        assert_eq!(shelf_biquad.z1_r.to_bits(), 0.0_f64.to_bits());
        assert_eq!(shelf_biquad.z2_r.to_bits(), 0.0_f64.to_bits());

        // Seeded subnormal / threshold / non-finite f64 states on low-cut biquad flush immediately
        let subnormal_f64 = f64::MIN_POSITIVE * 0.25;
        assert!(subnormal_f64 > 0.0 && !subnormal_f64.is_normal());
        let mut hpf_biquad = StereoBiquad::default();
        hpf_biquad.coeffs = StereoPunchDsp::calc_low_cut_coeffs(48000.0, 120.0);
        hpf_biquad.z1_l = subnormal_f64;
        hpf_biquad.z2_l = -DENORMAL_FLUSH_THRESHOLD_F64 * 0.5;
        hpf_biquad.z1_r = f64::NAN;
        hpf_biquad.z2_r = f64::INFINITY;
        let (hl, hr) = hpf_biquad.process_sample(0.0, 0.0);
        assert!(hl.is_finite() && hr.is_finite());
        assert_eq!(hpf_biquad.z1_l.to_bits(), 0.0_f64.to_bits());
        assert_eq!(hpf_biquad.z2_l.to_bits(), 0.0_f64.to_bits());
        assert_eq!(hpf_biquad.z1_r.to_bits(), 0.0_f64.to_bits());
        assert_eq!(hpf_biquad.z2_r.to_bits(), 0.0_f64.to_bits());

        // Both f32-subnormal (1e-40) and below-threshold (5e-25, between f32::MIN_POSITIVE and
        // DENORMAL_FLUSH_THRESHOLD) f64 outputs must flush uniformly to exact 0.0 f32.
        for &tiny_f64 in &[1.0e-40_f64, 5.0e-25_f64, -5.0e-25_f64] {
            hpf_biquad.z1_l = tiny_f64;
            hpf_biquad.z2_l = 1.0e-18_f64;
            let (flushed_l, _) = hpf_biquad.process_sample(0.0, 0.0);
            assert_eq!(
                flushed_l.to_bits(),
                0.0_f32.to_bits(),
                "Expected f64 state {tiny_f64:e} to flush output to exact 0.0 f32"
            );
        }

        // Corrupted f64 state exceeding f32::MAX (finite in f64, infinite in f32) must reset
        // immediately so the filter recovers cleanly instead of staying muted.
        hpf_biquad.z1_l = 1.0e39_f64;
        hpf_biquad.z2_l = -1.0e39_f64;
        hpf_biquad.z1_r = -1.0e39_f64;
        hpf_biquad.z2_r = 1.0e39_f64;
        let (ov_l, ov_r) = hpf_biquad.process_sample(0.25, -0.25);
        assert_eq!(ov_l.to_bits(), 0.0_f32.to_bits());
        assert_eq!(ov_r.to_bits(), 0.0_f32.to_bits());
        assert_eq!(hpf_biquad.z1_l.to_bits(), 0.0_f64.to_bits());
        assert_eq!(hpf_biquad.z2_l.to_bits(), 0.0_f64.to_bits());
        assert_eq!(hpf_biquad.z1_r.to_bits(), 0.0_f64.to_bits());
        assert_eq!(hpf_biquad.z2_r.to_bits(), 0.0_f64.to_bits());
        // Next sample must produce normal bounded filtered audio (not stuck muted)
        let (rec_l, rec_r) = hpf_biquad.process_sample(0.5, -0.5);
        assert!(rec_l.is_finite() && rec_l.abs() > 0.4 && rec_l.abs() <= 0.5);
        assert!(rec_r.is_finite() && rec_r.abs() > 0.4 && rec_r.abs() <= 0.5);

        // 3. StereoPunchDsp internal states enforce non-negative & uniform denormal flushing
        let mut dsp = StereoPunchDsp::new(48000.0);
        let cfg_active = DspConfig {
            input_db: 0.0,
            threshold_db: -20.0,
            ratio: 4.0,
            attack_ms: 1.0,
            release_ms: 50.0,
            release_mode: ReleaseMode::AutoPunch,
            sc_hpf_hz: 100.0,
            auto_makeup: false,
            makeup_db: 0.0,
            eq_low_cut_hz: 80.0,
            eq_mid_cut_db: -3.0,
            eq_high_shelf_db: 2.0,
            clipper_mode: ClipperMode::SoftClip,
            oversampling: Oversampling::Off,
            ceiling_db: -1.0,
            mix_pct: 100.0,
            gain_match: true,
            bypass: false,
        };

        // Seed corrupted/negative/subnormal internal states and verify single-sample cleanup
        dsp.env_gr_db = -1.0e-6;
        dsp.auto_slow_gr_db = f32::NAN;
        dsp.gm_presence_ms = -1.0e-8;
        dsp.gm_gain_db = -DENORMAL_FLUSH_THRESHOLD;

        let res = dsp.process_sample(0.0, 0.0, &cfg_active);
        assert!(res.out_l.is_finite() && res.out_r.is_finite());
        assert_eq!(dsp.env_gr_db.to_bits(), 0.0_f32.to_bits());
        assert_eq!(dsp.auto_slow_gr_db.to_bits(), 0.0_f32.to_bits());
        assert_eq!(dsp.gm_presence_ms.to_bits(), 0.0_f32.to_bits());
        assert_eq!(dsp.gm_gain_db.to_bits(), 0.0_f32.to_bits());

        // Exercise gm_in_ms and gm_post_ms non-negative flushing while presence gate is open
        dsp.gm_presence_ms = 1.0;
        dsp.gm_in_ms = -1.0;
        dsp.gm_post_ms = f32::NAN;
        let res_rms = dsp.process_sample(0.0, 0.0, &cfg_active);
        assert!(res_rms.out_l.is_finite() && res_rms.out_r.is_finite());
        assert_eq!(dsp.gm_in_ms.to_bits(), 0.0_f32.to_bits());
        assert_eq!(dsp.gm_post_ms.to_bits(), 0.0_f32.to_bits());

        // 4. Preserve functional 1.0e-5 dB snap-to-zero cutoff when Gain Match is OFF
        let mut cfg_gm_off = cfg_active;
        cfg_gm_off.gain_match = false;

        // Above 1.0e-5 dB: decays smoothly without snapping prematurely
        dsp.gm_gain_db = 2.0e-4;
        let _ = dsp.process_sample(0.0, 0.0, &cfg_gm_off);
        assert!(
            dsp.gm_gain_db > 1.0e-5 && dsp.gm_gain_db < 2.0e-4,
            "Expected smooth OFF decay above 1e-5 dB, got {}",
            dsp.gm_gain_db
        );

        // Below 1.0e-5 dB: snaps cleanly to exact 0.0
        dsp.gm_gain_db = 5.0e-6;
        let _ = dsp.process_sample(0.0, 0.0, &cfg_gm_off);
        assert_eq!(
            dsp.gm_gain_db.to_bits(),
            0.0_f32.to_bits(),
            "Expected OFF snap-to-zero below 1e-5 dB, got {}",
            dsp.gm_gain_db
        );
    }

    // Single-shot lifecycle target exercising every CLAP callback that reconstructs
    // `ClapGainReductionBox` from `*const clap_plugin` (including Miri provenance checks
    // via `cargo +nightly miri test test_clap_proxy_lifecycle_callbacks`; native runs alone
    // do not detect provenance narrowing because the numeric address is unchanged).
    #[test]
    fn test_clap_proxy_lifecycle_callbacks() {
        use nih_plug::wrapper::clap::{
            clap_host, clap_plugin_factory, CLAP_PLUGIN_FACTORY_ID, CLAP_VERSION,
        };

        let tracker = ClapHostRescanTracker {
            rescan_calls: AtomicU32::new(0),
            last_rescan_flags: AtomicU32::new(0),
        };
        let host_name = b"ReaperTestHost\0";
        let host_vendor = b"CockosTest\0";
        let host_url = b"https://example.invalid\0";
        let host_ver = b"7.0\0";

        let host = clap_host {
            clap_version: CLAP_VERSION,
            host_data: &tracker as *const ClapHostRescanTracker as *mut std::ffi::c_void,
            name: host_name.as_ptr() as *const std::ffi::c_char,
            vendor: host_vendor.as_ptr() as *const std::ffi::c_char,
            url: host_url.as_ptr() as *const std::ffi::c_char,
            version: host_ver.as_ptr() as *const std::ffi::c_char,
            get_extension: Some(test_clap_host_get_extension_with_params),
            request_restart: Some(test_clap_host_noop),
            request_process: Some(test_clap_host_noop),
            request_callback: Some(test_clap_host_noop),
        };

        unsafe {
            let init_fn = super::clap::clap_entry.init.expect("clap init missing");
            assert!(init_fn(std::ptr::null()));

            let get_factory_fn = super::clap::clap_entry
                .get_factory
                .expect("clap get_factory missing");
            let factory =
                get_factory_fn(CLAP_PLUGIN_FACTORY_ID.as_ptr()) as *const clap_plugin_factory;
            assert!(!factory.is_null());

            let desc = ((*factory).get_plugin_descriptor.unwrap())(factory, 0);
            assert!(!desc.is_null());

            let plugin = ((*factory).create_plugin.unwrap())(factory, &host, (*desc).id);
            assert!(!plugin.is_null());

            // Exercise every callback path that reconstructs ClapGainReductionBox from `plugin`.
            let telemetry = super::clap::test_telemetry(plugin);
            assert!(((*plugin).init.unwrap())(plugin));

            let get_ext = (*plugin).get_extension.unwrap();
            let gr_ext = get_ext(plugin, c"clap.gain-adjustment-metering/0".as_ptr())
                as *const super::clap::ClapPluginGainAdjustmentMetering;
            assert!(!gr_ext.is_null());
            let get_gr = (*gr_ext).get.unwrap();
            assert_eq!(get_gr(plugin), 0.0);

            store_f32_relaxed(&telemetry.current_gr_db, 6.5);
            assert!((get_gr(plugin) - (-6.5)).abs() < 1.0e-5);

            let state_ext =
                get_ext(plugin, c"clap.state".as_ptr()) as *const super::clap::ClapPluginState;
            assert!(!state_ext.is_null());

            let mut saved = ClapWriteBuffer { bytes: Vec::new() };
            let ostream = TestClapOStream {
                ctx: &mut saved as *mut ClapWriteBuffer as *mut std::ffi::c_void,
                write: Some(test_clap_ostream_write),
            };
            assert!(((*state_ext).save.unwrap())(
                plugin,
                &ostream as *const TestClapOStream as *const std::ffi::c_void
            ));
            assert!(!saved.bytes.is_empty());

            let mut cursor = ClapReadCursor {
                bytes: &saved.bytes,
                pos: 0,
            };
            let istream = TestClapIStream {
                ctx: &mut cursor as *mut ClapReadCursor<'_> as *mut std::ffi::c_void,
                read: Some(test_clap_istream_read),
            };
            assert!(((*state_ext).load.unwrap())(
                plugin,
                &istream as *const TestClapIStream as *const std::ffi::c_void
            ));
            assert_eq!(tracker.rescan_calls.load(Ordering::SeqCst), 1);
            assert_eq!(get_gr(plugin), 0.0);

            assert!(((*plugin).activate.unwrap())(plugin, 48000.0, 64, 512));
            assert!(((*plugin).start_processing.unwrap())(plugin));

            store_f32_relaxed(&telemetry.current_gr_db, 4.0);
            ((*plugin).reset.unwrap())(plugin);
            assert_eq!(get_gr(plugin), 0.0);

            store_f32_relaxed(&telemetry.current_gr_db, 3.0);
            ((*plugin).stop_processing.unwrap())(plugin);
            assert_eq!(get_gr(plugin), 0.0);

            ((*plugin).deactivate.unwrap())(plugin);
            ((*plugin).destroy.unwrap())(plugin);
        }
    }

    #[test]
    fn test_vst3_create_instance_unsupported_iid_releases_proxy() {
        use super::vst3::IGainReductionInfo;
        use nih_plug::wrapper::vst3::vst3_sys::base::{
            kInvalidArgument, kNoInterface, kResultOk, IPluginFactory,
        };
        use nih_plug::wrapper::vst3::vst3_sys::vst::IComponent;
        use nih_plug::wrapper::vst3::vst3_sys::{ComInterface, VstPtr, IID};

        unsafe {
            let factory_raw = super::vst3::GetPluginFactory();
            assert!(!factory_raw.is_null());
            let factory = VstPtr::<dyn IPluginFactory>::owned(factory_raw as *mut *mut _)
                .expect("Failed to wrap VST3 factory");

            let valid_cid = IID {
                data: OmorePunch::PLATFORM_VST3_CLASS_ID,
            };
            let unknown_cid = IID { data: [0x11; 16] };
            let unsupported_iid = IID { data: [0xEE; 16] };

            // Null argument checks
            let mut obj = std::ptr::null_mut();
            assert_eq!(
                factory.create_instance(&valid_cid, &<dyn IComponent>::IID, std::ptr::null_mut()),
                kInvalidArgument
            );
            assert_eq!(
                factory.create_instance(std::ptr::null(), &<dyn IComponent>::IID, &mut obj),
                kInvalidArgument
            );
            assert_eq!(
                factory.create_instance(&valid_cid, std::ptr::null(), &mut obj),
                kInvalidArgument
            );

            // Unknown CID returns kNoInterface without instantiating the proxy
            obj = 0x1234usize as *mut std::ffi::c_void;
            assert_eq!(
                factory.create_instance(&unknown_cid, &<dyn IComponent>::IID, &mut obj),
                kNoInterface
            );
            assert!(obj.is_null());

            // Valid CID with unsupported IID must destroy the proxy via IUnknown::release()
            // so vst3-com frees all 8 vtables (verified by __refcnt == 0 in Drop).
            let _ = super::vst3::take_test_vst3_telemetry();
            for _ in 0..32 {
                obj = 0x1234usize as *mut std::ffi::c_void;
                let res = factory.create_instance(&valid_cid, &unsupported_iid, &mut obj);
                assert_eq!(res, kNoInterface);
                assert!(obj.is_null());
                assert!(super::vst3::take_test_vst3_telemetry().is_none());
            }

            // Nominal creation path still succeeds and releases cleanly through COM refcounting
            let mut raw_comp = std::ptr::null_mut();
            assert_eq!(
                factory.create_instance(&valid_cid, &<dyn IComponent>::IID, &mut raw_comp),
                kResultOk
            );
            assert!(!raw_comp.is_null());
            let comp = VstPtr::<dyn IComponent>::owned(raw_comp as *mut *mut _)
                .expect("Failed to wrap IComponent");
            let gr = comp
                .cast::<dyn super::vst3::IGainReductionInfo>()
                .expect("IGainReductionInfo missing on IComponent");
            assert_eq!(gr.get_gain_reduction_value_in_db(), 0.0);
            drop(gr);
            drop(comp);
        }
    }

    #[test]
    fn test_telemetry_handoff_nominal_and_fallback() {
        let _ = take_last_created_telemetry();
        let _ = take_last_inspectable_telemetry();

        let _plugin = OmorePunch::default();
        let handed_off = take_created_telemetry_or_fallback("TEST");
        let inspectable =
            take_last_inspectable_telemetry().expect("expected inspectable telemetry");
        assert!(
            Arc::ptr_eq(&handed_off, &inspectable),
            "Proxy handoff must return the exact Arc<MeterTelemetry> created by OmorePunch::default()"
        );
        assert!(take_last_created_telemetry().is_none());

        #[cfg(not(debug_assertions))]
        {
            let fallback = take_created_telemetry_or_fallback("TEST");
            assert!(
                !Arc::ptr_eq(&fallback, &handed_off),
                "Fallback telemetry must be a fresh disconnected instance"
            );
            assert_eq!(fallback.host_gain_reduction_db(), 0.0);
        }
    }

    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "missed thread-local telemetry")]
    fn test_telemetry_handoff_missing_trips_debug_assert() {
        let _ = take_last_created_telemetry();
        let _ = take_created_telemetry_or_fallback("TEST");
    }

    #[test]
    fn test_clipper_oversampling_aliasing_reduction_and_1x_compat() {
        // Coherent DFT helper at fs = 48000 Hz, N = 960 (50 Hz/bin):
        // f0 = 7000 Hz lands exactly on bin 140; all harmonics & folded aliases land on exact bins.
        let measure_coherent_aliasing_db = |signal: &[f32], bin0: usize| -> f64 {
            let n = signal.len();
            let half = n / 2;
            let two_pi_over_n = 2.0 * std::f64::consts::PI / (n as f64);
            let mut fund_pow = 0.0_f64;
            let mut alias_pow = 0.0_f64;
            for bin in 1..half {
                let mut re = 0.0_f64;
                let mut im = 0.0_f64;
                let step = two_pi_over_n * (bin as f64);
                for (i, &sample) in signal.iter().enumerate() {
                    let angle = step * (i as f64);
                    let x = sample as f64;
                    re += x * angle.cos();
                    im -= x * angle.sin();
                }
                let mag_sq = re * re + im * im;
                if bin == bin0 {
                    fund_pow = mag_sq;
                } else if bin % bin0 != 0 {
                    alias_pow += mag_sq;
                }
            }
            10.0 * ((alias_pow + 1.0e-30) / (fund_pow + 1.0e-30)).log10()
        };

        let sr = 48000.0_f32;
        let n_fft = 960_usize;
        let bin0 = 140_usize; // 7000 Hz exact
        let f0 = 7000.0_f64;
        let pad = 256_usize;
        let drive_amp = 10.0_f64.powf(6.0 / 20.0); // +6 dB above 0 dBFS ceiling

        let run_clipper_aliasing = |mode: ClipperMode, os: Oversampling| -> (f64, f64, f32) {
            let mut dsp = StereoPunchDsp::new(sr);
            let cfg = DspConfig {
                input_db: 0.0,
                threshold_db: 0.0,
                ratio: 1.0,
                auto_makeup: false,
                makeup_db: 0.0,
                eq_low_cut_hz: 20.0,
                eq_mid_cut_db: 0.0,
                eq_high_shelf_db: 0.0,
                clipper_mode: mode,
                oversampling: os,
                ceiling_db: 0.0,
                mix_pct: 100.0,
                gain_match: false,
                bypass: false,
                ..DspConfig::default()
            };
            let mut buf_l = Vec::with_capacity(n_fft);
            let mut buf_r = Vec::with_capacity(n_fft);
            let mut max_abs = 0.0_f32;
            for i in 0..(pad + n_fft) {
                let s = (drive_amp * (2.0 * std::f64::consts::PI * f0 * (i as f64) / sr as f64).sin()) as f32;
                let out = dsp.process_sample(s, -s, &cfg);
                if i >= pad {
                    buf_l.push(out.out_l);
                    buf_r.push(out.out_r);
                    max_abs = max_abs.max(out.out_l.abs()).max(out.out_r.abs());
                }
            }
            assert_eq!(dsp.active_latency_samples(), os.latency_samples());
            (
                measure_coherent_aliasing_db(&buf_l, bin0),
                measure_coherent_aliasing_db(&buf_r, bin0),
                max_abs,
            )
        };

        // 1. SC-001 aliasing reduction on HardClip & SoftClip (L and R channels)
        let (hard_1x_l, hard_1x_r, hard_1x_peak) =
            run_clipper_aliasing(ClipperMode::HardClip, Oversampling::Off);
        let (hard_2x_l, hard_2x_r, _) =
            run_clipper_aliasing(ClipperMode::HardClip, Oversampling::X2);
        let (hard_4x_l, hard_4x_r, _) =
            run_clipper_aliasing(ClipperMode::HardClip, Oversampling::X4);

        let (soft_1x_l, soft_1x_r, soft_1x_peak) =
            run_clipper_aliasing(ClipperMode::SoftClip, Oversampling::Off);
        let (soft_2x_l, soft_2x_r, _) =
            run_clipper_aliasing(ClipperMode::SoftClip, Oversampling::X2);
        let (soft_4x_l, soft_4x_r, _) =
            run_clipper_aliasing(ClipperMode::SoftClip, Oversampling::X4);

        assert!(
            hard_1x_peak <= 1.0 && soft_1x_peak <= 1.0,
            "1x mode must preserve strict sample ceiling <= 1.0: hard={hard_1x_peak}, soft={soft_1x_peak}"
        );
        assert!(
            hard_2x_l <= -35.0 && hard_2x_r <= -35.0 && (hard_1x_l - hard_2x_l) >= 10.0,
            "HardClip 2x aliasing failed SC-001: 1x=({hard_1x_l:.2},{hard_1x_r:.2}) 2x=({hard_2x_l:.2},{hard_2x_r:.2})"
        );
        assert!(
            hard_4x_l <= -45.0 && hard_4x_r <= -45.0 && (hard_1x_l - hard_4x_l) >= 20.0,
            "HardClip 4x aliasing failed SC-001: 1x=({hard_1x_l:.2},{hard_1x_r:.2}) 4x=({hard_4x_l:.2},{hard_4x_r:.2})"
        );
        assert!(
            soft_2x_l <= -42.0 && soft_2x_r <= -42.0 && (soft_1x_l - soft_2x_l) >= 15.0,
            "SoftClip 2x aliasing failed SC-001: 1x=({soft_1x_l:.2},{soft_1x_r:.2}) 2x=({soft_2x_l:.2},{soft_2x_r:.2})"
        );
        assert!(
            soft_4x_l <= -67.0 && soft_4x_r <= -67.0 && (soft_1x_l - soft_4x_l) >= 40.0,
            "SoftClip 4x aliasing failed SC-001: 1x=({soft_1x_l:.2},{soft_1x_r:.2}) 4x=({soft_4x_l:.2},{soft_4x_r:.2})"
        );

        // 2. Inter-sample peak [CLIP] detection in 2x and 4x:
        // fs/4 tone at phase pi/4 has 1x samples at +/- 1.15 * sqrt(0.5) = +/- 0.813 (< 1.0),
        // while true continuous/oversampled inter-sample peaks reach +/- 1.15 (> 1.0).
        for os in [Oversampling::X2, Oversampling::X4] {
            let mut dsp_isp = StereoPunchDsp::new(sr);
            let mut dsp_1x = StereoPunchDsp::new(sr);
            let cfg_base = DspConfig {
                ratio: 1.0,
                auto_makeup: false,
                clipper_mode: ClipperMode::HardClip,
                ceiling_db: 0.0,
                mix_pct: 100.0,
                ..DspConfig::default()
            };
            let cfg_os = DspConfig {
                oversampling: os,
                ..cfg_base
            };
            let mut clipped_1x = false;
            let mut clipped_os = false;
            for i in 0..256 {
                let phase = std::f64::consts::FRAC_PI_4 + (i as f64) * std::f64::consts::FRAC_PI_2;
                let s = (1.15 * phase.sin()) as f32;
                let out_1x = dsp_1x.process_sample(s, -s, &cfg_base);
                let out_os = dsp_isp.process_sample(s, -s, &cfg_os);
                clipped_1x |= out_1x.clipped;
                clipped_os |= out_os.clipped;
            }
            assert!(!clipped_1x, "1x samples stay below 1.0 and must not trigger 1x clip");
            assert!(
                clipped_os,
                "Oversampling {:?} must detect inter-sample clipping > ceiling",
                os
            );
        }

        // 3. Multi-sample-rate (44.1..192 kHz) NaN/Inf/denormal/overflow sanitization & recovery
        for &test_sr in &[44100.0_f32, 48000.0, 96000.0, 192000.0] {
            for os in [Oversampling::X2, Oversampling::X4] {
                let mut dsp = StereoPunchDsp::new(test_sr);
                let cfg = DspConfig {
                    input_db: 12.0,
                    makeup_db: 24.0,
                    ratio: 1.0,
                    auto_makeup: false,
                    clipper_mode: ClipperMode::SoftClip,
                    oversampling: os,
                    ceiling_db: -3.0,
                    mix_pct: 50.0,
                    ..DspConfig::default()
                };
                for &(l, r) in &[
                    (f32::NAN, f32::INFINITY),
                    (f32::NEG_INFINITY, 1.0e-30),
                    (1.0e38, -1.0e38),
                    (0.0, 0.0),
                ] {
                    let out = dsp.process_sample(l, r, &cfg);
                    assert!(out.out_l.is_finite() && out.out_l.abs() <= SAFETY_CLAMP_LIMIT);
                    assert!(out.out_r.is_finite() && out.out_r.abs() <= SAFETY_CLAMP_LIMIT);
                }
                for _ in 0..256 {
                    let out = dsp.process_sample(1.0e-30, -1.0e-30, &cfg);
                    assert!(out.out_l.is_finite() && out.out_l.abs() <= SAFETY_CLAMP_LIMIT);
                    assert!(out.out_r.is_finite() && out.out_r.abs() <= SAFETY_CLAMP_LIMIT);
                }
                for _ in 0..256 {
                    let out = dsp.process_sample(0.0, 0.0, &cfg);
                    assert_eq!(out.out_l, 0.0);
                    assert_eq!(out.out_r, 0.0);
                }
                assert!(
                    dsp.clipper_os.stage1_l.up_buf.iter().all(|&v| v == 0.0)
                        && dsp.clipper_os.stage1_r.dn_even_buf.iter().all(|&v| v == 0.0)
                        && dsp.clipper_os.stage2_l.up_buf.iter().all(|&v| v == 0.0)
                        && dsp.clipper_os.align_prev_l == 0.0
                        && dsp.clipper_os.align_prev_r == 0.0
                        && dsp.dry_delay.buf_l.iter().all(|&v| v == 0.0)
                        && dsp.dry_delay.buf_r.iter().all(|&v| v == 0.0)
                        && dsp.pre_clip_history.buf_l.iter().all(|&v| v == 0.0)
                        && dsp.pre_clip_history.buf_r.iter().all(|&v| v == 0.0),
                    "sr={test_sr} os={os:?}: FIR or delay states retained non-zero residue after silence"
                );
            }
        }
    }

    #[test]
    fn test_clipper_oversampling_alignment_bypass_and_clipper_modes() {
        // 1. Exact integer impulse symmetry at 31 (2x) and 39 (4x) on both L and R
        for (os, expected_lat) in [(Oversampling::X2, 31_usize), (Oversampling::X4, 39_usize)] {
            let mut dsp = StereoPunchDsp::new(48000.0);
            let cfg = DspConfig {
                ratio: 1.0,
                auto_makeup: false,
                clipper_mode: ClipperMode::Bypass,
                oversampling: os,
                mix_pct: 100.0,
                ..DspConfig::default()
            };
            let mut imp_l = Vec::with_capacity(128);
            let mut imp_r = Vec::with_capacity(128);
            for i in 0..128 {
                let x = if i == 0 { 0.5_f32 } else { 0.0_f32 };
                let out = dsp.process_sample(x, -x, &cfg);
                imp_l.push(out.out_l);
                imp_r.push(out.out_r);
            }
            let pk_l = imp_l
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.abs().partial_cmp(&b.1.abs()).unwrap())
                .unwrap()
                .0;
            let pk_r = imp_r
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.abs().partial_cmp(&b.1.abs()).unwrap())
                .unwrap()
                .0;
            assert_eq!(pk_l, expected_lat, "L impulse peak mismatch for {:?}", os);
            assert_eq!(pk_r, expected_lat, "R impulse peak mismatch for {:?}", os);
            for d in 1..=expected_lat {
                assert!(
                    (imp_l[expected_lat - d] - imp_l[expected_lat + d]).abs() < 1.0e-6,
                    "L impulse asymmetry at offset {} for {:?}",
                    d,
                    os
                );
                assert!(
                    (imp_r[expected_lat - d] - imp_r[expected_lat + d]).abs() < 1.0e-6,
                    "R impulse asymmetry at offset {} for {:?}",
                    d,
                    os
                );
            }
        }

        // 2. Bit-exact delayed passthrough at Mix=0% and settled global Bypass,
        //    plus Mix=50% linear-phase flatness (20 Hz..18 kHz @ 48/96/192 kHz, 20 Hz..16 kHz @ 44.1 kHz)
        for &sr in &[44100.0_f32, 48000.0, 96000.0, 192000.0] {
            let test_freqs: &[f32] = if sr < 46000.0 {
                &[50.0, 200.0, 1000.0, 5000.0, 10000.0, 14000.0, 16000.0]
            } else {
                &[50.0, 200.0, 1000.0, 5000.0, 10000.0, 15000.0, 18000.0]
            };

            for os in [Oversampling::X2, Oversampling::X4] {
                let lat = os.latency_samples() as usize;

                // 2a. Mix = 0% bit-exact delayed dry path
                let mut dsp_dry = StereoPunchDsp::new(sr);
                let cfg_dry = DspConfig {
                    input_db: 12.0,
                    threshold_db: -30.0,
                    ratio: 10.0,
                    clipper_mode: ClipperMode::HardClip,
                    oversampling: os,
                    ceiling_db: -6.0,
                    mix_pct: 0.0,
                    ..DspConfig::default()
                };
                let mut history_l = Vec::with_capacity(256);
                let mut history_r = Vec::with_capacity(256);
                for i in 0..256 {
                    let s = 0.6 * (2.0 * std::f32::consts::PI * 333.0 * (i as f32) / sr).sin();
                    let dl = sanitize_sample(s);
                    let dr = sanitize_sample(-0.75 * s);
                    history_l.push(dl);
                    history_r.push(dr);
                    let out = dsp_dry.process_sample(s, -0.75 * s, &cfg_dry);
                    if i >= lat {
                        assert_eq!(out.out_l.to_bits(), history_l[i - lat].to_bits());
                        assert_eq!(out.out_r.to_bits(), history_r[i - lat].to_bits());
                    }
                }

                // 2b. Mix = 50% flatness within +-0.2 dB across passband (L and R)
                let amp = 0.25_f32; // -12 dBFS, below -6 dBFS SoftClip knee
                for &freq in test_freqs {
                    let mut dsp_mix = StereoPunchDsp::new(sr);
                    let cfg_mix = DspConfig {
                        ratio: 1.0,
                        auto_makeup: false,
                        clipper_mode: ClipperMode::SoftClip,
                        oversampling: os,
                        ceiling_db: 0.0,
                        mix_pct: 50.0,
                        ..DspConfig::default()
                    };
                    let settle = (lat * 4).max(256);
                    let measure = ((sr / freq).ceil() as usize * 8).max(512);
                    let mut sum_in_sq = 0.0_f64;
                    let mut sum_l_sq = 0.0_f64;
                    let mut sum_r_sq = 0.0_f64;
                    for i in 0..(settle + measure) {
                        let s = amp * (2.0 * std::f32::consts::PI * freq * (i as f32) / sr).sin();
                        let out = dsp_mix.process_sample(s, -s, &cfg_mix);
                        if i >= settle {
                            sum_in_sq += (s as f64) * (s as f64);
                            sum_l_sq += (out.out_l as f64) * (out.out_l as f64);
                            sum_r_sq += (out.out_r as f64) * (out.out_r as f64);
                        }
                    }
                    let dev_l_db = 10.0 * (sum_l_sq / sum_in_sq).log10();
                    let dev_r_db = 10.0 * (sum_r_sq / sum_in_sq).log10();
                    assert!(
                        dev_l_db.abs() <= 0.2 && dev_r_db.abs() <= 0.2,
                        "sr={sr} os={os:?} freq={freq}Hz Mix 50% comb/ripple > 0.2 dB: L={dev_l_db:+.3} dB R={dev_r_db:+.3} dB"
                    );
                }
            }
        }

        // 3. Click-free ClipperMode switches (Soft -> Hard -> Bypass -> Soft) in 2x and 4x,
        //    constant latency, and click-free global Bypass + unbypass FIR priming + Gain Match
        let sr = 48000.0_f32;
        for os in [Oversampling::X2, Oversampling::X4] {
            let lat = os.latency_samples() as usize;
            let mut dsp = StereoPunchDsp::new(sr);
            let mut cfg = DspConfig {
                input_db: 0.0,
                threshold_db: -24.0,
                ratio: 8.0,
                attack_ms: 15.0,
                release_ms: 80.0,
                auto_makeup: true,
                clipper_mode: ClipperMode::SoftClip,
                oversampling: os,
                ceiling_db: -3.0,
                mix_pct: 50.0,
                gain_match: true,
                bypass: false,
                ..DspConfig::default()
            };
            let w = 2.0 * std::f32::consts::PI * 250.0 / sr;
            let mut idx = 0_usize;

            // Converge Gain Match in active mode
            let mut in_sq_acc = 0.0_f64;
            let mut out_sq_acc = 0.0_f64;
            let mut prev_l = 0.0_f32;
            let mut prev_r = 0.0_f32;
            for n in 0..96000 {
                let s = 0.5 * (w * (idx as f32)).sin();
                let out = dsp.process_sample(s, -s, &cfg);
                if n >= 72000 {
                    in_sq_acc += (s as f64) * (s as f64);
                    out_sq_acc += (out.out_l as f64) * (out.out_l as f64);
                }
                prev_l = out.out_l;
                prev_r = out.out_r;
                idx += 1;
            }
            let gm_err_db = 10.0 * (out_sq_acc / in_sq_acc).log10();
            assert!(
                gm_err_db.abs() <= 1.0,
                "os={os:?}: Gain Match did not converge within 1.0 dB: {gm_err_db:+.2} dB"
            );

            // Switch ClipperMode Soft -> Hard -> Bypass -> Soft: constant latency & no click step
            let mut max_mode_step = 0.0_f32;
            for next_mode in [
                ClipperMode::HardClip,
                ClipperMode::Bypass,
                ClipperMode::SoftClip,
            ] {
                cfg.clipper_mode = next_mode;
                for _ in 0..1200 {
                    let s = 0.5 * (w * (idx as f32)).sin();
                    let out = dsp.process_sample(s, -s, &cfg);
                    assert_eq!(dsp.active_latency_samples(), lat as u32);
                    max_mode_step = max_mode_step
                        .max((out.out_l - prev_l).abs())
                        .max((out.out_r - prev_r).abs());
                    prev_l = out.out_l;
                    prev_r = out.out_r;
                    idx += 1;
                }
            }
            assert!(
                max_mode_step < 0.035,
                "os={os:?}: ClipperMode crossfade produced click step {max_mode_step:.5}"
            );

            // Engage global Bypass: delayed bit-exact passthrough, gr_db == 0.0, Gain Match frozen,
            // FIR reset once and prime counter armed to `lat`
            let frozen_gm = dsp.gm_gain_db;
            cfg.bypass = true;
            let mut dry_ring_l = Vec::new();
            let mut dry_ring_r = Vec::new();
            for n in 0..2400 {
                let s = 0.5 * (w * (idx as f32)).sin();
                let dl = sanitize_sample(s);
                let dr = sanitize_sample(-s);
                dry_ring_l.push(dl);
                dry_ring_r.push(dr);
                let out = dsp.process_sample(s, -s, &cfg);
                assert_eq!(out.gr_db, 0.0);
                assert!(!out.clipped);
                assert_eq!(out.gain_match_db.to_bits(), frozen_gm.to_bits());
                if n >= 800 {
                    assert!(dsp.bypass_settled);
                    assert_eq!(dsp.bypass_unbypass_prime_remaining, lat);
                    assert_eq!(out.out_l.to_bits(), dry_ring_l[n - lat].to_bits());
                    assert_eq!(out.out_r.to_bits(), dry_ring_r[n - lat].to_bits());
                }
                prev_l = out.out_l;
                prev_r = out.out_r;
                idx += 1;
            }

            // Disengage global Bypass: L-sample FIR priming + 10 ms linear ramp must be click-free
            // and keep Gain Match frozen throughout the priming window
            cfg.bypass = false;
            let mut max_unbypass_step = 0.0_f32;
            for n in 0..1000 {
                let s = 0.5 * (w * (idx as f32)).sin();
                let out = dsp.process_sample(s, -s, &cfg);
                if n < lat {
                    assert_eq!(
                        out.gain_match_db.to_bits(),
                        frozen_gm.to_bits(),
                        "Gain Match must stay frozen during unbypass FIR priming"
                    );
                }
                max_unbypass_step = max_unbypass_step
                    .max((out.out_l - prev_l).abs())
                    .max((out.out_r - prev_r).abs());
                prev_l = out.out_l;
                prev_r = out.out_r;
                idx += 1;
            }
            assert!(!dsp.bypass_settled);
            assert_eq!(dsp.bypass_unbypass_prime_remaining, 0);
            assert!(
                max_unbypass_step < 0.035,
                "os={os:?}: global unbypass with FIR priming produced click step {max_unbypass_step:.5}"
            );
        }

        // 4. Runtime factor switches (1x -> 2x -> 4x -> 2x -> 1x) while active (Mix 100% and 50%)
        //    must prewarm the FIR from live pre-clipper history and keep dry_delay continuous,
        //    matching continuously running reference instances bit-for-bit from sample 0 (no 31-39 spl dropout).
        let w_sw = 2.0 * std::f32::consts::PI * 440.0 / 48000.0;
        for mix_pct in [100.0_f32, 50.0_f32] {
            let mut dsp_sw = StereoPunchDsp::new(48000.0);
            let mut ref_1x = StereoPunchDsp::new(48000.0);
            let mut ref_2x = StereoPunchDsp::new(48000.0);
            let mut ref_4x = StereoPunchDsp::new(48000.0);
            let base_cfg = DspConfig {
                input_db: 4.0,
                threshold_db: -20.0,
                ratio: 4.0,
                eq_low_cut_hz: 60.0,
                eq_mid_cut_db: -3.0,
                eq_high_shelf_db: 2.0,
                clipper_mode: ClipperMode::SoftClip,
                ceiling_db: -2.0,
                mix_pct,
                bypass: false,
                ..DspConfig::default()
            };
            let cfg_1x = DspConfig {
                oversampling: Oversampling::Off,
                ..base_cfg
            };
            let cfg_2x = DspConfig {
                oversampling: Oversampling::X2,
                ..base_cfg
            };
            let cfg_4x = DspConfig {
                oversampling: Oversampling::X4,
                ..base_cfg
            };
            let mut cfg_sw = cfg_1x;
            let mut t = 0_usize;
            for os in [
                Oversampling::Off,
                Oversampling::X2,
                Oversampling::X4,
                Oversampling::X2,
                Oversampling::Off,
            ] {
                cfg_sw.oversampling = os;
                for k in 0..256 {
                    let s = 0.5 * (w_sw * (t as f32)).sin();
                    let out = dsp_sw.process_sample(s, -s, &cfg_sw);
                    let r1 = ref_1x.process_sample(s, -s, &cfg_1x);
                    let r2 = ref_2x.process_sample(s, -s, &cfg_2x);
                    let r4 = ref_4x.process_sample(s, -s, &cfg_4x);
                    let expected = match os {
                        Oversampling::Off => r1,
                        Oversampling::X2 => r2,
                        Oversampling::X4 => r4,
                    };
                    assert!(out.out_l.is_finite() && out.out_l.abs() <= SAFETY_CLAMP_LIMIT);
                    assert!(out.out_r.is_finite() && out.out_r.abs() <= SAFETY_CLAMP_LIMIT);
                    assert_eq!(dsp_sw.active_latency_samples(), os.latency_samples());
                    assert_eq!(
                        out.out_l.to_bits(),
                        expected.out_l.to_bits(),
                        "mix={mix_pct} os={os:?} k={k}: active live switch L diverged from continuous reference"
                    );
                    assert_eq!(
                        out.out_r.to_bits(),
                        expected.out_r.to_bits(),
                        "mix={mix_pct} os={os:?} k={k}: active live switch R diverged from continuous reference"
                    );
                    t += 1;
                }
            }
        }

        // Now settle global Bypass at 1x, then switch 1x -> 2x -> 4x -> 1x while bypassed:
        // output must match historical sanitized input bit-for-bit from sample k=0 (zero silence hole).
        let mut dsp_byp = StereoPunchDsp::new(48000.0);
        let mut cfg_byp = DspConfig {
            threshold_db: -20.0,
            ratio: 4.0,
            clipper_mode: ClipperMode::SoftClip,
            mix_pct: 50.0,
            oversampling: Oversampling::Off,
            bypass: true,
            ..DspConfig::default()
        };
        let mut full_in_l = Vec::new();
        let mut full_in_r = Vec::new();
        for t in 0..1000_usize {
            let s = 0.5 * (w_sw * (t as f32)).sin();
            full_in_l.push(sanitize_sample(s));
            full_in_r.push(sanitize_sample(-s));
            dsp_byp.process_sample(s, -s, &cfg_byp);
        }
        assert!(dsp_byp.bypass_settled);
        for os in [
            Oversampling::X2,
            Oversampling::X4,
            Oversampling::Off,
        ] {
            cfg_byp.oversampling = os;
            let lat = os.latency_samples() as usize;
            for k in 0..128 {
                let t = full_in_l.len();
                let s = 0.5 * (w_sw * (t as f32)).sin();
                full_in_l.push(sanitize_sample(s));
                full_in_r.push(sanitize_sample(-s));
                let out = dsp_byp.process_sample(s, -s, &cfg_byp);
                assert_eq!(out.gr_db, 0.0);
                assert!(!out.clipped);
                assert!(dsp_byp.bypass_settled);
                assert_eq!(dsp_byp.bypass_unbypass_prime_remaining, lat);
                assert_eq!(
                    out.out_l.to_bits(),
                    full_in_l[t - lat].to_bits(),
                    "bypass switch os={os:?} k={k}: dry delay dropout detected on L"
                );
                assert_eq!(
                    out.out_r.to_bits(),
                    full_in_r[t - lat].to_bits(),
                    "bypass switch os={os:?} k={k}: dry delay dropout detected on R"
                );
            }
        }

        // 5. Switching oversampling factor during the unbypass FIR-priming window (mid-window
        //    and on the exact final boundary sample where bypass_wet is still 0.0) must re-arm
        //    full L_new priming instead of starting the 10 ms soft-bypass ramp on an empty FIR.
        for (start_os, switch_os, pre_switch_samples) in [
            (Oversampling::X2, Oversampling::X4, 10_usize),
            (
                Oversampling::X2,
                Oversampling::X4,
                Oversampling::X2.latency_samples() as usize,
            ),
            (Oversampling::X4, Oversampling::X2, 12_usize),
            (Oversampling::X4, Oversampling::Off, 10_usize),
        ] {
            let mut dsp_p = StereoPunchDsp::new(48000.0);
            let mut cfg_p = DspConfig {
                input_db: 4.0,
                threshold_db: -20.0,
                ratio: 4.0,
                clipper_mode: ClipperMode::SoftClip,
                ceiling_db: -2.0,
                mix_pct: 100.0,
                gain_match: true,
                oversampling: start_os,
                bypass: false,
                ..DspConfig::default()
            };
            let mut hist_l = Vec::new();
            let mut hist_r = Vec::new();
            // Active warm-up so Gain Match settles at a non-zero trim
            for _ in 0..8000 {
                let t = hist_l.len();
                let s = 0.5 * (w_sw * (t as f32)).sin();
                hist_l.push(sanitize_sample(s));
                hist_r.push(sanitize_sample(-s));
                dsp_p.process_sample(s, -s, &cfg_p);
            }
            // Engage global Bypass and settle
            cfg_p.bypass = true;
            for _ in 0..1200 {
                let t = hist_l.len();
                let s = 0.5 * (w_sw * (t as f32)).sin();
                hist_l.push(sanitize_sample(s));
                hist_r.push(sanitize_sample(-s));
                dsp_p.process_sample(s, -s, &cfg_p);
            }
            assert!(dsp_p.bypass_settled);
            let frozen_gm = dsp_p.gm_gain_db;
            let start_lat = start_os.latency_samples() as usize;
            assert_eq!(dsp_p.bypass_unbypass_prime_remaining, start_lat);

            // Disengage bypass and advance `pre_switch_samples` within the priming window
            cfg_p.bypass = false;
            for k in 0..pre_switch_samples {
                let t = hist_l.len();
                let s = 0.5 * (w_sw * (t as f32)).sin();
                hist_l.push(sanitize_sample(s));
                hist_r.push(sanitize_sample(-s));
                let out = dsp_p.process_sample(s, -s, &cfg_p);
                assert_eq!(dsp_p.bypass_wet, 0.0);
                assert_eq!(out.gain_match_db.to_bits(), frozen_gm.to_bits());
                assert_eq!(out.out_l.to_bits(), hist_l[t - start_lat].to_bits());
                assert_eq!(out.out_r.to_bits(), hist_r[t - start_lat].to_bits());
                assert_eq!(
                    dsp_p.bypass_unbypass_prime_remaining,
                    start_lat - 1 - k
                );
            }
            assert!(!dsp_p.bypass_settled);
            assert_eq!(dsp_p.bypass_wet, 0.0);

            // Switch oversampling mid-priming
            cfg_p.oversampling = switch_os;
            let new_lat = switch_os.latency_samples() as usize;
            let mut prev_l = 0.0_f32;
            let mut prev_r = 0.0_f32;
            let mut max_ramp_step = 0.0_f32;
            for k in 0..1000 {
                let t = hist_l.len();
                let s = 0.5 * (w_sw * (t as f32)).sin();
                hist_l.push(sanitize_sample(s));
                hist_r.push(sanitize_sample(-s));
                let out = dsp_p.process_sample(s, -s, &cfg_p);
                if k < new_lat {
                    assert_eq!(
                        dsp_p.bypass_unbypass_prime_remaining,
                        new_lat - 1 - k,
                        "start={start_os:?} switch={switch_os:?} pre={pre_switch_samples} k={k}: priming counter was not re-armed"
                    );
                    assert_eq!(
                        dsp_p.bypass_wet, 0.0,
                        "start={start_os:?} switch={switch_os:?} k={k}: bypass_wet ramped before FIR primed"
                    );
                    assert_eq!(out.gain_match_db.to_bits(), frozen_gm.to_bits());
                    assert!(!out.clipped);
                    assert_eq!(out.out_l.to_bits(), hist_l[t - new_lat].to_bits());
                    assert_eq!(out.out_r.to_bits(), hist_r[t - new_lat].to_bits());
                } else {
                    if k == new_lat {
                        assert!(
                            dsp_p.bypass_wet > 0.0,
                            "start={start_os:?} switch={switch_os:?}: bypass_wet did not start ramping after priming"
                        );
                    }
                    // Measure ramp smoothness strictly after the one-sample latency-change index (k == 0)
                    if k > 0 {
                        max_ramp_step = max_ramp_step
                            .max((out.out_l - prev_l).abs())
                            .max((out.out_r - prev_r).abs());
                    }
                }
                prev_l = out.out_l;
                prev_r = out.out_r;
            }
            assert_eq!(dsp_p.bypass_wet, 1.0);
            assert_eq!(dsp_p.bypass_unbypass_prime_remaining, 0);
            assert!(
                max_ramp_step < 0.035,
                "start={start_os:?} switch={switch_os:?} pre={pre_switch_samples}: mid-priming switch ramp click step {max_ramp_step:.5}"
            );
        }
    }

    #[test]
    fn test_clipper_oversampling_vst3_and_clap_latency_reporting() {
        use nih_plug::prelude::Vst3Plugin;
        use nih_plug::wrapper::clap::{
            clap_host, clap_plugin, clap_plugin_factory, CLAP_PLUGIN_FACTORY_ID, CLAP_VERSION,
        };
        use nih_plug::wrapper::vst3::vst3_sys::base::{kResultOk, IPluginBase, IPluginFactory};
        use nih_plug::wrapper::vst3::vst3_sys::vst::{
            IAudioProcessor, IComponent, IEditController, ParameterInfo, ProcessModes,
            ProcessSetup, SymbolicSampleSizes,
        };
        use nih_plug::wrapper::vst3::vst3_sys::{ComInterface, VstPtr, IID};
        use vst3_test_mocks::{stream_to_bytes, to_shared_stream, MockVst3Stream};

        #[repr(C)]
        struct TestClapPluginLatency {
            get: Option<unsafe extern "C" fn(plugin: *const clap_plugin) -> u32>,
        }

        // 1. VST3 latency reporting across init, state load, ClipperMode/Bypass toggles, and live param changes
        unsafe {
            let factory =
                VstPtr::<dyn IPluginFactory>::owned(super::vst3::GetPluginFactory() as *mut *mut _)
                    .unwrap();
            let cid = IID {
                data: OmorePunch::PLATFORM_VST3_CLASS_ID,
            };
            let mut raw = std::ptr::null_mut();
            assert_eq!(
                factory.create_instance(&cid, &<dyn IComponent>::IID, &mut raw),
                kResultOk
            );
            let comp = VstPtr::<dyn IComponent>::owned(raw as *mut *mut _).unwrap();
            let edit = comp.cast::<dyn IEditController>().unwrap();
            let proc_if = comp.cast::<dyn IAudioProcessor>().unwrap();
            assert_eq!(comp.initialize(std::ptr::null_mut()), kResultOk);

            let mut os_id = None;
            let mut clip_id = None;
            let mut bypass_id = None;
            for idx in 0..edit.get_parameter_count() {
                let mut info: ParameterInfo = std::mem::zeroed();
                assert_eq!(edit.get_parameter_info(idx, &mut info), kResultOk);
                let end = info.title.iter().position(|&c| c == 0).unwrap_or(128);
                let utf16: Vec<u16> = info.title[..end].iter().map(|&c| c as u16).collect();
                let title = String::from_utf16_lossy(&utf16);
                match title.as_str() {
                    "Oversampling" => os_id = Some(info.id),
                    "Clipper Mode" => clip_id = Some(info.id),
                    "Bypass" => bypass_id = Some(info.id),
                    _ => {}
                }
            }
            let os_id = os_id.expect("VST3 Oversampling parameter missing");
            let clip_id = clip_id.expect("VST3 Clipper Mode parameter missing");
            let bypass_id = bypass_id.expect("VST3 Bypass parameter missing");

            let mut arr_in: u64 = 3;
            let mut arr_out: u64 = 3;
            assert_eq!(
                proc_if.set_bus_arrangements(&mut arr_in, 1, &mut arr_out, 1),
                kResultOk
            );
            let setup = ProcessSetup {
                process_mode: ProcessModes::kRealtime as i32,
                symbolic_sample_size: SymbolicSampleSizes::kSample32 as i32,
                max_samples_per_block: 128,
                sample_rate: 48000.0,
            };
            assert_eq!(proc_if.setup_processing(&setup), kResultOk);
            assert_eq!(comp.set_active(1), kResultOk);
            assert_eq!(proc_if.set_processing(1), kResultOk);

            // Default 1x -> 0 samples latency
            assert_eq!(proc_if.get_latency_samples(), 0);

            // Capture baseline state JSON and load 2x / 4x states
            let base_stream = MockVst3Stream::new_empty();
            assert_eq!(comp.get_state(to_shared_stream(&base_stream)), kResultOk);
            let base_json =
                String::from_utf8(stream_to_bytes(&base_stream)).expect("UTF-8 VST3 state");
            assert!(base_json.contains("\"oversampling\":{\"string\":\"1x\"}"));

            let json_2x = base_json.replace(
                "\"oversampling\":{\"string\":\"1x\"}",
                "\"oversampling\":{\"string\":\"2x\"}",
            );
            let stream_2x = MockVst3Stream::from_bytes(json_2x.into_bytes());
            assert_eq!(comp.set_state(to_shared_stream(&stream_2x)), kResultOk);
            assert_eq!(proc_if.get_latency_samples(), OS_LATENCY_2X);

            let json_4x = base_json.replace(
                "\"oversampling\":{\"string\":\"1x\"}",
                "\"oversampling\":{\"string\":\"4x\"}",
            );
            let stream_4x = MockVst3Stream::from_bytes(json_4x.into_bytes());
            assert_eq!(comp.set_state(to_shared_stream(&stream_4x)), kResultOk);
            assert_eq!(proc_if.get_latency_samples(), OS_LATENCY_4X);

            // Toggling Clipper Mode (HardClip / Bypass) and global Bypass must keep latency constant at 39
            let zeros = vec![0.0_f32; 128];
            for (param_id, val) in [
                (clip_id, 0.5),
                (clip_id, 1.0),
                (bypass_id, 1.0),
                (bypass_id, 0.0),
            ] {
                assert_eq!(proc_if.set_processing(0), kResultOk);
                assert_eq!(edit.set_param_normalized(param_id, val), kResultOk);
                assert!((edit.get_param_normalized(param_id) - val).abs() < 1e-6);
                assert_eq!(proc_if.set_processing(1), kResultOk);
                process_vst3_stereo_block(&proc_if, &zeros, &zeros);
                assert_eq!(proc_if.get_latency_samples(), OS_LATENCY_4X);
            }

            // Parameter switch back to 1x updates host latency to 0 on next process block
            assert_eq!(proc_if.set_processing(0), kResultOk);
            assert_eq!(edit.set_param_normalized(os_id, 0.0), kResultOk);
            assert!((edit.get_param_normalized(os_id) - 0.0).abs() < 1e-6);
            assert_eq!(proc_if.set_processing(1), kResultOk);
            process_vst3_stereo_block(&proc_if, &zeros, &zeros);
            assert_eq!(proc_if.get_latency_samples(), 0);

            assert_eq!(proc_if.set_processing(0), kResultOk);
            assert_eq!(comp.set_active(0), kResultOk);
            assert_eq!(comp.terminate(), kResultOk);
        }

        // 2. CLAP latency reporting via clap.latency across init, 2x/4x state loads, and legacy state
        #[repr(C)]
        struct TestClapHostLatency {
            changed: Option<unsafe extern "C" fn(host: *const clap_host)>,
        }
        unsafe extern "C" fn test_clap_host_latency_changed(host: *const clap_host) {
            if !host.is_null() && !(*host).host_data.is_null() {
                let counter = &*((*host).host_data as *const AtomicU32);
                counter.fetch_add(1, Ordering::SeqCst);
            }
        }
        static TEST_CLAP_HOST_LATENCY: TestClapHostLatency = TestClapHostLatency {
            changed: Some(test_clap_host_latency_changed),
        };
        unsafe extern "C" fn test_clap_host_get_ext_latency(
            _host: *const clap_host,
            id: *const std::ffi::c_char,
        ) -> *const std::ffi::c_void {
            if !id.is_null() && std::ffi::CStr::from_ptr(id) == c"clap.latency" {
                &TEST_CLAP_HOST_LATENCY as *const TestClapHostLatency as *const std::ffi::c_void
            } else {
                std::ptr::null()
            }
        }

        let latency_changed_calls = AtomicU32::new(0);
        let host_name = b"OversamplingClapHost\0";
        let host = clap_host {
            clap_version: CLAP_VERSION,
            host_data: &latency_changed_calls as *const AtomicU32 as *mut std::ffi::c_void,
            name: host_name.as_ptr() as *const std::ffi::c_char,
            vendor: std::ptr::null(),
            url: std::ptr::null(),
            version: std::ptr::null(),
            get_extension: Some(test_clap_host_get_ext_latency),
            request_restart: Some(test_clap_host_noop),
            request_process: Some(test_clap_host_noop),
            request_callback: Some(test_clap_host_noop),
        };

        unsafe {
            assert!((super::clap::clap_entry.init.unwrap())(std::ptr::null()));
            let factory = (super::clap::clap_entry.get_factory.unwrap())(
                CLAP_PLUGIN_FACTORY_ID.as_ptr(),
            ) as *const clap_plugin_factory;
            let desc = ((*factory).get_plugin_descriptor.unwrap())(factory, 0);
            let plugin = ((*factory).create_plugin.unwrap())(factory, &host, (*desc).id);
            assert!(((*plugin).init.unwrap())(plugin));

            let latency_ext = ((*plugin).get_extension.unwrap())(
                plugin,
                c"clap.latency".as_ptr(),
            ) as *const TestClapPluginLatency;
            let state_ext = ((*plugin).get_extension.unwrap())(
                plugin,
                c"clap.state".as_ptr(),
            ) as *const super::clap::ClapPluginState;
            assert!(!latency_ext.is_null() && !state_ext.is_null());

            assert!(((*plugin).activate.unwrap())(plugin, 48000.0, 64, 512));
            let get_latency = (*latency_ext).get.unwrap();
            assert_eq!(get_latency(plugin), 0);

            // Save current state to obtain exact JSON format
            let mut saved = ClapWriteBuffer { bytes: Vec::new() };
            let ostream = TestClapOStream {
                ctx: &mut saved as *mut ClapWriteBuffer as *mut std::ffi::c_void,
                write: Some(test_clap_ostream_write),
            };
            assert!(((*state_ext).save.unwrap())(
                plugin,
                &ostream as *const TestClapOStream as *const std::ffi::c_void
            ));
            let base_str = std::str::from_utf8(&saved.bytes[8..]).unwrap().to_string();
            assert!(base_str.contains("\"oversampling\":{\"string\":\"1x\"}"));

            let load_json = |json: &str| {
                let chunk = encode_clap_state_chunk(json.as_bytes());
                let mut cursor = ClapReadCursor {
                    bytes: &chunk,
                    pos: 0,
                };
                let istream = TestClapIStream {
                    ctx: &mut cursor as *mut ClapReadCursor<'_> as *mut std::ffi::c_void,
                    read: Some(test_clap_istream_read),
                };
                assert!(((*state_ext).load.unwrap())(
                    plugin,
                    &istream as *const TestClapIStream as *const std::ffi::c_void
                ));
            };

            load_json(&base_str.replace(
                "\"oversampling\":{\"string\":\"1x\"}",
                "\"oversampling\":{\"string\":\"2x\"}",
            ));
            assert_eq!(get_latency(plugin), OS_LATENCY_2X);

            load_json(&base_str.replace(
                "\"oversampling\":{\"string\":\"1x\"}",
                "\"oversampling\":{\"string\":\"4x\"}",
            ));
            assert_eq!(get_latency(plugin), OS_LATENCY_4X);

            // Legacy state missing "oversampling" falls back to 1x -> 0 samples latency
            let legacy = base_str
                .replace("\"oversampling\":{\"string\":\"1x\"},", "")
                .replace(",\"oversampling\":{\"string\":\"1x\"}", "");
            assert!(!legacy.contains("\"oversampling\""));
            load_json(&legacy);
            assert_eq!(get_latency(plugin), 0);

            ((*plugin).deactivate.unwrap())(plugin);
            ((*plugin).destroy.unwrap())(plugin);
        }
    }
}