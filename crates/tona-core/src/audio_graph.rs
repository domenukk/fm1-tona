//! Real `tonband = "0.2.2"` `#![no_std]` + `alloc` audio graph runner for `fm1-tona`.
//!
//! Bypasses `AudioThreadState`'s ~280 KiB DAW scheduler/telemetry overhead so **real,
//! unmodified `tonband 0.2.2` `GraphNode`s** fit comfortably inside FM-1's 879.7 KiB XIP
//! flash window (`fm1-assets.ld`) and 496 KiB SRAM:
//!
//! Signal flow (matches `rp2350_sampler_firmware/UX.md §1.6`):
//!   `Track Engine (tonband node)` → `Per-Track FX Rack (lazy, CPU auto-bypass >85%)`
//!   → `8-ch Stereo Sum + Aux1 PlateReverbNode + Aux2 DelayNode`
//!   → `PerformanceFxNode` → `TapeEffectNode` → `HwEqNode (FM-1 JL_EQ)` → `LimiterNode`
//!   → `fft_ring (JL_FFT) / scope / Q23 DAC`

#![forbid(unsafe_code)]

use alloc::{boxed::Box, sync::Arc, vec, vec::Vec};
use tonband::{
    buffer_pool::AudioBufferPool,
    events::{MidiEvent, TimedMidiEvent},
    graph::{
        DataBatch, DataType, DataValue, GraphMessage, GraphNode, NodeDefinition, PortDefinition,
        PortType, ProcessContext,
    },
    modules::{
        bitcrusher::BitcrusherNode,
        drum_machine::{DrumMachineConfig, DrumMachineNode, DrumOutputMode},
        fm::FmSynthNode,
        poly_synth::PolySynthNode,
        sampler::SamplerNode,
        synth::SynthNode,
    },
};

use crate::hwdsp::HwEqNode;
use crate::math::{MathTables, TWO_PI, absf, clampf, cut_norm_to_hz, exp2_fast};
use crate::plate_reverb::PlateReverbNode;
use crate::types::*;

/// Half-rate synthesis (`22.06 kHz`, `64` frames per `128`-frame DAC half) on PI32v2
/// hardware, 2× linear-upsampled in-place before full `44.1 kHz` mastering (`PerformFxNode`,
/// `TapeWarmthNode`, `JL_EQ` anti-imaging + mastering EQ, `MasterLimiterNode`, `JL_FFT`).
#[cfg(target_os = "none")]
const SYNTH_DIV: usize = 2;
#[cfg(not(target_os = "none"))]
const SYNTH_DIV: usize = 1;
const SYNTH_FS: f32 = FS_F / (SYNTH_DIV as f32);
const SYNTH_BLOCK_FRAMES: usize = BLOCK_FRAMES / SYNTH_DIV;
const DLY_MAX_SEC: f32 = if SYNTH_DIV == 2 { 0.35 } else { 0.275 };

/// Compact zero-heap, zero-stack stereo 2-pole Chamberlin SVF lowpass for `[F] LO-FI`
/// (replaces `tonband::ZdfFilterNode` whose `process_buffer` uses a 20 KiB stack frame).
#[derive(Debug)]
pub struct LofiFilter {
    lp_l: f32,
    bp_l: f32,
    lp_r: f32,
    bp_r: f32,
    f: f32,
    q: f32,
}

impl Default for LofiFilter {
    fn default() -> Self {
        Self::new(2_400.0, 0.25)
    }
}

impl LofiFilter {
    pub fn new(cutoff_hz: f32, resonance: f32) -> Self {
        let mut s = Self {
            lp_l: 0.0,
            bp_l: 0.0,
            lp_r: 0.0,
            bp_r: 0.0,
            f: 0.3,
            q: 0.8,
        };
        s.set_params(cutoff_hz, resonance);
        s
    }

    pub fn set_params(&mut self, cutoff_hz: f32, resonance: f32) {
        let fc = clampf(cutoff_hz, 80.0, SYNTH_FS * 0.42);
        // Safe Chamberlin SVF coefficient clamped below stability limit
        let w = TWO_PI * fc / SYNTH_FS;
        self.f = clampf(w, 0.01, 0.92);
        self.q = clampf(1.0 - clampf(resonance, 0.0, 0.9) * 0.82, 0.18, 1.0);
    }

    pub fn reset(&mut self) {
        self.lp_l = 0.0;
        self.bp_l = 0.0;
        self.lp_r = 0.0;
        self.bp_r = 0.0;
    }

    pub fn process_stereo_in_place(&mut self, left: &mut [f32], right: &mut [f32]) {
        let f = self.f;
        let q = self.q;
        let n = left.len().min(right.len());
        for i in 0..n {
            let xl = if left[i].is_finite() { left[i] } else { 0.0 };
            let hp_l = xl - self.lp_l - q * self.bp_l;
            self.bp_l = clampf(self.bp_l + f * hp_l, -4.0, 4.0);
            self.lp_l = clampf(self.lp_l + f * self.bp_l, -4.0, 4.0);
            left[i] = self.lp_l;

            let xr = if right[i].is_finite() { right[i] } else { 0.0 };
            let hp_r = xr - self.lp_r - q * self.bp_r;
            self.bp_r = clampf(self.bp_r + f * hp_r, -4.0, 4.0);
            self.lp_r = clampf(self.lp_r + f * self.bp_r, -4.0, 4.0);
            right[i] = self.lp_r;
        }
    }
}

/// Compact FM-1 stereo punch-in FX node (`16 KiB` single shared `i16` ring buffer vs `385 KiB`
/// for desktop/RP2350 `PerformanceFxNode`). Supports stutter (1/8, 1/16, 1/32), freeze, vinyl
/// tape brake, reverse, pitch riser, bitcrush, and tempo-synced trance gate.
/// (`HPF`/`LPF` sweeps drive `HwEqNode` and `WASH` boosts `PlateReverbNode`.)
const PFX_RING_FRAMES: usize = 4096;
const PFX_RING_MASK: usize = PFX_RING_FRAMES - 1;
const PFX_XFADE_FRAMES: usize = 64;

#[derive(Debug)]
pub struct PerformFxNode {
    ring: Vec<i16>, // interleaved stereo L/R (`32 KiB`)
    write_idx: usize,
    sample_rate: f32,
    bpm: f32,
    mask: u32,
    prev_mask: u32,

    // Stutter / freeze
    stut_anchor: usize,
    stut_read: usize,
    stut_len: usize,

    // Tape brake / reverse / riser
    read_pos: f32,
    tape_speed: f32,
    riser_speed: f32,
    rev_walked: usize,

    // Bitcrush
    crush_cnt: u8,
    crush_hold: [f32; 2],

    // Trance gate
    gate_cnt: usize,
    gate_env: f32,
}

impl Default for PerformFxNode {
    fn default() -> Self {
        Self::new()
    }
}

impl PerformFxNode {
    pub fn new() -> Self {
        Self {
            ring: vec![0i16; PFX_RING_FRAMES * 2],
            write_idx: 0,
            sample_rate: FS_F,
            bpm: 128.0,
            mask: 0,
            prev_mask: 0,
            stut_anchor: 0,
            stut_read: 0,
            stut_len: 512,
            read_pos: 0.0,
            tape_speed: 1.0,
            riser_speed: 1.0,
            rev_walked: 0,
            crush_cnt: 0,
            crush_hold: [0.0; 2],
            gate_cnt: 0,
            gate_env: 1.0,
        }
    }

    pub fn set_mask(&mut self, mask: u32, bpm: f32) {
        self.mask = mask;
        self.bpm = bpm.clamp(40.0, 260.0);
    }

    #[inline]
    fn read_ring_i16(&self, idx: usize) -> (f32, f32) {
        let base = (idx & PFX_RING_MASK) * 2;
        const INV_I16: f32 = 1.0 / 32767.0;
        (
            self.ring[base] as f32 * INV_I16,
            self.ring[base + 1] as f32 * INV_I16,
        )
    }

    #[inline]
    fn read_ring_lerp(&self, pos: f32) -> (f32, f32) {
        let rem = pos - ((pos as i32) as f32);
        let frac = if rem < 0.0 { rem + 1.0 } else { rem };
        let i0 = (pos as i32).rem_euclid(PFX_RING_FRAMES as i32) as usize;
        let i1 = (i0 + 1) & PFX_RING_MASK;
        let (l0, r0) = self.read_ring_i16(i0);
        let (l1, r1) = self.read_ring_i16(i1);
        (l0 + (l1 - l0) * frac, r0 + (r1 - r0) * frac)
    }

    #[inline]
    fn write_ring(&mut self, l: f32, r: f32) {
        let base = (self.write_idx & PFX_RING_MASK) * 2;
        self.ring[base] = (clampf(l, -1.0, 1.0) * 32767.0) as i16;
        self.ring[base + 1] = (clampf(r, -1.0, 1.0) * 32767.0) as i16;
    }

    /// Keep the shared stereo ring buffer warm when punch-in FX are idle so
    /// stutter / tape-stop / reverse grab real audio instantly.
    pub fn feed_dry(&mut self, left: &[f32], right: &[f32]) {
        let n = left.len().min(right.len());
        for i in 0..n {
            let l = if left[i].is_finite() { left[i] } else { 0.0 };
            let r = if right[i].is_finite() { right[i] } else { 0.0 };
            self.write_ring(l, r);
            self.write_idx = (self.write_idx + 1) & PFX_RING_MASK;
        }
        self.prev_mask = 0;
    }

    pub fn process_stereo_in_place(&mut self, left: &mut [f32], right: &mut [f32]) {
        let m = self.mask;
        let just_on = m & !self.prev_mask;
        let stutter_bits =
            (1 << PFX_REP_8) | (1 << PFX_REP_16) | (1 << PFX_REP_32) | (1 << PFX_FREEZE);
        let stut_on = (m & stutter_bits) != 0;
        let tape_on = (m & (1 << PFX_TAPE_STOP)) != 0;
        let rev_on = (m & (1 << PFX_REVERSE)) != 0;
        let riser_on = (m & (1 << PFX_RISER)) != 0;
        let crush_on = (m & (1 << PFX_BITCRUSH)) != 0;
        let gate_on = (m & (1 << PFX_GATE)) != 0;

        let spb = (self.sample_rate * 60.0 / self.bpm.max(40.0)).max(256.0);
        if (just_on & stutter_bits) != 0 {
            let div = if (m & (1 << PFX_REP_32)) != 0 {
                8.0
            } else if (m & (1 << PFX_REP_16)) != 0 {
                4.0
            } else if (m & (1 << PFX_FREEZE)) != 0 {
                3.0
            } else {
                2.0
            };
            self.stut_len =
                ((spb / div) as usize).clamp(PFX_XFADE_FRAMES * 2, PFX_RING_FRAMES - 128);
            self.stut_anchor = self.write_idx.wrapping_sub(self.stut_len) & PFX_RING_MASK;
            self.stut_read = 0;
        }
        if (just_on & (1 << PFX_TAPE_STOP)) != 0 {
            self.read_pos = self.write_idx as f32;
            self.tape_speed = 1.0;
        }
        if (just_on & (1 << PFX_REVERSE)) != 0 {
            self.read_pos = self.write_idx.wrapping_sub(1) as f32;
            self.rev_walked = 0;
        }
        if (just_on & (1 << PFX_RISER)) != 0 {
            self.read_pos = self.write_idx.wrapping_sub(2048) as f32;
            self.riser_speed = 1.0;
        }
        if (just_on & (1 << PFX_GATE)) != 0 {
            self.gate_cnt = 0;
        }
        self.prev_mask = m;

        let gate_period = ((spb * 0.25) as usize).max(128);
        let n = left.len().min(right.len());
        for i in 0..n {
            let il = if left[i].is_finite() { left[i] } else { 0.0 };
            let ir = if right[i].is_finite() { right[i] } else { 0.0 };

            // Keep ring warm while not frozen in stutter/tape/reverse
            if !stut_on && !tape_on {
                self.write_ring(il, ir);
            }

            let (mut ol, mut or) = (il, ir);

            if stut_on {
                let (sl, sr) = self.read_ring_i16(self.stut_anchor.wrapping_add(self.stut_read));
                let rem = self.stut_len.saturating_sub(self.stut_read);
                let g = if self.stut_read < PFX_XFADE_FRAMES {
                    (self.stut_read as f32) / (PFX_XFADE_FRAMES as f32)
                } else if rem < PFX_XFADE_FRAMES {
                    (rem as f32) / (PFX_XFADE_FRAMES as f32)
                } else {
                    1.0
                };
                ol = il * (1.0 - g) + sl * g;
                or = ir * (1.0 - g) + sr * g;
                self.stut_read += 1;
                if self.stut_read >= self.stut_len {
                    self.stut_read = 0;
                }
            } else if tape_on {
                let (tl, tr) = self.read_ring_lerp(self.read_pos);
                ol = tl;
                or = tr;
                self.tape_speed *= 0.999_86;
                if self.tape_speed < 0.02 {
                    self.tape_speed = 0.0;
                }
                self.read_pos += self.tape_speed;
                if self.read_pos >= PFX_RING_FRAMES as f32 {
                    self.read_pos -= PFX_RING_FRAMES as f32;
                }
            } else {
                // Smooth spin-up recovery when tape brake released
                if self.tape_speed < 0.999 {
                    self.tape_speed = (self.tape_speed + 0.001_5).min(1.0);
                    ol *= self.tape_speed;
                    or *= self.tape_speed;
                }
                if rev_on {
                    let (rl, rr) = self.read_ring_lerp(self.read_pos);
                    ol = rl;
                    or = rr;
                    self.read_pos -= 1.0;
                    if self.read_pos < 0.0 {
                        self.read_pos += PFX_RING_FRAMES as f32;
                    }
                    self.rev_walked += 1;
                    if self.rev_walked >= (PFX_RING_FRAMES / 2) {
                        self.read_pos = self.write_idx.wrapping_sub(1) as f32;
                        self.rev_walked = 0;
                    }
                } else if riser_on {
                    let (rl, rr) = self.read_ring_lerp(self.read_pos);
                    ol = il * 0.45 + rl * 0.55;
                    or = ir * 0.45 + rr * 0.55;
                    self.riser_speed = (self.riser_speed + 0.000_06).min(2.6);
                    self.read_pos += self.riser_speed;
                    if self.read_pos >= PFX_RING_FRAMES as f32 {
                        self.read_pos -= PFX_RING_FRAMES as f32;
                    }
                }
            }

            if crush_on {
                if self.crush_cnt == 0 {
                    const STEPS: f32 = 16.0;
                    self.crush_hold[0] = ((ol * STEPS) as i32) as f32 / STEPS;
                    self.crush_hold[1] = ((or * STEPS) as i32) as f32 / STEPS;
                }
                self.crush_cnt = if self.crush_cnt >= 5 {
                    0
                } else {
                    self.crush_cnt + 1
                };
                ol = self.crush_hold[0];
                or = self.crush_hold[1];
            }

            if gate_on {
                let target = if self.gate_cnt < (gate_period / 2) {
                    1.0
                } else {
                    0.0
                };
                self.gate_env += (target - self.gate_env) * 0.06;
                ol *= self.gate_env;
                or *= self.gate_env;
                self.gate_cnt += 1;
                if self.gate_cnt >= gate_period {
                    self.gate_cnt = 0;
                }
            }

            left[i] = clampf(ol, -1.0, 1.0);
            right[i] = clampf(or, -1.0, 1.0);
            self.write_idx = (self.write_idx + 1) & PFX_RING_MASK;
        }
    }
}

impl GraphNode for PerformFxNode {
    fn as_any(&self) -> &(dyn core::any::Any + 'static) {
        self
    }

    fn as_any_mut(&mut self) -> &mut (dyn core::any::Any + 'static) {
        self
    }

    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: "PerformFx".into(),
            inputs: vec![PortDefinition::new(
                "in",
                vec![DataType::Audio],
                PortType::Mandatory,
                "Stereo audio input",
            )],
            outputs: vec![PortDefinition::new(
                "out",
                vec![DataType::Audio],
                PortType::Mandatory,
                "Stereo punch-in FX output",
            )],
        }
    }

    fn activate(&mut self, sample_rate: f64, _max_frames: usize) {
        if sample_rate.is_finite() && sample_rate > 8_000.0 {
            self.sample_rate = sample_rate as f32;
        }
    }

    fn reset(&mut self) {
        self.ring.fill(0);
        self.write_idx = 0;
        self.mask = 0;
        self.prev_mask = 0;
        self.stut_read = 0;
        self.tape_speed = 1.0;
        self.riser_speed = 1.0;
        self.crush_cnt = 0;
        self.crush_hold = [0.0; 2];
        self.gate_cnt = 0;
        self.gate_env = 1.0;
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
            let raw = audio.as_raw_mut();
            let avail = (raw.len() / 2).min(frames);
            let mut l = [0.0_f32; BLOCK_FRAMES];
            let mut r = [0.0_f32; BLOCK_FRAMES];
            let lim = avail.min(BLOCK_FRAMES);
            for i in 0..lim {
                l[i] = raw[i * 2];
                r[i] = raw[i * 2 + 1];
            }
            self.process_stereo_in_place(&mut l[..lim], &mut r[..lim]);
            for i in 0..lim {
                raw[i * 2] = l[i];
                raw[i * 2 + 1] = r[i];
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

/// Compact sub-rate `i16` stereo ping-pong dub delay (`16 KiB` vs `83.3 KiB` `f32` `DelayNode`).
/// Runs at `SYNTH_FS / 2 = 11.03 kHz` on FM-1 hardware (`0.02..=0.35 s`, full dotted 1/8 @ 128 BPM!)
/// and `FS / 3 = 14.7 kHz` on host (`0.02..=0.275 s`).
const DLY_RING_FRAMES: usize = 4096;
const DLY_RING_MASK: usize = DLY_RING_FRAMES - 1;
const DLY_SUB_DIV: u8 = if SYNTH_DIV == 2 { 2 } else { 3 };
const DLY_SUB_SR: f32 = SYNTH_FS / (DLY_SUB_DIV as f32);

#[derive(Debug)]
pub struct AuxDelayNode {
    ring: Vec<i16>, // interleaved stereo L/R (`16 KiB`)
    write_idx: usize,
    sub_phase: u8,
    acc_l: f32,
    acc_r: f32,
    prev_out_l: f32,
    prev_out_r: f32,
    cur_out_l: f32,
    cur_out_r: f32,
    lp_l: f32,
    lp_r: f32,
    hp_l: f32,
    hp_r: f32,
    pub time_sec: f32,
    pub feedback: f32,
    pub damping: f32,
    pub ping_pong: bool,
}

impl Default for AuxDelayNode {
    fn default() -> Self {
        Self::new()
    }
}

impl AuxDelayNode {
    pub fn new() -> Self {
        Self {
            ring: vec![0i16; DLY_RING_FRAMES * 2],
            write_idx: 0,
            sub_phase: 0,
            acc_l: 0.0,
            acc_r: 0.0,
            prev_out_l: 0.0,
            prev_out_r: 0.0,
            cur_out_l: 0.0,
            cur_out_r: 0.0,
            lp_l: 0.0,
            lp_r: 0.0,
            hp_l: 0.0,
            hp_r: 0.0,
            time_sec: 0.234,
            feedback: 0.36,
            damping: 0.45,
            ping_pong: true,
        }
    }

    pub fn process_stereo_pure_wet(
        &mut self,
        in_l: &[f32],
        in_r: &[f32],
        out_l: &mut [f32],
        out_r: &mut [f32],
    ) {
        const INV_I16: f32 = 1.0 / 32767.0;
        const INV_SUB: f32 = 1.0 / (DLY_SUB_DIV as f32);
        let delay_frames = (self.time_sec.clamp(0.02, DLY_MAX_SEC) * DLY_SUB_SR)
            .clamp(4.0, (DLY_RING_FRAMES - 4) as f32);
        let d_int = delay_frames as usize;
        let d_frac = delay_frames - (d_int as f32);
        let fb = clampf(self.feedback, 0.0, 0.88);
        let lp_a = 0.65 - clampf(self.damping, 0.0, 0.9) * 0.45;
        let n = in_l.len().min(in_r.len()).min(out_l.len()).min(out_r.len());

        for i in 0..n {
            self.acc_l += in_l[i];
            self.acc_r += in_r[i];
            self.sub_phase += 1;
            if self.sub_phase >= DLY_SUB_DIV {
                let sl = self.acc_l * INV_SUB;
                let sr = self.acc_r * INV_SUB;
                self.acc_l = 0.0;
                self.acc_r = 0.0;
                self.sub_phase = 0;

                let r0 = self.write_idx.wrapping_sub(d_int) & DLY_RING_MASK;
                let r1 = r0.wrapping_sub(1) & DLY_RING_MASK;
                let rl = self.ring[r0 * 2] as f32 * INV_I16 * (1.0 - d_frac)
                    + self.ring[r1 * 2] as f32 * INV_I16 * d_frac;
                let rr = self.ring[r0 * 2 + 1] as f32 * INV_I16 * (1.0 - d_frac)
                    + self.ring[r1 * 2 + 1] as f32 * INV_I16 * d_frac;

                // One-pole LP damping + DC-blocking HP inside feedback loop
                self.lp_l += (rl - self.lp_l) * lp_a;
                self.lp_r += (rr - self.lp_r) * lp_a;
                self.hp_l += (self.lp_l - self.hp_l) * 0.02;
                self.hp_r += (self.lp_r - self.hp_r) * 0.02;
                let fl = self.lp_l - self.hp_l;
                let fr = self.lp_r - self.hp_r;

                let (wl, wr) = if self.ping_pong {
                    (sl + fr * fb, sr + fl * fb)
                } else {
                    (sl + fl * fb, sr + fr * fb)
                };
                let wb = self.write_idx * 2;
                self.ring[wb] = (clampf(wl, -1.0, 1.0) * 32767.0) as i16;
                self.ring[wb + 1] = (clampf(wr, -1.0, 1.0) * 32767.0) as i16;
                self.write_idx = (self.write_idx + 1) & DLY_RING_MASK;

                self.prev_out_l = self.cur_out_l;
                self.prev_out_r = self.cur_out_r;
                self.cur_out_l = rl;
                self.cur_out_r = rr;
            }
            let t = (self.sub_phase as f32) * INV_SUB;
            out_l[i] = self.prev_out_l + (self.cur_out_l - self.prev_out_l) * t;
            out_r[i] = self.prev_out_r + (self.cur_out_r - self.prev_out_r) * t;
        }
    }
}

impl GraphNode for AuxDelayNode {
    fn as_any(&self) -> &(dyn core::any::Any + 'static) {
        self
    }

    fn as_any_mut(&mut self) -> &mut (dyn core::any::Any + 'static) {
        self
    }

    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: "AuxDelay".into(),
            inputs: vec![PortDefinition::new(
                "in",
                vec![DataType::Audio],
                PortType::Mandatory,
                "Stereo send input",
            )],
            outputs: vec![PortDefinition::new(
                "out",
                vec![DataType::Audio],
                PortType::Mandatory,
                "Stereo wet ping-pong output",
            )],
        }
    }

    fn reset(&mut self) {
        self.ring.fill(0);
        self.write_idx = 0;
        self.sub_phase = 0;
        self.acc_l = 0.0;
        self.acc_r = 0.0;
        self.prev_out_l = 0.0;
        self.prev_out_r = 0.0;
        self.cur_out_l = 0.0;
        self.cur_out_r = 0.0;
        self.lp_l = 0.0;
        self.lp_r = 0.0;
        self.hp_l = 0.0;
        self.hp_r = 0.0;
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
            let raw = audio.as_raw_mut();
            let lim = (raw.len() / 2).min(frames).min(BLOCK_FRAMES);
            let mut il = [0.0_f32; BLOCK_FRAMES];
            let mut ir = [0.0_f32; BLOCK_FRAMES];
            let mut ol = [0.0_f32; BLOCK_FRAMES];
            let mut or = [0.0_f32; BLOCK_FRAMES];
            for i in 0..lim {
                il[i] = raw[i * 2];
                ir[i] = raw[i * 2 + 1];
            }
            self.process_stereo_pure_wet(&il[..lim], &ir[..lim], &mut ol[..lim], &mut or[..lim]);
            for i in 0..lim {
                raw[i * 2] = ol[i];
                raw[i * 2 + 1] = or[i];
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

/// Gentle pre-EQ soft-knee bus glue so heavy multi-track + aux sums never overload
/// `JL_EQ`, `PerformFxNode`'s `i16` ring, or the DAC.
#[inline]
pub fn soft_bus_knee(x: f32) -> f32 {
    if !x.is_finite() {
        return 0.0;
    }
    const KNEE: f32 = 0.80;
    const SPAN: f32 = 0.45;
    let a = absf(x);
    if a <= KNEE {
        return x;
    }
    let excess = (a - KNEE) / SPAN;
    let shaped = KNEE + SPAN * crate::math::tanh_fast(excess);
    if x < 0.0 { -shaped } else { shaped }
}

/// Fast approximate `log2(x)` for positive finite `x` (used only for `gr_db` meter).
#[inline]
fn log2_fast_pos(x: f32) -> f32 {
    if x <= 1e-6 || !x.is_finite() {
        return -20.0;
    }
    let bits = x.to_bits();
    let exp = (((bits >> 23) & 0xFF) as i32 - 127) as f32;
    let mant = f32::from_bits((bits & 0x007F_FFFF) | 0x3F80_0000);
    // mant in [1, 2): quadratic fit on (mant - 1)
    let m = mant - 1.0;
    exp + m * (core::f32::consts::LOG2_E - (core::f32::consts::LOG2_E - 1.0) * m)
}

/// Compact stereo quadrature chorus (`1024`-frame `i16` ring = `4 KiB` heap @ `SYNTH_FS`).
/// Runs only when `fx.cho_mix > 0` and CPU headroom allows.
const CHO_RING_FRAMES: usize = 1024;
const CHO_RING_MASK: usize = CHO_RING_FRAMES - 1;

#[derive(Debug)]
pub struct StereoChorusNode {
    ring: Vec<i16>, // interleaved stereo L/R (`4 KiB`)
    write_idx: usize,
    lfo_phase: f32,
}

impl Default for StereoChorusNode {
    fn default() -> Self {
        Self::new()
    }
}

impl StereoChorusNode {
    pub fn new() -> Self {
        Self {
            ring: vec![0i16; CHO_RING_FRAMES * 2],
            write_idx: 0,
            lfo_phase: 0.0,
        }
    }

    pub fn reset(&mut self) {
        self.ring.fill(0);
        self.write_idx = 0;
        self.lfo_phase = 0.0;
    }

    pub fn process_stereo_in_place(
        &mut self,
        math: &MathTables,
        mix: f32,
        left: &mut [f32],
        right: &mut [f32],
    ) {
        let wet = clampf(mix, 0.0, 0.85) * 0.55;
        let dry = 1.0 - wet * 0.35;
        let inc = 0.55 / SYNTH_FS;
        let base_d = 0.011 * SYNTH_FS; // ~11 ms center delay
        let mod_d = 0.0045 * SYNTH_FS; // ±4.5 ms sweep
        const INV_I16: f32 = 1.0 / 32767.0;
        let n = left.len().min(right.len());

        for i in 0..n {
            let il = if left[i].is_finite() { left[i] } else { 0.0 };
            let ir = if right[i].is_finite() { right[i] } else { 0.0 };
            let wb = self.write_idx * 2;
            self.ring[wb] = (clampf(il, -1.0, 1.0) * 32767.0) as i16;
            self.ring[wb + 1] = (clampf(ir, -1.0, 1.0) * 32767.0) as i16;

            let s_l = math.sin01(self.lfo_phase);
            let s_r = math.cos01(self.lfo_phase);
            self.lfo_phase += inc;
            if self.lfo_phase >= 1.0 {
                self.lfo_phase -= 1.0;
            }

            let dl = (base_d + s_l * mod_d).clamp(4.0, (CHO_RING_FRAMES - 4) as f32);
            let dr = (base_d + s_r * mod_d).clamp(4.0, (CHO_RING_FRAMES - 4) as f32);

            let read_lerp = |ring: &[i16], wr: usize, d: f32, ch: usize| -> f32 {
                let di = d as usize;
                let df = d - (di as f32);
                let i0 = wr.wrapping_sub(di) & CHO_RING_MASK;
                let i1 = i0.wrapping_sub(1) & CHO_RING_MASK;
                let v0 = ring[i0 * 2 + ch] as f32 * INV_I16;
                let v1 = ring[i1 * 2 + ch] as f32 * INV_I16;
                v0 + (v1 - v0) * df
            };

            let cl = read_lerp(&self.ring, self.write_idx, dl, 0);
            let cr = read_lerp(&self.ring, self.write_idx, dr, 1);
            left[i] = il * dry + cl * wet;
            right[i] = ir * dry + cr * wet;
            self.write_idx = (self.write_idx + 1) & CHO_RING_MASK;
        }
    }
}

/// Zero-heap 32-sample lookahead true-peak stereo mastering limiter (`~440 B`).
/// Features:
/// - Always-on 20 Hz stereo DC blocker
/// - 2× inter-sample peak (ISP) lookahead estimator
/// - Smooth attack ramp (zero click on sudden transients) + dual-stage program-dependent release
/// - Asymptotic `-0.3 dBFS` safety soft-clipper so the hardware DAC **never clips**.
const LIM_LOOK: usize = 32;
const LIM_MASK: usize = LIM_LOOK - 1;
const LIM_HARD_CEIL: f32 = 0.966; // -0.3 dBFS absolute ceiling

#[derive(Debug)]
pub struct MasterLimiterNode {
    pub ceiling_lin: f32,
    pub makeup_lin: f32,
    env_fast: f32,
    env_slow: f32,
    look_l: [f32; LIM_LOOK],
    look_r: [f32; LIM_LOOK],
    look_pk: [f32; LIM_LOOK],
    win_max: f32,
    look_wr: usize,
    prev_in_l: f32,
    prev_in_r: f32,
    dc_x_l: f32,
    dc_x_r: f32,
    dc_y_l: f32,
    dc_y_r: f32,
    pub gr_db: f32,
    pub clip_guard: bool,
}

impl Default for MasterLimiterNode {
    fn default() -> Self {
        Self::new()
    }
}

impl MasterLimiterNode {
    pub fn new() -> Self {
        Self {
            ceiling_lin: crate::math::db_to_lin(-1.5),
            makeup_lin: crate::math::db_to_lin(2.6),
            env_fast: 1.0,
            env_slow: 1.0,
            look_l: [0.0; LIM_LOOK],
            look_r: [0.0; LIM_LOOK],
            look_pk: [0.0; LIM_LOOK],
            win_max: 0.0,
            look_wr: 0,
            prev_in_l: 0.0,
            prev_in_r: 0.0,
            dc_x_l: 0.0,
            dc_x_r: 0.0,
            dc_y_l: 0.0,
            dc_y_r: 0.0,
            gr_db: 0.0,
            clip_guard: false,
        }
    }

    pub fn set_params_db(&mut self, ceiling_db: f32, makeup_db: f32) {
        self.ceiling_lin = crate::math::db_to_lin(clampf(ceiling_db, -12.0, -0.3));
        self.makeup_lin = crate::math::db_to_lin(clampf(makeup_db, 0.0, 12.0));
    }

    pub fn process_stereo_in_place(&mut self, left: &mut [f32], right: &mut [f32]) {
        let ceil = self.ceiling_lin.clamp(0.1, LIM_HARD_CEIL);
        let soft_knee = ceil * 0.92;
        let soft_span = (ceil - soft_knee).max(0.01);
        let inv_span = 1.0 / soft_span;
        let gain_in = self.makeup_lin;

        const DC_R: f32 = 0.997_15; // ~20 Hz @ 44.1 kHz
        const ATK_COEFF: f32 = 0.22; // settles over ~14 samples inside 32-sample lookahead
        const REL_FAST: f32 = 0.000_65; // ~35 ms fast recovery
        const REL_SLOW: f32 = 0.000_14; // ~160 ms slow glue recovery

        if !self.env_fast.is_finite() {
            self.env_fast = 1.0;
        }
        if !self.env_slow.is_finite() {
            self.env_slow = 1.0;
        }

        let n = left.len().min(right.len());
        let mut min_g = 1.0_f32;
        for i in 0..n {
            // 1. Finite guard + makeup gain + always-on 20 Hz DC blocker
            let xl = if left[i].is_finite() {
                left[i] * gain_in
            } else {
                0.0
            };
            let xr = if right[i].is_finite() {
                right[i] * gain_in
            } else {
                0.0
            };
            let yl = xl - self.dc_x_l + DC_R * self.dc_y_l;
            let yr = xr - self.dc_x_r + DC_R * self.dc_y_r;
            self.dc_x_l = xl;
            self.dc_x_r = xr;
            self.dc_y_l = if yl.is_finite() { yl } else { 0.0 };
            self.dc_y_r = if yr.is_finite() { yr } else { 0.0 };

            // 2. 2× inter-sample peak estimate
            let mid_l = 0.5 * (self.prev_in_l + self.dc_y_l);
            let mid_r = 0.5 * (self.prev_in_r + self.dc_y_r);
            self.prev_in_l = self.dc_y_l;
            self.prev_in_r = self.dc_y_r;
            let pk = absf(self.dc_y_l)
                .max(absf(self.dc_y_r))
                .max(absf(mid_l) * 1.06)
                .max(absf(mid_r) * 1.06);

            // 3. Push into 32-sample lookahead buffer and read oldest sample
            let wi = self.look_wr;
            let dl = self.look_l[wi];
            let dr = self.look_r[wi];
            self.look_l[wi] = self.dc_y_l;
            self.look_r[wi] = self.dc_y_r;
            let old_pk = self.look_pk[wi];
            self.look_pk[wi] = pk;
            self.look_wr = (wi + 1) & LIM_MASK;

            // 4. O(1) amortized maximum peak across the 32-sample lookahead window
            if pk >= self.win_max {
                self.win_max = pk;
            } else if old_pk >= self.win_max * 0.999_9 {
                let mut m = pk;
                for &p in &self.look_pk {
                    if p > m {
                        m = p;
                    }
                }
                self.win_max = m;
            }
            let win_pk = self.win_max;
            let target_g = if win_pk > ceil { ceil / win_pk } else { 1.0 };

            // 5. Smooth lookahead attack + dual-stage program-dependent release
            if target_g < self.env_fast {
                self.env_fast += (target_g - self.env_fast) * ATK_COEFF;
                // Instant safety floor if approaching clip while envelope is still high
                let cur_pk = absf(dl).max(absf(dr));
                if cur_pk * self.env_fast > ceil && cur_pk > 1e-6 {
                    self.env_fast = ceil / cur_pk;
                }
            } else {
                self.env_fast += (target_g - self.env_fast) * REL_FAST;
            }
            if target_g < self.env_slow {
                self.env_slow += (target_g - self.env_slow) * (ATK_COEFF * 0.45);
            } else {
                self.env_slow += (target_g - self.env_slow) * REL_SLOW;
            }
            let g = self.env_fast.min(self.env_slow).clamp(0.05, 1.0);
            if g < min_g {
                min_g = g;
            }

            // 6. Final asymptotic safety soft-clipper (-0.3 dBFS ceiling)
            let soft_cap = |s: f32| -> f32 {
                let a = absf(s);
                if a <= soft_knee {
                    s
                } else {
                    let y =
                        soft_knee + soft_span * crate::math::tanh_fast((a - soft_knee) * inv_span);
                    let clamped = y.min(LIM_HARD_CEIL);
                    if s < 0.0 { -clamped } else { clamped }
                }
            };
            left[i] = soft_cap(dl * g);
            right[i] = soft_cap(dr * g);
        }

        self.gr_db = clampf(-6.0206 * log2_fast_pos(min_g), 0.0, 18.0);
        self.clip_guard = min_g < 0.72;
    }
}

impl GraphNode for MasterLimiterNode {
    fn as_any(&self) -> &(dyn core::any::Any + 'static) {
        self
    }

    fn as_any_mut(&mut self) -> &mut (dyn core::any::Any + 'static) {
        self
    }

    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: "MasterLimiter".into(),
            inputs: vec![PortDefinition::new(
                "in",
                vec![DataType::Audio],
                PortType::Mandatory,
                "Stereo mix input",
            )],
            outputs: vec![PortDefinition::new(
                "out",
                vec![DataType::Audio],
                PortType::Mandatory,
                "Stereo limited output",
            )],
        }
    }

    fn reset(&mut self) {
        self.env_fast = 1.0;
        self.env_slow = 1.0;
        self.look_l = [0.0; LIM_LOOK];
        self.look_r = [0.0; LIM_LOOK];
        self.look_pk = [0.0; LIM_LOOK];
        self.win_max = 0.0;
        self.look_wr = 0;
        self.prev_in_l = 0.0;
        self.prev_in_r = 0.0;
        self.dc_x_l = 0.0;
        self.dc_x_r = 0.0;
        self.dc_y_l = 0.0;
        self.dc_y_r = 0.0;
        self.gr_db = 0.0;
        self.clip_guard = false;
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
            let raw = audio.as_raw_mut();
            let lim = (raw.len() / 2).min(frames).min(BLOCK_FRAMES);
            let mut l = [0.0_f32; BLOCK_FRAMES];
            let mut r = [0.0_f32; BLOCK_FRAMES];
            for i in 0..lim {
                l[i] = raw[i * 2];
                r[i] = raw[i * 2 + 1];
            }
            self.process_stereo_in_place(&mut l[..lim], &mut r[..lim]);
            for i in 0..lim {
                raw[i * 2] = l[i];
                raw[i * 2 + 1] = r[i];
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

/// Zero-heap analog tape warmth node (`< 64 B` vs `22.0 KiB` `TapeEffectNode`).
/// Subtle even-harmonic saturation, gentle one-pole HF rolloff, and 20 Hz DC blocker.
#[derive(Debug)]
pub struct TapeWarmthNode {
    pub drive: f32,
    pub mix: f32,
    lp_l: f32,
    lp_r: f32,
    dc_x_l: f32,
    dc_x_r: f32,
    dc_y_l: f32,
    dc_y_r: f32,
}

impl Default for TapeWarmthNode {
    fn default() -> Self {
        Self::new()
    }
}

impl TapeWarmthNode {
    pub fn new() -> Self {
        Self {
            drive: 0.10,
            mix: 0.35,
            lp_l: 0.0,
            lp_r: 0.0,
            dc_x_l: 0.0,
            dc_x_r: 0.0,
            dc_y_l: 0.0,
            dc_y_r: 0.0,
        }
    }

    pub fn process_stereo_in_place(&mut self, left: &mut [f32], right: &mut [f32]) {
        let d = clampf(self.drive, 0.0, 1.0);
        let wet = clampf(self.mix, 0.0, 1.0);
        let dry = 1.0 - wet;
        let k = 1.0 + d * 2.2;
        let asym = d * 0.10;
        let lp_a = 0.86 - d * 0.28;
        let inv_norm = 1.0 / crate::math::sqrt_fast(k).max(1.0);
        const DC_R: f32 = 0.997_15; // ~20 Hz @ 44.1 kHz
        let n = left.len().min(right.len());
        for i in 0..n {
            let il = left[i];
            let ir = right[i];
            // Soft cubic tape curve with subtle 2nd-harmonic asymmetry
            let xl = clampf(il * k, -1.5, 1.5);
            let xr = clampf(ir * k, -1.5, 1.5);
            let sl = (xl - (xl * xl * xl) * 0.148 + xl * xl * asym) * inv_norm;
            let sr = (xr - (xr * xr * xr) * 0.148 + xr * xr * asym) * inv_norm;
            self.lp_l += (sl - self.lp_l) * lp_a;
            self.lp_r += (sr - self.lp_r) * lp_a;
            let yl = self.lp_l - self.dc_x_l + DC_R * self.dc_y_l;
            let yr = self.lp_r - self.dc_x_r + DC_R * self.dc_y_r;
            self.dc_x_l = self.lp_l;
            self.dc_x_r = self.lp_r;
            self.dc_y_l = yl;
            self.dc_y_r = yr;
            left[i] = il * dry + yl * wet;
            right[i] = ir * dry + yr * wet;
        }
    }
}

impl GraphNode for TapeWarmthNode {
    fn as_any(&self) -> &(dyn core::any::Any + 'static) {
        self
    }

    fn as_any_mut(&mut self) -> &mut (dyn core::any::Any + 'static) {
        self
    }

    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: "TapeWarmth".into(),
            inputs: vec![PortDefinition::new(
                "in",
                vec![DataType::Audio],
                PortType::Mandatory,
                "Stereo mix input",
            )],
            outputs: vec![PortDefinition::new(
                "out",
                vec![DataType::Audio],
                PortType::Mandatory,
                "Stereo warmed output",
            )],
        }
    }

    fn reset(&mut self) {
        self.lp_l = 0.0;
        self.lp_r = 0.0;
        self.dc_x_l = 0.0;
        self.dc_x_r = 0.0;
        self.dc_y_l = 0.0;
        self.dc_y_r = 0.0;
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
            let raw = audio.as_raw_mut();
            let lim = (raw.len() / 2).min(frames).min(BLOCK_FRAMES);
            let mut l = [0.0_f32; BLOCK_FRAMES];
            let mut r = [0.0_f32; BLOCK_FRAMES];
            for i in 0..lim {
                l[i] = raw[i * 2];
                r[i] = raw[i * 2 + 1];
            }
            self.process_stereo_in_place(&mut l[..lim], &mut r[..lim]);
            for i in 0..lim {
                raw[i * 2] = l[i];
                raw[i * 2 + 1] = r[i];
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

/// Per-pad RAM kit sizing: mono decay-matched on FM-1 (44 KiB total vs 512 KiB stereo!).
#[cfg(target_os = "none")]
const KIT_FRAMES_PER_PAD: [usize; 8] = [1536, 1536, 768, 1536, 1536, 768, 1024, 2560];
#[cfg(target_os = "none")]
const KIT_CHANNELS: usize = 1;
#[cfg(not(target_os = "none"))]
const KIT_FRAMES_PER_PAD: [usize; 8] = [8192; 8];
#[cfg(not(target_os = "none"))]
const KIT_CHANNELS: usize = 2;

/// Map a pad index (`0..8`) to the canonical GM/starter MIDI note matching `monkey_business.rs`.
pub const fn drum_note_for_pad(pad: u8) -> u8 {
    match pad {
        0 => 36, // Kick
        1 => 38, // Snare
        2 => 42, // Closed Hat
        3 => 39, // Clap
        4 => 46, // Open Hat
        5 => 37, // Rim
        6 => 47, // Garage Wood/Shaker Perc
        7 => 60, // Cm9 Chord stab
        _ => 36 + (pad % 16),
    }
}

/// Curated Factory FX Chain presets matching `rp2350_sampler_firmware/fx_chain_factory.rs`.
pub const FACTORY_FX_NAMES: [&str; 4] = ["BYPASS", "[F] DUB DLY", "[F] LO-FI", "[F] WIDE"];

/// Real `tonband 0.2.2` audio graph engine with lazy node spawning and hardware `JL_EQ`.
pub struct TonaGraph {
    pool: AudioBufferPool,

    // Boot-spawned starter engines (Sound-on-First-Touch "Monkey Business")
    pub sampler: Box<SamplerNode>,
    pub poly_synth: Box<PolySynthNode>,
    pub drum_machine: Box<DrumMachineNode>,
    pub basic_synth: Box<SynthNode>,
    pub fm_synth: Box<FmSynthNode>,

    // Per-track Factory FX Rack inserts (auto-bypassed >=85% CPU)
    pub fx_crush: Box<BitcrusherNode>,
    pub fx_filter: LofiFilter,

    // Master FX & polishing chain (exact UX.md §1.6 + monkey_business.rs)
    pub chorus: Box<StereoChorusNode>,
    pub plate_reverb: Box<PlateReverbNode>,
    pub aux_delay: Box<AuxDelayNode>,
    pub perform_fx: Box<PerformFxNode>,
    pub tape: Box<TapeWarmthNode>,
    pub hweq: Box<HwEqNode>,
    pub limiter: Box<MasterLimiterNode>,

    // Metering & FFT analyzer feed
    pub fft_ring: [i16; FFT_N],
    pub fft_wr: usize,
    pub block_count: u32,
    pub fx_auto_bypassed: bool,

    // Two-tier hysteresis CPU governor (0=full, 1=bypass insert+tape, 2=also bypass chorus+delay)
    cpu_ema: u32,
    pub shed_level: u8,
    shed_hold: u8,

    // Cached master/fx params so we only call set_parameter when something changes
    last_bpm: u16,
    last_dly_time: u8,
    last_dly_fb: u8,
    last_rev_decay: u8,
    last_rev_damp: u8,
    last_tape_sat: f32,
    last_lim_ceil: f32,
    last_makeup: f32,
    last_pfx_mask: u32,

    // Reusable stereo scratch buffers (zero heap or stack churn per block!)
    mix_l: [f32; BLOCK_FRAMES],
    mix_r: [f32; BLOCK_FRAMES],
    rev_l: [f32; BLOCK_FRAMES],
    rev_r: [f32; BLOCK_FRAMES],
    dly_l: [f32; BLOCK_FRAMES],
    dly_r: [f32; BLOCK_FRAMES],
    tmp_l: [f32; BLOCK_FRAMES],
    tmp_r: [f32; BLOCK_FRAMES],
    eng_buf: [f32; BLOCK_FRAMES * 2],

    // Active engine tracking, click-free gain ramping & per-track modulation engine
    eng_last_trig: [u32; 5], // 0=Sampler, 1=Poly, 2=Drum, 3=Basic, 4=FM
    eng_quiet_blocks: [u8; 5],
    slot_owner: [usize; 5],
    slot_cur_gl: [f32; 5],
    slot_cur_gr: [f32; 5],
    eng_poly_pressure: [f32; NTRACKS],
    lfo_phase: [f32; NTRACKS],
    lfo_sh: [f32; NTRACKS],
    mod_rng: crate::math::Rng,
    pitch_bend: [f32; NTRACKS],
    cc_mod: [f32; NTRACKS],
    mod_pan_off: [f32; NTRACKS],
    mod_vol_mul: [f32; NTRACKS],
    rev_tail_blocks: u16,
    dly_tail_blocks: u16,
    up_prev_l: f32,
    up_prev_r: f32,
    sync_cursor: usize,
}

fn set_ctrl(node: &mut dyn GraphNode, name: &str, val: f32) {
    node.set_parameter(name, DataValue::Control(val));
}

impl TonaGraph {
    /// Allocate and initialize the full `tonband 0.2.2` starter graph on the heap.
    pub fn new(math: &MathTables) -> Box<Self> {
        let mut sampler = Box::new(SamplerNode::new_embedded(if cfg!(target_os = "none") {
            2
        } else {
            3
        }));
        let mut poly_synth = Box::new(PolySynthNode::new(if cfg!(target_os = "none") {
            2
        } else {
            3
        }));
        let mut drum_machine = Box::new(DrumMachineNode::with_config(DrumMachineConfig {
            max_synth_voices: if cfg!(target_os = "none") { 2 } else { 16 },
            max_active_samples: if cfg!(target_os = "none") { 4 } else { 32 },
            output_mode: DrumOutputMode::MixOnly,
        }));
        let mut basic_synth =
            Box::new(SynthNode::new(if cfg!(target_os = "none") { 1 } else { 2 }));
        let mut fm_synth = Box::new(FmSynthNode::new(1));

        let mut fx_crush = Box::new(BitcrusherNode::default());
        let fx_filter = LofiFilter::default();

        let chorus = Box::new(StereoChorusNode::new());
        let mut plate_reverb = Box::new(PlateReverbNode::new_aux_wet());
        let mut aux_delay = Box::new(AuxDelayNode::new());
        let mut perform_fx = Box::new(PerformFxNode::new());
        let mut tape = Box::new(TapeWarmthNode::new());
        let mut hweq = Box::new(HwEqNode::new(MasterParams::default()));
        let mut limiter = Box::new(MasterLimiterNode::new());

        let synth_sr = f64::from(SYNTH_FS);
        let sr = f64::from(FS);
        sampler.activate(synth_sr, SYNTH_BLOCK_FRAMES);
        poly_synth.activate(synth_sr, SYNTH_BLOCK_FRAMES);
        drum_machine.activate(synth_sr, SYNTH_BLOCK_FRAMES);
        basic_synth.activate(synth_sr, SYNTH_BLOCK_FRAMES);
        fm_synth.activate(synth_sr, SYNTH_BLOCK_FRAMES);
        fx_crush.activate(synth_sr, SYNTH_BLOCK_FRAMES);
        plate_reverb.activate(synth_sr, SYNTH_BLOCK_FRAMES);
        aux_delay.activate(synth_sr, SYNTH_BLOCK_FRAMES);
        perform_fx.activate(sr, BLOCK_FRAMES);
        tape.activate(sr, BLOCK_FRAMES);
        hweq.activate(sr, BLOCK_FRAMES);
        limiter.activate(sr, BLOCK_FRAMES);

        let mut g = Box::new(Self {
            pool: AudioBufferPool::default(),
            sampler,
            poly_synth,
            drum_machine,
            basic_synth,
            fm_synth,
            fx_crush,
            fx_filter,
            chorus,
            plate_reverb,
            aux_delay,
            perform_fx,
            tape,
            hweq,
            limiter,
            fft_ring: [0; FFT_N],
            fft_wr: 0,
            block_count: 0,
            fx_auto_bypassed: false,
            cpu_ema: 0,
            shed_level: 0,
            shed_hold: 0,
            last_bpm: 0,
            last_dly_time: 255,
            last_dly_fb: 255,
            last_rev_decay: 255,
            last_rev_damp: 255,
            last_tape_sat: -1.0,
            last_lim_ceil: -99.0,
            last_makeup: -99.0,
            last_pfx_mask: u32::MAX,
            mix_l: [0.0; BLOCK_FRAMES],
            mix_r: [0.0; BLOCK_FRAMES],
            rev_l: [0.0; BLOCK_FRAMES],
            rev_r: [0.0; BLOCK_FRAMES],
            dly_l: [0.0; BLOCK_FRAMES],
            dly_r: [0.0; BLOCK_FRAMES],
            tmp_l: [0.0; BLOCK_FRAMES],
            tmp_r: [0.0; BLOCK_FRAMES],
            eng_buf: [0.0; BLOCK_FRAMES * 2],
            eng_last_trig: [0; 5],
            eng_quiet_blocks: [0; 5],
            slot_owner: [0, 1, 2, 3, 4],
            slot_cur_gl: [0.0; 5],
            slot_cur_gr: [0.0; 5],
            eng_poly_pressure: [0.0; NTRACKS],
            lfo_phase: [0.0; NTRACKS],
            lfo_sh: [0.0; NTRACKS],
            mod_rng: crate::math::Rng(0x5EED_CAFE),
            pitch_bend: [0.0; NTRACKS],
            cc_mod: [0.0; NTRACKS],
            mod_pan_off: [0.0; NTRACKS],
            mod_vol_mul: [1.0; NTRACKS],
            rev_tail_blocks: 0,
            dly_tail_blocks: 0,
            up_prev_l: 0.0,
            up_prev_r: 0.0,
            sync_cursor: 0,
        });

        let mut bufs = Vec::with_capacity(4);
        for _ in 0..4 {
            bufs.push(g.pool.get_audio_buffer_zeroed(SYNTH_BLOCK_FRAMES, 2));
        }
        for b in bufs {
            b.recycle(&mut g.pool);
        }

        g.load_starter_ram_kit(math);
        g.apply_monkey_business_patches();
        g
    }

    /// Synthesize the exact 8-pad RAM kit from `monkey_business.rs:485-623`
    /// with zero DC offset, 16-frame attack ramp, and 256-frame cosine tail fade.
    /// Uses mono decay-matched lengths on FM-1 hardware (44 KiB total!).
    fn load_starter_ram_kit(&mut self, math: &MathTables) {
        let sr = SYNTH_FS;
        for pad_idx in 0..8u8 {
            let frames = KIT_FRAMES_PER_PAD[pad_idx as usize];
            let pcm = build_starter_pad_pcm(math, pad_idx, sr, frames, 16, 256, KIT_CHANNELS);
            let note = drum_note_for_pad(pad_idx);
            let msg = GraphMessage::LoadSample {
                note,
                data: Arc::new(pcm),
                sample_rate: Some(sr),
                channels: Some(KIT_CHANNELS),
                note_range: Some((note, note)),
                velocity_range: None,
                base_bpm: None,
                layer: 0,
            };
            self.sampler.handle_message(msg);
        }
    }

    /// Apply exact `"Monkey Business"` patches from `rp2350_sampler_firmware/monkey_business.rs:261-379`.
    pub fn apply_monkey_business_patches(&mut self) {
        // BasicSynth (T3): warm Moog/Juno sub-funk bass (cutoff = 440 Hz, env_mod = 920 Hz)
        for (p, v) in [
            ("cutoff", 440.0_f32),
            ("env_mod", 920.0),
            ("resonance", 0.10),
            ("attack", 0.006),
            ("decay", 0.26),
            ("sustain", 0.30),
            ("release", 0.12),
            ("drive", 0.24),
            ("osc1_waveform", 0.0),
            ("osc2_waveform", 2.0),
            ("spread", 0.04),
        ] {
            set_ctrl(self.basic_synth.as_mut(), p, v);
        }

        // PolySynth (T1): velvety Juno/Rhodes pad (cutoff = 8.2 kHz on FM-1 / 9 kHz host, sustain = 0.84)
        for (p, v) in [
            ("waveform", 0.0_f32),
            (
                "cutoff",
                if cfg!(target_os = "none") {
                    8_200.0
                } else {
                    9_000.0
                },
            ),
            ("resonance", 0.05),
            ("attack", 0.040),
            ("decay", 1.15),
            ("sustain", 0.84),
            ("release", 0.28),
            ("unison", if cfg!(target_os = "none") { 0.0 } else { 0.66 }),
            ("detune", 0.16),
            ("spread", 0.80),
            ("vibrato_rate", 4.4),
            ("vibrato_depth", 0.05),
            ("vibrato_delay", 0.18),
        ] {
            set_ctrl(self.poly_synth.as_mut(), p, v);
        }

        // DrumMachine (T2): tight 52 Hz UKG kick + organic percussion
        for (p, v) in [
            ("analog_drift", 0.40_f32),
            ("pad0_pitch", 0.42),
            ("pad0_decay", 0.50),
            ("pad0_tone", 0.42),
            ("pad1_snap", 0.10),
            ("pad1_tone", 0.42),
            ("pad2_tone", 0.40),
            ("pad3_tone", 0.42),
            ("pad4_tone", 0.42),
        ] {
            set_ctrl(self.drum_machine.as_mut(), p, v);
        }

        // FmSynth (T4): soulful C-minor electric-bell hook
        for (p, v) in [
            ("op1_ratio", 1.0_f32),
            ("op2_ratio", 2.0),
            ("op3_ratio", 3.0),
            ("op1_level", 0.85),
            ("op2_level", 0.28),
            ("op3_level", 0.08),
            ("op1_attack", 0.006),
            (
                "op1_decay",
                if cfg!(target_os = "none") { 0.36 } else { 0.55 },
            ),
            ("op1_sustain", 0.18),
            (
                "op1_release",
                if cfg!(target_os = "none") { 0.12 } else { 0.28 },
            ),
            ("op2_decay", 0.22),
            ("op2_sustain", 0.05),
            ("fm_depth", 0.26),
            ("cutoff", 3_200.0),
        ] {
            set_ctrl(self.fm_synth.as_mut(), p, v);
        }

        // Aux 1: Jon Dattorro Figure-8 Plate Reverb (decay 0.48, damping 0.52)
        self.plate_reverb.decay = 0.48;
        self.plate_reverb.damping = 0.52;
        self.plate_reverb.mix = 1.0;

        // Aux 2: Half-rate i16 Stereo Ping-Pong Delay (pure wet return on aux bus)
        self.aux_delay.ping_pong = true;
        self.aux_delay.feedback = 0.36;
        self.aux_delay.time_sec = 0.234;

        // Master Tape Vibe (subtle 0.10 warmth)
        self.tape.drive = 0.10;
        self.tape.mix = 0.35;

        // Master Limiter (-1.5 dBFS ceiling, +2.6 dB makeup, 32-sample lookahead + -0.3 dBFS soft cap)
        self.limiter.set_params_db(-1.5, 2.6);

        // Per-track Factory FX Rack inserts (matching fx_chain_factory.rs)
        set_ctrl(self.fx_crush.as_mut(), "bits", 8.0);
        set_ctrl(self.fx_crush.as_mut(), "downsample", 4.0);
        set_ctrl(self.fx_crush.as_mut(), "mix", 0.36);
        self.fx_filter.set_params(2_400.0, 0.25);
    }

    /// Map track engine ID to which of our 5 core `tonband` nodes renders it.
    pub fn node_slot_for_engine(engine: u8) -> usize {
        match engine {
            ENG_SAMPLER | ENG_SLICE | ENG_GRANULAR => 0,
            ENG_POLY_SYNTH | ENG_WAVETABLE | ENG_HOWLER => 1,
            ENG_DRUM_MACHINE => 2,
            ENG_BASIC_SYNTH | ENG_WAVEGUIDE => 3,
            _ => 4, // FM, Additive, Resonator
        }
    }

    fn node_mut_by_slot(&mut self, slot: usize) -> &mut dyn GraphNode {
        match slot {
            0 => self.sampler.as_mut(),
            1 => self.poly_synth.as_mut(),
            2 => self.drum_machine.as_mut(),
            3 => self.basic_synth.as_mut(),
            _ => self.fm_synth.as_mut(),
        }
    }

    /// Compute combined per-track modulation offsets `(cut_off, res_off, timbre_off, pitch_semi)`
    /// from LFO, Macro XY, Aftertouch, Pitch Bend, and CC1 Mod Wheel.
    fn eval_track_mod(
        &self,
        tr: usize,
        t: &TrackParams,
        math: &MathTables,
    ) -> (f32, f32, f32, f32) {
        let mut cut = 0.0_f32;
        let mut res = 0.0_f32;
        let mut timbre = 0.0_f32;
        let mut pitch =
            self.pitch_bend[tr] * f32::from(t.bend_range.clamp(1, 12)) + t.pitch_offset_semi();

        let apply =
            |tgt: u8, amt: f32, cut: &mut f32, res: &mut f32, timbre: &mut f32, pitch: &mut f32| {
                match tgt {
                    MOD_CUTOFF => *cut += amt,
                    MOD_PITCH => *pitch += amt * 12.0,
                    MOD_TIMBRE => *timbre += amt,
                    MOD_RES => *res += amt * 0.65,
                    _ => {}
                }
            };

        if t.lfo_depth > 0.005 {
            let p = self.lfo_phase[tr];
            let lfo_v = match t.lfo_shape {
                LFO_SINE => math.sin01(p),
                LFO_TRI => {
                    if p < 0.5 {
                        p * 4.0 - 1.0
                    } else {
                        3.0 - p * 4.0
                    }
                }
                LFO_SQR => {
                    if p < 0.5 {
                        1.0
                    } else {
                        -1.0
                    }
                }
                LFO_SAW => p * 2.0 - 1.0,
                _ => self.lfo_sh[tr],
            };
            apply(
                t.lfo_target,
                lfo_v * t.lfo_depth * 0.45,
                &mut cut,
                &mut res,
                &mut timbre,
                &mut pitch,
            );
        }

        let mx = (t.macro_x - 0.5) * 2.0;
        let my = (t.macro_y - 0.5) * 2.0;
        if absf(mx) > 0.01 {
            apply(
                t.macro_x_tgt,
                mx * 0.42,
                &mut cut,
                &mut res,
                &mut timbre,
                &mut pitch,
            );
        }
        if absf(my) > 0.01 {
            apply(
                t.macro_y_tgt,
                my * 0.42,
                &mut cut,
                &mut res,
                &mut timbre,
                &mut pitch,
            );
        }

        let at = (t.aftertouch as f32) * (1.0 / 127.0);
        if at > 0.01 && t.macro_mode == 2 {
            cut += at * 0.38;
            res += at * 0.20;
            timbre += at * 0.35;
        }
        let cc1 = self.cc_mod[tr];
        if cc1 > 0.01 {
            cut += cc1 * 0.32;
            timbre += cc1 * 0.45;
        }
        (cut, res, timbre, pitch)
    }

    /// Advance LFOs, spring-return Macro XY, and apply per-track modulation offsets.
    pub fn tick_modulation(&mut self, state: &mut GlobalState, math: &MathTables) {
        let dt_sec = (SYNTH_BLOCK_FRAMES as f32) / SYNTH_FS;
        let beat_hz = (state.bpm.max(40) as f32) / 60.0;

        for tr in 0..NTRACKS {
            let t = &mut state.tracks[tr];
            // Smooth spring return on Macro XY when macro_mode == 1 (SPRING)
            if t.macro_mode == 1 {
                if absf(t.macro_x - 0.5) > 0.005 {
                    t.macro_x += (0.5 - t.macro_x) * 0.06;
                }
                if absf(t.macro_y - 0.5) > 0.005 {
                    t.macro_y += (0.5 - t.macro_y) * 0.06;
                }
            }

            let mut pan_off = 0.0_f32;
            let mut vol_mul = 1.0_f32;
            let has_lfo = t.lfo_depth > 0.005;
            if has_lfo {
                let rate_hz = if t.lfo_sync != 0 {
                    // Quantized rhythmic divisions from 1/4 bar to 1/16 note
                    const MULT: [f32; 8] = [0.25, 0.5, 0.75, 1.0, 1.5, 2.0, 3.0, 4.0];
                    let idx = ((t.lfo_rate * 7.99) as usize).min(7);
                    beat_hz * MULT[idx]
                } else {
                    0.1 + t.lfo_rate * t.lfo_rate * 12.0
                };
                let prev = self.lfo_phase[tr];
                let mut next = prev + rate_hz * dt_sec;
                if next >= 1.0 {
                    next -= (next as i32) as f32;
                    self.lfo_sh[tr] = self.mod_rng.next_f32();
                }
                self.lfo_phase[tr] = next;
                let lfo_v = match t.lfo_shape {
                    LFO_SINE => math.sin01(next),
                    LFO_TRI => {
                        if next < 0.5 {
                            next * 4.0 - 1.0
                        } else {
                            3.0 - next * 4.0
                        }
                    }
                    LFO_SQR => {
                        if next < 0.5 {
                            1.0
                        } else {
                            -1.0
                        }
                    }
                    LFO_SAW => next * 2.0 - 1.0,
                    _ => self.lfo_sh[tr],
                };
                match t.lfo_target {
                    MOD_PAN => pan_off += lfo_v * t.lfo_depth * 0.75,
                    MOD_VOL => vol_mul *= (1.0 + lfo_v * t.lfo_depth * 0.55).clamp(0.1, 1.25),
                    _ => {
                        if (self.block_count & 1) == 0
                            && self.eng_last_trig[Self::node_slot_for_engine(t.engine)] != 0
                        {
                            state.track_dirty[tr] = true;
                        }
                    }
                }
            }
            if t.macro_x_tgt == MOD_PAN {
                pan_off += (t.macro_x - 0.5) * 1.4;
            }
            if t.macro_y_tgt == MOD_PAN {
                pan_off += (t.macro_y - 0.5) * 1.4;
            }
            if t.macro_x_tgt == MOD_VOL {
                vol_mul *= clampf(0.4 + t.macro_x * 0.85, 0.1, 1.25);
            }
            if t.macro_y_tgt == MOD_VOL {
                vol_mul *= clampf(0.4 + t.macro_y * 0.85, 0.1, 1.25);
            }
            self.mod_pan_off[tr] = clampf(pan_off, -1.0, 1.0);
            self.mod_vol_mul[tr] = clampf(vol_mul, 0.05, 1.35);
        }
    }

    /// Sync all 8 `eng_p` knobs, ADSR, Filter Env, and live modulation into the track's `tonband 0.2.2` node.
    pub fn sync_track_params(&mut self, t: &TrackParams) {
        let math = MathTables::new(); // lightweight fallback if called without tables
        self.sync_track_params_with_math(t, 0, &math);
    }

    pub fn sync_track_params_with_math(&mut self, t: &TrackParams, tr: usize, math: &MathTables) {
        let slot = Self::node_slot_for_engine(t.engine);
        let (cut_off, res_off, timbre_off, pitch_semi) =
            self.eval_track_mod(tr.min(NTRACKS - 1), t, math);
        let cut_hz = cut_norm_to_hz(clampf(t.cutoff + cut_off, 0.02, 1.0)).min(SYNTH_FS * 0.44);
        let res = clampf(t.res + res_off, 0.0, 0.95);
        let atk = 0.002 + t.amp_a * t.amp_a * 1.2;
        let dec = 0.02 + t.amp_d * t.amp_d * 2.0;
        let sus = clampf(t.amp_s, 0.0, 1.0);
        let rel = 0.015 + t.amp_r * t.amp_r * 1.8;
        let fatk = 0.002 + t.flt_a * t.flt_a * 1.0;
        let fdec = 0.02 + t.flt_d * t.flt_d * 1.6;
        let fsus = clampf(t.flt_s, 0.0, 1.0);
        let frel = 0.015 + t.flt_r * t.flt_r * 1.4;
        let p = &t.eng_p;

        match slot {
            0 => {
                // SamplerNode: pitch, offset, res, decay/fade, drive->vel_cut, loop/reverse
                let n = self.sampler.as_mut();
                set_ctrl(n, "pitch_semitones", (p[0] - 0.5) * 24.0 + pitch_semi);
                set_ctrl(n, "offset_norm", p[1] * 0.75);
                set_ctrl(n, "res", res);
                set_ctrl(n, "fade_out_frames", 128.0 + p[4] * 3500.0);
                set_ctrl(n, "vel_to_cutoff_st", (p[5] + timbre_off) * 24.0);
                set_ctrl(n, "loop_mode", if p[7] > 0.6 { 1.0 } else { 0.0 });
                set_ctrl(
                    n,
                    "reverse_one_shot",
                    if t.engine == ENG_GRANULAR && p[1] > 0.7 {
                        1.0
                    } else {
                        0.0
                    },
                );
            }
            1 => {
                // PolySynthNode: waveform, spread, cutoff, res, unison(capped on FM-1), detune, tine_mix, fenv
                let n = self.poly_synth.as_mut();
                set_ctrl(n, "waveform", (p[0] * 3.99) as i32 as f32);
                set_ctrl(n, "spread", p[1]);
                set_ctrl(n, "cutoff", cut_hz);
                set_ctrl(n, "resonance", res);
                set_ctrl(
                    n,
                    "unison",
                    if cfg!(target_os = "none") {
                        0.0
                    } else {
                        clampf(p[4], 0.0, 1.0)
                    },
                );
                set_ctrl(
                    n,
                    "detune",
                    clampf(p[5] * 0.5 + timbre_off * 0.15, 0.0, 1.0),
                );
                set_ctrl(n, "tine_mix", clampf(p[6] + timbre_off * 0.3, 0.0, 1.0));
                set_ctrl(n, "filter_type", f32::from(t.filter_type % 4));
                set_ctrl(n, "filter_attack", fatk);
                set_ctrl(n, "filter_decay", fdec);
                set_ctrl(n, "filter_sustain", fsus);
                set_ctrl(n, "filter_release", frel);
                set_ctrl(
                    n,
                    "filter_env_amount",
                    clampf(t.flt_depth + (p[7] - 0.5) * 0.4, -1.0, 1.0),
                );
                set_ctrl(n, "attack", atk);
                set_ctrl(n, "decay", dec);
                set_ctrl(n, "sustain", sus);
                set_ctrl(n, "release", rel);
                set_ctrl(n, "pitch", pitch_semi);
                set_ctrl(n, "legato", f32::from(t.mono.min(1)));
                set_ctrl(n, "glide", clampf(t.glide, 0.0, 1.0));
            }
            2 => {
                // DrumMachineNode: pitch, decay, tone, brightness, snap, drive, punch, master_tune
                let n = self.drum_machine.as_mut();
                set_ctrl(n, "pitch", clampf(p[0] + pitch_semi * 0.02, 0.0, 1.0));
                set_ctrl(n, "decay", clampf(p[1] * 0.65 + t.amp_d * 0.35, 0.05, 1.0));
                set_ctrl(n, "tone", clampf(p[2] + cut_off * 0.5, 0.0, 1.0));
                set_ctrl(n, "brightness", clampf(p[3] + res_off * 0.4, 0.0, 1.0));
                set_ctrl(n, "snap", p[4]);
                set_ctrl(n, "drive", clampf(p[5] + timbre_off * 0.3, 0.0, 1.0));
                set_ctrl(n, "punch", p[6]);
                set_ctrl(n, "master_tune", p[7]);
            }
            3 => {
                // SynthNode: wave, detune, cutoff, res, sub, drive, glide, env_mod + ADSR + FltEnv
                let n = self.basic_synth.as_mut();
                set_ctrl(n, "osc1_waveform", (p[0] * 3.99) as i32 as f32);
                set_ctrl(n, "detune", p[1] * 0.5);
                set_ctrl(n, "cutoff", cut_hz);
                set_ctrl(n, "resonance", res);
                set_ctrl(n, "sub_level", clampf(p[4], 0.0, 1.0));
                set_ctrl(n, "drive", clampf(p[5] + timbre_off * 0.35, 0.0, 1.0));
                set_ctrl(n, "glide", clampf(p[6] + t.glide, 0.0, 1.0) * 0.35);
                set_ctrl(n, "legato", f32::from(t.mono.min(1)));
                set_ctrl(
                    n,
                    "env_mod",
                    clampf((t.flt_depth.abs() * 1400.0) + p[7] * 1200.0, 0.0, 4000.0),
                );
                set_ctrl(n, "filter_attack", fatk);
                set_ctrl(n, "filter_decay", fdec);
                set_ctrl(n, "filter_sustain", fsus);
                set_ctrl(n, "filter_release", frel);
                set_ctrl(n, "attack", atk);
                set_ctrl(n, "decay", dec);
                set_ctrl(n, "sustain", sus);
                set_ctrl(n, "release", rel);
                set_ctrl(n, "pitch", pitch_semi);
            }
            _ => {
                // FmSynthNode: op2/op3/op4, fm_depth, feedback, algo, op2_decay, cutoff/res + op1 ADSR
                let n = self.fm_synth.as_mut();
                set_ctrl(n, "op2_level", clampf(p[0] + timbre_off * 0.35, 0.0, 1.2));
                set_ctrl(n, "op3_level", clampf(p[1], 0.0, 1.0));
                set_ctrl(
                    n,
                    "fm_depth",
                    clampf(p[2] * 1.4 + timbre_off * 0.5, 0.0, 4.0),
                );
                set_ctrl(n, "feedback", clampf(p[3] * 2.5, 0.0, 6.0));
                set_ctrl(n, "algo", (p[4] * 7.99) as i32 as f32);
                set_ctrl(n, "op2_decay", 0.03 + p[5] * 1.2);
                set_ctrl(n, "cutoff", cut_hz);
                set_ctrl(n, "resonance", res);
                set_ctrl(n, "op4_level", clampf(p[7], 0.0, 1.0));
                set_ctrl(n, "mod_env_amount", clampf(t.flt_depth.abs(), 0.0, 1.0));
                set_ctrl(n, "op1_attack", atk);
                set_ctrl(
                    n,
                    "op1_decay",
                    if cfg!(target_os = "none") {
                        dec.min(0.65)
                    } else {
                        dec
                    },
                );
                set_ctrl(n, "op1_sustain", sus);
                set_ctrl(
                    n,
                    "op1_release",
                    if cfg!(target_os = "none") {
                        rel.min(0.28)
                    } else {
                        rel
                    },
                );
                set_ctrl(n, "pitch", pitch_semi);
                set_ctrl(n, "legato", f32::from(t.mono.min(1)));
                set_ctrl(n, "glide", t.glide * t.glide);
                // OP1..OP4 pages (printed black-key legends). Shared entries are set above.
                set_ctrl(n, "op1_ratio", fm_ratio_of(t.fm_op(0, OpParam::Ratio)));
                set_ctrl(n, "op2_ratio", fm_ratio_of(t.fm_op(1, OpParam::Ratio)));
                set_ctrl(n, "op3_ratio", fm_ratio_of(t.fm_op(2, OpParam::Ratio)));
                set_ctrl(n, "op4_ratio", fm_ratio_of(t.fm_op(3, OpParam::Ratio)));
                set_ctrl(n, "op1_level", clampf(t.fm_op(0, OpParam::Level), 0.0, 1.0));
                let op_atk = |v: f32| 0.001 + v * v * 1.5;
                let op_dec = |v: f32| 0.01 + v * v * 3.0;
                set_ctrl(n, "op2_attack", op_atk(t.fm_op(1, OpParam::Attack)));
                set_ctrl(n, "op3_attack", op_atk(t.fm_op(2, OpParam::Attack)));
                set_ctrl(n, "op4_attack", op_atk(t.fm_op(3, OpParam::Attack)));
                set_ctrl(n, "op3_decay", op_dec(t.fm_op(2, OpParam::Decay)));
                set_ctrl(n, "op4_decay", op_dec(t.fm_op(3, OpParam::Decay)));
            }
        }
    }

    pub fn sync_all_tracks(&mut self, tracks: &[TrackParams; NTRACKS], math: &MathTables) {
        for (tr, t) in tracks.iter().enumerate() {
            self.sync_track_params_with_math(t, tr, math);
        }
    }

    pub fn note_on(
        &mut self,
        tracks: &mut [TrackParams; NTRACKS],
        tr: usize,
        note: u8,
        vel: u8,
        pad_override: u8,
    ) {
        if tr >= NTRACKS {
            return;
        }
        let t = &mut tracks[tr];
        let slot = Self::node_slot_for_engine(t.engine);
        let actual_note = if slot == 0 && pad_override > 0 {
            drum_note_for_pad((pad_override - 1) % 8)
        } else if slot == 2 && pad_override > 0 {
            match (pad_override - 1) % 8 {
                0 => 36,
                1 => 38,
                2 => 42,
                3 => 39,
                4 => 46,
                5 => 37,
                6 => 47,
                _ => 50,
            }
        } else {
            note
        };
        let vf = clampf((vel as f32) * (1.0 / 127.0), 0.06, 1.0);
        self.slot_owner[slot] = tr;
        self.eng_last_trig[slot] = self.block_count.wrapping_add(1).max(1);
        self.eng_quiet_blocks[slot] = 0;
        let ev = TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: (tr & 0x0F) as u8,
                note: actual_note,
                velocity: vf,
            },
        };
        self.node_mut_by_slot(slot).handle_midi_event(ev);
        t.activity = 1.0;
        t.last_note = actual_note;
    }

    pub fn note_off(&mut self, tr: usize, engine: u8, note: u8) {
        if tr >= NTRACKS {
            return;
        }
        let slot = Self::node_slot_for_engine(engine);
        let ev = TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOff {
                channel: (tr & 0x0F) as u8,
                note,
                velocity: 0.0,
            },
        };
        self.node_mut_by_slot(slot).handle_midi_event(ev);
    }

    /// Route real FM-1 hardware polyphonic aftertouch (`0..=127`) into `tonband`
    /// as `MidiEvent::PolyPressure` + track expression target!
    pub fn set_pressure(
        &mut self,
        tracks: &mut [TrackParams; NTRACKS],
        tr: usize,
        note: u8,
        pressure: u8,
    ) {
        if tr >= NTRACKS {
            return;
        }
        let pf = clampf((pressure as f32) * (1.0 / 127.0), 0.0, 1.0);
        self.eng_poly_pressure[tr] = pf;
        tracks[tr].aftertouch = pressure;
        let slot = Self::node_slot_for_engine(tracks[tr].engine);
        let ev = TimedMidiEvent {
            timing: 0,
            event: MidiEvent::PolyPressure {
                channel: (tr & 0x0F) as u8,
                note,
                pressure: pf,
            },
        };
        self.node_mut_by_slot(slot).handle_midi_event(ev);
    }

    pub fn on_midi_cc(&mut self, state: &mut GlobalState, tr: usize, cc: u8, val: u8) {
        if tr >= NTRACKS {
            return;
        }
        let v = (val as f32) * (1.0 / 127.0);
        match cc {
            1 => self.cc_mod[tr] = v,                   // Mod wheel -> cutoff/timbre
            7 => state.tracks[tr].vol = v * 1.25,       // Volume
            10 => state.tracks[tr].pan = v * 2.0 - 1.0, // Pan
            64 => {
                // Sustain pedal: stretch release
                if val >= 64 {
                    state.tracks[tr].amp_r = state.tracks[tr].amp_r.max(0.72);
                }
            }
            71 => state.tracks[tr].res = v.clamp(0.0, 0.92), // Resonance
            74 => state.tracks[tr].cutoff = v.clamp(0.04, 1.0), // Brightness / Cutoff
            91 => state.tracks[tr].rev_send = v,             // Reverb send
            93 => state.tracks[tr].dly_send = v,             // Delay send
            120 | 123 => self.all_notes_off(),               // All Sound/Notes Off
            _ => {}
        }
        state.track_dirty[tr] = true;
    }

    pub fn on_midi_pitch_bend(&mut self, state: &mut GlobalState, tr: usize, val: i16) {
        if tr >= NTRACKS {
            return;
        }
        self.pitch_bend[tr] = clampf((val as f32) / 8192.0, -1.0, 1.0);
        state.track_dirty[tr] = true;
    }

    pub fn on_midi_channel_pressure(&mut self, state: &mut GlobalState, tr: usize, pressure: u8) {
        if tr >= NTRACKS {
            return;
        }
        state.tracks[tr].aftertouch = pressure;
        state.track_dirty[tr] = true;
    }

    /// Distinct sonic identity for all 12 selectable engine types.
    pub fn apply_engine_profile(t: &mut TrackParams) {
        match t.engine {
            ENG_SAMPLER => {
                t.eng_p = [0.50, 0.00, 0.85, 0.12, 0.55, 0.10, 0.25, 0.00];
                t.cutoff = 0.85;
                t.res = 0.12;
            }
            ENG_SLICE => {
                t.eng_p = [0.50, 0.22, 0.80, 0.16, 0.35, 0.18, 0.20, 0.00];
                t.cutoff = 0.80;
                t.res = 0.16;
            }
            ENG_BASIC_SYNTH => {
                t.eng_p = [0.00, 0.08, 0.42, 0.12, 0.45, 0.24, 0.08, 0.65];
                t.cutoff = 0.42;
                t.res = 0.12;
                t.amp_a = 0.02;
                t.amp_d = 0.32;
                t.amp_s = 0.32;
                t.amp_r = 0.18;
            }
            ENG_POLY_SYNTH => {
                t.eng_p = [0.00, 0.78, 0.78, 0.06, 0.25, 0.16, 0.22, 0.30];
                t.cutoff = 0.78;
                t.res = 0.06;
                t.amp_a = 0.12;
                t.amp_d = 0.65;
                t.amp_s = 0.80;
                t.amp_r = 0.36;
            }
            ENG_FM_SYNTH => {
                t.eng_p = [0.28, 0.08, 0.26, 0.12, 0.15, 0.22, 0.65, 0.04];
                t.cutoff = 0.65;
                t.res = 0.10;
                t.amp_a = 0.02;
                t.amp_d = 0.38;
                t.amp_s = 0.18;
                t.amp_r = 0.22;
            }
            ENG_WAVETABLE => {
                // Bright evolving pad profile on PolySynth
                t.eng_p = [0.55, 0.90, 0.68, 0.26, 0.30, 0.32, 0.42, 0.55];
                t.cutoff = 0.68;
                t.res = 0.26;
                t.amp_a = 0.18;
                t.amp_d = 0.60;
                t.amp_s = 0.72;
                t.amp_r = 0.44;
            }
            ENG_HOWLER => {
                // Lush detuned vocal/horn lead on PolySynth
                t.eng_p = [0.30, 0.85, 0.58, 0.42, 0.20, 0.40, 0.65, 0.70];
                t.cutoff = 0.58;
                t.res = 0.42;
                t.amp_a = 0.06;
                t.amp_d = 0.38;
                t.amp_s = 0.68;
                t.amp_r = 0.30;
            }
            ENG_DRUM_MACHINE => {
                t.eng_p = [0.42, 0.50, 0.44, 0.42, 0.14, 0.18, 0.52, 0.50];
                t.cutoff = 0.72;
                t.res = 0.10;
            }
            ENG_ADDITIVE => {
                // Glassy harmonic organ on FmSynth
                t.eng_p = [0.52, 0.38, 0.42, 0.05, 0.75, 0.45, 0.78, 0.28];
                t.cutoff = 0.78;
                t.res = 0.08;
                t.amp_a = 0.04;
                t.amp_d = 0.45;
                t.amp_s = 0.55;
                t.amp_r = 0.32;
            }
            ENG_RESONATOR => {
                // Metallic plucked resonator on FmSynth
                t.eng_p = [0.68, 0.45, 0.62, 0.55, 0.40, 0.18, 0.56, 0.35];
                t.cutoff = 0.56;
                t.res = 0.38;
                t.amp_a = 0.01;
                t.amp_d = 0.28;
                t.amp_s = 0.08;
                t.amp_r = 0.24;
            }
            ENG_WAVEGUIDE => {
                // Plucked acoustic bass/string on BasicSynth
                t.eng_p = [0.60, 0.18, 0.58, 0.35, 0.22, 0.14, 0.12, 0.78];
                t.cutoff = 0.58;
                t.res = 0.35;
                t.amp_a = 0.008;
                t.amp_d = 0.28;
                t.amp_s = 0.12;
                t.amp_r = 0.22;
            }
            _ => {
                // ENG_GRANULAR: ambient texture on Sampler
                t.eng_p = [0.62, 0.72, 0.72, 0.22, 0.85, 0.28, 0.55, 1.00];
                t.cutoff = 0.72;
                t.res = 0.22;
            }
        }
    }

    /// Apply one of 6 curated factory presets for the track's engine.
    pub fn apply_preset(t: &mut TrackParams, preset: usize) {
        let p = preset % NPRESETS;
        t.preset_idx = p as u8;
        Self::apply_engine_profile(t);
        let pf = p as f32;
        match p {
            0 => {} // Signature engine preset
            1 => {
                // Warm Lush Pad / Deep
                t.cutoff = (t.cutoff - 0.16).clamp(0.18, 0.92);
                t.amp_a = 0.22;
                t.amp_s = 0.78;
                t.amp_r = 0.45;
                t.eng_p[2] = t.cutoff;
            }
            2 => {
                // Plucky / Percussive
                t.amp_a = 0.01;
                t.amp_d = 0.18;
                t.amp_s = 0.08;
                t.amp_r = 0.12;
                t.flt_depth = 0.72;
                t.res = (t.res + 0.18).min(0.75);
                t.eng_p[3] = t.res;
            }
            3 => {
                // Bright / Acid / Aggressive
                t.cutoff = (t.cutoff + 0.16).clamp(0.25, 0.96);
                t.res = (t.res + 0.30).min(0.82);
                t.eng_p[5] = (t.eng_p[5] + 0.35).min(0.95);
                t.eng_p[2] = t.cutoff;
                t.eng_p[3] = t.res;
            }
            4 => {
                // Dreamy / Slow Swell
                t.amp_a = 0.42;
                t.amp_d = 0.58;
                t.amp_s = 0.65;
                t.amp_r = 0.55;
                t.eng_p[1] = (t.eng_p[1] + 0.25).min(0.95);
            }
            _ => {
                // Lo-Fi / Vintage Detuned
                t.cutoff = (0.38 + pf * 0.03).clamp(0.2, 0.75);
                t.eng_p[1] = 0.62;
                t.eng_p[5] = 0.48;
                t.eng_p[2] = t.cutoff;
            }
        }
    }

    pub fn all_notes_off(&mut self) {
        for slot in 0..5 {
            self.node_mut_by_slot(slot).reset();
            self.eng_last_trig[slot] = 0;
        }
        self.eng_quiet_blocks = [0; 5];
        self.slot_cur_gl = [0.0; 5];
        self.slot_cur_gr = [0.0; 5];
        self.chorus.reset();
        self.plate_reverb.reset();
        self.aux_delay.reset();
        self.perform_fx.reset();
        self.hweq.reset();
        self.rev_tail_blocks = 0;
        self.dly_tail_blocks = 0;
        self.up_prev_l = 0.0;
        self.up_prev_r = 0.0;
    }

    pub fn shed_oldest_voice(&mut self) {
        // Bump hysteresis governor immediately when audio thread reports a hot block
        self.shed_level = self.shed_level.saturating_add(1).min(2);
        self.shed_hold = 16;
        self.fx_auto_bypassed = self.shed_level > 0;
    }

    fn update_cpu_governor(&mut self, cpu_pct: u32) {
        // Smooth EMA: 75% old + 25% new
        self.cpu_ema = (self.cpu_ema * 3 + cpu_pct) >> 2;
        if cpu_pct >= 68 {
            self.shed_level = 2;
            self.shed_hold = 24;
        } else if cpu_pct >= 60 && self.shed_level < 1 {
            self.shed_level = 1;
            self.shed_hold = 24;
        } else if self.shed_hold > 0 {
            self.shed_hold -= 1;
        } else if self.cpu_ema < 52 && self.shed_level > 0 {
            self.shed_level -= 1;
            self.shed_hold = 12;
        }
        self.fx_auto_bypassed = self.shed_level > 0;
    }

    fn sync_master_nodes(&mut self, state: &GlobalState) {
        let bpm_changed = state.bpm != self.last_bpm;
        if bpm_changed
            || state.fx.dly_time != self.last_dly_time
            || state.fx.dly_fb != self.last_dly_fb
        {
            let q_sec = 60.0 / (state.bpm.max(40) as f32);
            let d_sec = match state.fx.dly_time {
                0 => q_sec * 0.25,
                1 => (q_sec * 0.5).min(DLY_MAX_SEC),
                2 => (q_sec * 0.75).min(DLY_MAX_SEC), // full dotted 1/8 @ 128 BPM on FM-1!
                _ => q_sec.min(DLY_MAX_SEC),
            };
            self.aux_delay.time_sec = d_sec.clamp(0.02, DLY_MAX_SEC);
            self.aux_delay.feedback = clampf((state.fx.dly_fb as f32) * 0.01, 0.0, 0.88);
            self.last_bpm = state.bpm;
            self.last_dly_time = state.fx.dly_time;
            self.last_dly_fb = state.fx.dly_fb;
        }
        let wash_on = (state.perf_fx_mask & (1 << PFX_WASH)) != 0;
        if state.fx.rev_decay != self.last_rev_decay
            || state.fx.rev_damp != self.last_rev_damp
            || state.perf_fx_mask != self.last_pfx_mask
        {
            let base_decay = clampf((state.fx.rev_decay as f32) * 0.0085 + 0.04, 0.12, 0.90);
            self.plate_reverb.decay = if wash_on { 0.92 } else { base_decay };
            self.plate_reverb.damping = if wash_on {
                0.22
            } else {
                clampf((state.fx.rev_damp as f32) * 0.0085 + 0.05, 0.08, 0.92)
            };
            self.last_rev_decay = state.fx.rev_decay;
            self.last_rev_damp = state.fx.rev_damp;
        }
        if (state.master.tape_sat - self.last_tape_sat).abs() > 0.01 {
            self.tape.drive = clampf(state.master.tape_sat, 0.0, 1.0);
            self.tape.mix = if state.master.tape_sat > 0.01 {
                0.35
            } else {
                0.0
            };
            self.last_tape_sat = state.master.tape_sat;
        }
        if (state.master.lim_ceil_db - self.last_lim_ceil).abs() > 0.05
            || (state.master.makeup_db - self.last_makeup).abs() > 0.05
        {
            self.limiter
                .set_params_db(state.master.lim_ceil_db, state.master.makeup_db);
            self.last_lim_ceil = state.master.lim_ceil_db;
            self.last_makeup = state.master.makeup_db;
        }
        if state.perf_fx_mask != self.last_pfx_mask || bpm_changed {
            self.perform_fx
                .set_mask(state.perf_fx_mask, state.bpm as f32);
            self.last_pfx_mask = state.perf_fx_mask;
        }
        self.hweq.params = state.master;
    }

    fn run_interleaved_node(
        node: &mut dyn GraphNode,
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
        frames: usize,
        buf: &mut [f32],
    ) {
        let mut ab = pool.get_audio_buffer_zeroed(frames, 2);
        {
            let raw = ab.as_raw_mut();
            let lim = (raw.len() / 2).min(frames).min(buf.len() / 2);
            raw[..lim * 2].copy_from_slice(&buf[..lim * 2]);
        }
        let mut inp = pool.get_data_batch(1);
        inp.push(DataValue::Audio(ab));
        let mut out = node.process_buffer(inp, frames, pool, ctx);
        if let Some(oab) = out.take_audio(0, pool) {
            let raw = oab.as_raw();
            let lim = (raw.len() / 2).min(frames).min(buf.len() / 2);
            for i in 0..lim * 2 {
                buf[i] = if raw[i].is_finite() { raw[i] } else { 0.0 };
            }
            oab.recycle(pool);
        }
        pool.return_data_batch(out);
    }

    fn run_synth_slot(
        node: &mut dyn GraphNode,
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
        frames: usize,
        dst: &mut [f32],
    ) -> f32 {
        let inp = pool.get_data_batch(1);
        let mut out = node.process_buffer(inp, frames, pool, ctx);
        let mut peak = 0.0_f32;
        if let Some(oab) = out.take_audio(0, pool) {
            let raw = oab.as_raw();
            let chs = (raw.len() / frames).max(1);
            let n = frames.min(dst.len() / 2);
            if chs >= 2 {
                for i in 0..n {
                    let l = if raw[i * chs].is_finite() {
                        raw[i * chs]
                    } else {
                        0.0
                    };
                    let r = if raw[i * chs + 1].is_finite() {
                        raw[i * chs + 1]
                    } else {
                        0.0
                    };
                    dst[i * 2] = l;
                    dst[i * 2 + 1] = r;
                    peak = peak.max(absf(l)).max(absf(r));
                }
            } else {
                for i in 0..n {
                    let m = if raw[i].is_finite() { raw[i] } else { 0.0 };
                    dst[i * 2] = m;
                    dst[i * 2 + 1] = m;
                    peak = peak.max(absf(m));
                }
            }
            oab.recycle(pool);
        } else {
            dst[..frames * 2].fill(0.0);
        }
        pool.return_data_batch(out);
        peak
    }

    /// Render one stereo block (`frames <= BLOCK_FRAMES`) through the full `tonband 0.2.2`
    /// signal chain + FM-1 hardware `JL_EQ` + 32-sample lookahead true-peak limiter and write
    /// signed Q23 words to `out`.
    pub fn render_block_q23(
        &mut self,
        state: &mut GlobalState,
        math: &MathTables,
        out: &mut [[i32; 2]],
    ) {
        self.render_block_q23_budgeted(state, math, out, &|| false, &|| false);
    }

    #[inline(never)]
    pub fn render_block_q23_budgeted(
        &mut self,
        state: &mut GlobalState,
        math: &MathTables,
        out: &mut [[i32; 2]],
        fx_budget_hot: &dyn Fn() -> bool,
        slot_budget_hot: &dyn Fn() -> bool,
    ) {
        let n = out.len().min(BLOCK_FRAMES);
        let ns = (n / SYNTH_DIV).max(1);
        self.block_count = self.block_count.wrapping_add(1);
        self.update_cpu_governor(state.cpu_pct);
        state.fx_auto_bypassed = self.fx_auto_bypassed;
        self.sync_master_nodes(state);

        // Advance per-track LFO / Macro XY spring modulation, then sync at most 1 dirty track (round-robin)
        self.tick_modulation(state, math);
        for offset in 0..NTRACKS {
            let tr = (self.sync_cursor + offset) % NTRACKS;
            if state.track_dirty[tr] {
                let t = state.tracks[tr];
                self.sync_track_params_with_math(&t, tr, math);
                state.track_dirty[tr] = false;
                self.sync_cursor = (tr + 1) % NTRACKS;
                break;
            }
        }

        let transport = tonband::graph::Transport {
            bpm: state.bpm as f32,
            playing: state.playing,
            ..Default::default()
        };
        let mut ctx =
            ProcessContext::new(SYNTH_FS, 2, if BLOCK_FRAMES == 256 { 5_800 } else { 2_900 });
        ctx.transport = &transport;
        ctx.auto_bypass_active = self.fx_auto_bypassed;

        self.mix_l[..ns].fill(0.0);
        self.mix_r[..ns].fill(0.0);
        self.rev_l[..ns].fill(0.0);
        self.rev_r[..ns].fill(0.0);
        self.dly_l[..ns].fill(0.0);
        self.dly_r[..ns].fill(0.0);

        let any_solo = state.tracks.iter().any(|t| t.solo != 0);

        // Default trims calibrated to match monkey_business.rs
        const SLOT_TRIM: [f32; 5] = [0.95, 0.72, 0.85, 0.72, 0.76];
        const FX_TAIL_BLOCKS: u16 = if BLOCK_FRAMES == 256 { 200 } else { 400 };
        let inv_ns = 1.0 / (ns as f32);
        let mut any_eng_audio = false;
        let mut rev_send_active = false;
        let mut dly_send_active = false;
        let mut slot_rendered = [false; 5];
        let mut slot_track = [0usize; 5];

        let slot_order = if (self.block_count & 1) == 0 {
            [2usize, 0, 3, 1, 4]
        } else {
            [2usize, 0, 3, 4, 1]
        };
        for slot in slot_order {
            if (slot == 1 || slot == 4) && slot_budget_hot() {
                self.slot_cur_gl[slot] *= 0.5;
                self.slot_cur_gr[slot] *= 0.5;
                continue;
            }
            let age = self.block_count.wrapping_sub(self.eng_last_trig[slot]);
            if self.eng_last_trig[slot] == 0 || age > 1_800 {
                self.slot_cur_gl[slot] = 0.0;
                self.slot_cur_gr[slot] = 0.0;
                continue;
            }
            // Prefer the most recent track that triggered this slot (so T5/T6/T7 own their sound!)
            let owner = self.slot_owner[slot].min(NTRACKS - 1);
            let tr = if Self::node_slot_for_engine(state.tracks[owner].engine) == slot {
                owner
            } else {
                match state
                    .tracks
                    .iter()
                    .position(|t| Self::node_slot_for_engine(t.engine) == slot)
                {
                    Some(idx) => idx,
                    None => continue,
                }
            };
            slot_track[slot] = tr;
            slot_rendered[slot] = true;

            let t_muted = state.tracks[tr].mute != 0 || (any_solo && state.tracks[tr].solo == 0);
            let pan = clampf(state.tracks[tr].pan + self.mod_pan_off[tr], -1.0, 1.0);
            let vol = if t_muted {
                0.0
            } else {
                state.tracks[tr].vol * self.mod_vol_mul[tr]
            };
            let target_gl = SLOT_TRIM[slot] * vol * (1.0 - pan * 0.45);
            let target_gr = SLOT_TRIM[slot] * vol * (1.0 + pan * 0.45);
            let start_gl = self.slot_cur_gl[slot];
            let start_gr = self.slot_cur_gr[slot];

            // Skip DSP only when completely muted AND gain ramp already reached zero
            if t_muted && start_gl < 1e-4 && start_gr < 1e-4 {
                self.slot_cur_gl[slot] = 0.0;
                self.slot_cur_gr[slot] = 0.0;
                continue;
            }

            let rs = state.tracks[tr].rev_send;
            let ds = state.tracks[tr].dly_send;
            let chain = state.tracks[tr].fx_chain;
            let mut fx_rs = rs;
            let mut fx_ds = ds;
            let direct_mix = chain == 0 || chain == 1 || self.shed_level > 0;

            let peak = if direct_mix {
                if chain == 1 && self.shed_level == 0 {
                    fx_ds = (fx_ds + 0.35).min(0.95);
                    fx_rs = (fx_rs + 0.25).min(0.95);
                }
                let has_rev = fx_rs > 0.005;
                let has_dly = fx_ds > 0.005;
                let step_gl = (target_gl - start_gl) * inv_ns;
                let step_gr = (target_gr - start_gr) * inv_ns;
                let mut cur_gl = start_gl;
                let mut cur_gr = start_gr;
                let mut pk = 0.0_f32;
                let node: &mut dyn GraphNode = match slot {
                    0 => self.sampler.as_mut(),
                    1 => self.poly_synth.as_mut(),
                    2 => self.drum_machine.as_mut(),
                    3 => self.basic_synth.as_mut(),
                    _ => self.fm_synth.as_mut(),
                };
                let inp = self.pool.get_data_batch(1);
                let mut out_b = node.process_buffer(inp, ns, &mut self.pool, &ctx);
                if let Some(oab) = out_b.take_audio(0, &mut self.pool) {
                    let raw = oab.as_raw();
                    let chs = (raw.len() / ns).max(1);
                    if chs >= 2 {
                        for i in 0..ns {
                            cur_gl += step_gl;
                            cur_gr += step_gr;
                            let rl = raw[i * chs];
                            let rr = raw[i * chs + 1];
                            let fl = if rl.is_finite() { rl } else { 0.0 };
                            let fr = if rr.is_finite() { rr } else { 0.0 };
                            pk = pk.max(absf(fl)).max(absf(fr));
                            let l = fl * cur_gl;
                            let r = fr * cur_gr;
                            self.mix_l[i] += l;
                            self.mix_r[i] += r;
                            if has_rev {
                                self.rev_l[i] += l * fx_rs;
                                self.rev_r[i] += r * fx_rs;
                            }
                            if has_dly {
                                self.dly_l[i] += l * fx_ds;
                                self.dly_r[i] += r * fx_ds;
                            }
                        }
                    } else {
                        for i in 0..ns {
                            cur_gl += step_gl;
                            cur_gr += step_gr;
                            let rm = raw[i];
                            let fm = if rm.is_finite() { rm } else { 0.0 };
                            pk = pk.max(absf(fm));
                            let l = fm * cur_gl;
                            let r = fm * cur_gr;
                            self.mix_l[i] += l;
                            self.mix_r[i] += r;
                            if has_rev {
                                self.rev_l[i] += l * fx_rs;
                                self.rev_r[i] += r * fx_rs;
                            }
                            if has_dly {
                                self.dly_l[i] += l * fx_ds;
                                self.dly_r[i] += r * fx_ds;
                            }
                        }
                    }
                    oab.recycle(&mut self.pool);
                }
                self.pool.return_data_batch(out_b);
                pk
            } else {
                let pk = match slot {
                    0 => Self::run_synth_slot(
                        self.sampler.as_mut(),
                        &mut self.pool,
                        &ctx,
                        ns,
                        &mut self.eng_buf,
                    ),
                    1 => Self::run_synth_slot(
                        self.poly_synth.as_mut(),
                        &mut self.pool,
                        &ctx,
                        ns,
                        &mut self.eng_buf,
                    ),
                    2 => Self::run_synth_slot(
                        self.drum_machine.as_mut(),
                        &mut self.pool,
                        &ctx,
                        ns,
                        &mut self.eng_buf,
                    ),
                    3 => Self::run_synth_slot(
                        self.basic_synth.as_mut(),
                        &mut self.pool,
                        &ctx,
                        ns,
                        &mut self.eng_buf,
                    ),
                    _ => Self::run_synth_slot(
                        self.fm_synth.as_mut(),
                        &mut self.pool,
                        &ctx,
                        ns,
                        &mut self.eng_buf,
                    ),
                };
                match chain {
                    2 => {
                        Self::run_interleaved_node(
                            self.fx_crush.as_mut(),
                            &mut self.pool,
                            &ctx,
                            ns,
                            &mut self.eng_buf,
                        );
                        for i in 0..ns {
                            self.tmp_l[i] = self.eng_buf[i * 2];
                            self.tmp_r[i] = self.eng_buf[i * 2 + 1];
                        }
                        self.fx_filter
                            .process_stereo_in_place(&mut self.tmp_l[..ns], &mut self.tmp_r[..ns]);
                        for i in 0..ns {
                            self.eng_buf[i * 2] = self.tmp_l[i];
                            self.eng_buf[i * 2 + 1] = self.tmp_r[i];
                        }
                    }
                    _ => {
                        for i in 0..ns {
                            let fl = self.eng_buf[i * 2];
                            let fr = self.eng_buf[i * 2 + 1];
                            let mid = 0.5 * (fl + fr);
                            let side = 0.72 * (fl - fr);
                            self.eng_buf[i * 2] = mid + side;
                            self.eng_buf[i * 2 + 1] = mid - side;
                        }
                        fx_rs = (fx_rs + 0.42).min(0.95);
                    }
                }
                let step_gl = (target_gl - start_gl) * inv_ns;
                let step_gr = (target_gr - start_gr) * inv_ns;
                let mut cur_gl = start_gl;
                let mut cur_gr = start_gr;
                let has_rev = fx_rs > 0.005;
                let has_dly = fx_ds > 0.005;
                for i in 0..ns {
                    cur_gl += step_gl;
                    cur_gr += step_gr;
                    let l = self.eng_buf[i * 2] * cur_gl;
                    let r = self.eng_buf[i * 2 + 1] * cur_gr;
                    self.mix_l[i] += l;
                    self.mix_r[i] += r;
                    if has_rev {
                        self.rev_l[i] += l * fx_rs;
                        self.rev_r[i] += r * fx_rs;
                    }
                    if has_dly {
                        self.dly_l[i] += l * fx_ds;
                        self.dly_r[i] += r * fx_ds;
                    }
                }
                pk
            };

            if peak < 1e-5 {
                let q = self.eng_quiet_blocks[slot].saturating_add(1);
                self.eng_quiet_blocks[slot] = q;
                if q >= 2 {
                    self.eng_last_trig[slot] = 0;
                }
            } else {
                self.eng_quiet_blocks[slot] = 0;
            }
            if peak > 1e-6 && !t_muted {
                any_eng_audio = true;
                if fx_rs > 0.01 {
                    rev_send_active = true;
                }
                if fx_ds > 0.01 {
                    dly_send_active = true;
                }
            }
            self.slot_cur_gl[slot] = target_gl;
            self.slot_cur_gr[slot] = target_gr;

            let t = &mut state.tracks[tr];
            let shown_pk = if t_muted { 0.0 } else { peak };
            t.level = if shown_pk > t.level {
                shown_pk
            } else {
                t.level * 0.86
            };
            t.activity *= 0.90;
        }
        for (tr, t) in state.tracks.iter_mut().enumerate() {
            if !slot_rendered
                .iter()
                .enumerate()
                .any(|(s, &u)| u && slot_track[s] == tr)
            {
                t.level *= 0.84;
                t.activity *= 0.88;
            }
        }

        let fx_hot = fx_budget_hot();

        // Stereo quadrature chorus on synth bus (only when enabled, sounding, budget ok, and shed_level < 2)
        if !fx_hot && state.fx.cho_mix > 0 && self.shed_level < 2 && any_eng_audio {
            self.chorus.process_stereo_in_place(
                math,
                (state.fx.cho_mix as f32) * 0.01,
                &mut self.mix_l[..ns],
                &mut self.mix_r[..ns],
            );
        }

        // Aux 1: Jon Dattorro Figure-8 Plate Reverb (pure wet return; boosted on PFX_WASH)
        let wash_on = (state.perf_fx_mask & (1 << PFX_WASH)) != 0;
        if rev_send_active || (wash_on && any_eng_audio) {
            self.rev_tail_blocks = FX_TAIL_BLOCKS;
        } else {
            self.rev_tail_blocks = self.rev_tail_blocks.saturating_sub(1);
        }
        let rev_amt = if wash_on {
            0.95
        } else {
            (state.fx.rev_mix as f32) * 0.01 * 0.80
        };
        if !fx_hot && rev_amt > 0.01 && self.shed_level < 2 && self.rev_tail_blocks > 0 {
            if wash_on {
                for i in 0..ns {
                    self.rev_l[i] += self.mix_l[i] * 0.45;
                    self.rev_r[i] += self.mix_r[i] * 0.45;
                }
            }
            self.plate_reverb
                .process_stereo_in_place(&mut self.rev_l[..ns], &mut self.rev_r[..ns]);
            for i in 0..ns {
                self.mix_l[i] += self.rev_l[i] * rev_amt;
                self.mix_r[i] += self.rev_r[i] * rev_amt;
            }
        }

        // Aux 2: Compact sub-rate i16 stereo ping-pong dub delay (16 KiB)
        if dly_send_active {
            self.dly_tail_blocks = FX_TAIL_BLOCKS;
        } else {
            self.dly_tail_blocks = self.dly_tail_blocks.saturating_sub(1);
        }
        let dly_amt = (state.fx.dly_mix as f32) * 0.01 * 0.65;
        if !fx_hot && dly_amt > 0.01 && self.shed_level < 2 && self.dly_tail_blocks > 0 {
            self.aux_delay.process_stereo_pure_wet(
                &self.dly_l[..ns],
                &self.dly_r[..ns],
                &mut self.tmp_l[..ns],
                &mut self.tmp_r[..ns],
            );
            for i in 0..ns {
                self.mix_l[i] += self.tmp_l[i] * dly_amt;
                self.mix_r[i] += self.tmp_r[i] * dly_amt;
            }
        }

        // 2× linear upsample in-place (backward pass) from SYNTH_FS to full 44.1 kHz
        if SYNTH_DIV == 2 && n >= ns * 2 {
            let last_l = self.mix_l[ns - 1];
            let last_r = self.mix_r[ns - 1];
            let prev_l = self.up_prev_l;
            let prev_r = self.up_prev_r;
            for i in (0..ns).rev() {
                let sl = self.mix_l[i];
                let sr = self.mix_r[i];
                let pl = if i == 0 { prev_l } else { self.mix_l[i - 1] };
                let pr = if i == 0 { prev_r } else { self.mix_r[i - 1] };
                self.mix_l[i * 2] = 0.5 * (pl + sl);
                self.mix_l[i * 2 + 1] = sl;
                self.mix_r[i * 2] = 0.5 * (pr + sr);
                self.mix_r[i * 2 + 1] = sr;
            }
            self.up_prev_l = last_l;
            self.up_prev_r = last_r;
        }

        let pfx_active = state.perf_fx_mask != 0 || self.perform_fx.tape_speed < 0.999;
        let tape_active = !fx_hot
            && state.master.tape_sat > 0.01
            && self.shed_level == 0
            && (any_eng_audio || self.rev_tail_blocks > 0 || self.dly_tail_blocks > 0);
        // FM-1 Hardware JL_EQ 6-biquad mastering EQ (NEVER bypassed; includes 28 Hz sub-sonic guard)
        let eff_hpf = if (state.perf_fx_mask & (1 << PFX_HPF_SWEEP)) != 0 {
            state.master.hpf_hz.max(1_200.0)
        } else {
            state.master.hpf_hz
        };
        let eff_lpf = if (state.perf_fx_mask & (1 << PFX_LPF_SWEEP)) != 0 {
            state.master.lpf_hz.min(680.0)
        } else {
            state.master.lpf_hz
        };

        // Pre-EQ bus conditioning
        for i in 0..n {
            self.mix_l[i] = soft_bus_knee(self.mix_l[i]);
            self.mix_r[i] = soft_bus_knee(self.mix_r[i]);
        }
        if pfx_active {
            self.perform_fx
                .process_stereo_in_place(&mut self.mix_l[..n], &mut self.mix_r[..n]);
        } else if matches!(state.screen, Screen::Perform | Screen::Session) {
            self.perform_fx.feed_dry(&self.mix_l[..n], &self.mix_r[..n]);
        }
        if tape_active {
            self.tape
                .process_stereo_in_place(&mut self.mix_l[..n], &mut self.mix_r[..n]);
        }

        // 1-block zero-wait async ping-pong JL_EQ (no intermediate tmp_l/tmp_r copy on hardware;
        // synchronous 0-latency software fallback on host tests).
        self.hweq.swap_stereo_in_place(
            eff_hpf,
            eff_lpf,
            &mut self.mix_l[..n],
            &mut self.mix_r[..n],
        );
        state.hweq_runs = self.hweq.hw.runs;

        // 32-sample lookahead true-peak MasterLimiterNode + DC blocker + -0.3 dBFS soft cap (NEVER bypassed!)
        self.limiter
            .process_stereo_in_place(&mut self.mix_l[..n], &mut self.mix_r[..n]);

        // Metering, FFT ring feed, scope buffer, and Q23 DAC conversion
        const Q23_SCALE: f32 = 8_388_607.0;
        let mut pk_l = 0.0_f32;
        let mut pk_r = 0.0_f32;
        let mut sum_sq_l = 0.0_f32;
        let mut sum_sq_r = 0.0_f32;
        let scope_len = state.scope_buf.len();
        for i in 0..n {
            let l = clampf(self.mix_l[i], -LIM_HARD_CEIL, LIM_HARD_CEIL);
            let r = clampf(self.mix_r[i], -LIM_HARD_CEIL, LIM_HARD_CEIL);
            pk_l = pk_l.max(absf(l));
            pk_r = pk_r.max(absf(r));
            sum_sq_l += l * l;
            sum_sq_r += r * r;
            let mono = (l + r) * 0.5;
            self.fft_ring[self.fft_wr & (FFT_N - 1)] = (mono * 30_000.0) as i16;
            self.fft_wr = self.fft_wr.wrapping_add(1);
            if i < scope_len {
                state.scope_buf[i] = (mono * 44.0) as i8;
            }
            out[i] = [(l * Q23_SCALE) as i32, (r * Q23_SCALE) as i32];
        }
        state.gr_db = self.limiter.gr_db;
        state.clip_guard = self.limiter.clip_guard;
        state.peak_l = if pk_l > state.peak_l {
            pk_l
        } else {
            state.peak_l * 0.88
        };
        state.peak_r = if pk_r > state.peak_r {
            pk_r
        } else {
            state.peak_r * 0.88
        };
        state.rms_l = crate::math::sqrt_fast(sum_sq_l / (n.max(1) as f32));
        state.rms_r = crate::math::sqrt_fast(sum_sq_r / (n.max(1) as f32));
    }
}

/// Synthesize one stereo interleaved starter pad directly from `monkey_business.rs:485-623`.
fn build_starter_pad_pcm(
    math: &MathTables,
    pad_idx: u8,
    sr: f32,
    frames: usize,
    attack_frames: usize,
    tail_fade_frames: usize,
    channels: usize,
) -> Vec<f32> {
    let tail_start = frames.saturating_sub(tail_fade_frames);
    let tail_denom = tail_fade_frames as f32;
    let atk_denom = attack_frames as f32;
    let mut pcm = alloc::vec![0.0_f32; frames * channels];
    let mut sum_w = 0.0_f32;
    let mut sum_l = 0.0_f32;
    let mut sum_r = 0.0_f32;
    let mut phase = 0.0_f32;
    let mut lfsr: u32 = 0xACE1_u32.wrapping_add(u32::from(pad_idx) * 1_999);
    for i in 0..frames {
        let t = (i as f32) / sr;
        lfsr ^= lfsr << 13;
        lfsr ^= lfsr >> 17;
        lfsr ^= lfsr << 5;
        let noise = ((lfsr & 0xFFFF) as f32) * (1.0 / 32_768.0) - 1.0;
        let (sl, sr_sig, env) = match pad_idx {
            0 => {
                // Punchy Kick (58 Hz sub + pitch sweep + 4x harmonic)
                let hz = 58.0 + 105.0 * exp2_fast(-t * 75.0);
                phase += hz / sr;
                phase -= (phase as i32) as f32;
                let m = math.sin01(phase) * 0.44
                    + math.sin01(phase * 4.0) * 0.50
                    + noise * 0.06 * exp2_fast(-t * 50.0);
                let e = 0.84 * exp2_fast(-t * 16.5) + 0.04 * exp2_fast(-t * 5.8);
                (m, m, e)
            }
            1 => {
                // Crisp Snare
                let hz = 188.0 + 75.0 * exp2_fast(-t * 86.0);
                phase += hz / sr;
                phase -= (phase as i32) as f32;
                let body = math.sin01(phase) * 0.45 + math.sin01(phase * 1.78) * 0.20;
                let e = 0.82 * exp2_fast(-t * 23.0) + 0.04 * exp2_fast(-t * 7.2);
                (body + noise * 0.52, body - noise * 0.46, e)
            }
            2 => {
                // Closed Hat
                let metal = math.sin01(t * 3_420.0) * 0.35 + math.sin01(t * 5_810.0) * 0.25;
                let e = 0.76 * exp2_fast(-t * 40.4) + 0.03 * exp2_fast(-t * 8.6);
                (metal + noise * 0.58, -metal * 0.6 + noise * 0.54, e)
            }
            3 => {
                // Studio Clap
                let body = math.sin01(t * 310.0) * 0.32 + math.sin01(t * 1_180.0) * 0.28;
                let burst = if t < 0.024 {
                    0.92
                } else {
                    exp2_fast(-(t - 0.024) * 21.6)
                };
                let e = 0.78 * burst + 0.03 * exp2_fast(-t * 7.2);
                (body + noise * 0.52, body - noise * 0.48, e)
            }
            4 => {
                // Open Hat
                let cym = math.sin01(t * 2_890.0) * 0.36 + math.sin01(t * 6_340.0) * 0.28;
                let e = 0.78 * exp2_fast(-t * 18.0) + 0.04 * exp2_fast(-t * 6.5);
                (cym + noise * 0.52, cym * 0.7 - noise * 0.48, e)
            }
            5 => {
                // Studio Rim
                let rim = math.sin01(t * 466.16) * 0.55 + math.sin01(t * 932.33) * 0.32;
                let e = 0.82 * exp2_fast(-t * 28.8) + 0.03 * exp2_fast(-t * 7.2);
                (rim + noise * 0.20, rim - noise * 0.18, e)
            }
            6 => {
                // Garage Wood / Shaker Perc
                let wood = math.sin01(t * 587.33) * 0.44 + math.sin01(t * 1_174.66 + 0.05) * 0.26;
                let e = 0.80 * exp2_fast(-t * 34.6) + 0.03 * exp2_fast(-t * 8.6);
                (wood + noise * 0.34, wood * 0.85 - noise * 0.30, e)
            }
            _ => {
                // Lush Cm9 Chord stab ([C3, Eb4, G4, Bb4, D5])
                let c3 = math.sin01(t * 130.81) * 0.30;
                let eb4 = math.sin01(t * 311.13) * 0.24;
                let g4 = math.sin01(t * 392.00) * 0.22;
                let bb4 = math.sin01(t * 466.16 + 0.06) * 0.20;
                let d5 = math.sin01(t * 587.33 + 0.13) * 0.20;
                let e = 0.82 * exp2_fast(-t * 6.9);
                (c3 + eb4 + bb4 + g4 * 0.6, c3 + g4 + d5 + eb4 * 0.6, e)
            }
        };
        let atk = if i < attack_frames {
            0.5 * (1.0 - math.cos01(0.5 * (i as f32) / atk_denom))
        } else {
            1.0
        };
        let fade = if i >= tail_start {
            0.5 * (1.0 + math.cos01(0.5 * ((i - tail_start + 1) as f32) / tail_denom))
        } else {
            1.0
        };
        let gain = env * atk * fade;
        let l = clampf(sl * gain, -0.92, 0.92);
        let r = clampf(sr_sig * gain, -0.92, 0.92);
        if channels == 1 {
            let m = 0.5 * (l + r);
            pcm[i] = m;
            sum_l += m;
        } else {
            pcm[i * 2] = l;
            pcm[i * 2 + 1] = r;
            sum_l += l;
            sum_r += r;
        }
        sum_w += gain;
    }
    if sum_w > 1.0e-6 {
        let dl = sum_l / (frames as f32);
        let dr = sum_r / (frames as f32);
        if channels == 1 {
            for sample in pcm.iter_mut().take(frames) {
                *sample = clampf(*sample - dl, -0.95, 0.95);
            }
        } else {
            for i in 0..frames {
                pcm[i * 2] = clampf(pcm[i * 2] - dl, -0.95, 0.95);
                pcm[i * 2 + 1] = clampf(pcm[i * 2 + 1] - dr, -0.95, 0.95);
            }
        }
    }
    pcm
}
