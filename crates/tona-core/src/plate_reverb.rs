//! Jon Dattorro (JAES 1997) Figure-8 Cross-Coupled Stereo Plate Reverberator
//! ported directly from `rp2350_sampler_firmware/crates/sampler-core/src/audio/plate_reverb/`
//! and exposed as a native `tonband::graph::GraphNode` (`PlateReverbNode`).
//!
//! Uses a compact single contiguous `Box<[i16]>` slab on `target_os = "none"` (~66 KiB)
//! and `Box<[f32]>` on host with zero steady-state allocations on the audio thread.

#![forbid(unsafe_code)]

use alloc::{boxed::Box, string::String, vec};
use tonband::{
    buffer_pool::AudioBufferPool,
    graph::{
        DataBatch, DataType, DataValue, GraphNode, NodeDefinition, PortDefinition, PortType,
        ProcessContext,
    },
};

const DATTORRO_REF_SR: f32 = 29_761.0;
const DEFAULT_SR: f32 = 44_100.0;
const MIN_PLATE_SR_HZ: f32 = 8_000.0;
const MAX_PLATE_SR_HZ: f32 = 44_100.0;
#[cfg(target_os = "none")]
const MAX_PLATE_SCALE: f32 = (MAX_PLATE_SR_HZ / DATTORRO_REF_SR) * 0.55;
#[cfg(not(target_os = "none"))]
const MAX_PLATE_SCALE: f32 = MAX_PLATE_SR_HZ / DATTORRO_REF_SR;
const MIN_DELAY_CAP_SAMPLES: usize = 8;
const MIN_DELAY_LINE_LEN: usize = 4;
const DELAY_CAP_GUARD_SAMPLES: f32 = 4.0;
const NUM_PLATE_LINES: usize = 12;
const NUM_OUTPUT_TAPS: usize = 7;

const PLATE_DECAY_MIN: f32 = 0.10;
const PLATE_DECAY_MAX: f32 = 0.94;
const PLATE_DAMPING_MIN: f32 = 0.05;
const PLATE_DAMPING_MAX: f32 = 0.95;

#[cfg(target_os = "none")]
const I16_CLAMP_LIMIT: f32 = 1.95;
#[cfg(target_os = "none")]
const F32_TO_I16_SCALE: f32 = 16_384.0;
#[cfg(target_os = "none")]
const I16_TO_F32_SCALE: f32 = 1.0 / 16_384.0;

// Exact JAES 1997 line lengths @ 29,761 Hz
const LINE_REFS: [usize; NUM_PLATE_LINES] = [
    142, 107, 379, 277, // 0..4: input diffusers
    672, 4453, 1800, 3720, // 4..8: ap1_a, dly1_a, ap2_a, dly2_a
    908, 4217, 2656, 3163, // 8..12: ap1_b, dly1_b, ap2_b, dly2_b
];
const IN_DIFF_GAINS: [f32; 4] = [0.75, 0.75, 0.625, 0.625];

const IDX_AP1_A: usize = 4;
const IDX_DLY1_A: usize = 5;
const IDX_AP2_A: usize = 6;
const IDX_DLY2_A: usize = 7;
const IDX_AP1_B: usize = 8;
const IDX_DLY1_B: usize = 9;
const IDX_AP2_B: usize = 10;
const IDX_DLY2_B: usize = 11;

const PLATE_DECAY_DIFF1_GAIN: f32 = -0.70;
const PLATE_DECAY_DIFF2_GAIN: f32 = 0.50;
const PLATE_INPUT_BANDWIDTH: f32 = 0.9995;
const PLATE_OUTPUT_GAIN: f32 = 0.60;

const TAPS_LEFT_REF: [(usize, usize, f32); 7] = [
    (IDX_DLY1_A, 266, 1.0),
    (IDX_DLY1_A, 2974, 1.0),
    (IDX_AP2_A, 1913, -1.0),
    (IDX_DLY2_A, 1996, 1.0),
    (IDX_DLY1_B, 1990, -1.0),
    (IDX_AP2_B, 187, -1.0),
    (IDX_DLY2_B, 1066, -1.0),
];
const TAPS_RIGHT_REF: [(usize, usize, f32); 7] = [
    (IDX_DLY1_B, 353, 1.0),
    (IDX_DLY1_B, 3627, 1.0),
    (IDX_AP2_B, 1228, -1.0),
    (IDX_DLY2_B, 2673, 1.0),
    (IDX_DLY1_A, 2111, -1.0),
    (IDX_AP2_A, 335, -1.0),
    (IDX_DLY2_A, 121, -1.0),
];

#[derive(Debug, Clone, Copy)]
struct DelaySpan {
    base: usize,
    cap: usize,
    active_len: usize,
    write_idx: usize,
}

#[derive(Debug, Clone, Copy)]
struct ScaledTankTap {
    line_idx: usize,
    clamped_offset: usize,
    sign: f32,
}

fn compute_scaled_taps(
    refs: &[(usize, usize, f32); NUM_OUTPUT_TAPS],
    spans: &[DelaySpan; NUM_PLATE_LINES],
    scale: f32,
) -> [ScaledTankTap; NUM_OUTPUT_TAPS] {
    core::array::from_fn(|i| {
        let (line_idx, ref_offset, sign) = refs[i];
        let scaled = ((ref_offset as f32) * scale) as usize;
        let max_off = spans[line_idx].active_len.saturating_sub(1).max(1);
        ScaledTankTap {
            line_idx,
            clamped_offset: scaled.clamp(1, max_off),
            sign,
        }
    })
}

#[derive(Debug)]
enum PlateSlab {
    #[cfg(target_os = "none")]
    CompactI16(Box<[i16]>),
    #[cfg(not(target_os = "none"))]
    FullF32(Box<[f32]>),
}

impl PlateSlab {
    fn new_zeroed(total: usize) -> Self {
        #[cfg(target_os = "none")]
        {
            Self::CompactI16(vec![0i16; total].into_boxed_slice())
        }
        #[cfg(not(target_os = "none"))]
        {
            Self::FullF32(vec![0.0_f32; total].into_boxed_slice())
        }
    }

    fn clear(&mut self) {
        match self {
            #[cfg(target_os = "none")]
            Self::CompactI16(buf) => buf.fill(0),
            #[cfg(not(target_os = "none"))]
            Self::FullF32(buf) => buf.fill(0.0),
        }
    }

    #[inline(always)]
    fn read(&self, idx: usize) -> f32 {
        match self {
            #[cfg(target_os = "none")]
            Self::CompactI16(buf) => f32::from(buf[idx]) * I16_TO_F32_SCALE,
            #[cfg(not(target_os = "none"))]
            Self::FullF32(buf) => buf[idx],
        }
    }

    #[inline(always)]
    fn write(&mut self, idx: usize, val: f32) {
        let clean = if val.is_finite() { val } else { 0.0 };
        match self {
            #[cfg(target_os = "none")]
            Self::CompactI16(buf) => {
                buf[idx] =
                    (clean.clamp(-I16_CLAMP_LIMIT, I16_CLAMP_LIMIT) * F32_TO_I16_SCALE) as i16;
            }
            #[cfg(not(target_os = "none"))]
            Self::FullF32(buf) => {
                buf[idx] = clean;
            }
        }
    }
}

/// Dattorro (1997) Figure-8 Stereo Plate Reverberator tank.
#[derive(Debug)]
pub struct DattorroPlateTank {
    slab: PlateSlab,
    spans: [DelaySpan; NUM_PLATE_LINES],
    taps_left: [ScaledTankTap; NUM_OUTPUT_TAPS],
    taps_right: [ScaledTankTap; NUM_OUTPUT_TAPS],
    in_bw_state: f32,
    damp_a: f32,
    damp_b: f32,
    tank_out_a: f32,
    tank_out_b: f32,
    sample_rate: f32,
}

impl Default for DattorroPlateTank {
    fn default() -> Self {
        Self::new()
    }
}

impl DattorroPlateTank {
    pub fn new() -> Self {
        let init_scale = MAX_PLATE_SCALE;
        let mut cursor = 0usize;
        let spans = core::array::from_fn(|i| {
            let ref_samples = LINE_REFS[i];
            let cap = (((ref_samples as f32) * MAX_PLATE_SCALE + DELAY_CAP_GUARD_SAMPLES) as usize)
                .max(MIN_DELAY_CAP_SAMPLES);
            let active_len =
                (((ref_samples as f32) * init_scale) as usize).clamp(MIN_DELAY_LINE_LEN, cap);
            let base = cursor;
            cursor += cap;
            DelaySpan {
                base,
                cap,
                active_len,
                write_idx: 0,
            }
        });
        let taps_left = compute_scaled_taps(&TAPS_LEFT_REF, &spans, init_scale);
        let taps_right = compute_scaled_taps(&TAPS_RIGHT_REF, &spans, init_scale);
        Self {
            slab: PlateSlab::new_zeroed(cursor),
            spans,
            taps_left,
            taps_right,
            in_bw_state: 0.0,
            damp_a: 0.0,
            damp_b: 0.0,
            tank_out_a: 0.0,
            tank_out_b: 0.0,
            sample_rate: DEFAULT_SR,
        }
    }

    pub fn set_sample_rate(&mut self, sr: f32) {
        if !sr.is_finite() || sr <= 0.0 {
            return;
        }
        let clamped_sr = sr.clamp(MIN_PLATE_SR_HZ, MAX_PLATE_SR_HZ);
        if (clamped_sr - self.sample_rate).abs() <= 0.5 {
            return;
        }
        self.sample_rate = clamped_sr;
        let scale = clamped_sr / DATTORRO_REF_SR;
        for (i, span) in self.spans.iter_mut().enumerate() {
            span.active_len =
                (((LINE_REFS[i] as f32) * scale) as usize).clamp(MIN_DELAY_LINE_LEN, span.cap);
        }
        self.reset();
        self.taps_left = compute_scaled_taps(&TAPS_LEFT_REF, &self.spans, scale);
        self.taps_right = compute_scaled_taps(&TAPS_RIGHT_REF, &self.spans, scale);
    }

    pub fn reset(&mut self) {
        self.slab.clear();
        for span in &mut self.spans {
            span.write_idx = 0;
        }
        self.in_bw_state = 0.0;
        self.damp_a = 0.0;
        self.damp_b = 0.0;
        self.tank_out_a = 0.0;
        self.tank_out_b = 0.0;
    }

    #[inline(always)]
    fn push_and_read_end(&mut self, line_idx: usize, input: f32) -> f32 {
        let span = &mut self.spans[line_idx];
        let len = span.active_len;
        let wp = span.write_idx;
        let abs_idx = span.base + wp;
        let delayed = self.slab.read(abs_idx);
        self.slab.write(abs_idx, input);
        let next = wp + 1;
        span.write_idx = if next >= len { 0 } else { next };
        delayed
    }

    #[inline(always)]
    fn process_allpass(&mut self, line_idx: usize, input: f32, gain: f32) -> f32 {
        let span = &mut self.spans[line_idx];
        let len = span.active_len;
        let wp = span.write_idx;
        let abs_idx = span.base + wp;
        let delayed = self.slab.read(abs_idx);
        let v = input - gain * delayed;
        let clean_v = if v.is_finite() { v } else { 0.0 };
        self.slab.write(abs_idx, clean_v);
        let next = wp + 1;
        span.write_idx = if next >= len { 0 } else { next };
        delayed + gain * clean_v
    }

    #[inline(always)]
    fn read_tap(&self, tap: ScaledTankTap) -> f32 {
        let span = &self.spans[tap.line_idx];
        let rel_idx = if span.write_idx >= tap.clamped_offset {
            span.write_idx - tap.clamped_offset
        } else {
            span.write_idx + span.active_len - tap.clamped_offset
        };
        self.slab.read(span.base + rel_idx)
    }

    #[inline]
    pub fn process_frame(&mut self, in_l: f32, in_r: f32, decay: f32, damping: f32) -> (f32, f32) {
        let mono = 0.5 * (in_l + in_r);
        self.in_bw_state += PLATE_INPUT_BANDWIDTH * (mono - self.in_bw_state);
        let mut diff = self.in_bw_state;
        for (i, &g) in IN_DIFF_GAINS.iter().enumerate() {
            diff = self.process_allpass(i, diff, g);
        }

        let fb_decay = decay.clamp(PLATE_DECAY_MIN, PLATE_DECAY_MAX);
        let damp = damping.clamp(PLATE_DAMPING_MIN, PLATE_DAMPING_MAX);

        let a_in = diff + fb_decay * self.tank_out_b;
        let a1 = self.process_allpass(IDX_AP1_A, a_in, PLATE_DECAY_DIFF1_GAIN);
        let a2 = self.push_and_read_end(IDX_DLY1_A, a1);
        self.damp_a = a2 * (1.0 - damp) + self.damp_a * damp;
        let a3 = self.process_allpass(IDX_AP2_A, self.damp_a * fb_decay, PLATE_DECAY_DIFF2_GAIN);
        let out_a = self.push_and_read_end(IDX_DLY2_A, a3);

        let b_in = diff + fb_decay * self.tank_out_a;
        let b1 = self.process_allpass(IDX_AP1_B, b_in, PLATE_DECAY_DIFF1_GAIN);
        let b2 = self.push_and_read_end(IDX_DLY1_B, b1);
        self.damp_b = b2 * (1.0 - damp) + self.damp_b * damp;
        let b3 = self.process_allpass(IDX_AP2_B, self.damp_b * fb_decay, PLATE_DECAY_DIFF2_GAIN);
        let out_b = self.push_and_read_end(IDX_DLY2_B, b3);

        self.tank_out_a = if out_a.is_finite() { out_a } else { 0.0 };
        self.tank_out_b = if out_b.is_finite() { out_b } else { 0.0 };

        let mut wet_l = 0.0_f32;
        for &tap in &self.taps_left {
            wet_l += tap.sign * self.read_tap(tap);
        }
        let mut wet_r = 0.0_f32;
        for &tap in &self.taps_right {
            wet_r += tap.sign * self.read_tap(tap);
        }
        (wet_l * PLATE_OUTPUT_GAIN, wet_r * PLATE_OUTPUT_GAIN)
    }
}

/// Real `tonband::graph::GraphNode` wrapping the Dattorro Figure-8 Plate tank.
/// Defaults match `monkey_business.rs`: `decay = 0.48`, `damping = 0.52`, `mix = 1.0` (aux send).
#[derive(Debug)]
pub struct PlateReverbNode {
    tank: Box<DattorroPlateTank>,
    pub decay: f32,
    pub damping: f32,
    pub mix: f32,
}

impl PlateReverbNode {
    pub fn new_aux_wet() -> Self {
        Self {
            tank: Box::new(DattorroPlateTank::new()),
            decay: 0.48,
            damping: 0.52,
            mix: 1.0,
        }
    }

    pub fn process_stereo_in_place(&mut self, l: &mut [f32], r: &mut [f32]) {
        let n = l.len().min(r.len());
        let dry = 1.0 - self.mix;
        for i in 0..n {
            let (wl, wr) = self
                .tank
                .process_frame(l[i], r[i], self.decay, self.damping);
            l[i] = l[i] * dry + wl * self.mix;
            r[i] = r[i] * dry + wr * self.mix;
        }
    }
}

impl Default for PlateReverbNode {
    fn default() -> Self {
        Self::new_aux_wet()
    }
}

impl GraphNode for PlateReverbNode {
    tonband::impl_graph_node_as_any!(Self);

    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: String::from("DattorroPlateReverb"),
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
                "Stereo plate reverb output",
            )],
        }
    }

    fn activate(&mut self, sample_rate: f64, _max_frames: usize) {
        self.tank.set_sample_rate(sample_rate as f32);
    }

    fn reset(&mut self) {
        self.tank.reset();
    }

    fn set_parameter(&mut self, name: &str, value: DataValue) {
        let Some(v) = value.as_control().filter(|x| x.is_finite()) else {
            return;
        };
        match name {
            "decay" | "room" | "size" => self.decay = v.clamp(0.10, 0.94),
            "damping" | "damp" => self.damping = v.clamp(0.05, 0.95),
            "mix" | "wet" => self.mix = v.clamp(0.0, 1.0),
            _ => {}
        }
    }

    fn get_parameter(&self, name: &str) -> Option<DataValue> {
        match name {
            "decay" | "room" | "size" => Some(DataValue::Control(self.decay)),
            "damping" | "damp" => Some(DataValue::Control(self.damping)),
            "mix" | "wet" => Some(DataValue::Control(self.mix)),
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
            let dry = 1.0 - self.mix;
            let raw = audio.as_raw_mut();
            let avail = (raw.len() / 2).min(frames);
            for f in 0..avail {
                let il = raw[f * 2];
                let ir = raw[f * 2 + 1];
                let (wl, wr) = self.tank.process_frame(il, ir, self.decay, self.damping);
                raw[f * 2] = il * dry + wl * self.mix;
                raw[f * 2 + 1] = ir * dry + wr * self.mix;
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
