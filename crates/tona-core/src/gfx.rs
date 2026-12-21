//! Fast 240×240 8-bit indexed Tona OLED renderer with per-row dirty hashing.
//! Converts ONLY changed 8-row strips into big-endian RGB565 bytes for `fm1`'s ST7789 DMA.

#![forbid(unsafe_code)]

use crate::math::MathTables;
use crate::types::*;
use crate::ui::fmt_u32;

// Color indices into the 16-entry active theme palette
pub const C_BG: u8 = 0;       // warm-slate OLED chrome background
pub const C_PANEL: u8 = 1;    // raised card / meter well
pub const C_GRID: u8 = 2;     // subtle border / divider
pub const C_MUTED: u8 = 3;    // dim labels
pub const C_TEXT: u8 = 4;     // crisp off-white primary text
pub const C_WHITE: u8 = 5;    // bright white accent / playhead
pub const C_ACC: u8 = 6;      // primary theme accent (Amber / Cyan / Emerald)
pub const C_ACC_DIM: u8 = 7;  // dim accent fill
pub const C_ACC2: u8 = 8;     // secondary highlight
pub const C_GREEN: u8 = 9;    // active / play / safe CPU
pub const C_RED: u8 = 10;     // rec / mute / hot CPU
pub const C_AMBER: u8 = 11;   // warning / P-lock / swing
pub const C_BLUE: u8 = 12;    // scope / filter
pub const C_PURPLE: u8 = 13;  // macro / mod
pub const C_DARK: u8 = 14;    // deep slot recess
pub const C_BORDER: u8 = 15;  // stage-lock / focus ring

const fn rgb565(r: u8, g: u8, b: u8) -> u16 {
    (((r as u16) >> 3) << 11) | (((g as u16) >> 2) << 5) | ((b as u16) >> 3)
}

pub const PALETTES: [[u16; 16]; 3] = [
    // 0: TONA AMBER (matching rp2350_sampler_firmware warm-slate OLED chrome)
    [
        rgb565(18, 17, 20),   // BG
        rgb565(30, 29, 34),   // PANEL
        rgb565(56, 54, 62),   // GRID
        rgb565(138, 134, 142),// MUTED
        rgb565(235, 232, 224),// TEXT
        rgb565(255, 255, 255),// WHITE
        rgb565(245, 170, 56), // ACC (Amber-Gold)
        rgb565(112, 74, 24),  // ACC_DIM
        rgb565(82, 210, 228), // ACC2 (Ice-Cyan)
        rgb565(74, 212, 128), // GREEN
        rgb565(242, 82, 82),  // RED
        rgb565(245, 185, 62), // AMBER
        rgb565(96, 178, 255), // BLUE
        rgb565(186, 120, 255),// PURPLE
        rgb565(12, 12, 15),   // DARK
        rgb565(255, 128, 36), // BORDER
    ],
    // 1: CYBER CYAN
    [
        rgb565(10, 16, 22),
        rgb565(20, 32, 42),
        rgb565(42, 68, 86),
        rgb565(110, 146, 168),
        rgb565(225, 244, 252),
        rgb565(255, 255, 255),
        rgb565(64, 224, 255),
        rgb565(24, 96, 118),
        rgb565(255, 142, 200),
        rgb565(74, 232, 160),
        rgb565(255, 86, 108),
        rgb565(255, 202, 72),
        rgb565(80, 160, 255),
        rgb565(186, 120, 255),
        rgb565(6, 10, 14),
        rgb565(64, 224, 255),
    ],
    // 2: EMERALD STUDIO
    [
        rgb565(12, 19, 15),
        rgb565(22, 34, 28),
        rgb565(44, 70, 56),
        rgb565(118, 152, 134),
        rgb565(232, 244, 236),
        rgb565(255, 255, 255),
        rgb565(78, 228, 138),
        rgb565(28, 96, 56),
        rgb565(245, 192, 64),
        rgb565(92, 240, 152),
        rgb565(242, 86, 86),
        rgb565(245, 192, 64),
        rgb565(88, 206, 235),
        rgb565(192, 136, 255),
        rgb565(8, 12, 10),
        rgb565(78, 228, 138),
    ],
];

// Compact 5x7 uppercase ASCII bitmap font (32..=95)
const FONT_5X7: [[u8; 5]; 64] = [
    [0x00,0x00,0x00,0x00,0x00], // ' '
    [0x00,0x00,0x5F,0x00,0x00], // '!'
    [0x00,0x07,0x00,0x07,0x00], // '"'
    [0x14,0x7F,0x14,0x7F,0x14], // '#'
    [0x24,0x2A,0x7F,0x2A,0x12], // '$'
    [0x23,0x13,0x08,0x64,0x62], // '%'
    [0x36,0x49,0x55,0x22,0x50], // '&'
    [0x00,0x05,0x03,0x00,0x00], // '\''
    [0x00,0x1C,0x22,0x41,0x00], // '('
    [0x00,0x41,0x22,0x1C,0x00], // ')'
    [0x14,0x08,0x3E,0x08,0x14], // '*'
    [0x08,0x08,0x3E,0x08,0x08], // '+'
    [0x00,0x50,0x30,0x00,0x00], // ','
    [0x08,0x08,0x08,0x08,0x08], // '-'
    [0x00,0x60,0x60,0x00,0x00], // '.'
    [0x20,0x10,0x08,0x04,0x02], // '/'
    [0x3E,0x51,0x49,0x45,0x3E], // '0'
    [0x00,0x42,0x7F,0x40,0x00], // '1'
    [0x42,0x61,0x51,0x49,0x46], // '2'
    [0x21,0x41,0x45,0x4B,0x31], // '3'
    [0x18,0x14,0x12,0x7F,0x10], // '4'
    [0x27,0x45,0x45,0x45,0x39], // '5'
    [0x3C,0x4A,0x49,0x49,0x30], // '6'
    [0x01,0x71,0x09,0x05,0x03], // '7'
    [0x36,0x49,0x49,0x49,0x36], // '8'
    [0x06,0x49,0x49,0x29,0x1E], // '9'
    [0x00,0x36,0x36,0x00,0x00], // ':'
    [0x00,0x56,0x36,0x00,0x00], // ';'
    [0x08,0x14,0x22,0x41,0x00], // '<'
    [0x14,0x14,0x14,0x14,0x14], // '='
    [0x00,0x41,0x22,0x14,0x08], // '>'
    [0x02,0x01,0x51,0x09,0x06], // '?'
    [0x32,0x49,0x79,0x41,0x3E], // '@'
    [0x7E,0x11,0x11,0x11,0x7E], // 'A'
    [0x7F,0x49,0x49,0x49,0x36], // 'B'
    [0x3E,0x41,0x41,0x41,0x22], // 'C'
    [0x7F,0x41,0x41,0x22,0x1C], // 'D'
    [0x7F,0x49,0x49,0x49,0x41], // 'E'
    [0x7F,0x09,0x09,0x09,0x01], // 'F'
    [0x3E,0x41,0x49,0x49,0x7A], // 'G'
    [0x7F,0x08,0x08,0x08,0x7F], // 'H'
    [0x00,0x41,0x7F,0x41,0x00], // 'I'
    [0x20,0x40,0x41,0x3F,0x01], // 'J'
    [0x7F,0x08,0x14,0x22,0x41], // 'K'
    [0x7F,0x40,0x40,0x40,0x40], // 'L'
    [0x7F,0x02,0x0C,0x02,0x7F], // 'M'
    [0x7F,0x04,0x08,0x10,0x7F], // 'N'
    [0x3E,0x41,0x41,0x41,0x3E], // 'O'
    [0x7F,0x09,0x09,0x09,0x06], // 'P'
    [0x3E,0x41,0x51,0x21,0x5E], // 'Q'
    [0x7F,0x09,0x19,0x29,0x46], // 'R'
    [0x46,0x49,0x49,0x49,0x31], // 'S'
    [0x01,0x01,0x7F,0x01,0x01], // 'T'
    [0x3F,0x40,0x40,0x40,0x3F], // 'U'
    [0x1F,0x20,0x40,0x20,0x1F], // 'V'
    [0x3F,0x40,0x38,0x40,0x3F], // 'W'
    [0x63,0x14,0x08,0x14,0x63], // 'X'
    [0x07,0x08,0x70,0x08,0x07], // 'Y'
    [0x61,0x51,0x49,0x45,0x43], // 'Z'
    [0x00,0x7F,0x41,0x41,0x00], // '['
    [0x02,0x04,0x08,0x10,0x20], // '\\'
    [0x00,0x41,0x41,0x7F,0x00], // ']'
    [0x04,0x02,0x01,0x02,0x04], // '^'
    [0x40,0x40,0x40,0x40,0x40], // '_'
];

const FB_STRIDE: usize = SCREEN_W / 2;

pub struct TonaGfx {
    pub fb: alloc::vec::Vec<u8>,
    pub row_hash: [u32; SCREEN_H],
}

impl TonaGfx {
    pub fn new() -> Self {
        Self {
            fb: alloc::vec![0u8; FB_STRIDE * SCREEN_H],
            row_hash: [0xFFFF_FFFF; SCREEN_H],
        }
    }

    pub fn clear(&mut self, c: u8) {
        let nib = c & 0x0F;
        self.fb.fill(nib | (nib << 4));
    }

    #[inline]
    pub fn pset(&mut self, x: i32, y: i32, c: u8) {
        if x >= 0 && y >= 0 && (x as usize) < SCREEN_W && (y as usize) < SCREEN_H {
            let ux = x as usize;
            let idx = (y as usize) * FB_STRIDE + (ux >> 1);
            let nib = c & 0x0F;
            let cur = self.fb[idx];
            self.fb[idx] = if (ux & 1) == 0 {
                (cur & 0xF0) | nib
            } else {
                (cur & 0x0F) | (nib << 4)
            };
        }
    }

    pub fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: u8) {
        let x0 = x.max(0) as usize;
        let y0 = y.max(0) as usize;
        let x1 = (x + w).min(SCREEN_W as i32).max(0) as usize;
        let y1 = (y + h).min(SCREEN_H as i32).max(0) as usize;
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let nib = c & 0x0F;
        let packed = nib | (nib << 4);
        for row in y0..y1 {
            let rbase = row * FB_STRIDE;
            let mut px = x0;
            if (px & 1) != 0 {
                let idx = rbase + (px >> 1);
                self.fb[idx] = (self.fb[idx] & 0x0F) | (nib << 4);
                px += 1;
            }
            let bx0 = px >> 1;
            let bx1 = x1 >> 1;
            if bx0 < bx1 {
                self.fb[rbase + bx0..rbase + bx1].fill(packed);
            }
            if (x1 & 1) != 0 && (x1 - 1) >= x0 {
                let idx = rbase + (x1 >> 1);
                self.fb[idx] = (self.fb[idx] & 0xF0) | nib;
            }
        }
    }

    pub fn rect_outline(&mut self, x: i32, y: i32, w: i32, h: i32, c: u8) {
        self.fill_rect(x, y, w, 1, c);
        self.fill_rect(x, y + h - 1, w, 1, c);
        self.fill_rect(x, y, 1, h, c);
        self.fill_rect(x + w - 1, y, 1, h, c);
    }

    pub fn line(&mut self, mut x0: i32, mut y0: i32, x1: i32, y1: i32, c: u8) {
        let dx = (x1 - x0).abs();
        let sx = if x0 < x1 { 1 } else { -1 };
        let dy = -(y1 - y0).abs();
        let sy = if y0 < y1 { 1 } else { -1 };
        let mut err = dx + dy;
        for _ in 0..480 {
            self.pset(x0, y0, c);
            if x0 == x1 && y0 == y1 {
                break;
            }
            let e2 = err * 2;
            if e2 >= dy {
                err += dy;
                x0 += sx;
            }
            if e2 <= dx {
                err += dx;
                y0 += sy;
            }
        }
    }

    pub fn text(&mut self, mut x: i32, y: i32, s: &str, c: u8, scale: i32) {
        let sc = scale.max(1);
        for &raw in s.as_bytes() {
            let ch = if raw.is_ascii_lowercase() {
                raw - 32
            } else {
                raw
            };
            let gi = if (32..=95).contains(&ch) {
                (ch - 32) as usize
            } else {
                31
            };
            let glyph = FONT_5X7[gi];
            for (col, &bits) in glyph.iter().enumerate() {
                for row in 0..7 {
                    if (bits & (1 << row)) != 0 {
                        if sc == 1 {
                            self.pset(x + col as i32, y + row, c);
                        } else {
                            self.fill_rect(x + col as i32 * sc, y + row * sc, sc, sc, c);
                        }
                    }
                }
            }
            x += 6 * sc;
        }
    }

    pub fn text_u32(&mut self, x: i32, y: i32, v: u32, c: u8, scale: i32) {
        let mut b = [0u8; 12];
        let n = fmt_u32(v, &mut b);
        if let Ok(s) = core::str::from_utf8(&b[..n]) {
            self.text(x, y, s, c, scale);
        }
    }

    pub fn bar(&mut self, x: i32, y: i32, w: i32, h: i32, norm: f32, fg: u8) {
        self.fill_rect(x, y, w, h, C_DARK);
        let fill = ((w as f32) * norm.clamp(0.0, 1.0)) as i32;
        if fill > 0 {
            self.fill_rect(x, y, fill, h, fg);
        }
        self.rect_outline(x, y, w, h, C_GRID);
    }

    pub fn vbar(&mut self, x: i32, y: i32, w: i32, h: i32, norm: f32, fg: u8) {
        self.fill_rect(x, y, w, h, C_DARK);
        let fill = ((h as f32) * norm.clamp(0.0, 1.0)) as i32;
        if fill > 0 {
            self.fill_rect(x, y + h - fill, w, fill, fg);
        }
        self.rect_outline(x, y, w, h, C_GRID);
    }

    /// Render the complete 240×240 frame from a lock-free `UiSnapshot`.
    pub fn render_snapshot(&mut self, state: &UiSnapshot, math: &MathTables, now_ms: u32) {
        self.clear(C_BG);
        self.draw_transport_bar(state);
        self.draw_track_strip(state);

        match state.screen {
            Screen::Home => self.draw_home(state),
            Screen::Session => self.draw_session(state),
            Screen::Song => self.draw_song(state),
            Screen::Seq => self.draw_seq(state),
            Screen::Euclid => self.draw_euclid(state, math),
            Screen::Env => self.draw_env(state, false),
            Screen::FltEnv => self.draw_env(state, true),
            Screen::Lfo => self.draw_lfo(state, math),
            Screen::MacroXy => self.draw_macro_xy(state),
            Screen::Arp => self.draw_arp(state),
            Screen::FxSends => self.draw_fx_sends(state),
            Screen::Perform => self.draw_perform(state),
            Screen::Master => self.draw_master(state),
            Screen::Scale => self.draw_scale(state),
            Screen::Mixer => self.draw_mixer(state),
            Screen::FxRack => self.draw_fx_rack(state),
            Screen::Edit => self.draw_edit(state),
            Screen::Global => self.draw_global(state),
            Screen::Save => self.draw_save(state),
            Screen::Mutate => self.draw_mutate(state),
        }

        // Bottom ribbon: Shift Cheat-Sheet > Toast > Contextual Hint
        self.draw_bottom_ribbon(state, now_ms);

        // Shift Overlay HUD when GLO ([SHFT]) is held (UX.md §1.9)
        if state.shift_held {
            self.draw_shift_overlay(state);
        }

        // Dynamic Focus HUD popup when turning encoders
        if now_ms < state.hud_until_ms {
            self.draw_focus_hud(state);
        }

        // Stage lock orange safety border
        if state.stage_lock {
            self.rect_outline(0, 0, SCREEN_W as i32, SCREEN_H as i32, C_BORDER);
            self.rect_outline(1, 1, SCREEN_W as i32 - 2, SCREEN_H as i32 - 2, C_BORDER);
        }
    }

    /// Convenience wrapper for host tests and direct `GlobalState` rendering.
    pub fn render(&mut self, state: &GlobalState, math: &MathTables, now_ms: u32) {
        let mut snap = UiSnapshot::empty();
        state.capture_snapshot(&mut snap);
        self.render_snapshot(&snap, math, now_ms);
    }

    fn draw_transport_bar(&mut self, state: &UiSnapshot) {
        self.fill_rect(0, 0, 240, 20, C_PANEL);
        self.fill_rect(0, 20, 240, 1, C_GRID);

        // Play / Rec badges
        let play_c = if state.playing { C_GREEN } else { C_AMBER };
        self.fill_rect(4, 3, 28, 14, play_c);
        self.text(8, 6, if state.playing { "PLY" } else { "STP" }, C_DARK, 1);
        if state.recording {
            self.fill_rect(35, 3, 22, 14, C_RED);
            self.text(38, 6, "REC", C_WHITE, 1);
        } else if state.clip_guard {
            self.fill_rect(35, 3, 22, 14, C_AMBER);
            self.text(38, 6, "LIM", C_DARK, 1);
        } else if state.battery_low {
            self.fill_rect(35, 3, 22, 14, C_RED);
            self.text(38, 6, "BAT", C_WHITE, 1);
        } else {
            self.text(36, 6, "TNA", C_ACC, 1);
        }

        // BPM
        self.text_u32(62, 6, state.bpm as u32, C_TEXT, 1);
        self.text(82, 6, "BPM", C_MUTED, 1);

        // Scene badge
        self.text(106, 6, SCENE_NAMES[(state.scene_idx as usize) % NPATTERNS], C_ACC2, 1);

        // CPU% gauge (amber >75%, red >90%)
        let cpu_c = if state.cpu_pct >= 90 {
            C_RED
        } else if state.cpu_pct >= 75 {
            C_AMBER
        } else {
            C_GREEN
        };
        self.text(162, 6, "CPU", C_MUTED, 1);
        self.bar(183, 6, 30, 8, (state.cpu_pct as f32) * 0.01, cpu_c);
        self.text_u32(216, 6, state.cpu_pct.min(99), cpu_c, 1);
    }

    fn draw_track_strip(&mut self, state: &UiSnapshot) {
        for i in 0..NTRACKS {
            let x = 3 + (i as i32) * 29;
            let sel = state.cur_track as usize == i;
            let t = &state.tracks[i];
            let bg = if t.mute != 0 {
                C_DARK
            } else if sel {
                C_ACC_DIM
            } else {
                C_PANEL
            };
            self.fill_rect(x, 24, 27, 15, bg);
            self.rect_outline(
                x,
                24,
                27,
                15,
                if t.solo != 0 { C_AMBER } else if sel { C_ACC } else { C_GRID },
            );
            // Activity bar at bottom of chip
            let lw = (t.level.clamp(0.0, 1.0) * 23.0) as i32;
            if lw > 0 && t.mute == 0 {
                self.fill_rect(x + 2, 36, lw, 2, if sel { C_WHITE } else { C_GREEN });
            }
            let fg = if t.mute != 0 {
                C_MUTED
            } else if sel {
                C_WHITE
            } else {
                C_TEXT
            };
            self.text(x + 2, 27, ENGINE_SHORT[t.engine as usize], fg, 1);
        }
    }

    fn draw_home(&mut self, state: &UiSnapshot) {
        let tr = state.cur_track as usize;
        let t = &state.tracks[tr];

        // Title header
        self.text(6, 44, "T", C_ACC, 1);
        self.text_u32(13, 44, (tr + 1) as u32, C_ACC, 1);
        self.text(24, 44, ENGINE_NAMES[t.engine as usize], C_WHITE, 1);
        self.text(132, 44, "PRE:", C_MUTED, 1);
        self.text_u32(158, 44, (t.preset_idx + 1) as u32, C_ACC2, 1);
        self.text(182, 44, if t.knob_page == 0 { "PG:A" } else { "PG:B" }, C_AMBER, 1);
        self.draw_ape_mascot(216, 40, state);

        // Live Oscilloscope (left half)
        self.fill_rect(6, 56, 112, 66, C_DARK);
        self.rect_outline(6, 56, 112, 66, C_GRID);
        self.fill_rect(7, 89, 110, 1, C_PANEL);
        for i in 0..108 {
            let y0 = 89 - (state.scope_buf[i] as i32) * 28 / 44;
            let y1 = 89 - (state.scope_buf[i + 1] as i32) * 28 / 44;
            self.line(8 + i as i32, y0.clamp(58, 120), 9 + i as i32, y1.clamp(58, 120), C_ACC2);
        }
        self.text(10, 60, "SCOPE", C_MUTED, 1);

        // Live 16-band Hardware JL_FFT Spectrum Analyzer (right half)
        self.fill_rect(122, 56, 112, 66, C_DARK);
        self.rect_outline(122, 56, 112, 66, C_GRID);
        for b in 0..SPEC_BANDS {
            let bx = 126 + (b as i32) * 6;
            let h = (state.spec_bins[b] as i32).min(46);
            let pk = (state.spec_peak[b] as i32).min(47);
            let bc = if h > 34 { C_AMBER } else if h > 18 { C_ACC } else { C_GREEN };
            if h > 0 {
                self.fill_rect(bx, 118 - h, 5, h, bc);
            }
            if pk > 2 {
                self.fill_rect(bx, 118 - pk, 5, 1, C_WHITE);
            }
        }
        self.text(126, 60, "HW FFT", C_MUTED, 1);

        // 4 Active Knob Cards (Page A/B toggled by EDIT)
        let base_p = (t.knob_page as usize) * 4;
        for k in 0..4 {
            let kx = 6 + (k as i32) * 58;
            let val = t.eng_p[base_p + k];
            self.fill_rect(kx, 128, 54, 46, C_PANEL);
            self.rect_outline(kx, 128, 54, 46, C_GRID);
            self.text(kx + 4, 132, "K", C_MUTED, 1);
            self.text_u32(kx + 11, 132, (k + 1) as u32, C_MUTED, 1);
            self.text(kx + 4, 143, engine_param_name(t.engine, base_p + k), C_TEXT, 1);
            self.bar(kx + 4, 157, 46, 10, val, C_ACC);
        }

        // Mini stereo master VU & quick control legend
        self.text(6, 182, "L", C_MUTED, 1);
        self.bar(16, 182, 92, 7, state.peak_l, if state.peak_l > 0.85 { C_RED } else { C_GREEN });
        self.text(124, 182, "R", C_MUTED, 1);
        self.bar(134, 182, 98, 7, state.peak_r, if state.peak_r > 0.85 { C_RED } else { C_GREEN });

        self.text(6, 196, "ALGO:ENG  PRE:PATCH  EDIT:A/B", C_MUTED, 1);
    }

    fn draw_seq(&mut self, state: &UiSnapshot) {
        let tr = state.cur_track as usize;
        let base = (state.seq_page as usize) * 16;
        let len = (state.tracks[tr].step_len as usize).clamp(1, MAX_STEPS);
        let ph = (state.cur_step as usize) % len;

        self.text(6, 44, "STEP SEQ  BAR", C_WHITE, 1);
        self.text_u32(88, 44, (state.seq_page + 1) as u32, C_ACC, 1);
        self.text(102, 44, "LEN:", C_MUTED, 1);
        self.text_u32(128, 44, len as u32, C_ACC2, 1);
        self.text(158, 44, "SWG:", C_MUTED, 1);
        self.text_u32(184, 44, state.swing as u32, C_AMBER, 1);

        // 4x4 step grid (mirrors the 16 white keys!)
        for i in 0..16 {
            let si = (base + i).min(MAX_STEPS - 1);
            let cx = 8 + ((i % 4) as i32) * 58;
            let cy = 58 + ((i / 4) as i32) * 32;
            let st = state.cur_steps[si];
            let is_ph = state.playing && ph == si;
            let is_held = state.held_step_key == i as i8;
            let bg = if is_held {
                C_PURPLE
            } else if st.active != 0 {
                if st.plock_mask != 0 { C_AMBER } else { C_ACC }
            } else {
                C_PANEL
            };
            self.fill_rect(cx, cy, 52, 26, bg);
            self.rect_outline(cx, cy, 52, 26, if is_ph { C_WHITE } else { C_GRID });
            self.text_u32(cx + 4, cy + 4, (si + 1) as u32, if st.active != 0 { C_DARK } else { C_MUTED }, 1);
            if st.active != 0 {
                let vw = ((st.vel as f32) / 127.0 * 44.0) as i32;
                self.fill_rect(cx + 4, cy + 19, vw, 3, C_DARK);
            }
        }

        if state.held_step_key >= 0 {
            self.fill_rect(6, 190, 228, 16, C_PURPLE);
            self.text(10, 194, "K1-4:PLK ALG:NT PRE:GT B1:CLR", C_WHITE, 1);
        } else {
            self.text(6, 194, "KEYS:STEP HOLD:PLK BLK:TRK", C_MUTED, 1);
        }
    }

    fn draw_euclid(&mut self, state: &UiSnapshot, math: &MathTables) {
        let tr = state.cur_track as usize;
        let t = &state.tracks[tr];
        let steps = (t.euclid_steps as usize).clamp(1, MAX_STEPS);
        let pulses = (t.euclid_pulses as usize).min(steps);
        let rot = (t.euclid_rot as usize) % steps;

        self.text(6, 44, "EUCLIDEAN GENERATOR", C_WHITE, 1);
        let cx = 120;
        let cy = 112;
        let r = 46.0;
        for i in 0..steps {
            let ang = (i as f32) / (steps as f32) - 0.25;
            let px = cx + (math.cos01(ang) * r) as i32;
            let py = cy + (math.sin01(ang) * r) as i32;
            let hit = state.cur_steps[i].active != 0;
            let hi = i == ((state.cur_step as usize) % steps) && state.playing;
            self.fill_rect(px - 3, py - 3, 7, 7, if hi { C_WHITE } else if hit { C_ACC } else { C_GRID });
        }
        let p_digits = if pulses >= 10 { 2 } else { 1 };
        let s_digits = if steps >= 10 { 2 } else { 1 };
        let total_w = (2 + p_digits + 1 + s_digits + 1) * 6;
        let mut tx = cx - total_w / 2;
        self.text(tx, 108, "E(", C_MUTED, 1);
        tx += 12;
        self.text_u32(tx, 108, pulses as u32, C_ACC, 1);
        tx += p_digits * 6;
        self.text(tx, 108, ",", C_MUTED, 1);
        tx += 6;
        self.text_u32(tx, 108, steps as u32, C_TEXT, 1);
        tx += s_digits * 6;
        self.text(tx, 108, ")", C_MUTED, 1);

        self.text(6, 174, "K1:STP K2:HIT K3:ROT K4:VEL", C_ACC2, 1);
        self.text_u32(16, 188, steps as u32, C_TEXT, 1);
        self.text_u32(76, 188, pulses as u32, C_ACC, 1);
        self.text_u32(136, 188, rot as u32, C_AMBER, 1);
        self.text_u32(194, 188, t.euclid_vel as u32, C_GREEN, 1);
    }

    fn draw_env(&mut self, state: &UiSnapshot, flt: bool) {
        let t = &state.tracks[state.cur_track as usize];
        self.text(6, 44, if flt { "FILTER ENV + TYPE" } else { "AMP ENVELOPE ADSR" }, C_WHITE, 1);
        self.fill_rect(8, 58, 224, 96, C_DARK);
        self.rect_outline(8, 58, 224, 96, C_GRID);

        let (a, d, s, r) = if flt {
            (t.flt_a, t.flt_d, t.flt_s, t.flt_r)
        } else {
            (t.amp_a, t.amp_d, t.amp_s, t.amp_r)
        };
        let x0 = 16;
        let yb = 144;
        let x1 = x0 + (a * 50.0) as i32 + 6;
        let x2 = x1 + (d * 50.0) as i32 + 6;
        let xs = x2 + 44;
        let x3 = (xs + (r * 50.0) as i32 + 6).min(226);
        let ys = yb - (s * 74.0) as i32;
        let col = if flt { C_ACC2 } else { C_ACC };
        self.line(x0, yb, x1, 68, col);
        self.line(x1, 68, x2, ys, col);
        self.line(x2, ys, xs, ys, col);
        self.line(xs, ys, x3, yb, col);
        self.fill_rect(x1 - 2, 66, 5, 5, C_WHITE);
        self.fill_rect(x2 - 2, ys - 2, 5, 5, C_WHITE);
        self.fill_rect(xs - 2, ys - 2, 5, 5, C_WHITE);

        if flt {
            self.text(6, 162, "K1:ATK  K2:DEC  K3:DEP  K4:TYP", C_MUTED, 1);
            self.bar(6, 174, 52, 10, t.flt_a, C_ACC2);
            self.bar(64, 174, 52, 10, t.flt_d, C_ACC2);
            self.bar(122, 174, 52, 10, (t.flt_depth + 1.0) * 0.5, C_AMBER);
            self.text(182, 175, FLT_NAMES[(t.filter_type as usize) % 4], C_WHITE, 1);
        } else {
            self.text(6, 162, "K1:ATK  K2:DEC  K3:SUS  K4:REL", C_MUTED, 1);
            self.bar(6, 174, 52, 10, t.amp_a, C_ACC);
            self.bar(64, 174, 52, 10, t.amp_d, C_ACC);
            self.bar(122, 174, 52, 10, t.amp_s, C_ACC);
            self.bar(180, 174, 52, 10, t.amp_r, C_ACC);
        }
    }

    fn draw_lfo(&mut self, state: &UiSnapshot, math: &MathTables) {
        let t = &state.tracks[state.cur_track as usize];
        self.text(6, 44, "LFO MODULATOR", C_WHITE, 1);
        self.fill_rect(8, 58, 224, 86, C_DARK);
        self.rect_outline(8, 58, 224, 86, C_GRID);
        self.fill_rect(9, 101, 222, 1, C_PANEL);

        let mut prev_y = 101;
        for i in 0..216 {
            let raw_p = (i as f32) / 108.0;
            let p = if raw_p >= 1.0 { raw_p - 1.0 } else { raw_p };
            let v = match t.lfo_shape {
                LFO_SINE => math.sin01(p),
                LFO_TRI => if p < 0.5 { p * 4.0 - 1.0 } else { 3.0 - p * 4.0 },
                LFO_SQR => if p < 0.5 { 1.0 } else { -1.0 },
                LFO_SAW => p * 2.0 - 1.0,
                _ => math.sin01(((i / 18) as f32) * 0.37),
            };
            let y = 101 - (v * (12.0 + t.lfo_depth * 26.0)) as i32;
            if i > 0 {
                self.line(11 + i, prev_y, 12 + i, y, C_PURPLE);
            }
            prev_y = y;
        }
        self.text(6, 154, "K1:RAT  K2:DEP  K3:WAV  K4:TGT", C_MUTED, 1);
        self.bar(6, 168, 52, 12, t.lfo_rate, C_PURPLE);
        self.bar(64, 168, 52, 12, t.lfo_depth, C_PURPLE);
        self.text(124, 170, LFO_NAMES[(t.lfo_shape as usize) % 5], C_WHITE, 1);
        self.text(182, 170, MOD_NAMES[(t.lfo_target as usize) % 6], C_ACC2, 1);
    }

    fn draw_macro_xy(&mut self, state: &UiSnapshot) {
        let t = &state.tracks[state.cur_track as usize];
        self.text(6, 44, "MACRO XY + AFTERTOUCH", C_WHITE, 1);
        self.fill_rect(26, 58, 124, 124, C_DARK);
        self.rect_outline(26, 58, 124, 124, C_PURPLE);
        self.fill_rect(27, 120, 122, 1, C_GRID);
        self.fill_rect(88, 59, 1, 122, C_GRID);

        let px = 28 + (t.macro_x * 118.0) as i32;
        let py = 178 - (t.macro_y * 116.0) as i32;
        self.fill_rect(px - 5, py - 5, 11, 11, C_PURPLE);
        self.fill_rect(px - 2, py - 2, 5, 5, C_WHITE);

        self.text(158, 64, "X TGT:", C_MUTED, 1);
        self.text(158, 76, MOD_NAMES[(t.macro_x_tgt as usize) % 6], C_ACC2, 1);
        self.text(158, 96, "Y TGT:", C_MUTED, 1);
        self.text(158, 108, MOD_NAMES[(t.macro_y_tgt as usize) % 6], C_PURPLE, 1);
        self.text(158, 128, "AT:", C_MUTED, 1);
        self.bar(158, 140, 74, 10, (t.aftertouch as f32) / 127.0, C_AMBER);
        self.text(158, 160, if t.macro_mode == 2 { "MODE:AT" } else if t.macro_mode == 1 { "SPRNG" } else { "LATCH" }, C_GREEN, 1);
        self.text(6, 190, "K1:X K2:Y K3:XT K4:YT ALG:MOD", C_MUTED, 1);
    }

    fn draw_arp(&mut self, state: &UiSnapshot) {
        let a = &state.arp;
        self.text(6, 44, "ARPEGGIATOR", C_WHITE, 1);
        self.fill_rect(176, 42, 56, 12, if a.on { C_GREEN } else { C_PANEL });
        self.text(184, 44, if a.on { "ARP ON" } else { "OFF" }, if a.on { C_DARK } else { C_MUTED }, 1);

        const RN: [&str; 4] = ["1/4", "1/8", "1/16", "1/32"];
        let cards = [
            ("MODE", ARP_NAMES[(a.mode as usize) % 5], (a.mode as f32) / 4.0, C_ACC),
            ("RATE", RN[(a.rate as usize) % 4], (a.rate as f32) / 3.0, C_ACC2),
            ("OCT", "", (a.octaves as f32 - 1.0) / 3.0, C_AMBER),
            ("GATE", "", (a.gate as f32) / 100.0, C_GREEN),
        ];
        for (i, &(lbl, txt, norm, col)) in cards.iter().enumerate() {
            let x = 6 + (i as i32) * 58;
            self.fill_rect(x, 66, 54, 62, C_PANEL);
            self.rect_outline(x, 66, 54, 62, C_GRID);
            self.text(x + 6, 74, lbl, C_MUTED, 1);
            if !txt.is_empty() {
                self.text(x + 6, 92, txt, C_WHITE, 1);
            } else if i == 2 {
                self.text_u32(x + 18, 90, a.octaves as u32, C_WHITE, 2);
            } else {
                self.text_u32(x + 10, 90, a.gate as u32, C_WHITE, 1);
                self.text(x + 32, 90, "%", C_MUTED, 1);
            }
            self.bar(x + 4, 112, 46, 8, norm, col);
        }

        // Visual note-hold strip
        self.fill_rect(8, 140, 224, 34, C_DARK);
        self.rect_outline(8, 140, 224, 34, C_GRID);
        self.text(14, 146, "HOLD KEYS TO ARP (WORKS STOPPED)", C_MUTED, 1);
        for k in 0..27u8 {
            let on = (state.held_notes_mask & (1 << k)) != 0;
            self.fill_rect(14 + (k as i32) * 8, 160, 6, 8, if on { C_ACC } else { C_PANEL });
        }
        self.text(6, 188, "K1:MOD K2:RAT K3:OCT K4:GAT", C_MUTED, 1);
    }

    fn draw_fx_sends(&mut self, state: &UiSnapshot) {
        self.text(6, 44, if state.fx_page == 0 { "FX SENDS  PG:A" } else { "FX TAIL   PG:B" }, C_WHITE, 1);
        if state.fx_page == 0 {
            let items = [
                ("REVERB", (state.fx.rev_mix as f32) * 0.01, C_ACC2),
                ("DELAY", (state.fx.dly_mix as f32) * 0.01, C_ACC),
                ("CHORUS", (state.fx.cho_mix as f32) * 0.01, C_PURPLE),
            ];
            for (i, &(nm, val, col)) in items.iter().enumerate() {
                let y = 64 + (i as i32) * 32;
                self.text(10, y + 3, nm, C_TEXT, 1);
                self.bar(66, y, 130, 14, val, col);
                self.text_u32(204, y + 3, (val * 100.0) as u32, C_WHITE, 1);
            }
            self.text(10, 162, "TIME:", C_MUTED, 1);
            self.text(46, 162, DLY_TIME_NAMES[(state.fx.dly_time as usize) % 4], C_ACC, 1);
            self.text(110, 162, "FB:", C_MUTED, 1);
            self.text_u32(134, 162, state.fx.dly_fb as u32, C_AMBER, 1);
            self.text(6, 188, "K1:REV K2:DLY K3:TIM K4:CHO", C_MUTED, 1);
        } else {
            let items = [
                ("DECAY", (state.fx.rev_decay as f32) * 0.01, C_ACC2),
                ("DAMP", (state.fx.rev_damp as f32) * 0.01, C_BLUE),
                ("DLY FB", (state.fx.dly_fb as f32) / 88.0, C_AMBER),
                ("LPF HZ", state.master.lpf_hz / 20_000.0, C_GREEN),
            ];
            for (i, &(nm, val, col)) in items.iter().enumerate() {
                let y = 62 + (i as i32) * 28;
                self.text(10, y + 3, nm, C_TEXT, 1);
                self.bar(66, y, 130, 14, val, col);
                self.text_u32(204, y + 3, if i == 3 { state.master.lpf_hz as u32 / 100 } else { (val * 100.0) as u32 }, C_WHITE, 1);
            }
            self.text(6, 188, "K1:DEC K2:DMP K3:FB K4:LPF", C_MUTED, 1);
        }
    }

    fn draw_perform(&mut self, state: &UiSnapshot) {
        self.text(6, 44, "PERFORM DJ PUNCH-IN FX", C_WHITE, 1);
        for (i, &name) in PFX_NAMES.iter().enumerate() {
            let cx = 6 + ((i % 4) as i32) * 58;
            let cy = 60 + ((i / 4) as i32) * 40;
            let on = (state.perf_fx_mask & (1 << i)) != 0;
            self.fill_rect(cx, cy, 54, 34, if on { C_ACC } else { C_PANEL });
            self.rect_outline(cx, cy, 54, 34, if on { C_WHITE } else { C_GRID });
            self.text(cx + 4, cy + 12, name, if on { C_DARK } else { C_TEXT }, 1);
        }
        self.text(6, 188, "W1-12:FX  W13-16:SCN  B1-8:KILL", C_MUTED, 1);
    }

    fn draw_master(&mut self, state: &UiSnapshot) {
        let m = &state.master;
        self.text(
            6,
            44,
            if state.master_page == 0 { "MASTER JL_EQ  PG:A" } else { "MASTER LIM    PG:B" },
            C_WHITE,
            1,
        );
        if state.clip_guard {
            self.fill_rect(176, 42, 58, 12, C_AMBER);
            self.text(182, 44, "PROTECT", C_DARK, 1);
        }
        let bands = [
            ("90", m.eq_low_db),
            ("340", m.eq_lm_db),
            ("2.9K", m.eq_hm_db),
            ("8.2K", m.eq_air_db),
        ];
        for (i, &(lbl, db)) in bands.iter().enumerate() {
            let x = 14 + (i as i32) * 40;
            let norm = ((db + 12.0) / 24.0).clamp(0.0, 1.0);
            self.vbar(x, 60, 22, 86, norm, if db >= 0.0 { C_ACC2 } else { C_ACC });
            self.fill_rect(x, 103, 22, 1, C_WHITE);
            self.text(x - 2, 152, lbl, C_MUTED, 1);
        }
        // Tape & real GR meters on right
        self.text(178, 60, "TAPE", C_MUTED, 1);
        self.vbar(180, 72, 18, 74, m.tape_sat, C_AMBER);
        self.text(208, 60, "GR", C_MUTED, 1);
        self.vbar(208, 72, 18, 74, (state.gr_db / 18.0).clamp(0.0, 1.0), C_RED);

        self.text(6, 170, "HP:", C_MUTED, 1);
        self.text_u32(28, 170, m.hpf_hz as u32, C_ACC2, 1);
        self.text(68, 170, "LP:", C_MUTED, 1);
        self.text_u32(90, 170, m.lpf_hz as u32, C_ACC2, 1);
        self.text(146, 170, "EQ:", C_MUTED, 1);
        self.text_u32(168, 170, state.hweq_runs, C_GREEN, 1);

        if state.master_page == 0 {
            self.text(6, 188, "K1-3:EQ K4:TAPE EDIT:B ALG:DJ", C_MUTED, 1);
        } else {
            self.text(6, 188, "K1:AIR K2:LPF K3:CEIL K4:MKUP", C_MUTED, 1);
        }
    }

    fn draw_scale(&mut self, state: &UiSnapshot) {
        self.text(6, 44, "SCALE + CHORD HARMONY", C_WHITE, 1);
        self.text(14, 68, "ROOT:", C_MUTED, 1);
        self.text(56, 68, NOTE_NAMES[(state.scale_root as usize) % 12], C_ACC, 2);
        self.text(114, 68, "SCL:", C_MUTED, 1);
        self.text(146, 68, SCALE_NAMES[(state.scale_type as usize) % 7], C_ACC2, 2);

        for n in 0..12u8 {
            let x = 12 + (n as i32) * 18;
            let in_s = scale_contains(state.scale_root, state.scale_type, n);
            let is_r = (n % 12) == (state.scale_root % 12);
            self.fill_rect(x, 110, 15, 34, if is_r { C_ACC } else if in_s { C_ACC2 } else { C_PANEL });
            self.rect_outline(x, 110, 15, 34, C_GRID);
        }
        const CN: [&str; 4] = ["OFF", "TRIAD", "7TH", "9TH"];
        self.text(14, 158, "CHORD:", C_MUTED, 1);
        self.text(58, 158, CN[(state.chord_mode as usize) % 4], C_GREEN, 1);
        self.text(124, 158, "VEL:", C_MUTED, 1);
        self.text_u32(154, 158, state.base_vel as u32, C_AMBER, 1);
        self.text(6, 188, "K1:ROOT K2:SCL K3:CHD K4:VEL", C_MUTED, 1);
    }

    fn draw_mixer(&mut self, state: &UiSnapshot) {
        self.text(6, 44, "8-TRK MIXER (MUTE/SOLO/SEL)", C_WHITE, 1);
        for i in 0..NTRACKS {
            let x = 6 + (i as i32) * 29;
            let t = &state.tracks[i];
            let sel = state.cur_track as usize == i;
            let col = if t.mute != 0 {
                C_RED
            } else if t.solo != 0 {
                C_AMBER
            } else if sel {
                C_ACC
            } else {
                C_GREEN
            };
            self.vbar(x + 4, 62, 18, 92, t.vol / 1.25, col);
            let lvl = (t.level.clamp(0.0, 1.0) * 90.0) as i32;
            if lvl > 0 && t.mute == 0 {
                self.fill_rect(x + 8, 153 - lvl, 10, lvl, C_WHITE);
            }
            self.text_u32(x + 10, 160, (i + 1) as u32, if sel { C_ACC } else { C_TEXT }, 1);
            let (lbl, lc) = if t.solo != 0 {
                ("SOL", C_AMBER)
            } else if t.mute != 0 {
                ("MUT", C_RED)
            } else {
                ("ON", C_GREEN)
            };
            self.text(x + 2, 172, lbl, lc, 1);
        }
        self.text(6, 188, "W1-8:MUTE W9-16:SOLO BLK:SEL", C_MUTED, 1);
    }

    fn draw_session(&mut self, state: &UiSnapshot) {
        self.text(6, 44, "SESSION SCENES (1-4)", C_WHITE, 1);
        for (i, &name) in SCENE_NAMES.iter().enumerate() {
            let x = 8 + ((i % 2) as i32) * 116;
            let y = 64 + ((i / 2) as i32) * 56;
            let act = state.scene_idx as usize == i;
            let q = state.queued_scene == i as i8;
            self.fill_rect(x, y, 108, 48, if act { C_ACC } else if q { C_AMBER } else { C_PANEL });
            self.rect_outline(x, y, 108, 48, if act { C_WHITE } else { C_GRID });
            self.text(x + 12, y + 18, name, if act || q { C_DARK } else { C_TEXT }, 2);
        }
        self.text(6, 188, "W1-4:SCN W5-12:MUT W13-16:FX", C_MUTED, 1);
    }

    fn draw_song(&mut self, state: &UiSnapshot) {
        self.text(6, 44, "SONG ARRANGER", C_WHITE, 1);
        self.fill_rect(144, 42, 88, 12, if state.song_mode { C_GREEN } else { C_PANEL });
        self.text(
            150,
            44,
            if state.song_mode { "SONG: ON" } else { "SONG: OFF" },
            if state.song_mode { C_DARK } else { C_MUTED },
            1,
        );
        for i in 0..8 {
            let x = 8 + ((i % 4) as i32) * 58;
            let y = 64 + ((i / 4) as i32) * 52;
            let sc = state.song_chain[i] as usize;
            let sel = state.song_pos as usize == i;
            let in_len = i < (state.song_len as usize);
            self.fill_rect(x, y, 52, 44, if sel { C_ACC } else if in_len { C_PANEL } else { C_DARK });
            self.rect_outline(x, y, 52, 44, if sel { C_WHITE } else { C_GRID });
            self.text_u32(x + 4, y + 4, (i + 1) as u32, if sel { C_DARK } else { C_MUTED }, 1);
            self.text(x + 4, y + 20, SCENE_NAMES[sc % 4], if sel { C_DARK } else { C_ACC2 }, 1);
        }
        self.text(6, 174, "LEN:", C_MUTED, 1);
        self.text_u32(34, 174, state.song_len as u32, C_ACC, 1);
        self.text(6, 188, "W1-8:POS W9-12:SCN W16:ON/OFF", C_MUTED, 1);
    }

    fn draw_edit(&mut self, state: &UiSnapshot) {
        let tr = state.cur_track as usize;
        let t = &state.tracks[tr];
        self.text(6, 44, ENGINE_NAMES[t.engine as usize], C_WHITE, 1);
        self.text(146, 44, if state.edit_page == 0 { "PAGE A" } else { "PAGE B" }, C_ACC, 1);
        for i in 0..8 {
            let x = 8 + ((i % 2) as i32) * 114;
            let y = 62 + ((i / 2) as i32) * 30;
            let active_pg = (i / 4) == state.edit_page as usize;
            self.fill_rect(x, y, 108, 25, if active_pg { C_PANEL } else { C_DARK });
            self.rect_outline(x, y, 108, 25, if active_pg { C_ACC } else { C_GRID });
            self.text(x + 4, y + 4, engine_param_name(t.engine, i), if active_pg { C_WHITE } else { C_MUTED }, 1);
            self.bar(x + 4, y + 14, 100, 7, t.eng_p[i], if active_pg { C_ACC } else { C_MUTED });
        }
        self.text(6, 188, "EDIT:TOGGLE A/B  ALGO:ENGINE", C_MUTED, 1);
    }

    fn draw_global(&mut self, state: &UiSnapshot) {
        self.text(6, 44, "GLOBAL + HW DIAGNOSTICS", C_WHITE, 1);
        self.text(12, 64, "BPM:", C_MUTED, 1);
        self.text_u32(48, 64, state.bpm as u32, C_ACC, 1);
        self.text(110, 64, "SWING:", C_MUTED, 1);
        self.text_u32(154, 64, state.swing as u32, C_AMBER, 1);
        self.text(12, 82, "THEME:", C_MUTED, 1);
        self.text(56, 82, PALETTE_NAMES[(state.palette as usize) % 3], C_ACC2, 1);
        self.text(12, 100, "MIDI:", C_MUTED, 1);
        if state.midi_in_ch == 0 {
            self.text(56, 100, "OMNI", C_GREEN, 1);
        } else {
            self.text_u32(56, 100, state.midi_in_ch as u32, C_GREEN, 1);
        }
        self.text(110, 100, "LIM:", C_MUTED, 1);
        self.text(
            142,
            100,
            if state.clip_guard { "ACTIVE" } else { "SAFE" },
            if state.clip_guard { C_AMBER } else { C_GREEN },
            1,
        );
        self.text(12, 122, "CPU PK:", C_MUTED, 1);
        self.text_u32(62, 122, state.max_cpu_pct, C_TEXT, 1);
        self.text(110, 122, "OVRN:", C_MUTED, 1);
        self.text_u32(148, 122, state.overruns, if state.overruns == 0 { C_GREEN } else { C_RED }, 1);
        self.text(12, 140, "JL_EQ:", C_MUTED, 1);
        self.text_u32(56, 140, state.hweq_runs, C_GREEN, 1);
        self.text(110, 140, "JL_FFT:", C_MUTED, 1);
        self.text_u32(158, 140, state.hwfft_runs, C_ACC2, 1);
        self.text(12, 158, "BAT:", C_MUTED, 1);
        self.text_u32(46, 158, state.battery_raw as u32, if state.battery_low { C_RED } else { C_GREEN }, 1);
        self.text(110, 158, if state.battery_low { "LOW!" } else { "OK" }, if state.battery_low { C_RED } else { C_GREEN }, 1);
        self.text(6, 188, "K1:BPM K2:SWG K3:THM K4:MIDI", C_MUTED, 1);
    }

    fn draw_save(&mut self, state: &UiSnapshot) {
        self.text(6, 44, "FLASH PROJECT MANAGER", C_WHITE, 1);
        let s0 = state.save_slot == 0;
        let s1 = state.save_slot == 1;
        if s0 {
            self.fill_rect(8, 63, 224, 17, C_ACC_DIM);
            self.rect_outline(8, 63, 224, 17, C_ACC);
        }
        self.text(12, 68, "KEY 1: SAVE SLOT 1", if s0 { C_WHITE } else { C_ACC }, 1);
        if s1 {
            self.fill_rect(8, 83, 224, 17, C_ACC_DIM);
            self.rect_outline(8, 83, 224, 17, C_ACC);
        }
        self.text(12, 88, "KEY 2: SAVE SLOT 2", if s1 { C_WHITE } else { C_ACC }, 1);
        self.text(12, 108, "KEY 3: LOAD SLOT 1", C_ACC2, 1);
        self.text(12, 128, "KEY 4: LOAD SLOT 2", C_ACC2, 1);
        self.text(12, 148, "KEY 5: MONKEY BUSINESS", C_GREEN, 1);
        self.text(12, 170, if state.flash_ok { "FLASH: READY (V2 CRC)" } else { "FLASH: RAM ONLY" }, C_MUTED, 1);
        self.text(6, 190, "SEL:SLOT  SAVE:WRITE ACTIVE", C_MUTED, 1);
    }

    fn draw_mutate(&mut self, state: &UiSnapshot) {
        self.text(6, 44, "PATTERN MUTATE (KEYS 1-7)", C_WHITE, 1);
        for (i, &name) in MUTATE_NAMES.iter().enumerate() {
            let y = 62 + (i as i32) * 18;
            let sel = state.mutate_sel as usize == i;
            self.fill_rect(12, y, 216, 15, if sel { C_ACC } else { C_PANEL });
            self.text_u32(18, y + 4, (i + 1) as u32, if sel { C_DARK } else { C_MUTED }, 1);
            self.text(34, y + 4, name, if sel { C_DARK } else { C_TEXT }, 1);
        }
    }

    fn draw_bottom_ribbon(&mut self, state: &UiSnapshot, now_ms: u32) {
        self.fill_rect(0, 212, 240, 28, C_PANEL);
        self.fill_rect(0, 212, 240, 1, C_GRID);
        if state.shift_held {
            self.text(6, 216, "PLY:PANIC REC:CATCH SEQ:EUC", C_ACC, 1);
            self.text(6, 227, "ARP:FILL FX:LOCK LFO:ARP", C_ACC2, 1);
        } else if now_ms < state.toast_until_ms {
            self.fill_rect(4, 216, 232, 20, C_ACC_DIM);
            self.rect_outline(4, 216, 232, 20, C_ACC);
            self.text(12, 222, state.toast.as_str(), C_WHITE, 1);
        } else {
            self.text(6, 216, "TONBAND 0.2.2  FM-1", C_ACC, 1);
            self.text(6, 227, "HOLD GLO:SHIFT  HOME/SEQ/FX", C_MUTED, 1);
        }
    }

    fn draw_fx_rack(&mut self, state: &UiSnapshot) {
        let tr = state.cur_track as usize;
        let t = &state.tracks[tr];
        self.text(6, 44, "TRACK FX RACK (TONBAND)", C_WHITE, 1);
        if state.fx_auto_bypassed {
            self.fill_rect(176, 42, 58, 12, C_RED);
            self.text(180, 44, "!BYP CPU", C_WHITE, 1);
        }
        const LABELS: [&str; 4] = ["0 BYPASS", "1 [F] DUB DLY", "2 [F] LO-FI", "3 [F] WIDE"];
        const DESC: [&str; 4] = [
            "DRY DIRECT SIGNAL",
            "PING-PONG + PLATE SEND+",
            "BITCRUSH -> SVF LP24",
            "M/S WIDE -> PLATE SEND",
        ];
        for i in 0..4 {
            let y = 58 + (i as i32) * 26;
            let sel = (t.fx_chain as usize) == i;
            self.fill_rect(8, y, 224, 24, if sel { C_ACC_DIM } else { C_PANEL });
            self.rect_outline(8, y, 224, 24, if sel { C_ACC } else { C_GRID });
            self.text(14, y + 3, LABELS[i], if sel { C_WHITE } else { C_TEXT }, 1);
            self.text(14, y + 13, DESC[i], if sel { C_ACC2 } else { C_MUTED }, 1);
        }
        self.text(6, 170, "K1:CHN  K2:REV  K3:DLY  K4:CUT", C_MUTED, 1);
        self.bar(6, 182, 52, 10, (t.fx_chain as f32) / 3.0, C_PURPLE);
        self.bar(64, 182, 52, 10, t.rev_send, C_ACC2);
        self.bar(122, 182, 52, 10, t.dly_send, C_ACC);
        self.bar(180, 182, 52, 10, t.cutoff, C_GREEN);
    }

    fn draw_ape_mascot(&mut self, x: i32, y: i32, state: &UiSnapshot) {
        let bob = if state.playing && (state.beat_led || state.peak_l > 0.35) { -1 } else { 0 };
        let yy = y + bob;
        self.fill_rect(x, yy + 4, 2, 4, C_ACC_DIM);
        self.fill_rect(x + 14, yy + 4, 2, 4, C_ACC_DIM);
        self.fill_rect(x + 2, yy + 1, 12, 11, C_ACC_DIM);
        self.fill_rect(x + 4, yy + 3, 8, 7, C_ACC);
        let eye_c = if state.recording { C_RED } else { C_DARK };
        self.fill_rect(x + 5, yy + 5, 2, 2, eye_c);
        self.fill_rect(x + 9, yy + 5, 2, 2, eye_c);
        self.fill_rect(x + 2, yy, 12, 2, C_ACC2);
        self.fill_rect(x + 1, yy + 3, 2, 5, C_ACC2);
        self.fill_rect(x + 13, yy + 3, 2, 5, C_ACC2);
        self.fill_rect(x + 6, yy + 8, 4, 1, C_DARK);
    }

    fn draw_shift_overlay(&mut self, _state: &UiSnapshot) {
        self.fill_rect(10, 44, 220, 162, C_DARK);
        self.rect_outline(10, 44, 220, 162, C_ACC);
        self.fill_rect(10, 44, 220, 16, C_ACC_DIM);
        self.text(18, 48, "GLO SHIFT OVERLAY HUD", C_WHITE, 1);
        const ROWS: [(&str, &str); 9] = [
            ("GLO+PLAY", "STOP ALL PANIC"),
            ("GLO+REC",  "COMMIT CATCH JAM"),
            ("GLO+HOME", "SONG ARRANGER/ON"),
            ("GLO+SEQ",  "EUCLIDEAN CIRCLE"),
            ("GLO+ENV",  "FILTER ENV+TYPE"),
            ("GLO+LFO",  "ARPEGGIATOR"),
            ("GLO+SEL",  "SCALE + CHORDS"),
            ("GLO+FX",   "STAGE LOCK"),
            ("GLO+EDIT", "PATTERN MUTATE"),
        ];
        for (i, &(k, v)) in ROWS.iter().enumerate() {
            let y = 65 + (i as i32) * 14;
            self.text(18, y, k, C_ACC, 1);
            self.text(88, y, v, C_TEXT, 1);
        }
        self.text(18, 194, "GLO+SAVE:LOAD  GLO+ARP:FILL", C_ACC2, 1);
    }

    fn draw_focus_hud(&mut self, state: &UiSnapshot) {
        self.fill_rect(34, 72, 172, 68, C_DARK);
        self.rect_outline(34, 72, 172, 68, C_ACC);
        self.rect_outline(35, 73, 170, 66, C_ACC);
        self.text(46, 82, state.hud_name.as_str(), C_ACC2, 1);
        self.text(46, 98, state.hud_val.as_str(), C_WHITE, 2);
        self.bar(46, 120, 148, 10, state.hud_norm, C_ACC);
        let tx = 46 + (state.hud_def.clamp(0.0, 1.0) * 147.0) as i32;
        self.fill_rect(tx, 118, 2, 14, C_WHITE);
    }

    /// Encode one 8-row strip (`y..y+8`) into big-endian RGB565 bytes for `fm1::display`.
    /// Returns `true` if any row in the strip changed since the last flush!
    pub fn encode_strip_if_dirty(&mut self, y: usize, palette_idx: u8, out: &mut [u8]) -> bool {
        let pal = &PALETTES[(palette_idx as usize) % PALETTES.len()];
        let h = 8.min(SCREEN_H.saturating_sub(y));
        let mut dirty = false;
        let mut hashes = [0u32; 8];
        for (r, slot) in hashes.iter_mut().enumerate().take(h) {
            let row = y + r;
            let start = row * FB_STRIDE;
            let mut hash = 2_166_136_261_u32;
            for &packed in &self.fb[start..start + FB_STRIDE] {
                hash = (hash ^ u32::from(packed)).wrapping_mul(16_777_619);
            }
            *slot = hash;
            if hash != self.row_hash[row] {
                dirty = true;
            }
        }
        if !dirty {
            return false;
        }
        for (r, &hash) in hashes.iter().enumerate().take(h) {
            self.row_hash[y + r] = hash;
            let start = (y + r) * FB_STRIDE;
            for bx in 0..FB_STRIDE {
                let packed = self.fb[start + bx];
                let c0 = pal[(packed & 0x0F) as usize];
                let c1 = pal[(packed >> 4) as usize];
                let o = (r * SCREEN_W + bx * 2) * 2;
                out[o] = (c0 >> 8) as u8;
                out[o + 1] = c0 as u8;
                out[o + 2] = (c1 >> 8) as u8;
                out[o + 3] = c1 as u8;
            }
        }
        true
    }
}

impl Default for TonaGfx {
    fn default() -> Self {
        Self::new()
    }
}
