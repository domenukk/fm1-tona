//! Touchscreen-free FM-1 hardware control mapping & 4-phase PWM 41-LED choreography.
//! Strictly adheres to the FM-1 silkscreen labels:
//! - `SELECT`, `PRESETS`, `ALGORITHM`, `KNOB1..4`, `MASTER`
//! - `OCT-`, `OCT+`, `FX`, `SEL`, `ENV`, `LFO`, `EDIT`, `GLO` (Shift), `HOME`, `SAVE`, `ARP`, `SEQ`, `PLAY`, `REC`
//! - 27 keys (`F3..G5`) with real strike velocity, polyphonic aftertouch, black-key shortcuts & live LED choreography!

#![forbid(unsafe_code)]

use crate::audio_graph::TonaGraph;
use crate::math::clampf;
use crate::seq::Sequencer;
use crate::types::*;

const WHITES: [u8; 16] = [0, 2, 4, 6, 7, 9, 11, 12, 14, 16, 18, 19, 21, 23, 24, 26];
const BLACKS: [u8; 11] = [1, 3, 5, 8, 10, 13, 15, 17, 20, 22, 25];

/// White key index (`0..=15`) from physical piano key index (`0..=26`), if white.
pub fn white_index_of_key(key_idx: u8) -> Option<usize> {
    WHITES.iter().position(|&k| k == key_idx)
}

/// Physical piano key index (`0..=26`) for white key `0..=15`.
pub fn key_of_white(w: usize) -> u8 {
    WHITES[w & 15]
}

/// Black key index (`0..=10`) from physical piano key index (`0..=26`), if black.
pub fn black_index_of_key(key_idx: u8) -> Option<usize> {
    BLACKS.iter().position(|&k| k == key_idx)
}

/// Physical piano key index (`0..=26`) for black key `0..=10`.
pub fn key_of_black(b: usize) -> u8 {
    BLACKS[b.min(10)]
}

fn fmt_pct(v: f32, out: &mut SmallStr<16>) {
    let pct = (v.clamp(0.0, 1.0) * 100.0) as u32;
    let mut tmp = [b' '; 5];
    let n = fmt_u32(pct, &mut tmp);
    tmp[n] = b'%';
    out.set(core::str::from_utf8(&tmp[..n + 1]).unwrap_or("0%"));
}

fn fmt_signed_db(db: f32, out: &mut SmallStr<16>) {
    let neg = db < 0.0;
    let tenths = ((if neg { -db } else { db }) * 10.0) as u32;
    let mut b = [0u8; 10];
    let mut p = 0;
    b[p] = if neg { b'-' } else { b'+' };
    p += 1;
    p += fmt_u32(tenths / 10, &mut b[p..]);
    b[p] = b'.';
    p += 1;
    b[p] = b'0' + (tenths % 10) as u8;
    p += 1;
    b[p] = b'd';
    b[p + 1] = b'B';
    p += 2;
    out.set(core::str::from_utf8(&b[..p]).unwrap_or("0dB"));
}

pub fn fmt_u32(mut v: u32, buf: &mut [u8]) -> usize {
    if v == 0 {
        if !buf.is_empty() {
            buf[0] = b'0';
            return 1;
        }
        return 0;
    }
    let mut t = [0u8; 10];
    let mut n = 0;
    while v > 0 {
        t[n] = b'0' + (v % 10) as u8;
        v /= 10;
        n += 1;
    }
    let n = n.min(buf.len());
    for i in 0..n {
        buf[i] = t[n - 1 - i];
    }
    n
}

fn hud_u32(state: &mut GlobalState, name: &str, v: u32, norm: f32, now_ms: u32) {
    let mut b = [0u8; 12];
    let n = fmt_u32(v, &mut b);
    let s = core::str::from_utf8(&b[..n]).unwrap_or("0");
    state.set_hud(name, s, norm, 0.5, now_ms);
}

fn hud_pct(state: &mut GlobalState, name: &str, v: f32, def: f32, now_ms: u32) {
    let mut s = SmallStr::<16>::empty();
    fmt_pct(v, &mut s);
    state.set_hud(name, s.as_str(), v, def, now_ms);
}

pub fn handle_button(
    state: &mut GlobalState,
    seq: &mut Sequencer,
    graph: &mut TonaGraph,
    btn: Btn,
    pressed: bool,
    now_ms: u32,
) {
    if btn == Btn::Glo {
        state.shift_held = pressed;
    }
    if !pressed {
        if btn == Btn::Arp && state.fill_active {
            state.fill_active = false;
        }
        return;
    }

    // GLO held = SHIFT modifier combos (discoverable via Shift Overlay HUD + lit buttons!)
    if state.shift_held && btn != Btn::Glo {
        match btn {
            Btn::Play => {
                graph.all_notes_off();
                seq.arp_clear();
                state.perf_fx_mask = 0;
                state.seq_lit_mask = 0;
                state.set_toast("STOP ALL PANIC", now_ms);
                return;
            }
            Btn::Rec => {
                Sequencer::catch_jam(state, now_ms);
                return;
            }
            Btn::Home => {
                if state.screen == Screen::Song {
                    state.song_mode = !state.song_mode;
                    state.set_toast(
                        if state.song_mode {
                            "SONG MODE ON"
                        } else {
                            "SONG MODE OFF"
                        },
                        now_ms,
                    );
                } else {
                    state.screen = Screen::Song;
                    state.set_toast("SONG ARRANGER", now_ms);
                }
                return;
            }
            Btn::Seq => {
                state.screen = Screen::Euclid;
                state.set_toast("EUCLIDEAN GEN", now_ms);
                return;
            }
            Btn::Env => {
                state.screen = Screen::FltEnv;
                state.set_toast("FILTER ENV", now_ms);
                return;
            }
            Btn::Lfo => {
                state.screen = Screen::Arp;
                state.set_toast("ARPEGGIATOR", now_ms);
                return;
            }
            Btn::Sel => {
                state.screen = Screen::Scale;
                state.set_toast("SCALE + CHORD", now_ms);
                return;
            }
            Btn::Arp => {
                state.fill_active = true;
                state.set_toast("FILL ACTIVE", now_ms);
                return;
            }
            Btn::Fx => {
                state.stage_lock = !state.stage_lock;
                state.set_toast(
                    if state.stage_lock {
                        "STAGE LOCK ON"
                    } else {
                        "STAGE LOCK OFF"
                    },
                    now_ms,
                );
                return;
            }
            Btn::Edit => {
                if state.stage_lock {
                    state.set_toast("STAGE LOCKED!", now_ms);
                    return;
                }
                state.screen = Screen::Mutate;
                return;
            }
            Btn::Save => {
                if state.screen == Screen::Save {
                    state.load_req = Some(state.save_slot);
                    state.set_toast("LOADING SLOT...", now_ms);
                } else {
                    state.screen = Screen::Save;
                    state.set_toast("SAVE / LOAD", now_ms);
                }
                return;
            }
            _ => {}
        }
    }

    match btn {
        Btn::Play => {
            if state.playing {
                state.playing = false;
                state.fill_active = false;
                state.seq_lit_mask = 0;
                graph.all_notes_off();
                seq.arp_clear();
            } else {
                state.playing = true;
                seq.reset_clock();
            }
        }
        Btn::Rec => {
            if state.stage_lock {
                state.set_toast("STAGE LOCKED!", now_ms);
                return;
            }
            state.recording = !state.recording;
            state.set_toast(
                if state.recording {
                    "REC ARMED"
                } else {
                    "REC OFF"
                },
                now_ms,
            );
        }
        Btn::Arp => {
            state.arp.on = !state.arp.on;
            if !state.arp.on {
                seq.arp_clear();
            }
            state.set_toast(if state.arp.on { "ARP ON" } else { "ARP OFF" }, now_ms);
        }
        Btn::Home => {
            state.screen = match state.screen {
                Screen::Home => Screen::Session,
                Screen::Session => Screen::Song,
                _ => Screen::Home,
            };
        }
        Btn::Seq => {
            state.screen = match state.screen {
                Screen::Seq => Screen::Euclid,
                _ => Screen::Seq,
            };
        }
        Btn::Env => {
            state.screen = match state.screen {
                Screen::Env => Screen::FltEnv,
                _ => Screen::Env,
            };
        }
        Btn::Lfo => {
            state.screen = match state.screen {
                Screen::Lfo => Screen::MacroXy,
                Screen::MacroXy => Screen::Arp,
                _ => Screen::Lfo,
            };
        }
        Btn::Fx => {
            state.screen = match state.screen {
                Screen::FxSends => Screen::Perform,
                Screen::Perform => Screen::Master,
                _ => Screen::FxSends,
            };
        }
        Btn::Sel => {
            state.screen = match state.screen {
                Screen::Mixer => Screen::FxRack,
                Screen::FxRack => Screen::Scale,
                _ => Screen::Mixer,
            };
        }
        Btn::Edit => match state.screen {
            Screen::FxSends => {
                state.fx_page ^= 1;
                state.set_toast(
                    if state.fx_page == 0 {
                        "FX PAGE A"
                    } else {
                        "FX PAGE B"
                    },
                    now_ms,
                );
            }
            Screen::Master => {
                state.master_page ^= 1;
                state.set_toast(
                    if state.master_page == 0 {
                        "MSTR PAGE A"
                    } else {
                        "MSTR PAGE B"
                    },
                    now_ms,
                );
            }
            Screen::Edit => {
                let tr = state.cur_track as usize;
                if state.edit_sec != EditSection::Global {
                    state.edit_sec = EditSection::Global;
                    state.set_toast("GLO MACROS", now_ms);
                    return;
                }
                state.edit_page ^= 1;
                state.tracks[tr].knob_page = state.edit_page;
                state.set_toast(
                    if state.edit_page == 0 {
                        "KNOBS PAGE A"
                    } else {
                        "KNOBS PAGE B"
                    },
                    now_ms,
                );
            }
            Screen::Home => {
                let tr = state.cur_track as usize;
                state.edit_page ^= 1;
                state.tracks[tr].knob_page = state.edit_page;
                state.set_toast(
                    if state.edit_page == 0 {
                        "KNOBS PAGE A"
                    } else {
                        "KNOBS PAGE B"
                    },
                    now_ms,
                );
            }
            _ => {
                let tr = state.cur_track as usize;
                state.screen = Screen::Edit;
                state.edit_page = state.tracks[tr].knob_page;
            }
        },
        Btn::Glo => {
            state.screen = Screen::Global;
        }
        Btn::Save => {
            if state.screen == Screen::Save {
                state.save_req = Some(state.save_slot);
                state.set_toast("SAVING SLOT...", now_ms);
            } else {
                state.screen = Screen::Save;
            }
        }
        Btn::OctDown => {
            if state.screen == Screen::Seq {
                state.seq_page = state.seq_page.saturating_sub(1);
                let max_pg = (MAX_STEPS / 16).saturating_sub(1).max(1) as f32;
                hud_u32(
                    state,
                    "SEQ BAR",
                    (state.seq_page + 1) as u32,
                    (state.seq_page as f32) / max_pg,
                    now_ms,
                );
            } else if state.screen == Screen::Song {
                state.song_pos = state.song_pos.saturating_sub(1);
            } else if state.screen == Screen::Mutate {
                state.mutate_sel = (state.mutate_sel + 6) % 7;
            } else {
                state.octave = state.octave.saturating_sub(1);
                hud_u32(
                    state,
                    "OCTAVE",
                    state.octave as u32 + 1,
                    (state.octave as f32) / 4.0,
                    now_ms,
                );
            }
        }
        Btn::OctUp => {
            if state.screen == Screen::Seq {
                let max_pg_u8 = (MAX_STEPS / 16).saturating_sub(1) as u8;
                state.seq_page = (state.seq_page + 1).min(max_pg_u8);
                hud_u32(
                    state,
                    "SEQ BAR",
                    (state.seq_page + 1) as u32,
                    (state.seq_page as f32) / (max_pg_u8.max(1) as f32),
                    now_ms,
                );
            } else if state.screen == Screen::Song {
                state.song_pos = (state.song_pos + 1).min(state.song_len.saturating_sub(1));
            } else if state.screen == Screen::Mutate {
                state.mutate_sel = (state.mutate_sel + 1) % 7;
            } else {
                state.octave = (state.octave + 1).min(4);
                hud_u32(
                    state,
                    "OCTAVE",
                    state.octave as u32 + 1,
                    (state.octave as f32) / 4.0,
                    now_ms,
                );
            }
        }
    }
}

pub fn handle_encoder(
    state: &mut GlobalState,
    seq: &mut Sequencer,
    enc: Enc,
    detents: i8,
    now_ms: u32,
) {
    if detents == 0 {
        return;
    }
    let d = detents as i32;
    let df = (d as f32) * 0.04;
    let tr = state.cur_track as usize;

    // Non-destructive held-step P-Lock editing on ALGORITHM (Note) and PRESETS (Gate)!
    if state.screen == Screen::Seq && state.held_step_key >= 0 {
        let pat = (state.scene_idx as usize) % NPATTERNS;
        let len = (state.tracks[tr].step_len as usize).clamp(1, MAX_STEPS);
        let si = ((state.seq_page as usize) * 16 + (state.held_step_key as usize)) % len;
        if enc == Enc::Algorithm {
            let st = &mut state.steps[tr][pat][si];
            st.note = (st.note as i32 + d).clamp(24, 108) as u8;
            let n = st.note;
            state.step_plock_edited = true;
            state.set_hud(
                "STEP NOTE",
                NOTE_NAMES[(n % 12) as usize],
                (n as f32 - 24.0) / 84.0,
                0.5,
                now_ms,
            );
            return;
        }
        if enc == Enc::Presets {
            let st = &mut state.steps[tr][pat][si];
            st.gate = (st.gate as i32 + d).clamp(1, 16) as u8;
            let g = st.gate;
            state.step_plock_edited = true;
            hud_u32(state, "STEP GATE", g as u32, (g as f32) / 16.0, now_ms);
            return;
        }
    }

    // Top-left labeled encoders: SELECT, PRESETS, ALGORITHM
    match enc {
        Enc::Select => {
            match state.screen {
                Screen::Mutate => {
                    state.mutate_sel = ((state.mutate_sel as i32 + d).rem_euclid(7)) as u8;
                    state.set_hud(
                        "MUTATE",
                        MUTATE_NAMES[state.mutate_sel as usize],
                        (state.mutate_sel as f32) / 6.0,
                        0.0,
                        now_ms,
                    );
                }
                Screen::Save => {
                    state.save_slot = ((state.save_slot as i32 + d).rem_euclid(2)) as u8;
                    hud_u32(
                        state,
                        "FLASH SLOT",
                        (state.save_slot + 1) as u32,
                        state.save_slot as f32,
                        now_ms,
                    );
                }
                Screen::Song => {
                    let pos = state.song_pos as usize;
                    state.song_pos =
                        ((pos as i32 + d).rem_euclid(state.song_len.max(1) as i32)) as u8;
                    hud_u32(
                        state,
                        "SONG POS",
                        (state.song_pos + 1) as u32,
                        (state.song_pos as f32) / 15.0,
                        now_ms,
                    );
                }
                _ => {
                    state.cur_track =
                        ((state.cur_track as i32 + d).rem_euclid(NTRACKS as i32)) as u8;
                    let nt = state.cur_track as usize;
                    state.edit_page = state.tracks[nt].knob_page;
                    state.set_hud(
                        "TRACK",
                        ENGINE_SHORT[state.tracks[nt].engine as usize],
                        (nt as f32) / 7.0,
                        0.0,
                        now_ms,
                    );
                }
            }
            return;
        }
        Enc::Presets => {
            match state.screen {
                Screen::Seq | Screen::Session => {
                    let next = ((state.scene_idx as i32 + d).rem_euclid(NPATTERNS as i32)) as u8;
                    if state.playing && state.screen == Screen::Session {
                        state.queued_scene = next as i8;
                        state.set_hud(
                            "QUEUE SCN",
                            SCENE_NAMES[next as usize],
                            (next as f32) / 3.0,
                            0.33,
                            now_ms,
                        );
                    } else {
                        state.scene_idx = next;
                        state.set_hud(
                            "SCENE",
                            SCENE_NAMES[next as usize],
                            (next as f32) / 3.0,
                            0.33,
                            now_ms,
                        );
                    }
                }
                Screen::Song => {
                    let p = state.song_pos as usize;
                    state.song_chain[p] =
                        ((state.song_chain[p] as i32 + d).rem_euclid(NPATTERNS as i32)) as u8;
                    let s = state.song_chain[p] as usize;
                    state.set_hud("SLOT SCN", SCENE_NAMES[s], (s as f32) / 3.0, 0.33, now_ms);
                }
                Screen::FxRack => {
                    let nc = ((state.tracks[tr].fx_chain as i32 + d).rem_euclid(4)) as u8;
                    state.tracks[tr].fx_chain = nc;
                    state.set_hud(
                        "FX CHAIN",
                        crate::audio_graph::FACTORY_FX_NAMES[nc as usize],
                        (nc as f32) / 3.0,
                        0.0,
                        now_ms,
                    );
                }
                Screen::FxSends | Screen::Master => {
                    let nxt = (state.master.eq_air_db + (d as f32) * 0.5).clamp(-12.0, 12.0);
                    state.master.eq_air_db = nxt;
                    let mut s = SmallStr::<16>::empty();
                    fmt_signed_db(nxt, &mut s);
                    state.set_hud("AIR EQ", s.as_str(), (nxt + 12.0) / 24.0, 0.5, now_ms);
                }
                _ => {
                    let np = ((state.tracks[tr].preset_idx as i32 + d).rem_euclid(NPRESETS as i32))
                        as usize;
                    TonaGraph::apply_preset(&mut state.tracks[tr], np);
                    state.track_dirty[tr] = true;
                    hud_u32(state, "PRESET", (np + 1) as u32, (np as f32) / 5.0, now_ms);
                }
            }
            return;
        }
        Enc::Algorithm => {
            match state.screen {
                Screen::Seq | Screen::Euclid => {
                    state.swing = (state.swing as i32 + d * 2).clamp(0, 75) as u8;
                    hud_u32(
                        state,
                        "SWING %",
                        state.swing as u32,
                        (state.swing as f32) / 75.0,
                        now_ms,
                    );
                }
                Screen::MacroXy => {
                    state.tracks[tr].macro_mode =
                        ((state.tracks[tr].macro_mode as i32 + d).rem_euclid(3)) as u8;
                    let lbl = match state.tracks[tr].macro_mode {
                        0 => "LATCH",
                        1 => "SPRING",
                        _ => "AFTRTCH",
                    };
                    state.set_hud(
                        "XY MODE",
                        lbl,
                        (state.tracks[tr].macro_mode as f32) / 2.0,
                        1.0,
                        now_ms,
                    );
                }
                Screen::FxSends | Screen::Perform | Screen::Master => {
                    // Bipolar DJ filter: CCW sweeps LPF down from 20 kHz, CW sweeps HPF up from 28 Hz
                    if state.master.lpf_hz < 19_500.0 && d > 0 {
                        state.master.lpf_hz = (state.master.lpf_hz * 1.24).min(20_000.0);
                        hud_u32(
                            state,
                            "DJ LPF",
                            state.master.lpf_hz as u32,
                            state.master.lpf_hz / 20_000.0,
                            now_ms,
                        );
                    } else if state.master.hpf_hz > 30.0 && d < 0 {
                        state.master.hpf_hz = (state.master.hpf_hz * 0.80).max(28.0);
                        hud_u32(
                            state,
                            "DJ HPF",
                            state.master.hpf_hz as u32,
                            state.master.hpf_hz / 8_000.0,
                            now_ms,
                        );
                    } else if d > 0 {
                        state.master.hpf_hz = (state.master.hpf_hz * 1.22).clamp(28.0, 8_000.0);
                        hud_u32(
                            state,
                            "DJ HPF",
                            state.master.hpf_hz as u32,
                            state.master.hpf_hz / 8_000.0,
                            now_ms,
                        );
                    } else {
                        state.master.lpf_hz = (state.master.lpf_hz * 0.80).clamp(240.0, 20_000.0);
                        hud_u32(
                            state,
                            "DJ LPF",
                            state.master.lpf_hz as u32,
                            state.master.lpf_hz / 20_000.0,
                            now_ms,
                        );
                    }
                }
                Screen::Global => {
                    state.bpm = (state.bpm as i32 + d).clamp(40, 240) as u16;
                    hud_u32(
                        state,
                        "BPM",
                        state.bpm as u32,
                        ((state.bpm - 40) as f32) / 200.0,
                        now_ms,
                    );
                }
                _ => {
                    if state.stage_lock {
                        state.set_toast("STAGE LOCKED!", now_ms);
                        return;
                    }
                    let ne =
                        ((state.tracks[tr].engine as i32 + d).rem_euclid(NENGINES as i32)) as u8;
                    state.tracks[tr].engine = ne;
                    TonaGraph::apply_preset(&mut state.tracks[tr], 0);
                    state.track_dirty[tr] = true;
                    state.set_hud(
                        "ENGINE",
                        ENGINE_NAMES[ne as usize],
                        (ne as f32) / 11.0,
                        0.0,
                        now_ms,
                    );
                }
            }
            return;
        }
        _ => {}
    }

    // KNOB1..4
    let ki = match enc {
        Enc::Knob1 => 0,
        Enc::Knob2 => 1,
        Enc::Knob3 => 2,
        Enc::Knob4 => 3,
        _ => return,
    };

    // Pad-Hold Encoder Legend: holding a step key on SEQ writes instant non-destructive P-Locks!
    if state.screen == Screen::Seq && state.held_step_key >= 0 {
        let pat = (state.scene_idx as usize) % NPATTERNS;
        let len = (state.tracks[tr].step_len as usize).clamp(1, MAX_STEPS);
        let si = ((state.seq_page as usize) * 16 + (state.held_step_key as usize)) % len;
        let (vel, pcut, prob, cond) = {
            let st = &mut state.steps[tr][pat][si];
            match ki {
                0 => st.vel = (st.vel as i32 + d * 4).clamp(16, 127) as u8,
                1 => {
                    st.plock_mask |= 1 << PLOCK_CUTOFF;
                    st.plock_val[PLOCK_CUTOFF] =
                        (st.plock_val[PLOCK_CUTOFF] as i32 + d * 8).clamp(0, 255) as u8;
                }
                2 => st.prob = (st.prob as i32 + d * 5).clamp(5, 100) as u8,
                _ => st.cond = ((st.cond as i32 + d).rem_euclid(COND_COUNT as i32)) as u8,
            }
            (st.vel, st.plock_val[PLOCK_CUTOFF], st.prob, st.cond)
        };
        state.step_plock_edited = true;
        match ki {
            0 => hud_u32(state, "STEP VEL", vel as u32, (vel as f32) / 127.0, now_ms),
            1 => hud_pct(state, "P:CUTOFF", (pcut as f32) / 255.0, 0.5, now_ms),
            2 => hud_u32(state, "PROB %", prob as u32, (prob as f32) / 100.0, now_ms),
            _ => state.set_hud(
                "COND",
                COND_NAMES[cond as usize],
                (cond as f32) / 6.0,
                0.0,
                now_ms,
            ),
        }
        return;
    }

    match state.screen {
        Screen::Env => {
            let (nm, val) = {
                let t = &mut state.tracks[tr];
                match ki {
                    0 => {
                        t.amp_a = clampf(t.amp_a + df, 0.0, 1.0);
                        ("AMP ATK", t.amp_a)
                    }
                    1 => {
                        t.amp_d = clampf(t.amp_d + df, 0.0, 1.0);
                        ("AMP DEC", t.amp_d)
                    }
                    2 => {
                        t.amp_s = clampf(t.amp_s + df, 0.0, 1.0);
                        ("AMP SUS", t.amp_s)
                    }
                    _ => {
                        t.amp_r = clampf(t.amp_r + df, 0.0, 1.0);
                        ("AMP REL", t.amp_r)
                    }
                }
            };
            state.track_dirty[tr] = true;
            hud_pct(state, nm, val, 0.3, now_ms);
        }
        Screen::FltEnv => {
            let (fa, fd, fdep, ftyp) = {
                let t = &mut state.tracks[tr];
                match ki {
                    0 => t.flt_a = clampf(t.flt_a + df, 0.0, 1.0),
                    1 => t.flt_d = clampf(t.flt_d + df, 0.0, 1.0),
                    2 => t.flt_depth = clampf(t.flt_depth + df, -1.0, 1.0),
                    _ => t.filter_type = ((t.filter_type as i32 + d).rem_euclid(4)) as u8,
                }
                (t.flt_a, t.flt_d, t.flt_depth, t.filter_type)
            };
            state.track_dirty[tr] = true;
            match ki {
                0 => hud_pct(state, "FLT ATK", fa, 0.1, now_ms),
                1 => hud_pct(state, "FLT DEC", fd, 0.3, now_ms),
                2 => hud_pct(state, "FLT DEP", (fdep + 1.0) * 0.5, 0.5, now_ms),
                _ => state.set_hud(
                    "FLTR TYP",
                    FLT_NAMES[ftyp as usize],
                    (ftyp as f32) / 3.0,
                    0.0,
                    now_ms,
                ),
            }
        }
        Screen::Lfo => {
            let (lr, ld, ls, lt) = {
                let t = &mut state.tracks[tr];
                match ki {
                    0 => t.lfo_rate = clampf(t.lfo_rate + df, 0.0, 1.0),
                    1 => t.lfo_depth = clampf(t.lfo_depth + df, 0.0, 1.0),
                    2 => t.lfo_shape = ((t.lfo_shape as i32 + d).rem_euclid(5)) as u8,
                    _ => t.lfo_target = ((t.lfo_target as i32 + d).rem_euclid(6)) as u8,
                }
                (t.lfo_rate, t.lfo_depth, t.lfo_shape, t.lfo_target)
            };
            state.track_dirty[tr] = true;
            match ki {
                0 => hud_pct(state, "LFO RATE", lr, 0.35, now_ms),
                1 => hud_pct(state, "LFO DPTH", ld, 0.0, now_ms),
                2 => state.set_hud(
                    "LFO WAVE",
                    LFO_NAMES[ls as usize],
                    (ls as f32) / 4.0,
                    0.0,
                    now_ms,
                ),
                _ => state.set_hud(
                    "LFO TGT",
                    MOD_NAMES[lt as usize],
                    (lt as f32) / 5.0,
                    0.0,
                    now_ms,
                ),
            }
        }
        Screen::MacroXy => {
            let (mx, my, mxt, myt) = {
                let t = &mut state.tracks[tr];
                match ki {
                    0 => t.macro_x = clampf(t.macro_x + df, 0.0, 1.0),
                    1 => t.macro_y = clampf(t.macro_y + df, 0.0, 1.0),
                    2 => t.macro_x_tgt = ((t.macro_x_tgt as i32 + d).rem_euclid(6)) as u8,
                    _ => t.macro_y_tgt = ((t.macro_y_tgt as i32 + d).rem_euclid(6)) as u8,
                }
                (t.macro_x, t.macro_y, t.macro_x_tgt, t.macro_y_tgt)
            };
            state.track_dirty[tr] = true;
            match ki {
                0 => hud_pct(state, "MACRO X", mx, 0.5, now_ms),
                1 => hud_pct(state, "MACRO Y", my, 0.5, now_ms),
                2 => state.set_hud(
                    "X TARGET",
                    MOD_NAMES[mxt as usize],
                    (mxt as f32) / 5.0,
                    0.0,
                    now_ms,
                ),
                _ => state.set_hud(
                    "Y TARGET",
                    MOD_NAMES[myt as usize],
                    (myt as f32) / 5.0,
                    0.5,
                    now_ms,
                ),
            }
        }
        Screen::Arp => match ki {
            0 => {
                state.arp.mode = ((state.arp.mode as i32 + d).rem_euclid(5)) as u8;
                state.set_hud(
                    "ARP MODE",
                    ARP_NAMES[state.arp.mode as usize],
                    (state.arp.mode as f32) / 4.0,
                    0.0,
                    now_ms,
                );
            }
            1 => {
                state.arp.rate = ((state.arp.rate as i32 + d).rem_euclid(4)) as u8;
                const RN: [&str; 4] = ["1/4", "1/8", "1/16", "1/32"];
                state.set_hud(
                    "ARP RATE",
                    RN[state.arp.rate as usize],
                    (state.arp.rate as f32) / 3.0,
                    0.66,
                    now_ms,
                );
            }
            2 => {
                state.arp.octaves = (state.arp.octaves as i32 + d).clamp(1, 4) as u8;
                hud_u32(
                    state,
                    "ARP OCT",
                    state.arp.octaves as u32,
                    (state.arp.octaves as f32 - 1.0) / 3.0,
                    now_ms,
                );
            }
            _ => {
                state.arp.gate = (state.arp.gate as i32 + d * 5).clamp(10, 100) as u8;
                hud_u32(
                    state,
                    "ARP GATE",
                    state.arp.gate as u32,
                    (state.arp.gate as f32) / 100.0,
                    now_ms,
                );
            }
        },
        Screen::Song => match ki {
            0 => {
                if d != 0 {
                    state.song_mode = d > 0;
                    state.set_hud(
                        "SONG MODE",
                        if state.song_mode { "ON" } else { "OFF" },
                        if state.song_mode { 1.0 } else { 0.0 },
                        0.0,
                        now_ms,
                    );
                }
            }
            1 => {
                state.song_len = (state.song_len as i32 + d).clamp(1, SONG_MAX as i32) as u8;
                hud_u32(
                    state,
                    "SONG LEN",
                    state.song_len as u32,
                    (state.song_len as f32) / (SONG_MAX as f32),
                    now_ms,
                );
            }
            2 => {
                let p = state.song_pos as usize;
                state.song_chain[p] =
                    ((state.song_chain[p] as i32 + d).rem_euclid(NPATTERNS as i32)) as u8;
                let s = state.song_chain[p] as usize;
                state.set_hud("SLOT SCN", SCENE_NAMES[s], (s as f32) / 3.0, 0.33, now_ms);
            }
            _ => {
                state.bpm = (state.bpm as i32 + d).clamp(40, 240) as u16;
                hud_u32(
                    state,
                    "BPM",
                    state.bpm as u32,
                    ((state.bpm - 40) as f32) / 200.0,
                    now_ms,
                );
            }
        },
        Screen::FxSends | Screen::Perform => {
            if state.fx_page == 0 || state.screen == Screen::Perform {
                match ki {
                    0 => {
                        state.fx.rev_mix = (state.fx.rev_mix as i32 + d * 3).clamp(0, 100) as u8;
                        hud_u32(
                            state,
                            "REV MIX",
                            state.fx.rev_mix as u32,
                            (state.fx.rev_mix as f32) * 0.01,
                            now_ms,
                        );
                    }
                    1 => {
                        state.fx.dly_mix = (state.fx.dly_mix as i32 + d * 3).clamp(0, 100) as u8;
                        hud_u32(
                            state,
                            "DLY MIX",
                            state.fx.dly_mix as u32,
                            (state.fx.dly_mix as f32) * 0.01,
                            now_ms,
                        );
                    }
                    2 => {
                        state.fx.dly_time = ((state.fx.dly_time as i32 + d).rem_euclid(4)) as u8;
                        state.set_hud(
                            "DLY TIME",
                            DLY_TIME_NAMES[state.fx.dly_time as usize],
                            (state.fx.dly_time as f32) / 3.0,
                            0.66,
                            now_ms,
                        );
                    }
                    _ => {
                        state.fx.cho_mix = (state.fx.cho_mix as i32 + d * 3).clamp(0, 100) as u8;
                        hud_u32(
                            state,
                            "CHORUS",
                            state.fx.cho_mix as u32,
                            (state.fx.cho_mix as f32) * 0.01,
                            now_ms,
                        );
                    }
                }
            } else {
                match ki {
                    0 => {
                        state.fx.rev_decay =
                            (state.fx.rev_decay as i32 + d * 3).clamp(5, 100) as u8;
                        hud_u32(
                            state,
                            "REV DEC",
                            state.fx.rev_decay as u32,
                            (state.fx.rev_decay as f32) * 0.01,
                            now_ms,
                        );
                    }
                    1 => {
                        state.fx.rev_damp = (state.fx.rev_damp as i32 + d * 3).clamp(5, 100) as u8;
                        hud_u32(
                            state,
                            "REV DMP",
                            state.fx.rev_damp as u32,
                            (state.fx.rev_damp as f32) * 0.01,
                            now_ms,
                        );
                    }
                    2 => {
                        state.fx.dly_fb = (state.fx.dly_fb as i32 + d * 3).clamp(0, 88) as u8;
                        hud_u32(
                            state,
                            "DLY FB",
                            state.fx.dly_fb as u32,
                            (state.fx.dly_fb as f32) / 88.0,
                            now_ms,
                        );
                    }
                    _ => {
                        state.master.lpf_hz = if d > 0 {
                            (state.master.lpf_hz * 1.18).min(20_000.0)
                        } else {
                            (state.master.lpf_hz * 0.84).max(240.0)
                        };
                        hud_u32(
                            state,
                            "MSTR LPF",
                            state.master.lpf_hz as u32,
                            state.master.lpf_hz / 20_000.0,
                            now_ms,
                        );
                    }
                }
            }
        }
        Screen::Master => {
            let mut s = SmallStr::<16>::empty();
            if state.master_page == 0 {
                match ki {
                    0 => {
                        state.master.eq_low_db =
                            (state.master.eq_low_db + (d as f32) * 0.5).clamp(-12.0, 12.0);
                        fmt_signed_db(state.master.eq_low_db, &mut s);
                        state.set_hud(
                            "EQ 90Hz",
                            s.as_str(),
                            (state.master.eq_low_db + 12.0) / 24.0,
                            0.5,
                            now_ms,
                        );
                    }
                    1 => {
                        state.master.eq_lm_db =
                            (state.master.eq_lm_db + (d as f32) * 0.5).clamp(-12.0, 12.0);
                        fmt_signed_db(state.master.eq_lm_db, &mut s);
                        state.set_hud(
                            "EQ 340Hz",
                            s.as_str(),
                            (state.master.eq_lm_db + 12.0) / 24.0,
                            0.5,
                            now_ms,
                        );
                    }
                    2 => {
                        state.master.eq_hm_db =
                            (state.master.eq_hm_db + (d as f32) * 0.5).clamp(-12.0, 12.0);
                        fmt_signed_db(state.master.eq_hm_db, &mut s);
                        state.set_hud(
                            "EQ 2.9k",
                            s.as_str(),
                            (state.master.eq_hm_db + 12.0) / 24.0,
                            0.5,
                            now_ms,
                        );
                    }
                    _ => {
                        state.master.tape_sat = clampf(state.master.tape_sat + df, 0.0, 1.0);
                        hud_pct(state, "TAPE SAT", state.master.tape_sat, 0.10, now_ms);
                    }
                }
            } else {
                match ki {
                    0 => {
                        state.master.eq_air_db =
                            (state.master.eq_air_db + (d as f32) * 0.5).clamp(-12.0, 12.0);
                        fmt_signed_db(state.master.eq_air_db, &mut s);
                        state.set_hud(
                            "AIR 8.2k",
                            s.as_str(),
                            (state.master.eq_air_db + 12.0) / 24.0,
                            0.5,
                            now_ms,
                        );
                    }
                    1 => {
                        state.master.lpf_hz = if d > 0 {
                            (state.master.lpf_hz * 1.18).min(20_000.0)
                        } else {
                            (state.master.lpf_hz * 0.84).max(240.0)
                        };
                        hud_u32(
                            state,
                            "MSTR LPF",
                            state.master.lpf_hz as u32,
                            state.master.lpf_hz / 20_000.0,
                            now_ms,
                        );
                    }
                    2 => {
                        state.master.lim_ceil_db =
                            (state.master.lim_ceil_db + (d as f32) * 0.3).clamp(-9.0, -0.3);
                        fmt_signed_db(state.master.lim_ceil_db, &mut s);
                        state.set_hud(
                            "LIM CEIL",
                            s.as_str(),
                            (state.master.lim_ceil_db + 9.0) / 8.7,
                            0.86,
                            now_ms,
                        );
                    }
                    _ => {
                        state.master.makeup_db =
                            (state.master.makeup_db + (d as f32) * 0.3).clamp(0.0, 9.0);
                        fmt_signed_db(state.master.makeup_db, &mut s);
                        state.set_hud(
                            "MAKEUP",
                            s.as_str(),
                            state.master.makeup_db / 9.0,
                            0.29,
                            now_ms,
                        );
                    }
                }
            }
        }
        Screen::Euclid => {
            let (steps, pulses) = {
                let t = &mut state.tracks[tr];
                match ki {
                    0 => {
                        t.euclid_steps =
                            (t.euclid_steps as i32 + d).clamp(4, MAX_STEPS as i32) as u8
                    }
                    1 => {
                        t.euclid_pulses =
                            (t.euclid_pulses as i32 + d).clamp(0, t.euclid_steps as i32) as u8
                    }
                    2 => {
                        t.euclid_rot = ((t.euclid_rot as i32 + d)
                            .rem_euclid(t.euclid_steps.max(1) as i32))
                            as u8
                    }
                    _ => t.euclid_vel = (t.euclid_vel as i32 + d * 4).clamp(24, 127) as u8,
                }
                (t.euclid_steps, t.euclid_pulses)
            };
            Sequencer::euclid_generate(state, tr);
            hud_u32(
                state,
                "EUCLID",
                pulses as u32,
                (pulses as f32) / (steps.max(1) as f32),
                now_ms,
            );
        }
        Screen::Scale => match ki {
            0 => {
                state.scale_root = ((state.scale_root as i32 + d).rem_euclid(12)) as u8;
                state.set_hud(
                    "ROOT",
                    NOTE_NAMES[state.scale_root as usize],
                    (state.scale_root as f32) / 11.0,
                    0.0,
                    now_ms,
                );
            }
            1 => {
                state.scale_type = ((state.scale_type as i32 + d).rem_euclid(7)) as u8;
                state.set_hud(
                    "SCALE",
                    SCALE_NAMES[state.scale_type as usize],
                    (state.scale_type as f32) / 6.0,
                    0.16,
                    now_ms,
                );
            }
            2 => {
                state.chord_mode = ((state.chord_mode as i32 + d).rem_euclid(4)) as u8;
                const CN: [&str; 4] = ["OFF", "TRIAD", "7TH", "9TH"];
                state.set_hud(
                    "CHORD",
                    CN[state.chord_mode as usize],
                    (state.chord_mode as f32) / 3.0,
                    0.0,
                    now_ms,
                );
            }
            _ => {
                state.base_vel = (state.base_vel as i32 + d * 4).clamp(16, 127) as u8;
                hud_u32(
                    state,
                    "VEL",
                    state.base_vel as u32,
                    (state.base_vel as f32) / 127.0,
                    now_ms,
                );
            }
        },
        Screen::FxRack => match ki {
            0 => {
                let nc = ((state.tracks[tr].fx_chain as i32 + d).rem_euclid(4)) as u8;
                state.tracks[tr].fx_chain = nc;
                state.set_hud(
                    "FX CHAIN",
                    crate::audio_graph::FACTORY_FX_NAMES[nc as usize],
                    (nc as f32) / 3.0,
                    0.0,
                    now_ms,
                );
            }
            1 => {
                let v = clampf(state.tracks[tr].rev_send + df, 0.0, 1.0);
                state.tracks[tr].rev_send = v;
                hud_pct(state, "REV SEND", v, 0.25, now_ms);
            }
            2 => {
                let v = clampf(state.tracks[tr].dly_send + df, 0.0, 1.0);
                state.tracks[tr].dly_send = v;
                hud_pct(state, "DLY SEND", v, 0.15, now_ms);
            }
            _ => {
                let v = clampf(state.tracks[tr].cutoff + df, 0.05, 1.0);
                state.tracks[tr].cutoff = v;
                state.track_dirty[tr] = true;
                hud_pct(state, "CUTOFF", v, 0.72, now_ms);
            }
        },
        Screen::Mixer => {
            let (vol, pan, rs, ds) = {
                let t = &mut state.tracks[tr];
                match ki {
                    0 => t.vol = clampf(t.vol + df, 0.0, 1.25),
                    1 => t.pan = clampf(t.pan + df, -1.0, 1.0),
                    2 => t.rev_send = clampf(t.rev_send + df, 0.0, 1.0),
                    _ => t.dly_send = clampf(t.dly_send + df, 0.0, 1.0),
                }
                (t.vol, t.pan, t.rev_send, t.dly_send)
            };
            match ki {
                0 => hud_pct(state, "TRK VOL", vol / 1.25, 0.65, now_ms),
                1 => hud_pct(state, "TRK PAN", (pan + 1.0) * 0.5, 0.5, now_ms),
                2 => hud_pct(state, "REV SEND", rs, 0.25, now_ms),
                _ => hud_pct(state, "DLY SEND", ds, 0.15, now_ms),
            }
        }
        Screen::Global => match ki {
            0 => {
                state.bpm = (state.bpm as i32 + d).clamp(40, 240) as u16;
                hud_u32(
                    state,
                    "BPM",
                    state.bpm as u32,
                    ((state.bpm - 40) as f32) / 200.0,
                    now_ms,
                );
            }
            1 => {
                state.swing = (state.swing as i32 + d * 2).clamp(0, 75) as u8;
                hud_u32(
                    state,
                    "SWING %",
                    state.swing as u32,
                    (state.swing as f32) / 75.0,
                    now_ms,
                );
            }
            2 => {
                state.palette = ((state.palette as i32 + d).rem_euclid(3)) as u8;
                state.set_hud(
                    "THEME",
                    PALETTE_NAMES[state.palette as usize],
                    (state.palette as f32) / 2.0,
                    0.0,
                    now_ms,
                );
            }
            _ => {
                state.midi_in_ch = ((state.midi_in_ch as i32 + d).rem_euclid(17)) as u8;
                if state.midi_in_ch == 0 {
                    state.set_hud("MIDI CH", "OMNI", 0.0, 0.0, now_ms);
                } else {
                    hud_u32(
                        state,
                        "MIDI CH",
                        state.midi_in_ch as u32,
                        (state.midi_in_ch as f32) / 16.0,
                        now_ms,
                    );
                }
            }
        },
        Screen::Seq => {
            let (cut, res, slen) = {
                let t = &mut state.tracks[tr];
                match ki {
                    0 => t.cutoff = clampf(t.cutoff + df, 0.0, 1.0),
                    1 => t.res = clampf(t.res + df, 0.0, 1.0),
                    2 => t.step_len = (t.step_len as i32 + d).clamp(4, MAX_STEPS as i32) as u8,
                    _ => {}
                }
                (t.cutoff, t.res, t.step_len)
            };
            state.track_dirty[tr] = true;
            match ki {
                0 => {
                    Sequencer::record_plock(state, tr, PLOCK_CUTOFF, (cut * 255.0) as u8);
                    hud_pct(state, "CUTOFF", cut, 0.72, now_ms);
                }
                1 => hud_pct(state, "RES", res, 0.14, now_ms),
                2 => hud_u32(
                    state,
                    "PAT LEN",
                    slen as u32,
                    (slen as f32) / (MAX_STEPS as f32),
                    now_ms,
                ),
                _ => {
                    state.bpm = (state.bpm as i32 + d).clamp(40, 240) as u16;
                    hud_u32(
                        state,
                        "BPM",
                        state.bpm as u32,
                        ((state.bpm - 40) as f32) / 200.0,
                        now_ms,
                    );
                }
            }
        }
        Screen::Edit if state.edit_sec != EditSection::Global => {
            edit_section_knob(state, tr, ki, d, df, now_ms);
        }
        _ => {
            // Home / Edit / Session / Save / Mutate: KNOB1..4 edit all 8 engine params (Page A/B!)
            let (nm, v, cut) = {
                let p_idx = ((state.tracks[tr].knob_page as usize) * 4 + ki).min(7);
                let t = &mut state.tracks[tr];
                let v = clampf(t.eng_p[p_idx] + df, 0.0, 1.0);
                t.eng_p[p_idx] = v;
                if matches!(t.engine, ENG_FM_SYNTH | ENG_ADDITIVE | ENG_RESONATOR) {
                    if p_idx == 6 {
                        t.cutoff = v;
                    }
                } else {
                    if p_idx == 2 {
                        t.cutoff = v;
                    }
                    if p_idx == 3 {
                        t.res = v;
                    }
                }
                (engine_param_name(t.engine, p_idx), v, t.cutoff)
            };
            state.track_dirty[tr] = true;
            hud_pct(state, nm, v, 0.5, now_ms);
            if state.recording && state.playing {
                Sequencer::record_plock(state, tr, PLOCK_CUTOFF, (cut * 255.0) as u8);
            }
            let _ = seq;
        }
    }
}

/// Apply gentle musical velocity curve so quiet taps feel expressive and hard strikes punch cleanly.
fn shape_velocity(raw: u8) -> u8 {
    let x = clampf((raw as f32) * (1.0 / 127.0), 0.0, 1.0);
    let curved = x * (0.65 + 0.35 * x);
    (curved * 127.0).clamp(18.0, 127.0) as u8
}

/// KNOB1..4 on the `OP1`..`OP4` and `PIT` EDIT sections.
fn edit_section_knob(state: &mut GlobalState, tr: usize, ki: usize, d: i32, df: f32, now_ms: u32) {
    let sec = state.edit_sec;
    if let Some(op) = sec.op_index() {
        if state.tracks[tr].engine != ENG_FM_SYNTH {
            state.set_toast("OPS: FM4 TRACKS", now_ms);
            return;
        }
        let param = OpParam::ALL[ki.min(3)];
        let step = if param == OpParam::Ratio {
            (d as f32) / FM_RATIOS.len() as f32
        } else {
            df
        };
        let v = {
            let slot = state.tracks[tr].fm_op_mut(op, param);
            *slot = clampf(*slot + step, 0.0, 1.0);
            *slot
        };
        state.track_dirty[tr] = true;
        if param == OpParam::Ratio {
            let r = fm_ratio_of(v);
            let mut b = [0u8; 8];
            let n = if r < 1.0 {
                b[..3].copy_from_slice(b"0.5");
                3
            } else if (r - (r as u32) as f32) > 0.1 {
                let n = fmt_u32(r as u32, &mut b);
                b[n..n + 2].copy_from_slice(b".5");
                n + 2
            } else {
                fmt_u32(r as u32, &mut b)
            };
            b[n] = b'x';
            state.set_hud(
                "RATIO",
                core::str::from_utf8(&b[..=n]).unwrap_or("1x"),
                v,
                0.0,
                now_ms,
            );
        } else {
            hud_pct(state, param.label(), v, 0.5, now_ms);
        }
        return;
    }
    if sec == EditSection::Pitch {
        let t = &mut state.tracks[tr];
        match ki {
            0 => t.tune_semi = (i32::from(t.tune_semi) + d).clamp(-24, 24) as i8,
            1 => t.fine_cents = (i32::from(t.fine_cents) + d * 2).clamp(-50, 50) as i8,
            2 => t.glide = clampf(t.glide + df, 0.0, 1.0),
            _ => t.bend_range = (i32::from(t.bend_range) + d).clamp(1, 12) as u8,
        }
        let (tune, fine, glide, bend) = (t.tune_semi, t.fine_cents, t.glide, t.bend_range);
        state.track_dirty[tr] = true;
        match ki {
            0 => hud_signed(
                state,
                "TUNE ST",
                i32::from(tune),
                (f32::from(tune) + 24.0) / 48.0,
                now_ms,
            ),
            1 => hud_signed(
                state,
                "FINE CT",
                i32::from(fine),
                (f32::from(fine) + 50.0) / 100.0,
                now_ms,
            ),
            2 => hud_pct(state, "GLIDE", glide, 0.0, now_ms),
            _ => hud_u32(
                state,
                "BEND ST",
                u32::from(bend),
                f32::from(bend) / 12.0,
                now_ms,
            ),
        }
    }
}

fn hud_signed(state: &mut GlobalState, name: &str, v: i32, norm: f32, now_ms: u32) {
    let mut b = [0u8; 12];
    b[0] = if v < 0 { b'-' } else { b'+' };
    let n = fmt_u32(v.unsigned_abs(), &mut b[1..]) + 1;
    state.set_hud(
        name,
        core::str::from_utf8(&b[..n]).unwrap_or("0"),
        norm,
        0.5,
        now_ms,
    );
}

/// Printed `MONO` / `POLY` keys: switch the current track's voice mode.
fn set_voice_mode(state: &mut GlobalState, mono: bool, now_ms: u32) {
    let tr = state.cur_track as usize;
    if is_drum_engine(state.tracks[tr].engine) {
        state.set_toast("DRUM KITS STAY POLY", now_ms);
        return;
    }
    state.tracks[tr].mono = u8::from(mono);
    state.track_dirty[tr] = true;
    state.set_toast(if mono { "MONO LEGATO" } else { "POLY" }, now_ms);
}

/// Whether black keys act as labeled function keys (not notes) on `screen`.
const fn black_keys_are_functions(screen: Screen) -> bool {
    matches!(
        screen,
        Screen::Edit | Screen::Seq | Screen::Euclid | Screen::Mixer | Screen::Perform
    )
}

/// Handle a black key by its printed legend; returns `true` when consumed.
///
/// - `GLO` held, any screen: `OP1`..`GLO` open that EDIT section, `MONO`/`POLY` set voice mode.
/// - EDIT: `OP1`..`GLO` pick the section (like the stock firmware), `MONO`/`POLY` voice mode.
/// - Seq/Euclid/Mixer/Perform: `MONO`/`POLY` voice mode (keys 1-8 stay track shortcuts).
fn handle_black_legend(state: &mut GlobalState, bi: usize, now_ms: u32) -> bool {
    let functional = state.shift_held || black_keys_are_functions(state.screen);
    if !functional {
        return false;
    }
    match bi {
        BLACK_MONO => set_voice_mode(state, true, now_ms),
        BLACK_POLY => set_voice_mode(state, false, now_ms),
        _ if state.shift_held || state.screen == Screen::Edit => {
            let Some(sec) = EditSection::from_black_key(bi) else {
                return state.screen == Screen::Edit;
            };
            let tr = state.cur_track as usize;
            if !sec.available_for(state.tracks[tr].engine) {
                state.set_toast(
                    if sec.op_index().is_some() {
                        "OPS: FM4 TRACKS"
                    } else {
                        "4-OP ENGINE"
                    },
                    now_ms,
                );
                return true;
            }
            state.screen = Screen::Edit;
            state.edit_sec = sec;
            state.edit_page = state.tracks[tr].knob_page;
            state.set_toast(sec.label(), now_ms);
        }
        _ => return false,
    }
    true
}

/// Handle piano key press (`key_idx: 0..26`, `velocity: 1..127`).
pub fn handle_key_press(
    state: &mut GlobalState,
    seq: &mut Sequencer,
    graph: &mut TonaGraph,
    key_idx: u8,
    velocity: u8,
    now_ms: u32,
) {
    state.held_notes_mask |= 1 << (key_idx.min(26));
    let w = white_index_of_key(key_idx);
    let bk = black_index_of_key(key_idx);
    let vel = shape_velocity(velocity);

    if let Some(bi) = bk {
        let holding_step = state.screen == Screen::Seq && state.held_step_key >= 0;
        if !holding_step && handle_black_legend(state, bi, now_ms) {
            state.black_fn_mask |= 1 << bi;
            return;
        }
        // Track shortcuts / step tools below also consume black keys on function screens.
        if black_keys_are_functions(state.screen) && (bi < NTRACKS || holding_step) {
            state.black_fn_mask |= 1 << bi;
        }
    }

    match state.screen {
        Screen::Seq => {
            if let Some(wi) = w {
                let pat = (state.scene_idx as usize) % NPATTERNS;
                let si = (state.seq_page as usize) * 16 + wi;
                if si < MAX_STEPS {
                    let tr = state.cur_track as usize;
                    let was = state.steps[tr][pat][si].active != 0;
                    state.step_was_active = was;
                    state.step_plock_edited = false;
                    state.held_step_key = wi as i8;
                    if !was {
                        state.steps[tr][pat][si].active = 1;
                        state.steps[tr][pat][si].vel = vel.max(64);
                    }
                    return;
                }
            }
            if let Some(bi) = bk {
                if state.held_step_key >= 0 {
                    // BlackKey 0 = Clear P-locks, BlackKey 1 = Toggle Accent while holding step!
                    let tr = state.cur_track as usize;
                    let pat = (state.scene_idx as usize) % NPATTERNS;
                    let len = (state.tracks[tr].step_len as usize).clamp(1, MAX_STEPS);
                    let si =
                        ((state.seq_page as usize) * 16 + (state.held_step_key as usize)) % len;
                    let accent = {
                        let st = &mut state.steps[tr][pat][si];
                        if bi == 0 {
                            st.plock_mask = 0;
                            None
                        } else if bi == 1 {
                            st.vel = if st.vel >= 118 { 88 } else { 127 };
                            Some(st.vel >= 118)
                        } else {
                            return;
                        }
                    };
                    state.step_plock_edited = true;
                    match accent {
                        None => state.set_toast("P-LOCKS CLEARED", now_ms),
                        Some(true) => state.set_toast("STEP ACCENT ON", now_ms),
                        Some(false) => state.set_toast("STEP NORMAL", now_ms),
                    }
                    return;
                } else if bi < NTRACKS {
                    state.cur_track = bi as u8;
                    state.edit_page = state.tracks[bi].knob_page;
                    state.set_toast(ENGINE_SHORT[state.tracks[bi].engine as usize], now_ms);
                    return;
                }
            }
        }
        Screen::Euclid => {
            if let Some(wi) = w {
                let tr = state.cur_track as usize;
                let pat = (state.scene_idx as usize) % NPATTERNS;
                let si = (state.seq_page as usize) * 16 + wi;
                if si < MAX_STEPS {
                    let st = &mut state.steps[tr][pat][si];
                    st.active ^= 1;
                    if st.active != 0 {
                        st.vel = vel.max(72);
                    }
                    return;
                }
            }
            if let Some(bi) = bk
                && bi < NTRACKS
            {
                state.cur_track = bi as u8;
                state.edit_page = state.tracks[bi].knob_page;
                state.set_toast(ENGINE_SHORT[state.tracks[bi].engine as usize], now_ms);
                return;
            }
        }
        Screen::Perform => {
            if let Some(wi) = w {
                if wi < 12 {
                    state.perf_fx_mask |= 1 << wi;
                    state.set_toast(PFX_NAMES[wi], now_ms);
                } else {
                    let sc = (wi - 12) % NPATTERNS;
                    if state.playing {
                        state.queued_scene = sc as i8;
                    } else {
                        state.scene_idx = sc as u8;
                    }
                    state.set_toast(SCENE_NAMES[sc], now_ms);
                }
                return;
            }
            if let Some(bi) = bk
                && bi < NTRACKS
            {
                // Momentary kill-switch mute while holding black key!
                if state.tracks[bi].mute == 0 {
                    state.perf_mute_saved |= 1 << bi;
                    state.tracks[bi].mute = 1;
                }
                return;
            }
        }
        Screen::FxRack => {
            if let Some(wi) = w
                && wi < 4
            {
                state.tracks[state.cur_track as usize].fx_chain = wi as u8;
                state.set_toast(crate::audio_graph::FACTORY_FX_NAMES[wi], now_ms);
                return;
            }
            // White keys 4..15 fall through to audition the track instrument!
        }
        Screen::Mixer => {
            if let Some(wi) = w {
                if wi < NTRACKS {
                    state.tracks[wi].mute ^= 1;
                    state.set_toast(
                        if state.tracks[wi].mute != 0 {
                            "TRACK MUTED"
                        } else {
                            "TRACK ON"
                        },
                        now_ms,
                    );
                    return;
                }
                let si = wi - NTRACKS;
                if si < NTRACKS {
                    state.tracks[si].solo ^= 1;
                    state.set_toast(
                        if state.tracks[si].solo != 0 {
                            "TRACK SOLO"
                        } else {
                            "SOLO OFF"
                        },
                        now_ms,
                    );
                    return;
                }
            }
            if let Some(bi) = bk
                && bi < NTRACKS
            {
                state.cur_track = bi as u8;
                state.edit_page = state.tracks[bi].knob_page;
                state.set_toast(ENGINE_SHORT[state.tracks[bi].engine as usize], now_ms);
                return;
            }
        }
        Screen::Session => {
            if let Some(wi) = w {
                if wi < NPATTERNS {
                    if state.playing {
                        state.queued_scene = wi as i8;
                    } else {
                        state.scene_idx = wi as u8;
                    }
                    state.set_toast(SCENE_NAMES[wi], now_ms);
                    return;
                }
                if wi < 12 {
                    let tr = wi - 4;
                    state.tracks[tr].mute ^= 1;
                    state.set_toast(
                        if state.tracks[tr].mute != 0 {
                            "TRACK MUTED"
                        } else {
                            "TRACK ON"
                        },
                        now_ms,
                    );
                    return;
                }
                const QUICK_FX: [u32; 4] = [PFX_REP_16, PFX_TAPE_STOP, PFX_HPF_SWEEP, PFX_WASH];
                let fx = QUICK_FX[wi - 12];
                state.perf_fx_mask |= 1 << fx;
                state.set_toast(PFX_NAMES[fx as usize], now_ms);
                return;
            }
        }
        Screen::Song => {
            if let Some(wi) = w {
                if wi < 8 {
                    state.song_pos = wi as u8;
                    return;
                }
                if wi < 12 {
                    let p = state.song_pos as usize;
                    state.song_chain[p] = (wi - 8) as u8;
                    state.set_toast(SCENE_NAMES[wi - 8], now_ms);
                    return;
                }
                if wi == 15 {
                    state.song_mode = !state.song_mode;
                    state.set_toast(
                        if state.song_mode {
                            "SONG MODE ON"
                        } else {
                            "SONG MODE OFF"
                        },
                        now_ms,
                    );
                    return;
                }
            }
        }
        Screen::Mutate => {
            if let Some(wi) = w
                && wi < 7
            {
                state.mutate_sel = wi as u8;
                let tr = state.cur_track as usize;
                seq.mutate(state, tr, wi);
                state.set_toast(MUTATE_NAMES[wi], now_ms);
                return;
            }
        }
        Screen::Save => {
            if let Some(wi) = w {
                match wi {
                    0 => {
                        state.save_req = Some(0);
                        state.set_toast("SAVE SLOT 1", now_ms);
                    }
                    1 => {
                        state.save_req = Some(1);
                        state.set_toast("SAVE SLOT 2", now_ms);
                    }
                    2 => {
                        state.load_req = Some(0);
                        state.set_toast("LOAD SLOT 1", now_ms);
                    }
                    3 => {
                        state.load_req = Some(1);
                        state.set_toast("LOAD SLOT 2", now_ms);
                    }
                    4 => {
                        state.reset_req = true;
                        state.set_toast("MONKEY BUSINESS!", now_ms);
                    }
                    _ => {}
                }
                return;
            }
        }
        _ => {}
    }

    // Play current track instrument (ergonomic 8-pad drums on W0..7 + W8..15 accented, diatonic chords, velocity!)
    let tr = state.cur_track as usize;
    let is_drum = matches!(state.tracks[tr].engine, ENG_SAMPLER | ENG_DRUM_MACHINE);
    let (note, pad, play_vel) = if is_drum {
        if let Some(wi) = w {
            let p_idx = (wi % 8) as u8;
            let accented = wi >= 8;
            let pv = if accented { vel.max(116) } else { vel };
            (crate::audio_graph::drum_note_for_pad(p_idx), p_idx + 1, pv)
        } else {
            let p_idx = key_idx % 8;
            (crate::audio_graph::drum_note_for_pad(p_idx), p_idx + 1, vel)
        }
    } else {
        let base = state.octave * 12 + 29 + key_idx; // F3..G5 at oct=2
        (
            scale_quantize(state.scale_root, state.scale_type, base.clamp(24, 108)),
            0,
            vel,
        )
    };

    if state.arp.on && !is_drum {
        seq.arp_note_on(note);
    } else {
        graph.note_on(&mut state.tracks, tr, note, play_vel, pad);
        if state.chord_mode > 0 && !is_drum {
            let third = scale_degree_offset(state.scale_root, state.scale_type, note, 2);
            let fifth = scale_degree_offset(state.scale_root, state.scale_type, note, 4);
            graph.note_on(&mut state.tracks, tr, third, play_vel, 0);
            graph.note_on(&mut state.tracks, tr, fifth, play_vel, 0);
            if state.chord_mode >= 2 {
                let sev = scale_degree_offset(state.scale_root, state.scale_type, note, 6);
                graph.note_on(&mut state.tracks, tr, sev, play_vel, 0);
            }
            if state.chord_mode >= 3 {
                let ninth = scale_degree_offset(state.scale_root, state.scale_type, note, 8);
                graph.note_on(&mut state.tracks, tr, ninth, play_vel, 0);
            }
        }
    }
    seq.record_hit_pad(state, tr, note, play_vel, pad);
}

pub fn handle_key_release(
    state: &mut GlobalState,
    seq: &mut Sequencer,
    graph: &mut TonaGraph,
    key_idx: u8,
) {
    state.held_notes_mask &= !(1 << (key_idx.min(26)));
    let w = white_index_of_key(key_idx);
    let bk = black_index_of_key(key_idx);

    if let Some(wi) = w {
        if state.screen == Screen::Seq {
            if state.held_step_key == wi as i8 {
                // Non-destructive hold: only turn off an existing step if no P-lock/note/gate was edited!
                if state.step_was_active && !state.step_plock_edited {
                    let tr = state.cur_track as usize;
                    let pat = (state.scene_idx as usize) % NPATTERNS;
                    let si = (state.seq_page as usize) * 16 + wi;
                    if si < MAX_STEPS {
                        state.steps[tr][pat][si].active = 0;
                    }
                }
                state.held_step_key = -1;
                state.step_was_active = false;
                state.step_plock_edited = false;
            }
            return;
        }
        if state.screen == Screen::Perform {
            if wi < 12 {
                state.perf_fx_mask &= !(1 << wi);
            }
            return;
        }
        if state.screen == Screen::Session {
            if wi >= 12 {
                const QUICK_FX: [u32; 4] = [PFX_REP_16, PFX_TAPE_STOP, PFX_HPF_SWEEP, PFX_WASH];
                state.perf_fx_mask &= !(1 << QUICK_FX[wi - 12]);
            }
            return;
        }
        if matches!(
            state.screen,
            Screen::Euclid | Screen::Mixer | Screen::Song | Screen::Save
        ) || (state.screen == Screen::FxRack && wi < 4)
            || (state.screen == Screen::Mutate && wi < 7)
        {
            return;
        }
    }
    if let Some(bi) = bk {
        if bi < NTRACKS && (state.perf_mute_saved & (1 << bi)) != 0 {
            state.perf_mute_saved &= !(1 << bi);
            state.tracks[bi].mute = 0;
        }
        if (state.black_fn_mask & (1 << bi)) != 0 {
            state.black_fn_mask &= !(1 << bi);
            return;
        }
    }

    let tr = state.cur_track as usize;
    let is_drum = matches!(state.tracks[tr].engine, ENG_SAMPLER | ENG_DRUM_MACHINE);
    let base = state.octave * 12 + 29 + key_idx;
    let note = scale_quantize(state.scale_root, state.scale_type, base.clamp(24, 108));
    if state.arp.on && !is_drum {
        seq.arp_note_off(note);
    } else if !is_drum {
        let eng = state.tracks[tr].engine;
        graph.note_off(tr, eng, note);
        if state.chord_mode > 0 {
            graph.note_off(
                tr,
                eng,
                scale_degree_offset(state.scale_root, state.scale_type, note, 2),
            );
            graph.note_off(
                tr,
                eng,
                scale_degree_offset(state.scale_root, state.scale_type, note, 4),
            );
            if state.chord_mode >= 2 {
                graph.note_off(
                    tr,
                    eng,
                    scale_degree_offset(state.scale_root, state.scale_type, note, 6),
                );
            }
            if state.chord_mode >= 3 {
                graph.note_off(
                    tr,
                    eng,
                    scale_degree_offset(state.scale_root, state.scale_type, note, 8),
                );
            }
        }
    }
}

/// Apply live FM-1 polyphonic key pressure (`PianoTouch`) to active voices across all tracks!
pub fn handle_key_pressure(
    state: &mut GlobalState,
    graph: &mut TonaGraph,
    key_idx: u8,
    pressure: u8,
) {
    let tr = state.cur_track as usize;
    state.tracks[tr].aftertouch = pressure;
    state.track_dirty[tr] = true;
    let base = state.octave * 12 + 29 + key_idx;
    let note = scale_quantize(state.scale_root, state.scale_type, base.clamp(24, 108));
    graph.set_pressure(&mut state.tracks, tr, note, pressure);
}

/// Compute 4-phase PWM illuminated LED states for all 14 buttons + 27 piano keys + bi-color PLAY LED.
pub fn compute_led_frame(state: &GlobalState, now_ms: u32) -> LedFrame {
    let mut f = LedFrame::default();
    let slow_on = ((now_ms >> 8) & 1) == 0; // ~2 Hz pulse
    let fast_on = ((now_ms >> 6) & 1) == 0; // ~8 Hz flash

    // 1. Shift Held illuminates all valid Shift-combo buttons so combos are instantly discoverable!
    if state.shift_held {
        f.btn_bright |= 1 << (Btn::Glo as u16);
        f.btn_dim |= (1 << (Btn::Play as u16))
            | (1 << (Btn::Rec as u16))
            | (1 << (Btn::Home as u16))
            | (1 << (Btn::Seq as u16))
            | (1 << (Btn::Env as u16))
            | (1 << (Btn::Lfo as u16))
            | (1 << (Btn::Sel as u16))
            | (1 << (Btn::Arp as u16))
            | (1 << (Btn::Fx as u16))
            | (1 << (Btn::Edit as u16))
            | (1 << (Btn::Save as u16));
    } else {
        // Active screen button
        let active_btn = match state.screen {
            Screen::Home | Screen::Session | Screen::Song => Btn::Home,
            Screen::Seq | Screen::Euclid => Btn::Seq,
            Screen::Env | Screen::FltEnv => Btn::Env,
            Screen::Lfo | Screen::MacroXy | Screen::Arp => Btn::Lfo,
            Screen::FxSends | Screen::Perform | Screen::Master => Btn::Fx,
            Screen::Scale | Screen::Mixer | Screen::FxRack => Btn::Sel,
            Screen::Edit | Screen::Mutate => Btn::Edit,
            Screen::Global => Btn::Glo,
            Screen::Save => Btn::Save,
        };
        f.btn_bright |= 1 << (active_btn as u16);

        // REC: slow pulse when armed, solid bright when actively recording during play
        if state.recording {
            if state.playing || slow_on {
                f.btn_bright |= 1 << (Btn::Rec as u16);
            } else {
                f.btn_dim |= 1 << (Btn::Rec as u16);
            }
        }
        // ARP: solid bright when active, pulse when fill active
        if state.arp.on {
            if state.last_arp_note > 0 || fast_on {
                f.btn_bright |= 1 << (Btn::Arp as u16);
            } else {
                f.btn_dim |= 1 << (Btn::Arp as u16);
            }
        } else if state.fill_active && fast_on {
            f.btn_bright |= 1 << (Btn::Arp as u16);
        }
        // EDIT: blink on Page B, dim reminder when Page B selected on Home/FxSends/Master
        let on_pg_b = match state.screen {
            Screen::Edit | Screen::Home => state.tracks[state.cur_track as usize].knob_page != 0,
            Screen::FxSends => state.fx_page != 0,
            Screen::Master => state.master_page != 0,
            _ => false,
        };
        if on_pg_b {
            if state.screen == Screen::Edit && !slow_on {
                f.btn_bright &= !(1 << (Btn::Edit as u16));
                f.btn_dim |= 1 << (Btn::Edit as u16);
            } else {
                f.btn_dim |= 1 << (Btn::Edit as u16);
            }
        }
        // FX: fast flash when punch-in FX held or CPU auto-bypass engaged
        if state.perf_fx_mask != 0 || (state.fx_auto_bypassed && fast_on) {
            f.btn_bright |= 1 << (Btn::Fx as u16);
        }
        // Stage lock warning on SAVE
        if state.stage_lock {
            if slow_on {
                f.btn_bright |= 1 << (Btn::Save as u16);
            } else {
                f.btn_dim |= 1 << (Btn::Save as u16);
            }
        }
        // OCT- / OCT+ indicate octave offset, Seq bar page, or Song bounds
        match state.screen {
            Screen::Seq => {
                if state.seq_page > 0 {
                    f.btn_bright |= 1 << (Btn::OctDown as u16);
                }
                if state.seq_page + 1 < (MAX_STEPS / 16) as u8 {
                    f.btn_bright |= 1 << (Btn::OctUp as u16);
                }
            }
            Screen::Song => {
                if state.song_pos > 0 {
                    f.btn_dim |= 1 << (Btn::OctDown as u16);
                }
                if state.song_pos + 1 < state.song_len {
                    f.btn_dim |= 1 << (Btn::OctUp as u16);
                }
            }
            _ => {
                if state.octave < 2 {
                    f.btn_bright |= 1 << (Btn::OctDown as u16);
                } else if state.octave > 0 {
                    f.btn_dim |= 1 << (Btn::OctDown as u16);
                }
                if state.octave > 2 {
                    f.btn_bright |= 1 << (Btn::OctUp as u16);
                } else if state.octave < 4 {
                    f.btn_dim |= 1 << (Btn::OctUp as u16);
                }
            }
        }
    }

    // 2. 27-Key PWM Choreography mirroring the active screen
    match state.screen {
        Screen::Seq | Screen::Euclid => {
            let pat = (state.scene_idx as usize) % NPATTERNS;
            let tr = state.cur_track as usize;
            let base = (state.seq_page as usize) * 16;
            let len = (state.tracks[tr].step_len as usize).clamp(1, MAX_STEPS);
            let ph = (state.cur_step as usize) % len;
            for wi in 0..16 {
                let si = base + wi;
                if si >= MAX_STEPS {
                    continue;
                }
                let st = state.steps[tr][pat][si];
                let kbit = 1u32 << key_of_white(wi);
                if (state.playing && ph == si) || state.held_step_key == wi as i8 {
                    f.key_bright |= kbit;
                } else if st.active != 0 {
                    if st.plock_mask != 0 && fast_on {
                        f.key_bright |= kbit;
                    } else {
                        f.key_dim |= kbit;
                    }
                }
            }
            // Black keys 0..7 highlight active track
            f.key_bright |= 1u32 << key_of_black(tr);
        }
        Screen::Mixer => {
            for (wi, t) in state.tracks.iter().enumerate() {
                let mbit = 1u32 << key_of_white(wi);
                let sbit = 1u32 << key_of_white(8 + wi);
                if t.mute == 0 {
                    if t.level > 0.14 {
                        f.key_bright |= mbit;
                    } else {
                        f.key_dim |= mbit;
                    }
                }
                if t.solo != 0 {
                    f.key_bright |= sbit;
                }
            }
            f.key_bright |= 1u32 << key_of_black(state.cur_track as usize);
        }
        Screen::Session => {
            for sc in 0..NPATTERNS {
                let bit = 1u32 << key_of_white(sc);
                if state.scene_idx as usize == sc || (state.queued_scene == sc as i8 && fast_on) {
                    f.key_bright |= bit;
                } else {
                    f.key_dim |= bit;
                }
            }
            for (i, t) in state.tracks.iter().enumerate() {
                if t.mute == 0 {
                    f.key_dim |= 1u32 << key_of_white(4 + i);
                }
            }
            const QUICK_FX: [u32; 4] = [PFX_REP_16, PFX_TAPE_STOP, PFX_HPF_SWEEP, PFX_WASH];
            for (qi, &fx) in QUICK_FX.iter().enumerate() {
                let bit = 1u32 << key_of_white(12 + qi);
                if (state.perf_fx_mask & (1 << fx)) != 0 {
                    f.key_bright |= bit;
                } else {
                    f.key_dim |= bit;
                }
            }
        }
        Screen::Song => {
            if (state.song_pos as usize) < 8 {
                f.key_bright |= 1u32 << key_of_white(state.song_pos as usize);
            }
            let cur_sc = state.song_chain[(state.song_pos as usize).min(SONG_MAX - 1)] as usize;
            f.key_dim |= 1u32 << key_of_white(8 + (cur_sc % 4));
            if state.song_mode {
                f.key_bright |= 1u32 << key_of_white(15);
            }
        }
        Screen::Perform => {
            for wi in 0..12 {
                let bit = 1u32 << key_of_white(wi);
                if (state.perf_fx_mask & (1 << wi)) != 0 {
                    f.key_bright |= bit;
                } else {
                    f.key_dim |= bit;
                }
            }
            f.key_bright |= 1u32 << key_of_white(12 + (state.scene_idx as usize));
            for bi in 0..NTRACKS {
                if (state.perf_mute_saved & (1 << bi)) != 0 {
                    f.key_bright |= 1u32 << key_of_black(bi);
                }
            }
        }
        Screen::FxRack => {
            let cur = state.tracks[state.cur_track as usize].fx_chain as usize;
            f.key_bright |= 1u32 << key_of_white(cur.min(3));
            f.key_dim |= state.seq_lit_mask;
            f.key_bright |= state.held_notes_mask;
        }
        Screen::Mutate => {
            f.key_bright |= 1u32 << key_of_white((state.mutate_sel as usize).min(6));
        }
        Screen::Edit => {
            // Stock-firmware style: selectable OP/PIT/GLO keys blink, the active section is solid.
            let engine = state.tracks[state.cur_track as usize].engine;
            for bi in 0..=EditSection::Global.black_key() {
                let Some(sec) = EditSection::from_black_key(bi) else {
                    continue;
                };
                let bit = 1u32 << key_of_black(bi);
                if sec == state.edit_sec {
                    f.key_bright |= bit;
                } else if sec.available_for(engine) && slow_on {
                    f.key_dim |= bit;
                }
            }
            f.key_bright |= state.held_notes_mask;
        }
        Screen::Save => {
            f.key_bright |= 1u32 << key_of_white((state.save_slot as usize).min(1));
            f.key_dim |=
                (1u32 << key_of_white(2)) | (1u32 << key_of_white(3)) | (1u32 << key_of_white(4));
        }
        Screen::Scale => {
            for ki in 0..27u8 {
                let note = state.octave * 12 + 29 + ki;
                if (note % 12) == (state.scale_root % 12) {
                    f.key_bright |= 1u32 << ki;
                } else if scale_contains(state.scale_root, state.scale_type, note) {
                    f.key_dim |= 1u32 << ki;
                }
            }
            f.key_bright |= state.held_notes_mask;
        }
        _ => {
            // Play screens: root notes dim, drum pads dim, live sequencer + held notes bright!
            let tr = state.cur_track as usize;
            if matches!(state.tracks[tr].engine, ENG_SAMPLER | ENG_DRUM_MACHINE) {
                for wi in 0..8 {
                    f.key_dim |= 1u32 << key_of_white(wi);
                }
            } else {
                for ki in 0..27u8 {
                    let note = state.octave * 12 + 29 + ki;
                    if (note % 12) == (state.scale_root % 12) {
                        f.key_dim |= 1u32 << ki;
                    }
                }
            }
            f.key_bright |= state.held_notes_mask | state.seq_lit_mask;
        }
    }

    // MONO / POLY keys show the current track's voice mode wherever they are function keys.
    if black_keys_are_functions(state.screen) {
        let t = &state.tracks[state.cur_track as usize];
        if !is_drum_engine(t.engine) {
            let bi = if t.mono != 0 { BLACK_MONO } else { BLACK_POLY };
            let bit = 1u32 << key_of_black(bi);
            if state.screen == Screen::Edit {
                f.key_bright |= bit;
            } else {
                f.key_dim |= bit;
            }
        }
    }

    // 3. Bi-color PLAY/STOP LED choreography
    f.play_mode = if !state.playing {
        LedFrame::PLAY_RED
    } else if (state.fill_active && fast_on)
        || (state.cur_step.is_multiple_of(16) && state.beat_led)
        || (state.clip_guard && fast_on)
    {
        LedFrame::PLAY_BOTH // Fill, bar downbeat flash, or limiter guard shimmer
    } else {
        LedFrame::PLAY_GREEN
    };

    f
}

/// Legacy single-mask wrapper for host tests and simple callers.
/// Returns `(buttons_mask_14, keys_mask_27, play_green)`.
pub fn compute_led_masks(state: &GlobalState) -> (u16, u32, bool) {
    let f = compute_led_frame(state, 0);
    let mut b = f.btn_bright | f.btn_dim;
    if !state.playing {
        b |= 1 << (Btn::Play as u16);
    }
    let play_green = matches!(f.play_mode, LedFrame::PLAY_GREEN | LedFrame::PLAY_BOTH);
    (b, f.key_bright | f.key_dim, play_green)
}
