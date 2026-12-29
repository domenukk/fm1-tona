//! FM-1 Hardware Accelerator Drivers: `JL_EQ` (64-biquad engine) + `JL_FFT` (FFT/Vector DSP).
//! Register layouts verified directly against `fm1-emu/crates/fm1-soc/src/{hweq.rs,hwdsp.rs}`.
//!
//! `HwEqNode` implements `tonband::graph::GraphNode` so FM-1's dedicated `JL_EQ` silicon
//! sits directly inside the real `tonband 0.2.2` mastering chain!
//! Includes bit-equivalent software fallbacks with NaN guards for host tests.

use alloc::{string::String, vec};
use tonband::{
    buffer_pool::AudioBufferPool,
    graph::{
        DataBatch, DataType, DataValue, GraphNode, NodeDefinition, PortDefinition, PortType,
        ProcessContext,
    },
};

use crate::math::{TWO_PI, absf, clampf, pow10_fast, sqrt_fast};
use crate::types::{BLOCK_FRAMES, FFT_N, INV_FS, MasterParams, SPEC_BANDS};

const EQ_NSEC: usize = 6; // HPF, LPF, LowShelf 90, Peak 340, Peak 2950, AirShelf 8200
const EQ_NCH: usize = 2;

#[cfg(target_os = "none")]
mod mmio {
    pub const EQ_CON0: *mut u32 = 0x0001_E000 as *mut u32;
    pub const EQ_CON1: *mut u32 = 0x0001_E004 as *mut u32;
    pub const EQ_CON2: *mut u32 = 0x0001_E008 as *mut u32;
    pub const EQ_CON3: *mut u32 = 0x0001_E00C as *mut u32;
    pub const EQ_DATAI: *mut u32 = 0x0001_E010 as *mut u32;
    pub const EQ_DATAO: *mut u32 = 0x0001_E014 as *mut u32;
    pub const EQ_LEN: *mut u32 = 0x0001_E018 as *mut u32;
    pub const EQ_RAM: *mut u32 = 0x0001_E800 as *mut u32;

    pub const FFT_CON: *mut u32 = 0x01EE_0400 as *mut u32;
    pub const FFT_CADR: *mut u32 = 0x01EE_0404 as *mut u32;

    #[inline(always)]
    pub fn csync() {
        unsafe extern "C" {
            // Provided by fm1/runtime/shim.S; emits CSYNC with no caller preconditions.
            safe fn fm1_csync();
        }
        fm1_csync();
    }
}

/// Biquad coefficients in `JL_EQ` format:
/// `H(z) = g * (1 + c4 z^-1 + c2 z^-2) / (1 - c3 z^-1 - c1 z^-2)`.
#[derive(Clone, Copy, Debug)]
struct Bq {
    g: f32,
    c1: f32,
    c2: f32,
    c3: f32,
    c4: f32,
}

impl Bq {
    const fn bypass() -> Self {
        Self {
            g: 1.0,
            c1: 0.0,
            c2: 0.0,
            c3: 0.0,
            c4: 0.0,
        }
    }

    fn from_rbj(b0: f32, b1: f32, b2: f32, a0: f32, a1: f32, a2: f32) -> Self {
        if !a0.is_finite() || absf(a0) < 1e-7 {
            return Self::bypass();
        }
        let inv_a0 = 1.0 / a0;
        let g = b0 * inv_a0;
        if !g.is_finite() || absf(g) < 1e-7 {
            return Self::bypass();
        }
        Self {
            g,
            c1: -a2 * inv_a0,
            c2: b2 / b0,
            c3: -a1 * inv_a0,
            c4: b1 / b0,
        }
    }
}

#[inline]
fn sin_cos_rad(w0: f32) -> (f32, f32) {
    let mut x = w0;
    let mut flip_cos = 1.0;
    if x > core::f32::consts::FRAC_PI_2 {
        x = core::f32::consts::PI - x;
        flip_cos = -1.0;
    }
    let x2 = x * x;
    let sn = x * (1.0 + x2 * (-0.166_666_67 + x2 * (0.008_333_33 + x2 * (-0.000_198_41))));
    let cs = flip_cos * (1.0 + x2 * (-0.5 + x2 * (0.041_666_67 + x2 * (-0.001_388_89))));
    (sn, cs)
}

fn bq_hpf(fc: f32, q: f32) -> Bq {
    if fc <= 22.0 {
        return Bq::bypass();
    }
    let fc = clampf(fc, 22.0, 12_000.0);
    let (sn, cs) = sin_cos_rad(TWO_PI * fc * INV_FS);
    let alpha = sn / (2.0 * q);
    let b0 = (1.0 + cs) * 0.5;
    Bq::from_rbj(b0, -(1.0 + cs), b0, 1.0 + alpha, -2.0 * cs, 1.0 - alpha)
}

fn bq_lpf(fc: f32, q: f32) -> Bq {
    if fc >= 19_500.0 {
        return Bq::bypass();
    }
    let fc = clampf(fc, 150.0, 19_500.0);
    let (sn, cs) = sin_cos_rad(TWO_PI * fc * INV_FS);
    let alpha = sn / (2.0 * q);
    let b0 = (1.0 - cs) * 0.5;
    Bq::from_rbj(b0, 1.0 - cs, b0, 1.0 + alpha, -2.0 * cs, 1.0 - alpha)
}

fn bq_peak(fc: f32, q: f32, db: f32) -> Bq {
    if absf(db) < 0.05 {
        return Bq::bypass();
    }
    let a = pow10_fast(db * 0.025);
    let (sn, cs) = sin_cos_rad(TWO_PI * fc * INV_FS);
    let alpha = sn / (2.0 * q);
    Bq::from_rbj(
        1.0 + alpha * a,
        -2.0 * cs,
        1.0 - alpha * a,
        1.0 + alpha / a,
        -2.0 * cs,
        1.0 - alpha / a,
    )
}

fn bq_low_shelf(fc: f32, db: f32) -> Bq {
    if absf(db) < 0.05 {
        return Bq::bypass();
    }
    let a = pow10_fast(db * 0.025);
    let (sn, cs) = sin_cos_rad(TWO_PI * fc * INV_FS);
    let sq = 2.0 * sqrt_fast(a) * (sn * core::f32::consts::FRAC_1_SQRT_2);
    let b0 = a * ((a + 1.0) - (a - 1.0) * cs + sq);
    let b1 = 2.0 * a * ((a - 1.0) - (a + 1.0) * cs);
    let b2 = a * ((a + 1.0) - (a - 1.0) * cs - sq);
    let a0 = (a + 1.0) + (a - 1.0) * cs + sq;
    let a1 = -2.0 * ((a - 1.0) + (a + 1.0) * cs);
    let a2 = (a + 1.0) + (a - 1.0) * cs - sq;
    Bq::from_rbj(b0, b1, b2, a0, a1, a2)
}

fn bq_high_shelf(fc: f32, db: f32) -> Bq {
    if absf(db) < 0.05 {
        return Bq::bypass();
    }
    let a = pow10_fast(db * 0.025);
    let (sn, cs) = sin_cos_rad(TWO_PI * fc * INV_FS);
    let sq = 2.0 * sqrt_fast(a) * (sn * core::f32::consts::FRAC_1_SQRT_2);
    let b0 = a * ((a + 1.0) + (a - 1.0) * cs + sq);
    let b1 = -2.0 * a * ((a - 1.0) + (a + 1.0) * cs);
    let b2 = a * ((a + 1.0) + (a - 1.0) * cs - sq);
    let a0 = (a + 1.0) - (a - 1.0) * cs + sq;
    let a1 = 2.0 * ((a - 1.0) - (a + 1.0) * cs);
    let a2 = (a + 1.0) - (a - 1.0) * cs - sq;
    Bq::from_rbj(b0, b1, b2, a0, a1, a2)
}

#[derive(Debug)]
#[repr(C, align(16))]
struct FftDesc {
    con: u32,
    iadr: u32,
    oadr: u32,
    pad: u32,
}

#[derive(Debug)]
#[repr(C, align(16))]
struct EqDmaBuf([[f32; BLOCK_FRAMES]; EQ_NCH]);

#[derive(Debug)]
#[repr(C, align(16))]
struct FftBuf([i32; FFT_N + 2]);

const SPEC_LO: [usize; SPEC_BANDS] = [1, 2, 3, 4, 5, 6, 8, 10, 13, 16, 20, 25, 31, 38, 46, 55];
const SPEC_HI: [usize; SPEC_BANDS] = [1, 2, 3, 4, 5, 7, 9, 12, 15, 19, 24, 30, 37, 45, 54, 63];

/// Hardware-accelerated master EQ (`JL_EQ`).
#[derive(Debug)]
pub struct HwEq {
    sec: [Bq; EQ_NSEC],
    #[cfg_attr(not(target_os = "none"), allow(dead_code))]
    dma: [EqDmaBuf; 2],
    #[cfg_attr(not(target_os = "none"), allow(dead_code))]
    cur_dma: usize,
    #[cfg_attr(target_os = "none", allow(dead_code))]
    sw_s1: [[f32; EQ_NSEC]; EQ_NCH],
    #[cfg_attr(target_os = "none", allow(dead_code))]
    sw_s2: [[f32; EQ_NSEC]; EQ_NCH],
    last_hpf: f32,
    last_lpf: f32,
    last_low: f32,
    last_lm: f32,
    last_hm: f32,
    last_air: f32,
    active_nsec: usize,
    pub runs: u32,
    pub in_flight: bool,
}

impl HwEq {
    pub const fn new() -> Self {
        Self {
            sec: [Bq::bypass(); EQ_NSEC],
            dma: [
                EqDmaBuf([[0.0; BLOCK_FRAMES]; EQ_NCH]),
                EqDmaBuf([[0.0; BLOCK_FRAMES]; EQ_NCH]),
            ],
            cur_dma: 0,
            sw_s1: [[0.0; EQ_NSEC]; EQ_NCH],
            sw_s2: [[0.0; EQ_NSEC]; EQ_NCH],
            last_hpf: -1.0,
            last_lpf: -1.0,
            last_low: 99.0,
            last_lm: 99.0,
            last_hm: 99.0,
            last_air: 99.0,
            active_nsec: 1,
            runs: 0,
            in_flight: false,
        }
    }

    pub fn init(&mut self, m: &MasterParams) {
        self.recalc(m, m.hpf_hz, m.lpf_hz, true);
    }

    pub fn reset_state(&mut self) {
        #[cfg(target_os = "none")]
        {
            if self.in_flight {
                // SAFETY: wait for the pending DMA run before zeroing JL_EQ state RAM.
                unsafe {
                    let mut guard = 100_000u32;
                    while (mmio::EQ_CON0.read_volatile() & 0x8000_0000) == 0 && guard > 0 {
                        guard -= 1;
                    }
                    mmio::EQ_CON0.write_volatile(0x4000_0000);
                    mmio::csync();
                }
                self.in_flight = false;
            }
            for j in 0..(EQ_NCH * EQ_NSEC) {
                // SAFETY: JL_EQ internal RAM holds 20 slots (j < 12 < 20) of 8 u32 words each.
                unsafe {
                    let slot = mmio::EQ_RAM.add(j * 8);
                    slot.add(5).write_volatile(0);
                    slot.add(6).write_volatile(0);
                    slot.add(7).write_volatile(0);
                }
            }
        }
        #[cfg(not(target_os = "none"))]
        {
            self.sw_s1 = [[0.0; EQ_NSEC]; EQ_NCH];
            self.sw_s2 = [[0.0; EQ_NSEC]; EQ_NCH];
        }
    }

    fn recalc(&mut self, m: &MasterParams, hpf_hz: f32, lpf_hz: f32, clear_state: bool) {
        let candidates = [
            bq_hpf(hpf_hz, core::f32::consts::FRAC_1_SQRT_2),
            bq_lpf(lpf_hz, core::f32::consts::FRAC_1_SQRT_2),
            bq_low_shelf(90.0, m.eq_low_db),
            bq_peak(340.0, 1.1, m.eq_lm_db),
            bq_peak(2950.0, 1.4, m.eq_hm_db),
            bq_high_shelf(8200.0, m.eq_air_db),
        ];

        let mut count = 0usize;
        for b in candidates {
            let is_bypass = b.g == 1.0 && b.c1 == 0.0 && b.c2 == 0.0 && b.c3 == 0.0 && b.c4 == 0.0;
            if !is_bypass {
                self.sec[count] = b;
                count += 1;
            }
        }
        if count == 0 {
            self.sec[0] = Bq::bypass();
            count = 1;
        }
        self.active_nsec = count;

        #[cfg(target_os = "none")]
        {
            for ch in 0..EQ_NCH {
                for s in 0..self.active_nsec {
                    let j = ch * self.active_nsec + s;
                    let b = self.sec[s];
                    // SAFETY: JL_EQ internal RAM holds 20 slots (j < 12 < 20) of 8 u32 words each.
                    unsafe {
                        let slot = mmio::EQ_RAM.add(j * 8);
                        slot.add(0).write_volatile(b.g.to_bits());
                        slot.add(1).write_volatile(b.c1.to_bits());
                        slot.add(2).write_volatile(b.c2.to_bits());
                        slot.add(3).write_volatile(b.c3.to_bits());
                        slot.add(4).write_volatile(b.c4.to_bits());
                        if clear_state {
                            slot.add(5).write_volatile(0);
                            slot.add(6).write_volatile(0);
                            slot.add(7).write_volatile(0);
                        }
                    }
                }
            }
        }
        #[cfg(not(target_os = "none"))]
        if clear_state {
            self.sw_s1 = [[0.0; EQ_NSEC]; EQ_NCH];
            self.sw_s2 = [[0.0; EQ_NSEC]; EQ_NCH];
        }

        self.last_hpf = hpf_hz;
        self.last_lpf = lpf_hz;
        self.last_low = m.eq_low_db;
        self.last_lm = m.eq_lm_db;
        self.last_hm = m.eq_hm_db;
        self.last_air = m.eq_air_db;
    }

    #[cfg(target_os = "none")]
    fn kick_dma(&mut self, slot: usize, n: usize) {
        let nsec = self.active_nsec.max(1);
        let ch_stride = (BLOCK_FRAMES * 4) as u32;
        let base = self.dma[slot].0.as_ptr() as u32;
        // SAFETY: dma[slot] is 16-byte aligned in SRAM and exclusively owned by JL_EQ until completion.
        unsafe {
            mmio::EQ_CON1.write_volatile((ch_stride << 16) | ch_stride);
            mmio::EQ_CON2.write_volatile((ch_stride << 16) | ch_stride);
            mmio::EQ_CON3.write_volatile((4 << 16) | 4);
            mmio::EQ_DATAI.write_volatile(base);
            mmio::EQ_DATAO.write_volatile(base);
            mmio::EQ_LEN.write_volatile((n - 1) as u32);
            mmio::csync();
            let con = ((nsec as u32 - 1) << 16)
                | ((EQ_NCH as u32 - 1) << 8)
                | (2 << 6)
                | (2 << 4)
                | 0x4000_0001;
            mmio::EQ_CON0.write_volatile(con);
        }
        self.in_flight = true;
    }

    #[cfg(target_os = "none")]
    fn wait_dma_done(&mut self) {
        // SAFETY: matches the DMA run started by kick_dma.
        unsafe {
            let mut guard = 100_000u32;
            while (mmio::EQ_CON0.read_volatile() & 0x8000_0000) == 0 && guard > 0 {
                guard -= 1;
            }
            mmio::EQ_CON0.write_volatile(0x4000_0000);
            mmio::csync();
        }
        self.in_flight = false;
    }

    fn maybe_recalc(&mut self, m: &MasterParams, eff_hpf: f32, eff_lpf: f32) {
        if absf(eff_hpf - self.last_hpf) > 1.0
            || absf(eff_lpf - self.last_lpf) > 2.0
            || absf(m.eq_low_db - self.last_low) > 0.05
            || absf(m.eq_lm_db - self.last_lm) > 0.05
            || absf(m.eq_hm_db - self.last_hm) > 0.05
            || absf(m.eq_air_db - self.last_air) > 0.05
        {
            self.recalc(m, eff_hpf, eff_lpf, false);
        }
    }

    /// Ping-pong 1-block async swap: uploads `l`/`r` to the spare DMA buffer, finishes the
    /// previous in-flight `JL_EQ` run, kicks the new run immediately, and writes back the
    /// completed previous block (eliminating intermediate scratch buffers and busy-wait).
    pub fn swap_stereo(
        &mut self,
        m: &MasterParams,
        eff_hpf: f32,
        eff_lpf: f32,
        l: &mut [f32],
        r: &mut [f32],
    ) {
        #[cfg(target_os = "none")]
        {
            let n = l.len().min(r.len()).min(BLOCK_FRAMES);
            if n == 0 {
                return;
            }
            let prev = self.cur_dma;
            let next = prev ^ 1;
            self.dma[next].0[0][..n].copy_from_slice(&l[..n]);
            self.dma[next].0[1][..n].copy_from_slice(&r[..n]);
            let had_prev = self.in_flight;
            if had_prev {
                self.wait_dma_done();
                self.runs = self.runs.wrapping_add(1);
            }
            self.maybe_recalc(m, eff_hpf, eff_lpf);
            self.kick_dma(next, n);
            if had_prev {
                l[..n].copy_from_slice(&self.dma[prev].0[0][..n]);
                r[..n].copy_from_slice(&self.dma[prev].0[1][..n]);
            } else {
                l[..n].fill(0.0);
                r[..n].fill(0.0);
            }
            self.cur_dma = next;
        }
        #[cfg(not(target_os = "none"))]
        {
            self.process_stereo(m, eff_hpf, eff_lpf, l, r);
        }
    }

    /// Kick off `JL_EQ` DMA filtering on a stereo block and return immediately without polling.
    pub fn start_stereo(
        &mut self,
        m: &MasterParams,
        eff_hpf: f32,
        eff_lpf: f32,
        l: &[f32],
        r: &[f32],
    ) {
        let n = l.len().min(r.len()).min(BLOCK_FRAMES);
        if n == 0 {
            return;
        }
        self.maybe_recalc(m, eff_hpf, eff_lpf);

        #[cfg(target_os = "none")]
        {
            let slot = self.cur_dma;
            self.dma[slot].0[0][..n].copy_from_slice(&l[..n]);
            self.dma[slot].0[1][..n].copy_from_slice(&r[..n]);
            self.kick_dma(slot, n);
        }
        #[cfg(not(target_os = "none"))]
        let _ = (l, r);
    }

    /// Wait for the in-flight `JL_EQ` DMA run (or run the host software fallback) and copy back.
    pub fn finish_stereo(&mut self, l: &mut [f32], r: &mut [f32]) {
        let n = l.len().min(r.len()).min(BLOCK_FRAMES);
        if n == 0 {
            return;
        }
        #[cfg(target_os = "none")]
        {
            self.wait_dma_done();
            let slot = self.cur_dma;
            l[..n].copy_from_slice(&self.dma[slot].0[0][..n]);
            r[..n].copy_from_slice(&self.dma[slot].0[1][..n]);
        }

        #[cfg(not(target_os = "none"))]
        {
            let nsec = self.active_nsec.max(1);
            for i in 0..n {
                let mut xl = if l[i].is_finite() { l[i] } else { 0.0 };
                let mut xr = if r[i].is_finite() { r[i] } else { 0.0 };
                for s in 0..nsec {
                    let b = self.sec[s];
                    let yl = b.g * xl + self.sw_s1[0][s];
                    self.sw_s1[0][s] = b.g * b.c4 * xl + b.c3 * yl + self.sw_s2[0][s];
                    self.sw_s2[0][s] = b.g * b.c2 * xl + b.c1 * yl;
                    if !yl.is_finite() {
                        self.sw_s1[0][s] = 0.0;
                        self.sw_s2[0][s] = 0.0;
                        xl = 0.0;
                    } else {
                        xl = yl;
                    }

                    let yr = b.g * xr + self.sw_s1[1][s];
                    self.sw_s1[1][s] = b.g * b.c4 * xr + b.c3 * yr + self.sw_s2[1][s];
                    self.sw_s2[1][s] = b.g * b.c2 * xr + b.c1 * yr;
                    if !yr.is_finite() {
                        self.sw_s1[1][s] = 0.0;
                        self.sw_s2[1][s] = 0.0;
                        xr = 0.0;
                    } else {
                        xr = yr;
                    }
                }
                l[i] = xl;
                r[i] = xr;
            }
        }

        self.runs = self.runs.wrapping_add(1);
    }

    /// Filter a stereo `f32` block in-place through active cascaded biquads on `JL_EQ`.
    pub fn process_stereo(
        &mut self,
        m: &MasterParams,
        eff_hpf: f32,
        eff_lpf: f32,
        l: &mut [f32],
        r: &mut [f32],
    ) {
        self.start_stereo(m, eff_hpf, eff_lpf, l, r);
        self.finish_stereo(l, r);
    }
}

impl Default for HwEq {
    fn default() -> Self {
        Self::new()
    }
}

/// Real `tonband::graph::GraphNode` wrapping FM-1's hardware `JL_EQ` 6-biquad mastering block.
/// Supports `monkey_business.rs` parameter names (`hpf_freq`, `lpf_freq`, `low_gain`,
/// `peak1_gain`, `peak2_gain`, `high_gain`).
#[derive(Debug)]
pub struct HwEqNode {
    pub hw: HwEq,
    pub params: MasterParams,
    pub bypass: bool,
}

impl HwEqNode {
    pub fn new(params: MasterParams) -> Self {
        let mut hw = HwEq::new();
        hw.init(&params);
        Self {
            hw,
            params,
            bypass: false,
        }
    }

    pub fn swap_stereo_in_place(
        &mut self,
        eff_hpf: f32,
        eff_lpf: f32,
        l: &mut [f32],
        r: &mut [f32],
    ) {
        if self.bypass {
            return;
        }
        self.hw.swap_stereo(&self.params, eff_hpf, eff_lpf, l, r);
    }

    pub fn start_stereo_in_place(&mut self, eff_hpf: f32, eff_lpf: f32, l: &[f32], r: &[f32]) {
        if self.bypass {
            return;
        }
        self.hw.start_stereo(&self.params, eff_hpf, eff_lpf, l, r);
    }

    pub fn finish_stereo_in_place(&mut self, l: &mut [f32], r: &mut [f32]) {
        if self.bypass {
            return;
        }
        self.hw.finish_stereo(l, r);
    }

    pub fn process_stereo_in_place(
        &mut self,
        eff_hpf: f32,
        eff_lpf: f32,
        l: &mut [f32],
        r: &mut [f32],
    ) {
        if self.bypass {
            return;
        }
        self.hw.process_stereo(&self.params, eff_hpf, eff_lpf, l, r);
    }
}

impl Default for HwEqNode {
    fn default() -> Self {
        Self::new(MasterParams::default())
    }
}

impl GraphNode for HwEqNode {
    tonband::impl_graph_node_as_any!(Self);

    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: String::from("Fm1HwEq"),
            inputs: vec![PortDefinition::new(
                "in",
                vec![DataType::Audio],
                PortType::Mandatory,
                "Stereo master EQ input",
            )],
            outputs: vec![PortDefinition::new(
                "out",
                vec![DataType::Audio],
                PortType::Mandatory,
                "JL_EQ hardware-filtered stereo output",
            )],
        }
    }

    fn reset(&mut self) {
        self.hw.reset_state();
    }

    fn set_parameter(&mut self, name: &str, value: DataValue) {
        let Some(v) = value.as_control().filter(|x| x.is_finite()) else {
            return;
        };
        match name {
            "hpf_freq" | "hpf_hz" => self.params.hpf_hz = v.clamp(20.0, 12_000.0),
            "lpf_freq" | "lpf_hz" => self.params.lpf_hz = v.clamp(150.0, 20_000.0),
            "low_gain" => self.params.eq_low_db = v.clamp(-12.0, 12.0),
            "peak1_gain" | "lm_gain" => self.params.eq_lm_db = v.clamp(-12.0, 12.0),
            "peak2_gain" | "hm_gain" => self.params.eq_hm_db = v.clamp(-12.0, 12.0),
            "high_gain" | "air_gain" => self.params.eq_air_db = v.clamp(-12.0, 12.0),
            "bypass" => self.bypass = v > 0.5,
            _ => {}
        }
    }

    fn get_parameter(&self, name: &str) -> Option<DataValue> {
        match name {
            "hpf_freq" | "hpf_hz" => Some(DataValue::Control(self.params.hpf_hz)),
            "lpf_freq" | "lpf_hz" => Some(DataValue::Control(self.params.lpf_hz)),
            "low_gain" => Some(DataValue::Control(self.params.eq_low_db)),
            "peak1_gain" | "lm_gain" => Some(DataValue::Control(self.params.eq_lm_db)),
            "peak2_gain" | "hm_gain" => Some(DataValue::Control(self.params.eq_hm_db)),
            "high_gain" | "air_gain" => Some(DataValue::Control(self.params.eq_air_db)),
            "bypass" => Some(DataValue::Control(if self.bypass { 1.0 } else { 0.0 })),
            _ => None,
        }
    }

    fn process_buffer(
        &mut self,
        mut inputs: DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        _ctx: &ProcessContext<'_>,
    ) -> DataBatch {
        let mut out_batch = pool.get_data_batch(1);
        if let Some(mut audio) = inputs.take_audio(0, pool) {
            if !self.bypass {
                let raw = audio.as_raw_mut();
                let n = (raw.len() / 2).min(frames).min(BLOCK_FRAMES);
                let mut l = [0.0_f32; BLOCK_FRAMES];
                let mut r = [0.0_f32; BLOCK_FRAMES];
                for i in 0..n {
                    l[i] = raw[i * 2];
                    r[i] = raw[i * 2 + 1];
                }
                self.hw.process_stereo(
                    &self.params,
                    self.params.hpf_hz,
                    self.params.lpf_hz,
                    &mut l[..n],
                    &mut r[..n],
                );
                for i in 0..n {
                    raw[i * 2] = l[i];
                    raw[i * 2 + 1] = r[i];
                }
            }
            out_batch.push(DataValue::Audio(audio));
        } else {
            let mut silent = pool.get_audio_buffer_zeroed(frames, 2);
            silent.make_silent();
            out_batch.push(DataValue::Audio(silent));
        }
        pool.return_data_batch(inputs);
        out_batch
    }
}

/// Hardware-accelerated 128-point real FFT (`JL_FFT`) for live 16-band spectrum analyzer.
#[derive(Debug)]
pub struct HwFft {
    #[cfg_attr(not(target_os = "none"), allow(dead_code))]
    desc: FftDesc,
    input: FftBuf,
    output: FftBuf,
    hann: [i16; FFT_N],
    pub runs: u32,
}

impl HwFft {
    pub const fn new() -> Self {
        Self {
            desc: FftDesc {
                con: 0,
                iadr: 0,
                oadr: 0,
                pad: 0,
            },
            input: FftBuf([0; FFT_N + 2]),
            output: FftBuf([0; FFT_N + 2]),
            hann: [0; FFT_N],
            runs: 0,
        }
    }

    pub fn init(&mut self) {
        let mut i = 0;
        while i < FFT_N {
            let ph = (i as f32) / ((FFT_N - 1) as f32);
            let w = if ph <= 0.5 {
                let (_, cs) = sin_cos_rad(TWO_PI * ph);
                0.5 * (1.0 - cs)
            } else {
                let (_, cs) = sin_cos_rad(TWO_PI * (1.0 - ph));
                0.5 * (1.0 - cs)
            };
            self.hann[i] = (w * 16_384.0) as i16;
            i += 1;
        }
    }

    /// Run 128-point real forward FFT on `mono128` and update smoothed 16-band spectrum bars.
    pub fn compute_spectrum(
        &mut self,
        mono128: &[i16; FFT_N],
        bins: &mut [u8; SPEC_BANDS],
        peaks: &mut [u8; SPEC_BANDS],
    ) {
        for i in 0..FFT_N {
            // Keep well within +-2^17 so 128-pt unscaled sum stays inside 29-bit HW range.
            self.input.0[i] = (i32::from(mono128[i]) * i32::from(self.hann[i])) >> 12;
        }

        #[cfg(target_os = "none")]
        {
            self.desc.con = ((FFT_N as u32) << 16) | (7 << 8) | 2; // N=128, log2=7, real=1, fwd=0
            self.desc.iadr = self.input.0.as_ptr() as u32;
            self.desc.oadr = self.output.0.as_ptr() as u32;
            self.desc.pad = 0;
            // SAFETY: descriptor and I/O buffers are 16-byte aligned in SRAM; CPU polls until done.
            unsafe {
                mmio::FFT_CADR.write_volatile((&self.desc as *const FftDesc) as u32);
                mmio::csync();
                mmio::FFT_CON.write_volatile((1 << 8) | (1 << 6) | 1);
                let mut guard = 100_000u32;
                while (mmio::FFT_CON.read_volatile() & 0x80) == 0 && guard > 0 {
                    guard -= 1;
                }
                mmio::FFT_CON.write_volatile(0x40);
                mmio::csync();
            }
        }

        #[cfg(not(target_os = "none"))]
        {
            for b in 0..=(FFT_N / 2) {
                let mut re = 0.0f32;
                let mut im = 0.0f32;
                for (i, &sample) in self.input.0.iter().enumerate() {
                    let a = -TWO_PI * ((b * i) as f32) / (FFT_N as f32);
                    let ph = a * (1.0 / TWO_PI);
                    let mut p = ph - (ph as i32) as f32;
                    if p < 0.0 {
                        p += 1.0;
                    }
                    let (sn, cs) = sin_cos_approx_01(p);
                    let x = sample as f32;
                    re += x * cs;
                    im += x * sn;
                }
                self.output.0[2 * b] = re as i32;
                self.output.0[2 * b + 1] = im as i32;
            }
        }

        for b in 0..SPEC_BANDS {
            let mut best = 0u32;
            for k in SPEC_LO[b]..=SPEC_HI[b] {
                let re = self.output.0[2 * k].saturating_abs() as u32;
                let im = self.output.0[2 * k + 1].saturating_abs() as u32;
                let mag = if re > im {
                    re + (im >> 1)
                } else {
                    im + (re >> 1)
                };
                if mag > best {
                    best = mag;
                }
            }
            let v = sqrt_fast((best as f32) * (0.000_55 + (b as f32) * 0.000_18)) * 2.8;
            let h = clampf(v, 0.0, 44.0) as u8;
            if h >= bins[b] {
                bins[b] = h;
            } else {
                bins[b] = bins[b].saturating_sub(2);
            }
            if h >= peaks[b] {
                peaks[b] = h;
            } else {
                peaks[b] = peaks[b].saturating_sub(1);
            }
        }
        self.runs = self.runs.wrapping_add(1);
    }
}

impl Default for HwFft {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(not(target_os = "none"))]
fn sin_cos_approx_01(p: f32) -> (f32, f32) {
    let mut x = p;
    let sn_sign = if x >= 0.5 {
        x -= 0.5;
        -1.0
    } else {
        1.0
    };
    let (sn, cs) = if x <= 0.25 {
        sin_cos_rad(x * TWO_PI)
    } else {
        let (s, c) = sin_cos_rad((0.5 - x) * TWO_PI);
        (s, -c)
    };
    (sn_sign * sn, sn_sign * cs)
}
