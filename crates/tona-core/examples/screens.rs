//! Render every screen at the panel's native 240×240 into `target/screens/*.ppm`.
//!
//! `cargo run -p tona-core --release --example screens`
//! Used to check legibility at real size (1.54", ~0.16 mm per pixel) before flashing.

use tona_core::gfx::PALETTES;
use tona_core::types::*;
use tona_core::{TonaSystem, ui};

fn dump(sys: &TonaSystem, name: &str) {
    let pal = &PALETTES[(sys.state.palette as usize) % PALETTES.len()];
    let mut out = format!("P6\n{SCREEN_W} {SCREEN_H}\n255\n").into_bytes();
    for y in 0..SCREEN_H {
        for x in 0..SCREEN_W {
            let b = sys.gfx.fb[y * (SCREEN_W / 2) + x / 2];
            let idx = if x & 1 == 0 { b & 0x0F } else { b >> 4 };
            let c = pal[idx as usize];
            let r = ((c >> 11) & 0x1F) as u8;
            let g = ((c >> 5) & 0x3F) as u8;
            let bl = (c & 0x1F) as u8;
            out.extend_from_slice(&[
                (r << 3) | (r >> 2),
                (g << 2) | (g >> 4),
                (bl << 3) | (bl >> 2),
            ]);
        }
    }
    std::fs::create_dir_all("target/screens").expect("mkdir");
    std::fs::write(format!("target/screens/{name}.ppm"), out).expect("write");
}

fn main() {
    let mut sys = TonaSystem::new_boxed();
    let mut block = [[0i32; 2]; 64];
    let mut now = 1_000;
    sys.on_button(Btn::Play, true, now);
    sys.on_button(Btn::Play, false, now);
    for _ in 0..400 {
        sys.render_block_q23(&mut block);
    }
    sys.update_spectrum();
    now += 5_000;
    // Hold a chord so the arp/keys views have content.
    for k in [0usize, 4, 7] {
        sys.on_key_press(ui::key_of_white(k), 100, now);
    }

    let shots: &[(Screen, &str)] = &[
        (Screen::Home, "home"),
        (Screen::Seq, "seq"),
        (Screen::Euclid, "euclid"),
        (Screen::Env, "env"),
        (Screen::FltEnv, "fltenv"),
        (Screen::Lfo, "lfo"),
        (Screen::MacroXy, "macro"),
        (Screen::Arp, "arp"),
        (Screen::FxSends, "fx"),
        (Screen::Perform, "perform"),
        (Screen::Master, "master"),
        (Screen::Scale, "scale"),
        (Screen::Mixer, "mixer"),
        (Screen::Session, "session"),
        (Screen::Song, "song"),
        (Screen::FxRack, "fxrack"),
        (Screen::Global, "global"),
        (Screen::Save, "save"),
        (Screen::Mutate, "mutate"),
    ];
    for &(scr, name) in shots {
        sys.state.screen = scr;
        sys.state.toast_until_ms = 0;
        sys.state.hud_until_ms = 0;
        sys.draw_frame(now);
        dump(&sys, name);
    }

    // EDIT pages on an FM track, selected via the printed black keys.
    sys.state.cur_track = 4;
    sys.state.tracks[4] = TrackParams::new(ENG_FM_SYNTH);
    sys.state.screen = Screen::Edit;
    for (bk, name) in [(7usize, "edit_glo"), (1, "edit_op2"), (6, "edit_pit")] {
        sys.on_key_press(ui::key_of_black(bk), 100, now);
        sys.on_key_release(ui::key_of_black(bk));
        sys.state.toast_until_ms = 0;
        sys.draw_frame(now);
        dump(&sys, name);
    }
    sys.on_encoder(Enc::Knob1, 3, now);
    sys.draw_frame(now + 10);
    dump(&sys, "hud");
    sys.state.hud_until_ms = 0;
    sys.on_button(Btn::Glo, true, now);
    sys.draw_frame(now + 20);
    dump(&sys, "shift");
}
