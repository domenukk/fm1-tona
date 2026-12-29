//! 64-step polymetric sequencer, 0.24 pocket swing, P-locks, probability & trigger conditions,
//! Euclidean Bjorklund generator, Arpeggiator, Catch Jam, Session/Song chain,
//! Pattern mutations, and the **exact 4-scene `"Monkey Business"` starter groove**
//! ported directly from `rp2350_sampler_firmware/crates/sampler-core/src/app/session_and_starter/monkey_business.rs`!

#![forbid(unsafe_code)]

use crate::audio_graph::{TonaGraph, drum_note_for_pad};
use crate::math::Rng;
use crate::types::*;

pub const STARTER_BPM: u16 = 128;
pub const STARTER_SWING: u8 = 24;

// Open mid-register Neo-Soul C-minor voicings from monkey_business.rs:
// Cm9, Abmaj7, Fm9, G7sus4
const OPEN_CHORDS_CM: [[u8; 4]; 4] = [
    [60, 63, 67, 74],
    [56, 63, 67, 72],
    [56, 60, 67, 75],
    [55, 62, 65, 72],
];

const MAX_GATES: usize = 16;

#[derive(Clone, Copy)]
struct ActiveGate {
    active: bool,
    track: u8,
    engine: u8,
    note: u8,
    rem_samples: u32,
}

impl ActiveGate {
    const fn empty() -> Self {
        Self {
            active: false,
            track: 0,
            engine: 0,
            note: 0,
            rem_samples: 0,
        }
    }
}

pub struct Sequencer {
    step_accum: f32,
    global_step: u32,
    loop_count: u32,
    gates: [ActiveGate; MAX_GATES],

    // Arpeggiator state
    arp_held: [u8; 8],
    arp_held_len: usize,
    arp_accum: f32,
    arp_idx: usize,
    arp_active_notes: [u8; 8],
    arp_active_len: usize,
    arp_active_tr: usize,
    arp_active_eng: u8,
    arp_gate_rem: u32,

    rng: Rng,
}

impl Sequencer {
    pub const fn new() -> Self {
        Self {
            step_accum: 0.0,
            global_step: 0,
            loop_count: 0,
            gates: [ActiveGate::empty(); MAX_GATES],
            arp_held: [0; 8],
            arp_held_len: 0,
            arp_accum: 0.0,
            arp_idx: 0,
            arp_active_notes: [0; 8],
            arp_active_len: 0,
            arp_active_tr: 0,
            arp_active_eng: 0,
            arp_gate_rem: 0,
            rng: Rng(0xC0FF_EE42),
        }
    }

    pub fn reset_clock(&mut self) {
        self.step_accum = 0.0;
        self.global_step = 0;
        self.arp_accum = 0.0;
        self.arp_idx = 0;
        self.arp_active_len = 0;
        self.arp_gate_rem = 0;
        for g in &mut self.gates {
            g.active = false;
        }
    }

    /// Push a polyphonic note gate (steals oldest/shortest if all 16 slots are busy).
    pub fn push_gate(&mut self, tr: usize, engine: u8, note: u8, rem_samples: u32) {
        for g in &mut self.gates {
            if !g.active || (g.track as usize == tr && g.note == note) {
                *g = ActiveGate {
                    active: true,
                    track: tr as u8,
                    engine,
                    note,
                    rem_samples,
                };
                return;
            }
        }
        // Recycle slot with shortest remaining time
        let mut best = 0usize;
        for i in 1..MAX_GATES {
            if self.gates[i].rem_samples < self.gates[best].rem_samples {
                best = i;
            }
        }
        self.gates[best] = ActiveGate {
            active: true,
            track: tr as u8,
            engine,
            note,
            rem_samples,
        };
    }

    /// Load the exact built-in 128 BPM C-minor 4-scene `"Monkey Business"` starter project.
    pub fn load_monkey_business(&mut self, state: &mut GlobalState) {
        self.reset_clock();
        state.bpm = STARTER_BPM;
        state.swing = STARTER_SWING;
        state.scale_root = 0; // C
        state.scale_type = SCL_MINOR;
        state.chord_mode = 0;
        state.scene_idx = 1; // Boot straight into Scene 1 (Main Groove)!
        state.queued_scene = -1;
        state.song_mode = false;
        state.song_len = 8;
        state.song_pos = 0;
        state.song_chain = [0, 1, 1, 2, 3, 3, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        state.fx = FxParams::default();
        state.master = MasterParams::default();
        state.cur_track = 0;
        state.seq_lit_mask = 0;
        state.last_arp_note = 0;

        // Track engines & mixer staging aligned with monkey_business.rs:35-42
        const SPECS: [(u8, f32, f32, f32, f32, u8); NTRACKS] = [
            (ENG_SAMPLER, 0.95, 0.00, 0.28, 0.18, 0), // T0 Sampler kit
            (ENG_POLY_SYNTH, 0.78, -0.18, 0.46, 0.26, 0), // T1 Velvet Juno/Rhodes chords
            (ENG_DRUM_MACHINE, 0.90, 0.00, 0.18, 0.06, 0), // T2 UKG drum synth
            (ENG_BASIC_SYNTH, 0.74, 0.00, 0.05, 0.05, 0), // T3 Sub-funk bass
            (ENG_FM_SYNTH, 0.76, 0.20, 0.48, 0.34, 0), // T4 4-op FM electric bell lead
            (ENG_WAVETABLE, 0.62, -0.25, 0.35, 0.28, 1), // T5 Jam track (muted Euclid demo)
            (ENG_HOWLER, 0.58, 0.25, 0.32, 0.24, 0),  // T6 Jam track
            (ENG_RESONATOR, 0.60, 0.00, 0.42, 0.30, 0), // T7 Jam track
        ];
        for (i, &(eng, vol, pan, rev, dly, mute)) in SPECS.iter().enumerate() {
            let t = &mut state.tracks[i];
            *t = TrackParams::new(eng);
            TonaGraph::apply_engine_profile(t);
            t.vol = vol;
            t.pan = pan;
            t.rev_send = rev;
            t.dly_send = dly;
            t.step_len = 32;
            t.mute = mute;
            t.solo = 0;
            state.track_dirty[i] = true;
        }
        // Fine-match exact Monkey Business starter patch knobs so turning knobs never jumps
        state.tracks[1].cutoff = 0.88;
        state.tracks[1].eng_p[2] = 0.88;
        state.tracks[3].cutoff = 0.40;
        state.tracks[3].eng_p[2] = 0.40;
        state.tracks[4].cutoff = 0.72;
        state.tracks[4].eng_p[6] = 0.72;

        // Clear all patterns
        for tr_pats in state.steps.iter_mut() {
            for steps in tr_pats.iter_mut() {
                for st in steps.iter_mut() {
                    *st = Step::empty();
                }
            }
        }

        let put = |state: &mut GlobalState,
                   tr: usize,
                   pat: usize,
                   st: usize,
                   note: u8,
                   vel: u8,
                   gate: u8,
                   pad: u8| {
            let s = &mut state.steps[tr][pat][st];
            s.active = 1;
            s.note = note;
            s.vel = vel;
            s.gate = gate;
            s.pad_id = pad;
            s.prob = 100;
            s.cond = COND_ALWAYS;
        };

        // ── Scene 0: Warm Intro (brushed hats, Cm9 Rhodes, warm sub-bass, dreamy bell) ──
        for &(st, pad, vel, dur) in &[
            (0, 8u8, 89u8, 16u8),
            (6, 5, 48, 2),
            (7, 7, 54, 2),
            (12, 4, 51, 2),
            (16, 8, 54, 8),
            (22, 5, 51, 2),
            (23, 7, 56, 2),
            (28, 4, 54, 2),
        ] {
            put(state, 0, 0, st, drum_note_for_pad(pad - 1), vel, dur, pad);
        }
        for s in (0..32).step_by(2) {
            let vel = if s % 4 == 2 { 56 } else { 38 };
            put(state, 2, 0, s, 42, vel, 1, 3);
        }
        for &(st, note, vel, dur) in &[
            (0, 36u8, 79u8, 12u8),
            (7, 43, 61, 3),
            (8, 32, 76, 12),
            (15, 39, 61, 3),
            (16, 29, 79, 12),
            (23, 36, 64, 3),
            (24, 31, 81, 10),
            (31, 38, 69, 3),
        ] {
            put(state, 3, 0, st, note, vel, dur, 0);
        }
        for &(st, note, vel, dur, cut) in &[
            (0, 72u8, 58u8, 12u8, 128u8),
            (6, 74, 56, 7, 135),
            (8, 75, 64, 18, 143),
            (18, 68, 58, 12, 133),
            (24, 65, 61, 18, 128),
        ] {
            put(state, 4, 0, st, note, vel, dur, 0);
            state.steps[4][0][st].plock_mask |= 1 << PLOCK_CUTOFF;
            state.steps[4][0][st].plock_val[PLOCK_CUTOFF] = cut;
        }
        for (c, chord) in OPEN_CHORDS_CM.iter().enumerate() {
            put(state, 1, 0, c * 8, chord[0], 74, 24, 0);
            put(state, 1, 0, c * 8 + 2, chord[2], 70, 20, 0);
            put(state, 1, 0, c * 8 + 4, chord[3], 68, 16, 0);
        }

        // ── Scene 1: Main Groove (active at boot! exact monkey_business.rs:718-827) ──
        for &(st, vel) in &[(0, 119u8), (8, 117), (14, 84), (16, 119), (24, 117)] {
            put(state, 2, 1, st, 36, vel, 2, 1);
        }
        for &st in &[4, 12, 20, 28] {
            put(state, 2, 1, st, 38, 82, 2, 2);
        }
        for &(st, vel) in &[(7, 41u8), (15, 48), (23, 43), (31, 53)] {
            put(state, 2, 1, st, 38, vel, 1, 2);
        }
        for s in (0..32).step_by(2) {
            if matches!(s, 6 | 14 | 22 | 30) {
                put(state, 2, 1, s, 46, 69, 2, 5);
            } else {
                put(state, 2, 1, s, 42, if s % 4 == 2 { 74 } else { 51 }, 1, 3);
            }
        }
        for &(st, pad, vel, dur) in &[
            (0, 8u8, 89u8, 16u8),
            (3, 7, 61, 2),
            (4, 2, 66, 2),
            (6, 5, 53, 2),
            (12, 4, 61, 2),
            (16, 8, 56, 8),
            (19, 7, 64, 2),
            (20, 2, 66, 2),
            (22, 5, 56, 2),
            (28, 4, 64, 2),
        ] {
            put(state, 0, 1, st, drum_note_for_pad(pad - 1), vel, dur, pad);
        }
        for &(st, note, vel, dur) in &[
            (0, 36u8, 112u8, 8u8),
            (3, 43, 86, 3),
            (6, 39, 94, 3),
            (7, 36, 81, 2),
            (8, 32, 109, 8),
            (11, 39, 86, 3),
            (14, 44, 91, 4),
            (15, 39, 81, 2),
            (16, 29, 112, 8),
            (19, 36, 86, 3),
            (22, 41, 91, 4),
            (23, 36, 81, 2),
            (24, 31, 112, 8),
            (27, 38, 89, 3),
            (30, 43, 97, 4),
            (31, 38, 84, 2),
        ] {
            put(state, 3, 1, st, note, vel, dur, 0);
        }
        for &(st, note, vel, dur, cut) in &[
            (0, 67u8, 84u8, 10u8, 133u8),
            (3, 72, 89, 9, 148),
            (6, 74, 84, 7, 153),
            (8, 75, 91, 16, 163),
            (16, 72, 86, 10, 148),
            (19, 68, 84, 9, 140),
            (22, 67, 81, 7, 138),
            (24, 65, 86, 10, 140),
            (27, 62, 84, 11, 133),
        ] {
            put(state, 4, 1, st, note, vel, dur, 0);
            state.steps[4][1][st].plock_mask |= 1 << PLOCK_CUTOFF;
            state.steps[4][1][st].plock_val[PLOCK_CUTOFF] = cut;
        }
        for (c, chord) in OPEN_CHORDS_CM.iter().enumerate() {
            put(state, 1, 1, c * 8, chord[0], 102, 26, 0);
            put(state, 1, 1, c * 8 + 2, chord[2], 96, 20, 0);
            put(state, 1, 1, c * 8 + 4, chord[3], 92, 16, 0);
        }

        // ── Scene 2: Lift & Snare Build ──
        for &(st, vel) in &[(0, 96u8), (16, 91)] {
            put(state, 2, 2, st, 36, vel, 2, 1);
        }
        for &(st, note, vel) in &[
            (24, 38u8, 48u8),
            (25, 47, 48),
            (26, 38, 56),
            (27, 47, 56),
            (28, 38, 66),
            (29, 38, 74),
            (30, 38, 84),
            (31, 38, 94),
        ] {
            put(state, 2, 2, st, note, vel, 2, 0);
        }
        for &(st, pad, vel, dur) in &[
            (0, 8u8, 84u8, 16u8),
            (3, 7, 56, 2),
            (6, 5, 48, 2),
            (12, 4, 56, 2),
            (16, 8, 53, 8),
            (19, 7, 58, 2),
            (22, 5, 51, 2),
            (28, 4, 58, 2),
        ] {
            put(state, 0, 2, st, drum_note_for_pad(pad - 1), vel, dur, pad);
        }
        for &(st, note, vel, dur) in &[
            (0, 36u8, 97u8, 12u8),
            (7, 43, 79, 3),
            (8, 32, 97, 12),
            (15, 39, 81, 3),
            (16, 29, 99, 10),
            (22, 36, 89, 5),
            (24, 31, 102, 8),
            (27, 43, 91, 3),
            (30, 38, 99, 5),
        ] {
            put(state, 3, 2, st, note, vel, dur, 0);
        }
        for &(st, note, vel, dur, cut) in &[
            (0, 72u8, 76u8, 10u8, 133u8),
            (3, 74, 79, 9, 140),
            (6, 75, 81, 7, 148),
            (8, 79, 84, 16, 163),
            (16, 77, 81, 10, 153),
            (19, 75, 84, 9, 161),
            (22, 72, 84, 7, 166),
            (24, 74, 86, 16, 173),
        ] {
            put(state, 4, 2, st, note, vel, dur, 0);
            state.steps[4][2][st].plock_mask |= 1 << PLOCK_CUTOFF;
            state.steps[4][2][st].plock_val[PLOCK_CUTOFF] = cut;
        }
        for (c, chord) in OPEN_CHORDS_CM.iter().enumerate() {
            put(state, 1, 2, c * 8, chord[0], 94, 24, 0);
            put(state, 1, 2, c * 8 + 3, chord[3], 90, 18, 0);
        }

        // ── Scene 3: Peak Drop (4-on-the-floor house/garage drop) ──
        for &(st, vel) in &[
            (0, 117u8),
            (4, 109),
            (8, 114),
            (12, 109),
            (14, 81),
            (16, 117),
            (20, 109),
            (24, 114),
            (28, 109),
            (30, 84),
        ] {
            put(state, 2, 3, st, 36, vel, 2, 1);
        }
        for &st in &[4, 12, 20, 28] {
            put(state, 2, 3, st, 38, 82, 2, 2);
        }
        for s in (0..32).step_by(2) {
            if s % 4 == 2 {
                put(state, 2, 3, s, 46, 74, 2, 5);
            } else {
                put(state, 2, 3, s, 42, 56, 1, 3);
            }
        }
        for &(st, pad, vel, dur) in &[
            (0, 8u8, 84u8, 16u8),
            (3, 7, 56, 2),
            (4, 2, 61, 2),
            (6, 5, 48, 2),
            (12, 4, 56, 2),
            (16, 8, 51, 8),
            (19, 7, 58, 2),
            (20, 2, 61, 2),
            (22, 5, 51, 2),
            (28, 4, 56, 2),
        ] {
            put(state, 0, 3, st, drum_note_for_pad(pad - 1), vel, dur, pad);
        }
        for &(st, note, vel, dur) in &[
            (0, 36u8, 114u8, 8u8),
            (3, 43, 94, 3),
            (6, 39, 99, 4),
            (7, 36, 86, 2),
            (8, 32, 112, 8),
            (11, 39, 94, 3),
            (14, 44, 97, 4),
            (15, 39, 86, 2),
            (16, 29, 114, 8),
            (19, 36, 94, 3),
            (22, 41, 97, 4),
            (23, 36, 86, 2),
            (24, 31, 114, 8),
            (27, 38, 97, 3),
            (30, 43, 102, 4),
            (31, 38, 89, 2),
        ] {
            put(state, 3, 3, st, note, vel, dur, 0);
        }
        for &(st, note, vel, dur, cut) in &[
            (0, 79u8, 84u8, 9u8, 153u8),
            (3, 75, 86, 9, 163),
            (6, 74, 84, 7, 153),
            (8, 72, 89, 16, 168),
            (16, 75, 86, 10, 161),
            (19, 72, 84, 9, 153),
            (22, 67, 81, 7, 148),
            (24, 65, 86, 10, 148),
            (27, 67, 84, 11, 148),
        ] {
            put(state, 4, 3, st, note, vel, dur, 0);
            state.steps[4][3][st].plock_mask |= 1 << PLOCK_CUTOFF;
            state.steps[4][3][st].plock_val[PLOCK_CUTOFF] = cut;
        }
        for (c, chord) in OPEN_CHORDS_CM.iter().enumerate() {
            put(state, 1, 3, c * 8, chord[0], 107, 9, 0);
            put(state, 1, 3, c * 8 + 3, chord[2], 99, 12, 0);
        }

        // Pre-seed & pre-generate Euclidean demo on muted T5 (unmute to jam!)
        state.tracks[5].euclid_steps = 16;
        state.tracks[5].euclid_pulses = 5;
        state.tracks[5].euclid_rot = 2;
        Self::euclid_generate(state, 5);
    }

    fn key_bit_for_note(state: &GlobalState, tr: usize, note: u8, pad_id: u8) -> Option<u8> {
        let eng = state.tracks[tr].engine;
        if (eng == ENG_SAMPLER || eng == ENG_DRUM_MACHINE) && pad_id > 0 {
            const WHITES: [u8; 8] = [0, 2, 4, 6, 7, 9, 11, 12];
            return Some(WHITES[((pad_id - 1) % 8) as usize]);
        }
        let base = state.octave * 12 + 29;
        if note >= base && (note - base) < 27 {
            Some(note - base)
        } else {
            None
        }
    }

    /// Block clock tick (call inside audio render before `TonaGraph::render_block_q23`).
    pub fn tick_block(&mut self, state: &mut GlobalState, graph: &mut TonaGraph, nframes: usize) {
        // Release active polyphonic note gates
        for g in &mut self.gates {
            if g.active {
                if g.rem_samples <= nframes as u32 {
                    graph.note_off(g.track as usize, g.engine, g.note);
                    if g.track == state.cur_track
                        && let Some(kb) = Self::key_bit_for_note(state, g.track as usize, g.note, 0)
                    {
                        state.seq_lit_mask &= !(1 << kb);
                    }
                    g.active = false;
                } else {
                    g.rem_samples -= nframes as u32;
                }
            }
        }

        // Arpeggiator runs freely even when transport is stopped!
        self.tick_arp(state, graph, nframes);

        if !state.playing {
            state.beat_led = false;
            state.seq_lit_mask = 0;
            return;
        }

        // 16th-note clock with pocket swing on odd steps
        let base_sp_step = (FS_F * 15.0) / (state.bpm.max(40) as f32);
        let swing_frac = (state.swing.min(75) as f32) * 0.006;
        let step_len_s = if self.global_step & 1 != 0 {
            base_sp_step * (1.0 - swing_frac)
        } else {
            base_sp_step * (1.0 + swing_frac)
        };

        self.step_accum += nframes as f32;
        if self.step_accum < step_len_s {
            return;
        }
        self.step_accum -= step_len_s;

        let gs = self.global_step;
        state.cur_step = gs % (MAX_STEPS as u32);
        state.beat_led = gs.is_multiple_of(4);
        state.step_flash = true;
        state.seq_lit_mask = 0;

        if gs > 0 && gs.is_multiple_of(32) {
            state.bar_count = state.bar_count.wrapping_add(1);
            if state.song_mode && state.song_len > 0 {
                state.song_pos = (state.song_pos + 1) % state.song_len;
                state.scene_idx = state.song_chain[state.song_pos as usize] % (NPATTERNS as u8);
            } else if state.queued_scene >= 0 {
                state.scene_idx = (state.queued_scene as u8) % (NPATTERNS as u8);
                state.queued_scene = -1;
            }
            if gs.is_multiple_of(64) {
                self.loop_count = self.loop_count.wrapping_add(1);
            }
        }

        let pat = (state.scene_idx as usize) % NPATTERNS;
        let any_solo = state.tracks.iter().any(|t| t.solo != 0);

        for tr in 0..NTRACKS {
            let t_muted = state.tracks[tr].mute != 0 || (any_solo && state.tracks[tr].solo == 0);
            let len = (state.tracks[tr].step_len as usize).clamp(1, MAX_STEPS);
            let si = (gs as usize) % len;
            let st = state.steps[tr][pat][si];
            if st.active == 0 || t_muted {
                continue;
            }
            if st.prob < 100 && ((self.rng.next_u32() % 100) as u8) >= st.prob {
                continue;
            }
            let fire = match st.cond {
                COND_1ST => self.loop_count == 0,
                COND_2ND => self.loop_count.is_multiple_of(2),
                COND_3RD => self.loop_count.is_multiple_of(3),
                COND_4TH => self.loop_count.is_multiple_of(4),
                COND_FILL => state.fill_active,
                COND_NOFILL => !state.fill_active,
                _ => true,
            };
            if !fire {
                continue;
            }

            let mut note = st.note;
            let mut plock_dirty = false;
            if (st.plock_mask & (1 << PLOCK_CUTOFF)) != 0 {
                state.tracks[tr].cutoff = (st.plock_val[PLOCK_CUTOFF] as f32) * (1.0 / 255.0);
                plock_dirty = true;
            }
            if (st.plock_mask & (1 << PLOCK_PITCH)) != 0 {
                let offs = (st.plock_val[PLOCK_PITCH] as i32) - 128;
                note = (note as i32 + offs / 5).clamp(12, 108) as u8;
            }
            if (st.plock_mask & (1 << PLOCK_MACRO)) != 0 {
                state.tracks[tr].macro_x = (st.plock_val[PLOCK_MACRO] as f32) * (1.0 / 255.0);
                plock_dirty = true;
            }
            if (st.plock_mask & (1 << PLOCK_DECAY)) != 0 {
                state.tracks[tr].amp_d = (st.plock_val[PLOCK_DECAY] as f32) * (1.0 / 255.0);
                plock_dirty = true;
            }
            if plock_dirty {
                state.track_dirty[tr] = true;
            }

            // Subtle micro-timing humanization reflected as gentle velocity nuance & gate offset
            let vel = (st.vel as i32 + (st.utime as i32) / 2).clamp(16, 127) as u8;
            let eng = state.tracks[tr].engine;
            graph.note_on(&mut state.tracks, tr, note, vel, st.pad_id);
            if tr == state.cur_track as usize
                && let Some(kb) = Self::key_bit_for_note(state, tr, note, st.pad_id)
            {
                state.seq_lit_mask |= 1 << kb;
            }
            let g_mul = (st.gate.max(1) as f32) * 0.25;
            let utime_samples = ((st.utime as f32) * 0.015 * base_sp_step) as i32;
            let rem = ((base_sp_step * g_mul) as i32 + utime_samples).max(nframes as i32) as u32;
            self.push_gate(tr, eng, note, rem);
        }

        self.global_step = self.global_step.wrapping_add(1);
    }

    #[cfg(test)]
    pub(crate) const fn arp_held_len(&self) -> usize {
        self.arp_held_len
    }

    pub fn arp_note_on(&mut self, note: u8) {
        if self.arp_held[..self.arp_held_len].contains(&note) {
            return;
        }
        if self.arp_held_len < self.arp_held.len() {
            self.arp_held[self.arp_held_len] = note;
            self.arp_held_len += 1;
        }
    }

    pub fn arp_note_off(&mut self, note: u8) {
        if let Some(pos) = self.arp_held[..self.arp_held_len]
            .iter()
            .position(|&n| n == note)
        {
            for i in pos..self.arp_held_len - 1 {
                self.arp_held[i] = self.arp_held[i + 1];
            }
            self.arp_held_len -= 1;
        }
    }

    pub fn arp_clear(&mut self) {
        self.arp_held_len = 0;
        self.arp_active_len = 0;
        self.arp_gate_rem = 0;
    }

    fn release_arp_notes(&mut self, graph: &mut TonaGraph) {
        for i in 0..self.arp_active_len {
            graph.note_off(
                self.arp_active_tr,
                self.arp_active_eng,
                self.arp_active_notes[i],
            );
        }
        self.arp_active_len = 0;
    }

    fn tick_arp(&mut self, state: &mut GlobalState, graph: &mut TonaGraph, nframes: usize) {
        // Always service pending arp gate note-offs cleanly
        if self.arp_active_len > 0 {
            if self.arp_gate_rem <= nframes as u32 {
                self.release_arp_notes(graph);
                state.last_arp_note = 0;
            } else {
                self.arp_gate_rem -= nframes as u32;
            }
        }

        if !state.arp.on || self.arp_held_len == 0 {
            if self.arp_active_len > 0 {
                self.release_arp_notes(graph);
                state.last_arp_note = 0;
            }
            return;
        }
        let div = match state.arp.rate {
            0 => 1.0,
            1 => 0.5,
            2 => 0.25,
            _ => 0.125,
        };
        let sp = (FS_F * 60.0 * div) / (state.bpm.max(40) as f32);
        self.arp_accum += nframes as f32;
        if self.arp_accum < sp {
            return;
        }
        self.arp_accum -= sp;

        self.release_arp_notes(graph);

        let tr = state.cur_track as usize;
        let eng = state.tracks[tr].engine;
        let gate_frac = (state.arp.gate.clamp(10, 100) as f32) * 0.01;
        let gate_samples = (sp * gate_frac).max(128.0) as u32;
        self.arp_active_tr = tr;
        self.arp_active_eng = eng;
        self.arp_gate_rem = gate_samples;

        if state.arp.mode == ARP_CHORD {
            // Pulse all held notes simultaneously
            for i in 0..self.arp_held_len {
                let note = self.arp_held[i];
                graph.note_on(&mut state.tracks, tr, note, state.base_vel, 0);
                self.arp_active_notes[i] = note;
            }
            self.arp_active_len = self.arp_held_len;
            state.last_arp_note = self.arp_held[0];
        } else {
            let total = self.arp_held_len * (state.arp.octaves.clamp(1, 4) as usize);
            let idx = match state.arp.mode {
                ARP_DOWN => (total - 1).saturating_sub(self.arp_idx % total),
                ARP_RAND => (self.rng.next_u32() as usize) % total,
                ARP_UPDOWN => {
                    let n = self.arp_idx % (total * 2).saturating_sub(1).max(1);
                    if n < total {
                        n
                    } else {
                        (total * 2 - 2).saturating_sub(n)
                    }
                }
                _ => self.arp_idx % total,
            };
            let base_note = self.arp_held[idx % self.arp_held_len];
            let oct = (idx / self.arp_held_len) as u8;
            let note = (base_note + oct * 12).min(120);
            graph.note_on(&mut state.tracks, tr, note, state.base_vel, 0);
            self.arp_active_notes[0] = note;
            self.arp_active_len = 1;
            state.last_arp_note = note;
        }
        self.arp_idx = self.arp_idx.wrapping_add(1);
    }

    pub fn euclid_generate(state: &mut GlobalState, tr: usize) {
        let pat = (state.scene_idx as usize) % NPATTERNS;
        let t = &state.tracks[tr];
        let steps = (t.euclid_steps as usize).clamp(1, MAX_STEPS);
        let pulses = (t.euclid_pulses as usize).min(steps);
        let rot = (t.euclid_rot as usize) % steps;
        let vel = t.euclid_vel.max(20);
        let eng = t.engine;
        let note = if eng == ENG_SAMPLER || eng == ENG_DRUM_MACHINE {
            t.last_note.clamp(36, 60)
        } else {
            scale_quantize(state.scale_root, state.scale_type, 48 + (tr as u8 * 3))
        };

        for st in state.steps[tr][pat].iter_mut() {
            st.active = 0;
        }
        state.tracks[tr].step_len = steps as u8;
        if pulses == 0 {
            return;
        }
        let mut bucket = 0usize;
        for i in 0..steps {
            bucket += pulses;
            if bucket >= steps {
                bucket -= steps;
                let idx = (i + rot) % steps;
                let st = &mut state.steps[tr][pat][idx];
                st.active = 1;
                st.note = note;
                st.vel = vel;
                st.gate = 3;
                st.prob = 100;
                st.pad_id = if eng == ENG_SAMPLER { 1 } else { 0 };
            }
        }
    }

    pub fn mutate(&mut self, state: &mut GlobalState, tr: usize, op: usize) {
        let pat = (state.scene_idx as usize) % NPATTERNS;
        let len = (state.tracks[tr].step_len as usize).clamp(1, MAX_STEPS);
        match op {
            0 => {
                for st in state.steps[tr][pat].iter_mut().take(len) {
                    if st.active != 0 {
                        let dv = ((self.rng.next_u32() % 21) as i32) - 10;
                        st.vel = (st.vel as i32 + dv).clamp(24, 127) as u8;
                        st.utime = (((self.rng.next_u32() % 19) as i32) - 9) as i8;
                    }
                }
            }
            1 => {
                for st in state.steps[tr][pat].iter_mut().take(len) {
                    if st.active != 0 {
                        st.prob = 40 + (self.rng.next_u32() % 61) as u8;
                    }
                }
            }
            2 => {
                for st in state.steps[tr][pat].iter_mut().take(len) {
                    if st.active != 0 {
                        st.vel = 48 + (self.rng.next_u32() % 80) as u8;
                    }
                }
            }
            3 => {
                let mut i = 0;
                let mut j = len - 1;
                while i < j {
                    state.steps[tr][pat].swap(i, j);
                    i += 1;
                    j -= 1;
                }
            }
            4 => {
                let first = state.steps[tr][pat][0];
                for s in 0..len - 1 {
                    state.steps[tr][pat][s] = state.steps[tr][pat][s + 1];
                }
                state.steps[tr][pat][len - 1] = first;
            }
            5 => {
                let last = state.steps[tr][pat][len - 1];
                for s in (1..len).rev() {
                    state.steps[tr][pat][s] = state.steps[tr][pat][s - 1];
                }
                state.steps[tr][pat][0] = last;
            }
            _ => {
                for st in state.steps[tr][pat].iter_mut() {
                    *st = Step::empty();
                }
            }
        }
    }

    pub fn record_hit(&mut self, state: &mut GlobalState, tr: usize, note: u8, vel: u8) {
        self.record_hit_pad(state, tr, note, vel, 0);
    }

    pub fn record_hit_pad(
        &mut self,
        state: &mut GlobalState,
        tr: usize,
        note: u8,
        vel: u8,
        pad_id: u8,
    ) {
        let len = (state.tracks[tr].step_len as usize).clamp(1, MAX_STEPS);
        let pos = (state.cur_step as usize) % len;
        state.catch_buf[state.catch_wr] = CatchEvent {
            valid: true,
            track: tr as u8,
            note,
            vel,
            step_pos: pos as u8,
        };
        state.catch_wr = (state.catch_wr + 1) % CATCH_MAX;
        if state.catch_count < CATCH_MAX {
            state.catch_count += 1;
        }
        if state.recording && state.playing {
            let pat = (state.scene_idx as usize) % NPATTERNS;
            let st = &mut state.steps[tr][pat][pos];
            st.active = 1;
            st.note = note;
            st.vel = vel.max(24);
            st.gate = 4;
            st.prob = 100;
            st.pad_id = pad_id;
        }
    }

    pub fn commit_catch_jam(&mut self, state: &mut GlobalState) -> usize {
        let pat = (state.scene_idx as usize) % NPATTERNS;
        let mut n = 0;
        for ev in &mut state.catch_buf {
            if ev.valid {
                let tr = (ev.track as usize) % NTRACKS;
                let si = (ev.step_pos as usize) % MAX_STEPS;
                let st = &mut state.steps[tr][pat][si];
                st.active = 1;
                st.note = ev.note;
                st.vel = ev.vel.max(24);
                st.gate = 4;
                st.prob = 100;
                st.pad_id = if matches!(state.tracks[tr].engine, ENG_SAMPLER | ENG_DRUM_MACHINE) {
                    (ev.note.wrapping_sub(35) % 8) + 1
                } else {
                    0
                };
                ev.valid = false;
                n += 1;
            }
        }
        state.catch_count = 0;
        n
    }

    pub fn catch_jam(state: &mut GlobalState, now_ms: u32) {
        let pat = (state.scene_idx as usize) % NPATTERNS;
        let mut n = 0usize;
        for ev in &mut state.catch_buf {
            if ev.valid {
                let tr = (ev.track as usize) % NTRACKS;
                let si = (ev.step_pos as usize) % MAX_STEPS;
                let st = &mut state.steps[tr][pat][si];
                st.active = 1;
                st.note = ev.note;
                st.vel = ev.vel.max(24);
                st.gate = 4;
                st.prob = 100;
                st.pad_id = if matches!(state.tracks[tr].engine, ENG_SAMPLER | ENG_DRUM_MACHINE) {
                    (ev.note.wrapping_sub(35) % 8) + 1
                } else {
                    0
                };
                ev.valid = false;
                n += 1;
            }
        }
        state.catch_count = 0;
        state.set_toast(
            if n > 0 {
                "JAM CAPTURED!"
            } else {
                "NO JAM NOTES"
            },
            now_ms,
        );
    }

    pub fn record_plock(state: &mut GlobalState, tr: usize, slot: usize, val: u8) {
        if !state.recording || !state.playing || tr >= NTRACKS || slot >= 4 {
            return;
        }
        let pat = (state.scene_idx as usize) % NPATTERNS;
        let len = (state.tracks[tr].step_len as usize).clamp(1, MAX_STEPS);
        let si = (state.cur_step as usize) % len;
        let st = &mut state.steps[tr][pat][si];
        st.plock_mask |= 1 << slot;
        st.plock_val[slot] = val;
    }
}

impl Default for Sequencer {
    fn default() -> Self {
        Self::new()
    }
}
