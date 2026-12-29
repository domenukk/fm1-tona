//! Compact CRC32 project serialization designed to fit inside a single `fm1::storage` slot
//! (`<= 3,584` bytes). Stores tempo, swing, scale, FX, mastering, all 8 tracks' params &
//! engine patches, song chain, and active steps across all 4 scenes.

#![forbid(unsafe_code)]

use crate::types::*;

pub const PERSIST_MAGIC: [u8; 4] = *b"TON1";
pub const PERSIST_VERSION: u8 = 3;
/// Oldest project version still accepted by [`decode_project`] (new fields get defaults).
const PERSIST_MIN_VERSION: u8 = 2;
pub const MAX_SAVE_LEN: usize = 3500;

fn crc32(bytes: &[u8]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for &b in bytes {
        c ^= u32::from(b);
        for _ in 0..8 {
            c = if c & 1 != 0 {
                (c >> 1) ^ 0xEDB8_8320
            } else {
                c >> 1
            };
        }
    }
    !c
}

#[inline]
fn f_to_u8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0) as u8
}
#[inline]
fn u8_to_f(b: u8) -> f32 {
    (b as f32) * (1.0 / 255.0)
}
#[inline]
fn db_to_u8(db: f32) -> u8 {
    ((db.clamp(-12.0, 12.0) + 12.0) * (255.0 / 24.0)) as u8
}
#[inline]
fn u8_to_db(b: u8) -> f32 {
    (b as f32) * (24.0 / 255.0) - 12.0
}

struct Writer<'a> {
    buf: &'a mut [u8],
    pos: usize,
}
impl<'a> Writer<'a> {
    fn put(&mut self, b: u8) -> bool {
        if self.pos >= self.buf.len() {
            return false;
        }
        self.buf[self.pos] = b;
        self.pos += 1;
        true
    }
    fn put_u16(&mut self, v: u16) -> bool {
        let le = v.to_le_bytes();
        self.put(le[0]) && self.put(le[1])
    }
}

struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}
impl<'a> Reader<'a> {
    fn get(&mut self) -> Option<u8> {
        let b = *self.buf.get(self.pos)?;
        self.pos += 1;
        Some(b)
    }
    fn get_u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes([self.get()?, self.get()?]))
    }
}

/// Encode `state` into `out[..n]` (v2 format). Returns `Some(n)` if it fits in `out`.
pub fn encode_project(state: &GlobalState, out: &mut [u8]) -> Option<usize> {
    encode_project_as(state, out, PERSIST_VERSION)
}

/// Encode in the older v2 layout (compatibility tests only).
#[cfg(test)]
pub fn encode_project_v2(state: &GlobalState, out: &mut [u8]) -> Option<usize> {
    encode_project_as(state, out, PERSIST_MIN_VERSION)
}

fn encode_project_as(state: &GlobalState, out: &mut [u8], version: u8) -> Option<usize> {
    let cap = out.len().min(MAX_SAVE_LEN);
    let mut w = Writer {
        buf: &mut out[..cap],
        pos: 0,
    };
    for b in PERSIST_MAGIC {
        w.put(b).then_some(())?;
    }
    w.put(version).then_some(())?;
    w.put_u16(state.bpm).then_some(())?;
    w.put(state.swing).then_some(())?;
    w.put(state.scale_root).then_some(())?;
    w.put(state.scale_type).then_some(())?;
    w.put(state.chord_mode).then_some(())?;
    w.put(state.scene_idx).then_some(())?;
    w.put(u8::from(state.song_mode)).then_some(())?;
    w.put(state.song_len).then_some(())?;
    w.put(state.palette).then_some(())?;
    w.put(state.midi_in_ch).then_some(())?;
    for &sc in &state.song_chain {
        w.put(sc).then_some(())?;
    }
    // Arp (5 bytes)
    w.put(u8::from(state.arp.on)).then_some(())?;
    w.put(state.arp.mode).then_some(())?;
    w.put(state.arp.rate).then_some(())?;
    w.put(state.arp.gate).then_some(())?;
    w.put(state.arp.octaves).then_some(())?;
    // FX (7 bytes)
    w.put(state.fx.rev_mix).then_some(())?;
    w.put(state.fx.rev_decay).then_some(())?;
    w.put(state.fx.rev_damp).then_some(())?;
    w.put(state.fx.dly_mix).then_some(())?;
    w.put(state.fx.dly_time).then_some(())?;
    w.put(state.fx.dly_fb).then_some(())?;
    w.put(state.fx.cho_mix).then_some(())?;
    // Master (14 bytes: adds hpf_hz/lpf_hz as u16)
    w.put_u16(state.master.hpf_hz.clamp(20.0, 12_000.0) as u16)
        .then_some(())?;
    w.put_u16(state.master.lpf_hz.clamp(150.0, 20_000.0) as u16)
        .then_some(())?;
    w.put(db_to_u8(state.master.eq_low_db)).then_some(())?;
    w.put(db_to_u8(state.master.eq_lm_db)).then_some(())?;
    w.put(db_to_u8(state.master.eq_hm_db)).then_some(())?;
    w.put(db_to_u8(state.master.eq_air_db)).then_some(())?;
    w.put(f_to_u8(state.master.tape_sat)).then_some(())?;
    w.put(f_to_u8(state.master.drive)).then_some(())?;
    w.put(f_to_u8(state.master.vinyl_noise)).then_some(())?;
    w.put(f_to_u8((state.master.lim_ceil_db + 6.0) / 6.0))
        .then_some(())?;
    w.put(f_to_u8(state.master.makeup_db / 9.0)).then_some(())?;
    w.put(f_to_u8((state.master.comp_thresh + 30.0) / 30.0))
        .then_some(())?;

    // 8 tracks (41 bytes each = 328 bytes)
    for t in &state.tracks {
        w.put(t.engine).then_some(())?;
        w.put(t.preset_idx).then_some(())?;
        w.put((t.mute & 1) | ((t.solo & 1) << 1)).then_some(())?;
        w.put(t.fx_chain).then_some(())?;
        w.put(t.filter_type).then_some(())?;
        w.put(t.lfo_shape).then_some(())?;
        w.put(t.lfo_target).then_some(())?;
        w.put(t.macro_x_tgt).then_some(())?;
        w.put(t.macro_y_tgt).then_some(())?;
        w.put(t.macro_mode).then_some(())?;
        w.put(t.step_len).then_some(())?;
        w.put(t.euclid_steps).then_some(())?;
        w.put(t.euclid_pulses).then_some(())?;
        w.put(t.euclid_rot).then_some(())?;
        w.put(f_to_u8(t.vol / 1.25)).then_some(())?;
        w.put(f_to_u8((t.pan + 1.0) * 0.5)).then_some(())?;
        w.put(f_to_u8(t.rev_send)).then_some(())?;
        w.put(f_to_u8(t.dly_send)).then_some(())?;
        w.put(f_to_u8(t.cutoff)).then_some(())?;
        w.put(f_to_u8(t.res)).then_some(())?;
        w.put(f_to_u8(t.drive)).then_some(())?;
        w.put(f_to_u8(t.amp_a)).then_some(())?;
        w.put(f_to_u8(t.amp_d)).then_some(())?;
        w.put(f_to_u8(t.amp_s)).then_some(())?;
        w.put(f_to_u8(t.amp_r)).then_some(())?;
        w.put(f_to_u8(t.flt_a)).then_some(())?;
        w.put(f_to_u8(t.flt_d)).then_some(())?;
        w.put(f_to_u8((t.flt_depth + 1.0) * 0.5)).then_some(())?;
        w.put(f_to_u8(t.lfo_rate)).then_some(())?;
        w.put(f_to_u8(t.lfo_depth)).then_some(())?;
        w.put(f_to_u8(t.macro_x)).then_some(())?;
        w.put(f_to_u8(t.macro_y)).then_some(())?;
        for &p in &t.eng_p {
            w.put(f_to_u8(p)).then_some(())?;
        }
        if version < 3 {
            continue;
        }
        // v3: black-key legend pages (MONO/POLY, PIT, OP1..OP4)
        w.put(t.mono).then_some(())?;
        w.put(t.tune_semi.clamp(-24, 24).wrapping_add(24) as u8)
            .then_some(())?;
        w.put(t.fine_cents.clamp(-50, 50).wrapping_add(50) as u8)
            .then_some(())?;
        w.put(t.bend_range).then_some(())?;
        w.put(f_to_u8(t.glide)).then_some(())?;
        for op in &t.fm_op {
            for &v in op {
                w.put(f_to_u8(v)).then_some(())?;
            }
        }
    }

    // Active steps only (sparse list: hdr u16 + 7 B + optional P-locks)
    let count_pos = w.pos;
    w.put_u16(0).then_some(())?;
    let mut n_steps = 0u16;
    for (tr, tr_pats) in state.steps.iter().enumerate() {
        for (pat, steps) in tr_pats.iter().enumerate() {
            for (si, &st) in steps.iter().enumerate() {
                if st.active != 0 && w.pos + 13 <= cap - 4 {
                    let hdr = ((tr as u16) << 12) | ((pat as u16) << 8) | (si as u16);
                    w.put_u16(hdr).then_some(())?;
                    w.put(st.note).then_some(())?;
                    w.put(st.vel).then_some(())?;
                    w.put(st.gate).then_some(())?;
                    w.put(st.pad_id).then_some(())?;
                    w.put(st.prob).then_some(())?;
                    w.put(st.cond).then_some(())?;
                    w.put(st.plock_mask).then_some(())?;
                    for k in 0..4 {
                        if (st.plock_mask & (1 << k)) != 0 {
                            w.put(st.plock_val[k]).then_some(())?;
                        }
                    }
                    n_steps = n_steps.saturating_add(1);
                }
            }
        }
    }
    let cnt_le = n_steps.to_le_bytes();
    w.buf[count_pos] = cnt_le[0];
    w.buf[count_pos + 1] = cnt_le[1];

    let end = w.pos;
    if end + 4 > cap {
        return None;
    }
    let crc = crc32(&out[..end]);
    out[end..end + 4].copy_from_slice(&crc.to_le_bytes());
    Some(end + 4)
}

/// Decode and validate CRC32-protected project bytes into `state` (supports v2 and v3).
pub fn decode_project(bytes: &[u8], state: &mut GlobalState) -> bool {
    decode_project_inner(bytes, state).is_some()
}

fn decode_project_inner(bytes: &[u8], state: &mut GlobalState) -> Option<()> {
    if bytes.len() < 40 {
        return None;
    }
    let body_len = bytes.len() - 4;
    let expected = u32::from_le_bytes([
        bytes[body_len],
        bytes[body_len + 1],
        bytes[body_len + 2],
        bytes[body_len + 3],
    ]);
    if crc32(&bytes[..body_len]) != expected {
        return None;
    }

    let mut r = Reader {
        buf: &bytes[..body_len],
        pos: 0,
    };
    for &m in &PERSIST_MAGIC {
        if r.get() != Some(m) {
            return None;
        }
    }
    let version = r.get()?;
    if !(PERSIST_MIN_VERSION..=PERSIST_VERSION).contains(&version) {
        return None;
    }
    let bpm = r.get_u16()?;
    let swing = r.get()?;
    let root = r.get()?;
    let scl = r.get()?;
    let chord = r.get()?;
    let scene = r.get()?;
    let song_mode = r.get()? != 0;
    let song_len = r.get()?;
    let palette = r.get()?;
    let midi_ch = r.get()?;
    let mut chain = [0u8; SONG_MAX];
    for c in &mut chain {
        *c = r.get()? % (NPATTERNS as u8);
    }
    let arp = ArpParams {
        on: r.get()? != 0,
        mode: r.get()? % 5,
        rate: r.get()? % 4,
        gate: r.get()?.clamp(10, 100),
        octaves: r.get()?.clamp(1, 4),
    };
    let fx = FxParams {
        rev_mix: r.get()?,
        rev_decay: r.get()?,
        rev_damp: r.get()?,
        dly_mix: r.get()?,
        dly_time: r.get()? % 4,
        dly_fb: r.get()?.min(95),
        cho_mix: r.get()?,
    };
    let hpf_hz = (r.get_u16()? as f32).clamp(20.0, 12_000.0);
    let lpf_hz = (r.get_u16()? as f32).clamp(150.0, 20_000.0);
    let eq_low_db = u8_to_db(r.get()?);
    let eq_lm_db = u8_to_db(r.get()?);
    let eq_hm_db = u8_to_db(r.get()?);
    let eq_air_db = u8_to_db(r.get()?);
    let tape_sat = u8_to_f(r.get()?);
    let drive = u8_to_f(r.get()?);
    let vinyl_noise = u8_to_f(r.get()?);
    let lim_ceil_db = u8_to_f(r.get()?) * 6.0 - 6.0;
    let makeup_db = u8_to_f(r.get()?) * 9.0;
    let comp_thresh = u8_to_f(r.get()?) * 30.0 - 30.0;

    let mut tracks = state.tracks;
    for t in &mut tracks {
        t.engine = r.get()? % (NENGINES as u8);
        t.preset_idx = r.get()? % (NPRESETS as u8);
        let ms = r.get()?;
        t.mute = ms & 1;
        t.solo = (ms >> 1) & 1;
        t.fx_chain = r.get()? % 4;
        t.filter_type = r.get()? % 4;
        t.lfo_shape = r.get()? % 5;
        t.lfo_target = r.get()? % 6;
        t.macro_x_tgt = r.get()? % 6;
        t.macro_y_tgt = r.get()? % 6;
        t.macro_mode = r.get()? % 3;
        t.step_len = r.get()?.clamp(1, MAX_STEPS as u8);
        t.euclid_steps = r.get()?.clamp(1, MAX_STEPS as u8);
        t.euclid_pulses = r.get()?.min(MAX_STEPS as u8);
        t.euclid_rot = r.get()?.min(MAX_STEPS as u8);
        t.vol = u8_to_f(r.get()?) * 1.25;
        t.pan = u8_to_f(r.get()?) * 2.0 - 1.0;
        t.rev_send = u8_to_f(r.get()?);
        t.dly_send = u8_to_f(r.get()?);
        t.cutoff = u8_to_f(r.get()?);
        t.res = u8_to_f(r.get()?);
        t.drive = u8_to_f(r.get()?);
        t.amp_a = u8_to_f(r.get()?);
        t.amp_d = u8_to_f(r.get()?);
        t.amp_s = u8_to_f(r.get()?);
        t.amp_r = u8_to_f(r.get()?);
        t.flt_a = u8_to_f(r.get()?);
        t.flt_d = u8_to_f(r.get()?);
        t.flt_depth = u8_to_f(r.get()?) * 2.0 - 1.0;
        t.lfo_rate = u8_to_f(r.get()?);
        t.lfo_depth = u8_to_f(r.get()?);
        t.macro_x = u8_to_f(r.get()?);
        t.macro_y = u8_to_f(r.get()?);
        for p in &mut t.eng_p {
            *p = u8_to_f(r.get()?);
        }
        if version >= 3 {
            t.mono = r.get()? & 1;
            t.tune_semi = (i16::from(r.get()?.min(48)) - 24) as i8;
            t.fine_cents = (i16::from(r.get()?.min(100)) - 50) as i8;
            t.bend_range = r.get()?.clamp(1, 12);
            t.glide = u8_to_f(r.get()?);
            for op in &mut t.fm_op {
                for v in op.iter_mut() {
                    *v = u8_to_f(r.get()?);
                }
            }
        } else {
            let d = TrackParams::new(t.engine);
            t.mono = d.mono;
            t.tune_semi = d.tune_semi;
            t.fine_cents = d.fine_cents;
            t.bend_range = d.bend_range;
            t.glide = d.glide;
            t.fm_op = d.fm_op;
        }
    }

    let n_steps = r.get_u16()?;

    // Apply atomically only after parsing header & tracks cleanly
    state.bpm = bpm.clamp(40, 240);
    state.swing = swing.min(75);
    state.scale_root = root % 12;
    state.scale_type = scl % 7;
    state.chord_mode = chord % 4;
    state.scene_idx = scene % (NPATTERNS as u8);
    state.song_mode = song_mode;
    state.song_len = song_len.clamp(1, SONG_MAX as u8);
    state.palette = palette % 3;
    state.midi_in_ch = midi_ch % 17;
    state.song_chain = chain;
    state.arp = arp;
    state.fx = fx;
    state.master.hpf_hz = hpf_hz;
    state.master.lpf_hz = lpf_hz;
    state.master.eq_low_db = eq_low_db;
    state.master.eq_lm_db = eq_lm_db;
    state.master.eq_hm_db = eq_hm_db;
    state.master.eq_air_db = eq_air_db;
    state.master.tape_sat = tape_sat;
    state.master.drive = drive;
    state.master.vinyl_noise = vinyl_noise;
    state.master.lim_ceil_db = lim_ceil_db;
    state.master.makeup_db = makeup_db;
    state.master.comp_thresh = comp_thresh;
    state.tracks = tracks;
    state.track_dirty = [true; NTRACKS];

    for tr_pats in state.steps.iter_mut() {
        for steps in tr_pats.iter_mut() {
            for st in steps.iter_mut() {
                *st = Step::empty();
            }
        }
    }
    for _ in 0..n_steps {
        let Some(hdr) = r.get_u16() else { break };
        let tr = ((hdr >> 12) as usize).min(NTRACKS - 1);
        let pat = (((hdr >> 8) & 0x0F) as usize).min(NPATTERNS - 1);
        let si = ((hdr & 0xFF) as usize).min(MAX_STEPS - 1);
        let (Some(note), Some(vel), Some(gate), Some(pad_id), Some(prob), Some(cond), Some(pmask)) = (
            r.get(),
            r.get(),
            r.get(),
            r.get(),
            r.get(),
            r.get(),
            r.get(),
        ) else {
            break;
        };
        let st = &mut state.steps[tr][pat][si];
        st.active = 1;
        st.note = note;
        st.vel = vel.max(1);
        st.gate = gate.max(1);
        st.pad_id = pad_id;
        st.prob = prob.min(100);
        st.cond = cond % COND_COUNT;
        st.plock_mask = pmask;
        for (k, pv_slot) in st.plock_val.iter_mut().enumerate() {
            if (pmask & (1 << k)) != 0
                && let Some(pv) = r.get()
            {
                *pv_slot = pv;
            }
        }
    }
    Some(())
}
