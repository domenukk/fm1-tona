//! Fast 240×240 8-bit indexed Tona OLED renderer with per-row dirty hashing.
//! Converts ONLY changed 8-row strips into big-endian RGB565 bytes for `fm1`'s ST7789 DMA.

#![forbid(unsafe_code)]

use crate::math::MathTables;
use crate::types::*;
use crate::ui::fmt_u32;

// Color indices into the 16-entry active theme palette
pub const C_BG: u8 = 0; // warm-slate OLED chrome background
pub const C_PANEL: u8 = 1; // raised card / meter well
pub const C_GRID: u8 = 2; // subtle border / divider
pub const C_MUTED: u8 = 3; // dim labels
pub const C_TEXT: u8 = 4; // crisp off-white primary text
pub const C_WHITE: u8 = 5; // bright white accent / playhead
pub const C_ACC: u8 = 6; // primary theme accent (Amber / Cyan / Emerald)
pub const C_ACC_DIM: u8 = 7; // dim accent fill
pub const C_ACC2: u8 = 8; // secondary highlight
pub const C_GREEN: u8 = 9; // active / play / safe CPU
pub const C_RED: u8 = 10; // rec / mute / hot CPU
pub const C_AMBER: u8 = 11; // warning / P-lock / swing
pub const C_BLUE: u8 = 12; // scope / filter
pub const C_PURPLE: u8 = 13; // macro / mod
pub const C_DARK: u8 = 14; // deep slot recess
pub const C_BORDER: u8 = 15; // stage-lock / focus ring

const fn rgb565(r: u8, g: u8, b: u8) -> u16 {
    (((r as u16) >> 3) << 11) | (((g as u16) >> 2) << 5) | ((b as u16) >> 3)
}

pub const PALETTES: [[u16; 16]; 3] = [
    // 0: TONA AMBER (matching rp2350_sampler_firmware warm-slate OLED chrome)
    [
        rgb565(18, 17, 20),    // BG
        rgb565(30, 29, 34),    // PANEL
        rgb565(56, 54, 62),    // GRID
        rgb565(138, 134, 142), // MUTED
        rgb565(235, 232, 224), // TEXT
        rgb565(255, 255, 255), // WHITE
        rgb565(245, 170, 56),  // ACC (Amber-Gold)
        rgb565(112, 74, 24),   // ACC_DIM
        rgb565(82, 210, 228),  // ACC2 (Ice-Cyan)
        rgb565(74, 212, 128),  // GREEN
        rgb565(242, 82, 82),   // RED
        rgb565(245, 185, 62),  // AMBER
        rgb565(96, 178, 255),  // BLUE
        rgb565(186, 120, 255), // PURPLE
        rgb565(12, 12, 15),    // DARK
        rgb565(255, 128, 36),  // BORDER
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
    [0x00, 0x00, 0x00, 0x00, 0x00], // ' '
    [0x00, 0x00, 0x5F, 0x00, 0x00], // '!'
    [0x00, 0x07, 0x00, 0x07, 0x00], // '"'
    [0x14, 0x7F, 0x14, 0x7F, 0x14], // '#'
    [0x24, 0x2A, 0x7F, 0x2A, 0x12], // '$'
    [0x23, 0x13, 0x08, 0x64, 0x62], // '%'
    [0x36, 0x49, 0x55, 0x22, 0x50], // '&'
    [0x00, 0x05, 0x03, 0x00, 0x00], // '\''
    [0x00, 0x1C, 0x22, 0x41, 0x00], // '('
    [0x00, 0x41, 0x22, 0x1C, 0x00], // ')'
    [0x14, 0x08, 0x3E, 0x08, 0x14], // '*'
    [0x08, 0x08, 0x3E, 0x08, 0x08], // '+'
    [0x00, 0x50, 0x30, 0x00, 0x00], // ','
    [0x08, 0x08, 0x08, 0x08, 0x08], // '-'
    [0x00, 0x60, 0x60, 0x00, 0x00], // '.'
    [0x20, 0x10, 0x08, 0x04, 0x02], // '/'
    [0x3E, 0x51, 0x49, 0x45, 0x3E], // '0'
    [0x00, 0x42, 0x7F, 0x40, 0x00], // '1'
    [0x42, 0x61, 0x51, 0x49, 0x46], // '2'
    [0x21, 0x41, 0x45, 0x4B, 0x31], // '3'
    [0x18, 0x14, 0x12, 0x7F, 0x10], // '4'
    [0x27, 0x45, 0x45, 0x45, 0x39], // '5'
    [0x3C, 0x4A, 0x49, 0x49, 0x30], // '6'
    [0x01, 0x71, 0x09, 0x05, 0x03], // '7'
    [0x36, 0x49, 0x49, 0x49, 0x36], // '8'
    [0x06, 0x49, 0x49, 0x29, 0x1E], // '9'
    [0x00, 0x36, 0x36, 0x00, 0x00], // ':'
    [0x00, 0x56, 0x36, 0x00, 0x00], // ';'
    [0x08, 0x14, 0x22, 0x41, 0x00], // '<'
    [0x14, 0x14, 0x14, 0x14, 0x14], // '='
    [0x00, 0x41, 0x22, 0x14, 0x08], // '>'
    [0x02, 0x01, 0x51, 0x09, 0x06], // '?'
    [0x32, 0x49, 0x79, 0x41, 0x3E], // '@'
    [0x7E, 0x11, 0x11, 0x11, 0x7E], // 'A'
    [0x7F, 0x49, 0x49, 0x49, 0x36], // 'B'
    [0x3E, 0x41, 0x41, 0x41, 0x22], // 'C'
    [0x7F, 0x41, 0x41, 0x22, 0x1C], // 'D'
    [0x7F, 0x49, 0x49, 0x49, 0x41], // 'E'
    [0x7F, 0x09, 0x09, 0x09, 0x01], // 'F'
    [0x3E, 0x41, 0x49, 0x49, 0x7A], // 'G'
    [0x7F, 0x08, 0x08, 0x08, 0x7F], // 'H'
    [0x00, 0x41, 0x7F, 0x41, 0x00], // 'I'
    [0x20, 0x40, 0x41, 0x3F, 0x01], // 'J'
    [0x7F, 0x08, 0x14, 0x22, 0x41], // 'K'
    [0x7F, 0x40, 0x40, 0x40, 0x40], // 'L'
    [0x7F, 0x02, 0x0C, 0x02, 0x7F], // 'M'
    [0x7F, 0x04, 0x08, 0x10, 0x7F], // 'N'
    [0x3E, 0x41, 0x41, 0x41, 0x3E], // 'O'
    [0x7F, 0x09, 0x09, 0x09, 0x06], // 'P'
    [0x3E, 0x41, 0x51, 0x21, 0x5E], // 'Q'
    [0x7F, 0x09, 0x19, 0x29, 0x46], // 'R'
    [0x46, 0x49, 0x49, 0x49, 0x31], // 'S'
    [0x01, 0x01, 0x7F, 0x01, 0x01], // 'T'
    [0x3F, 0x40, 0x40, 0x40, 0x3F], // 'U'
    [0x1F, 0x20, 0x40, 0x20, 0x1F], // 'V'
    [0x3F, 0x40, 0x38, 0x40, 0x3F], // 'W'
    [0x63, 0x14, 0x08, 0x14, 0x63], // 'X'
    [0x07, 0x08, 0x70, 0x08, 0x07], // 'Y'
    [0x61, 0x51, 0x49, 0x45, 0x43], // 'Z'
    [0x00, 0x7F, 0x41, 0x41, 0x00], // '['
    [0x02, 0x04, 0x08, 0x10, 0x20], // '\\'
    [0x00, 0x41, 0x41, 0x7F, 0x00], // ']'
    [0x04, 0x02, 0x01, 0x02, 0x04], // '^'
    [0x40, 0x40, 0x40, 0x40, 0x40], // '_'
];

/// 8×8 1-bit icon, one byte per row, bit 7 = leftmost pixel. Drawn at 2× (16 px) or 3×.
pub type Icon = [u8; 8];

/// `(x, y, w, h)` in pixels.
type Rect = (i32, i32, i32, i32);

pub const IC_PLAY: Icon = [0x60, 0x78, 0x7E, 0x7F, 0x7F, 0x7E, 0x78, 0x60];
pub const IC_STOP: Icon = [0x00, 0x7E, 0x7E, 0x7E, 0x7E, 0x7E, 0x7E, 0x00];
pub const IC_REC: Icon = [0x3C, 0x7E, 0xFF, 0xFF, 0xFF, 0xFF, 0x7E, 0x3C];
pub const IC_SAMPLE: Icon = [0x80, 0xA0, 0xA8, 0xAA, 0xAA, 0xA8, 0xA0, 0x80];
pub const IC_SLICE: Icon = [0x10, 0x10, 0x99, 0xDB, 0xDB, 0x99, 0x10, 0x10];
pub const IC_SAW: Icon = [0x00, 0x00, 0x11, 0x33, 0x55, 0x99, 0x00, 0x00];
pub const IC_POLY: Icon = [0x3F, 0x21, 0x21, 0x21, 0x21, 0xE7, 0xE7, 0x00];
pub const IC_BELL: Icon = [0x18, 0x3C, 0x3C, 0x7E, 0x7E, 0xFF, 0x00, 0x18];
pub const IC_WTBL: Icon = [0x60, 0x92, 0x0C, 0x00, 0x60, 0x92, 0x0C, 0x00];
pub const IC_MOON: Icon = [0x3C, 0x70, 0xE0, 0xE0, 0xE0, 0xE0, 0x70, 0x3C];
pub const IC_DRUM: Icon = [0x3C, 0x42, 0x7E, 0xA5, 0xA5, 0xA5, 0x42, 0x3C];
pub const IC_ADD: Icon = [0x80, 0x80, 0xA0, 0xA0, 0xA8, 0xAA, 0xAA, 0xFF];
pub const IC_FORK: Icon = [0x42, 0x42, 0x42, 0x42, 0x3C, 0x18, 0x18, 0x18];
pub const IC_PIPE: Icon = [0x00, 0xFF, 0x81, 0xA5, 0x81, 0xFF, 0x00, 0x00];
pub const IC_GRAIN: Icon = [0x44, 0x11, 0x84, 0x20, 0x0A, 0x40, 0x12, 0x80];
pub const IC_NOTE: Icon = [0x0C, 0x0A, 0x09, 0x08, 0x08, 0x78, 0xF8, 0x70];
pub const IC_KEYS: Icon = [0xFF, 0xDB, 0xDB, 0xDB, 0x91, 0x91, 0x91, 0xFF];
pub const IC_KEY: Icon = [0x3C, 0x24, 0x24, 0x24, 0x24, 0x24, 0x24, 0x3C];
pub const IC_BKEY: Icon = [0x3C, 0x3C, 0x3C, 0x3C, 0x3C, 0x3C, 0x00, 0x00];
pub const IC_PRESS: Icon = [0x18, 0x18, 0x18, 0x7E, 0x3C, 0x18, 0x00, 0xFF];
pub const IC_KNOB: Icon = [0x3C, 0x46, 0x89, 0x91, 0x81, 0x81, 0x42, 0x3C];
pub const IC_MUTE: Icon = [0x10, 0x30, 0xF5, 0xF2, 0xF5, 0x30, 0x10, 0x00];
pub const IC_SPEAKER: Icon = [0x10, 0x34, 0xF2, 0xF2, 0xF2, 0x34, 0x10, 0x00];
pub const IC_SOLO: Icon = [0x3C, 0x42, 0x81, 0x81, 0xE7, 0xE7, 0xE7, 0x66];
pub const IC_DICE: Icon = [0x7E, 0x81, 0xA5, 0x81, 0xA5, 0x81, 0x7E, 0x00];
pub const IC_DICE_S: Icon = [0x7E, 0x42, 0x5A, 0x5A, 0x42, 0x7E, 0x00, 0x00];
pub const IC_FLOPPY: Icon = [0xFE, 0xA5, 0xBD, 0x81, 0xBD, 0xA5, 0xBD, 0xFF];
pub const IC_LOAD: Icon = [0x70, 0x8F, 0x81, 0x81, 0x81, 0x81, 0xFF, 0x00];
pub const IC_ARP: Icon = [0x03, 0x03, 0x0C, 0x0C, 0x30, 0x30, 0xC0, 0xC0];
pub const IC_SPARKLE: Icon = [0x10, 0x10, 0x38, 0xFE, 0x38, 0x10, 0x10, 0x00];
pub const IC_REV: Icon = [0x18, 0x24, 0x42, 0x99, 0xA5, 0xA5, 0xA5, 0xA5];
pub const IC_DLY: Icon = [0x00, 0x00, 0xC0, 0xDA, 0xDA, 0xC0, 0x00, 0x00];
pub const IC_CHORUS: Icon = [0x00, 0x66, 0x99, 0x00, 0x66, 0x99, 0x00, 0x00];
pub const IC_SINE: Icon = [0x00, 0x60, 0x90, 0x90, 0x09, 0x09, 0x06, 0x00];
pub const IC_TAPE: Icon = [0x00, 0xFF, 0x81, 0xA5, 0xDB, 0xA5, 0xFF, 0x00];
pub const IC_LOOP: Icon = [0x3C, 0x42, 0x81, 0x81, 0x8F, 0x46, 0x34, 0x00];
pub const IC_BAT: Icon = [0x00, 0xFE, 0x83, 0xBB, 0xBB, 0x83, 0xFE, 0x00];
pub const IC_BAT_LOW: Icon = [0x00, 0xFE, 0x83, 0xA3, 0xA3, 0x83, 0xFE, 0x00];
pub const IC_WARN: Icon = [0x18, 0x18, 0x18, 0x18, 0x18, 0x00, 0x18, 0x18];

/// Engine icons, same order as [`ENGINE_SHORT`].
pub const ENGINE_ICONS: [&Icon; NENGINES] = [
    &IC_SAMPLE, &IC_SLICE, &IC_SAW, &IC_POLY, &IC_BELL, &IC_WTBL, &IC_MOON, &IC_DRUM, &IC_ADD,
    &IC_FORK, &IC_PIPE, &IC_GRAIN,
];

/// Layout for the real 1.54" panel: header bar, body, one footer pill.
const HEADER_H: i32 = 26;
const BODY_Y: i32 = 30;
/// First row below the track chips.
const GRID_Y: i32 = 64;
const FOOTER_Y: i32 = 212;

/// Pixel width of `s` at `scale` (5×7 font, 1-column gap).
fn text_w(s: &str, scale: i32) -> i32 {
    let n = s.len() as i32;
    if n == 0 { 0 } else { n * 6 * scale - scale }
}

/// `+5` / `-12` style signed number.
fn signed_str(v: i32, b: &mut [u8]) -> usize {
    b[0] = if v < 0 { b'-' } else { b'+' };
    fmt_u32(v.unsigned_abs(), &mut b[1..]) + 1
}

/// FM ratio as `0.5X`, `1.5X`, `3X`.
fn ratio_str(r: f32, b: &mut [u8; 8]) -> usize {
    let whole = r as u32;
    let mut n = fmt_u32(whole, b);
    if r - whole as f32 > 0.1 {
        b[n..n + 2].copy_from_slice(b".5");
        n += 2;
    }
    b[n] = b'X';
    n + 1
}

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
    ///
    /// Sized for the real 1.54" panel: every readable word uses the 2× font (or bigger),
    /// 1× text only appears as a colored tag next to an icon, and each screen shows a few
    /// big shapes instead of dense rows. Layout mirrors the stock UI: header, body, one pill.
    pub fn render_snapshot(&mut self, state: &UiSnapshot, math: &MathTables, now_ms: u32) {
        self.clear(C_BG);
        self.draw_header(state, now_ms);

        match state.screen {
            Screen::Home => self.draw_home(state, now_ms),
            Screen::Session => self.draw_session(state, now_ms),
            Screen::Song => self.draw_song(state, now_ms),
            Screen::Seq => self.draw_seq(state),
            Screen::Euclid => self.draw_euclid(state, math),
            Screen::Env => self.draw_env(state, false),
            Screen::FltEnv => self.draw_env(state, true),
            Screen::Lfo => self.draw_lfo(state, math, now_ms),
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

        if state.shift_held {
            self.draw_shift_overlay();
        }
        self.draw_footer(state, now_ms);

        if now_ms < state.hud_until_ms {
            self.draw_focus_hud(state);
        }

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

    // ---------------------------------------------------------------- primitives

    /// Draw an 8×8 1-bit icon (bit 7 = leftmost pixel) at `scale`.
    pub fn icon(&mut self, x: i32, y: i32, ic: &Icon, c: u8, scale: i32) {
        for (row, &bits) in ic.iter().enumerate() {
            for col in 0..8 {
                if bits & (0x80 >> col) != 0 {
                    self.fill_rect(x + col * scale, y + row as i32 * scale, scale, scale, c);
                }
            }
        }
    }

    /// Filled box with 2-pixel rounded corners (cheap "pill" look).
    pub fn pill(&mut self, x: i32, y: i32, w: i32, h: i32, c: u8) {
        self.fill_rect(x + 2, y, w - 4, h, c);
        self.fill_rect(x + 1, y + 1, 1, h - 2, c);
        self.fill_rect(x, y + 2, 1, h - 4, c);
        self.fill_rect(x + w - 2, y + 1, 1, h - 2, c);
        self.fill_rect(x + w - 1, y + 2, 1, h - 4, c);
    }

    /// Centered text inside `[x, x + w)`.
    fn text_center(&mut self, x: i32, w: i32, y: i32, s: &str, c: u8, scale: i32) {
        self.text(x + (w - text_w(s, scale)) / 2, y, s, c, scale);
    }

    /// Right-aligned text ending at `right`.
    fn text_right(&mut self, right: i32, y: i32, s: &str, c: u8, scale: i32) {
        self.text(right - text_w(s, scale), y, s, c, scale);
    }

    /// Screen title: icon + 2× word at the top of the body.
    fn title(&mut self, ic: &Icon, s: &str) {
        self.icon(6, BODY_Y + 2, ic, C_ACC, 2);
        self.text(28, BODY_Y + 3, s, C_WHITE, 2);
    }

    /// Card with a 2× name and a value bar (the universal "knob" widget).
    fn knob_card(&mut self, (x, y, w, h): Rect, name: &str, norm: f32, col: u8) {
        self.pill(x, y, w, h, C_PANEL);
        self.text(x + 6, y + 6, name, C_TEXT, 2);
        self.bar(x + 6, y + h - 16, w - 12, 10, norm, col);
    }

    /// Card with a 2× name and a big 3× value (for numbers that matter: ratio, semitones).
    fn value_card(&mut self, (x, y, w, h): Rect, name: &str, val: &str, col: u8) {
        self.pill(x, y, w, h, C_PANEL);
        self.text(x + 6, y + 6, name, C_TEXT, 2);
        let sc = if text_w(val, 3) <= w - 12 { 3 } else { 2 };
        self.text(x + 6, y + h - 8 - 7 * sc, val, col, sc);
    }

    // ---------------------------------------------------------------- chrome

    fn draw_header(&mut self, state: &UiSnapshot, now_ms: u32) {
        self.fill_rect(0, 0, 240, HEADER_H, C_PANEL);
        self.fill_rect(0, HEADER_H, 240, 1, C_GRID);

        // Transport: ● blinks while recording, ▶ green while playing, ■ when stopped.
        let blink = (now_ms / 400).is_multiple_of(2);
        if state.recording {
            if blink {
                self.icon(5, 5, &IC_REC, C_RED, 2);
            }
        } else if state.playing {
            self.icon(5, 5, &IC_PLAY, C_GREEN, 2);
        } else {
            self.icon(5, 5, &IC_STOP, C_MUTED, 2);
        }
        self.text_u32(28, 6, u32::from(state.bpm), C_TEXT, 2);

        // Current track: engine icon + track number.
        let tr = state.cur_track as usize;
        let eng = state.tracks[tr].engine as usize % NENGINES;
        self.icon(72, 5, ENGINE_ICONS[eng], C_ACC, 2);
        self.text_u32(92, 6, (tr + 1) as u32, C_WHITE, 2);

        // Scene name (blinks amber while a scene change is queued).
        let queued = state.queued_scene >= 0;
        let sc = if queued {
            state.queued_scene as usize
        } else {
            state.scene_idx as usize
        };
        if !queued || blink {
            self.text_right(
                214,
                6,
                SCENE_NAMES[sc % NPATTERNS],
                if queued { C_AMBER } else { C_ACC2 },
                2,
            );
        }

        // One status icon: battery low > limiter > battery ok.
        if state.battery_low {
            self.icon(220, 5, &IC_BAT_LOW, C_RED, 2);
        } else if state.clip_guard {
            self.icon(220, 5, &IC_WARN, C_AMBER, 2);
        } else {
            self.icon(220, 5, &IC_BAT, C_MUTED, 2);
        }
    }

    fn draw_footer(&mut self, state: &UiSnapshot, now_ms: u32) {
        let (x, y, w, h) = (4, FOOTER_Y, 232, 26);
        if now_ms < state.toast_until_ms {
            self.pill(x, y, w, h, C_ACC);
            let s = state.toast.as_str();
            let sc = if text_w(s, 2) <= w - 8 { 2 } else { 1 };
            self.text_center(x, w, y + 13 - (7 * sc) / 2, s, C_DARK, sc);
            return;
        }
        if state.shift_held {
            self.pill(x, y, w, h, C_ACC_DIM);
            self.text_center(x, w, y + 6, "GLO + BUTTON", C_WHITE, 2);
            return;
        }
        let tr = state.cur_track as usize;
        let mut bg = C_PANEL;
        let hints: &[(&Icon, &str)] = match state.screen {
            Screen::Home => &[(&IC_KNOB, "TWEAK"), (&IC_KEYS, "PLAY")],
            Screen::Seq if state.held_step_key >= 0 => {
                bg = C_PURPLE;
                &[(&IC_KNOB, "LOCK"), (&IC_NOTE, "NOTE")]
            }
            Screen::Seq => &[(&IC_KEY, "STEP"), (&IC_PRESS, "LOCK")],
            Screen::Euclid => &[(&IC_KNOB, "SHAPE"), (&IC_BKEY, "TRACK")],
            Screen::Perform => &[(&IC_KEY, "FX"), (&IC_BKEY, "KILL")],
            Screen::Mixer => &[(&IC_MUTE, "1-8"), (&IC_SOLO, "9-16")],
            Screen::Session => &[(&IC_KEY, "SCENE"), (&IC_MUTE, "MUTE")],
            Screen::Song => &[(&IC_KEY, "SLOT"), (&IC_KNOB, "SCENE")],
            Screen::Edit => &[(&IC_BKEY, "PAGES")],
            Screen::Save => &[(&IC_KEY, "1-5")],
            Screen::Mutate => &[(&IC_DICE, "1-7")],
            _ => &[(&IC_KNOB, "TWEAK")],
        };
        self.pill(x, y, w, h, bg);
        let mut hx = x + 8;
        for &(ic, s) in hints {
            self.icon(hx, y + 5, ic, C_ACC, 2);
            self.text(hx + 20, y + 6, s, C_TEXT, 2);
            hx += 20 + text_w(s, 2) + 14;
        }

        // Right side: page dots, or the MONO/POLY badge on EDIT.
        let pages = match state.screen {
            Screen::Seq => {
                let len = (state.tracks[tr].step_len as usize).clamp(1, MAX_STEPS);
                Some((len.div_ceil(16) as u8, state.seq_page))
            }
            Screen::Home => Some((2, state.tracks[tr].knob_page)),
            Screen::Edit if state.edit_sec == EditSection::Global => None,
            Screen::FxSends => Some((2, state.fx_page)),
            Screen::Master => Some((2, state.master_page)),
            _ => None,
        };
        if state.screen == Screen::Edit {
            let t = &state.tracks[tr];
            let (lbl, c) = if is_drum_engine(t.engine) {
                ("KIT", C_MUTED)
            } else if t.mono != 0 {
                ("MONO", C_AMBER)
            } else {
                ("POLY", C_GREEN)
            };
            let bw = text_w(lbl, 2) + 12;
            self.pill(x + w - bw - 3, y + 3, bw, h - 6, c);
            self.text_center(x + w - bw - 3, bw, y + 6, lbl, C_DARK, 2);
            if state.edit_sec == EditSection::Global {
                self.page_dots(x + w - bw - 10, y, 2, state.edit_page);
            }
        } else if let Some((n, cur)) = pages {
            self.page_dots(x + w - 6, y, n, cur);
        }
    }

    /// `n` page dots right-aligned at `right`; the current one is a wide accent pill.
    fn page_dots(&mut self, right: i32, y: i32, n: u8, cur: u8) {
        if n < 2 {
            return;
        }
        let mut px = right;
        for i in (0..n).rev() {
            let wide = i == cur;
            let dw = if wide { 14 } else { 6 };
            px -= dw;
            self.pill(px, y + 10, dw, 6, if wide { C_ACC } else { C_GRID });
            px -= 4;
        }
    }

    /// Track chips for screens where black keys 1-8 pick tracks: the chip shows the
    /// black key's printed legend (`OP1`..`GLO`) and the engine icon.
    fn draw_track_chips(&mut self, state: &UiSnapshot) {
        let y = BODY_Y;
        for i in 0..NTRACKS {
            let x = 2 + (i as i32) * 30;
            let t = &state.tracks[i];
            let sel = state.cur_track as usize == i;
            self.pill(x, y, 28, 31, if sel { C_ACC_DIM } else { C_PANEL });
            if t.solo != 0 {
                self.rect_outline(x, y, 28, 31, C_AMBER);
            } else if sel {
                self.rect_outline(x, y, 28, 31, C_ACC);
            }
            self.text_center(
                x,
                28,
                y + 3,
                BLACK_KEY_LABELS[i],
                if sel { C_WHITE } else { C_MUTED },
                1,
            );
            let ic = ENGINE_ICONS[t.engine as usize % NENGINES];
            let fg = if t.mute != 0 {
                C_MUTED
            } else if sel {
                C_WHITE
            } else {
                C_TEXT
            };
            self.icon(x + 6, y + 12, ic, fg, 2);
            if t.mute != 0 {
                self.line(x + 4, y + 29, x + 24, y + 11, C_RED);
                self.line(x + 5, y + 29, x + 25, y + 11, C_RED);
            } else {
                let lw = (t.level.clamp(0.0, 1.0) * 24.0) as i32;
                if lw > 0 {
                    self.fill_rect(x + 2, y + 29, lw, 2, C_GREEN);
                }
            }
        }
    }

    // ---------------------------------------------------------------- screens

    fn draw_home(&mut self, state: &UiSnapshot, now_ms: u32) {
        let tr = state.cur_track as usize;
        let t = &state.tracks[tr];

        // Mascot dances to the beat, engine name + preset next to it.
        self.draw_ape_mascot(6, BODY_Y + 6, 3, state, now_ms);
        self.text(
            62,
            BODY_Y + 6,
            ENGINE_NAMES[t.engine as usize % NENGINES],
            C_WHITE,
            2,
        );
        self.icon(62, BODY_Y + 26, &IC_NOTE, C_ACC2, 2);
        self.text_u32(82, BODY_Y + 27, u32::from(t.preset_idx) + 1, C_ACC2, 2);

        // Mini spectrum (top right) and scope band.
        for (b, &bin) in state.spec_bins.iter().enumerate() {
            let bx = 174 + (b as i32) * 4;
            let h = (i32::from(bin) * 40 / 46).min(40);
            if h > 0 {
                self.fill_rect(
                    bx,
                    BODY_Y + 46 - h,
                    3,
                    h,
                    if h > 30 { C_AMBER } else { C_ACC },
                );
            }
        }
        let (sy, sh) = (BODY_Y + 52, 34);
        self.pill(4, sy, 232, sh, C_DARK);
        let mid = sy + sh / 2;
        for i in 0..108 {
            let y0 = mid - i32::from(state.scope_buf[i]) * 15 / 44;
            let y1 = mid - i32::from(state.scope_buf[i + 1]) * 15 / 44;
            let x = 8 + (i as i32) * 2;
            self.line(
                x,
                y0.clamp(sy + 1, sy + sh - 2),
                x + 2,
                y1.clamp(sy + 1, sy + sh - 2),
                C_ACC2,
            );
        }

        // 4 knob cards (2×2) for KNOB1..4 on the active page.
        let base_p = (t.knob_page as usize) * 4;
        for k in 0..4 {
            let x = 4 + ((k % 2) as i32) * 118;
            let y = BODY_Y + 90 + ((k / 2) as i32) * 44;
            self.knob_card(
                (x, y, 114, 40),
                engine_param_name(t.engine, base_p + k),
                t.eng_p[base_p + k],
                C_ACC,
            );
        }
    }

    fn draw_seq(&mut self, state: &UiSnapshot) {
        self.draw_track_chips(state);
        let tr = state.cur_track as usize;
        let base = (state.seq_page as usize) * 16;
        let len = (state.tracks[tr].step_len as usize).clamp(1, MAX_STEPS);
        let ph = (state.cur_step as usize) % len;

        // 4×4 grid mirrors the 16 white keys. No numbers: beats are marked by brighter
        // frames, velocity is the fill height, the playhead pulses and hit steps "pop".
        for i in 0..16 {
            let si = (base + i).min(MAX_STEPS - 1);
            let cx = 4 + ((i % 4) as i32) * 58;
            let cy = GRID_Y + ((i / 4) as i32) * 36;
            let st = state.cur_steps[si];
            let on = st.active != 0;
            let is_ph = state.playing && ph == si;
            let in_len = si < len;
            if is_ph && on {
                self.pill(cx - 2, cy - 2, 60, 37, C_WHITE);
            }
            if state.held_step_key == i as i8 {
                self.pill(cx, cy, 56, 33, C_PURPLE);
            } else if on {
                let fill_c = if st.plock_mask != 0 { C_AMBER } else { C_ACC };
                self.pill(cx, cy, 56, 33, C_ACC_DIM);
                let vh = (i32::from(st.vel) * 31 / 127).clamp(6, 31);
                self.fill_rect(cx + 2, cy + 32 - vh, 52, vh, fill_c);
                if st.prob < 100 || st.cond != 0 {
                    self.icon(cx + 40, cy + 3, &IC_DICE_S, C_DARK, 1);
                }
            } else {
                self.pill(cx, cy, 56, 33, if in_len { C_PANEL } else { C_DARK });
                if i % 4 == 0 && in_len {
                    self.fill_rect(cx + 25, cy + 14, 6, 6, C_GRID);
                }
            }
            if is_ph && !on {
                let thick = if state.beat_led { 3 } else { 2 };
                for d in 0..thick {
                    self.rect_outline(cx + d, cy + d, 56 - 2 * d, 33 - 2 * d, C_WHITE);
                }
            }
        }
    }

    fn draw_euclid(&mut self, state: &UiSnapshot, math: &MathTables) {
        self.draw_track_chips(state);
        let t = &state.tracks[state.cur_track as usize];
        let steps = (t.euclid_steps as usize).clamp(1, MAX_STEPS);
        let pulses = (t.euclid_pulses as usize).min(steps);
        let (cx, cy, r) = (120, 120, 50.0);
        for i in 0..steps {
            let ang = (i as f32) / (steps as f32) - 0.25;
            let px = cx + (math.cos01(ang) * r) as i32;
            let py = cy + (math.sin01(ang) * r) as i32;
            let hit = state.cur_steps[i].active != 0;
            let hi = state.playing && i == (state.cur_step as usize) % steps;
            let sz = if hi {
                11
            } else if hit {
                9
            } else {
                5
            };
            self.pill(
                px - sz / 2,
                py - sz / 2,
                sz,
                sz,
                if hi {
                    C_WHITE
                } else if hit {
                    C_ACC
                } else {
                    C_GRID
                },
            );
        }
        let mut b = [0u8; 8];
        let mut n = fmt_u32(pulses as u32, &mut b);
        b[n] = b'/';
        n += 1;
        n += fmt_u32(steps as u32, &mut b[n..]);
        self.text_center(
            0,
            240,
            cy - 7,
            core::str::from_utf8(&b[..n]).unwrap_or(""),
            C_WHITE,
            2,
        );
        self.text(6, 186, "ROT", C_MUTED, 2);
        self.text_u32(46, 186, u32::from(t.euclid_rot), C_AMBER, 2);
        let mut vb = [0u8; 4];
        let vn = fmt_u32(u32::from(t.euclid_vel), &mut vb);
        self.text_right(
            234,
            186,
            core::str::from_utf8(&vb[..vn]).unwrap_or(""),
            C_GREEN,
            2,
        );
        self.text_right(
            234 - text_w(core::str::from_utf8(&vb[..vn]).unwrap_or(""), 2) - 12,
            186,
            "VEL",
            C_MUTED,
            2,
        );
    }

    fn draw_env(&mut self, state: &UiSnapshot, flt: bool) {
        let t = &state.tracks[state.cur_track as usize];
        self.title(&IC_KNOB, if flt { "FILTER ENV" } else { "AMP ENV" });
        let (gx, gy, gw, gh) = (4, BODY_Y + 24, 232, 92);
        self.pill(gx, gy, gw, gh, C_DARK);
        let (a, d, s, r) = if flt {
            (t.flt_a, t.flt_d, t.flt_s, t.flt_r)
        } else {
            (t.amp_a, t.amp_d, t.amp_s, t.amp_r)
        };
        let x0 = gx + 8;
        let yb = gy + gh - 8;
        let ytop = gy + 8;
        let x1 = x0 + (a * 50.0) as i32 + 6;
        let x2 = x1 + (d * 50.0) as i32 + 6;
        let xs = x2 + 40;
        let x3 = (xs + (r * 50.0) as i32 + 6).min(gx + gw - 8);
        let ys = yb - (s * (yb - ytop) as f32) as i32;
        let col = if flt { C_ACC2 } else { C_ACC };
        for o in 0..2 {
            self.line(x0, yb - o, x1, ytop - o, col);
            self.line(x1, ytop - o, x2, ys - o, col);
            self.line(x2, ys - o, xs, ys - o, col);
            self.line(xs, ys - o, x3, yb - o, col);
        }
        for &(px, py) in &[(x1, ytop), (x2, ys), (xs, ys)] {
            self.pill(px - 3, py - 3, 7, 7, C_WHITE);
        }
        let cols: [(&str, f32, u8); 4] = if flt {
            [
                ("A", t.flt_a, C_ACC2),
                ("D", t.flt_d, C_ACC2),
                ("AMT", (t.flt_depth + 1.0) * 0.5, C_AMBER),
                ("", 0.0, 0),
            ]
        } else {
            [
                ("A", t.amp_a, C_ACC),
                ("D", t.amp_d, C_ACC),
                ("S", t.amp_s, C_ACC),
                ("R", t.amp_r, C_ACC),
            ]
        };
        for (i, &(lbl, v, c)) in cols.iter().enumerate() {
            let x = 4 + (i as i32) * 58;
            let y = BODY_Y + 124;
            if lbl.is_empty() {
                self.pill(x, y, 56, 50, C_PANEL);
                self.text_center(
                    x,
                    56,
                    y + 18,
                    FLT_NAMES[(t.filter_type as usize) % 4],
                    C_WHITE,
                    2,
                );
                continue;
            }
            self.pill(x, y, 56, 50, C_PANEL);
            self.text_center(x, 56, y + 6, lbl, C_TEXT, 2);
            self.bar(x + 5, y + 32, 46, 10, v, c);
        }
    }

    fn draw_lfo(&mut self, state: &UiSnapshot, math: &MathTables, now_ms: u32) {
        let t = &state.tracks[state.cur_track as usize];
        self.title(&IC_SINE, "LFO");
        self.text_right(
            234,
            BODY_Y + 3,
            MOD_NAMES[(t.lfo_target as usize) % 6],
            C_ACC2,
            2,
        );
        let (gx, gy, gw, gh) = (4, BODY_Y + 24, 232, 92);
        self.pill(gx, gy, gw, gh, C_DARK);
        let mid = gy + gh / 2;
        let amp = 10.0 + t.lfo_depth * 30.0;
        let shape = |p: f32, i: i32| match t.lfo_shape {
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
            _ => math.sin01(((i / 18) as f32) * 0.37),
        };
        let mut prev = mid;
        for i in 0..216 {
            let raw = (i as f32) / 108.0;
            let p = if raw >= 1.0 { raw - 1.0 } else { raw };
            let y = mid - (shape(p, i) * amp) as i32;
            if i > 0 {
                self.line(11 + i, prev, 12 + i, y, C_PURPLE);
                self.line(11 + i, prev + 1, 12 + i, y + 1, C_PURPLE);
            }
            prev = y;
        }
        // Animated "ball" riding the wave at the LFO rate.
        let hz = 0.1 + t.lfo_rate * t.lfo_rate * 8.0;
        let cycles = (now_ms as f32) * 0.0005 * hz; // half-cycles: wave shows 2 periods
        let ph = (cycles - (cycles as u32) as f32) * 2.0; // no float `%` (pulls in libm fmodf)
        let bi = (ph * 108.0) as i32;
        let pb = if ph >= 1.0 { ph - 1.0 } else { ph };
        let by = mid - (shape(pb, bi) * amp) as i32;
        self.pill(10 + bi, by - 4, 9, 9, C_WHITE);

        let y = BODY_Y + 124;
        let cards: [(&str, f32); 2] = [("RATE", t.lfo_rate), ("AMT", t.lfo_depth)];
        for (i, &(n, v)) in cards.iter().enumerate() {
            self.knob_card((4 + (i as i32) * 78, y, 74, 50), n, v, C_PURPLE);
        }
        self.pill(160, y, 76, 50, C_PANEL);
        self.text_center(
            160,
            76,
            y + 18,
            LFO_NAMES[(t.lfo_shape as usize) % 5],
            C_WHITE,
            2,
        );
    }

    fn draw_macro_xy(&mut self, state: &UiSnapshot) {
        let t = &state.tracks[state.cur_track as usize];
        let (px0, py0, sz) = (4, BODY_Y + 4, 150);
        self.pill(px0, py0, sz, sz, C_DARK);
        self.rect_outline(px0, py0, sz, sz, C_PURPLE);
        self.fill_rect(px0 + 1, py0 + sz / 2, sz - 2, 1, C_GRID);
        self.fill_rect(px0 + sz / 2, py0 + 1, 1, sz - 2, C_GRID);
        let px = px0 + 6 + (t.macro_x * (sz - 12) as f32) as i32;
        let py = py0 + sz - 6 - (t.macro_y * (sz - 12) as f32) as i32;
        self.pill(px - 7, py - 7, 15, 15, C_PURPLE);
        self.pill(px - 3, py - 3, 7, 7, C_WHITE);

        let rx = 160;
        self.text(rx, BODY_Y + 6, "X", C_MUTED, 2);
        self.text(
            rx,
            BODY_Y + 24,
            MOD_NAMES[(t.macro_x_tgt as usize) % 6],
            C_ACC2,
            2,
        );
        self.text(rx, BODY_Y + 50, "Y", C_MUTED, 2);
        self.text(
            rx,
            BODY_Y + 68,
            MOD_NAMES[(t.macro_y_tgt as usize) % 6],
            C_PURPLE,
            2,
        );
        self.icon(rx, BODY_Y + 96, &IC_PRESS, C_AMBER, 2);
        self.bar(
            rx + 20,
            BODY_Y + 99,
            56,
            10,
            f32::from(t.aftertouch) / 127.0,
            C_AMBER,
        );
        let mode = match t.macro_mode {
            2 => "PRESS",
            1 => "SPRNG",
            _ => "LATCH",
        };
        self.text(rx, BODY_Y + 124, mode, C_GREEN, 2);
    }

    fn draw_arp(&mut self, state: &UiSnapshot) {
        let a = &state.arp;
        self.title(&IC_ARP, "ARP");
        self.pill(
            170,
            BODY_Y + 1,
            64,
            18,
            if a.on { C_GREEN } else { C_PANEL },
        );
        self.text_center(
            170,
            64,
            BODY_Y + 3,
            if a.on { "ON" } else { "OFF" },
            if a.on { C_DARK } else { C_MUTED },
            2,
        );

        const RN: [&str; 4] = ["1/4", "1/8", "1/16", "1/32"];
        let mut ob = [0u8; 4];
        let on = fmt_u32(u32::from(a.octaves), &mut ob);
        let mut gb = [0u8; 6];
        let mut gn = fmt_u32(u32::from(a.gate), &mut gb);
        gb[gn] = b'%';
        gn += 1;
        let vals = [
            ("MODE", ARP_NAMES[(a.mode as usize) % 5], C_ACC),
            ("RATE", RN[(a.rate as usize) % 4], C_ACC2),
            (
                "OCT",
                core::str::from_utf8(&ob[..on]).unwrap_or(""),
                C_AMBER,
            ),
            (
                "GATE",
                core::str::from_utf8(&gb[..gn]).unwrap_or(""),
                C_GREEN,
            ),
        ];
        for (i, &(n, v, c)) in vals.iter().enumerate() {
            let x = 4 + ((i % 2) as i32) * 118;
            let y = BODY_Y + 24 + ((i / 2) as i32) * 50;
            self.pill(x, y, 114, 46, C_PANEL);
            self.text(x + 6, y + 5, n, C_MUTED, 2);
            self.text(x + 6, y + 25, v, c, 2);
        }

        let y = BODY_Y + 126;
        self.pill(4, y, 232, 48, C_DARK);
        if state.held_notes_mask == 0 {
            self.icon(30, y + 16, &IC_KEYS, C_MUTED, 2);
            self.text(54, y + 17, "HOLD KEYS", C_MUTED, 2);
        } else {
            for k in 0..27u8 {
                let lit = (state.held_notes_mask & (1 << k)) != 0;
                self.pill(
                    10 + (k as i32) * 8,
                    y + 12,
                    6,
                    24,
                    if lit { C_ACC } else { C_PANEL },
                );
            }
        }
    }

    fn draw_fx_sends(&mut self, state: &UiSnapshot) {
        self.title(
            &IC_SPARKLE,
            if state.fx_page == 0 { "FX" } else { "FX TAIL" },
        );
        let fx = &state.fx;
        let rows: [(&Icon, &str, f32, u8); 4] = if state.fx_page == 0 {
            [
                (&IC_REV, "REVERB", f32::from(fx.rev_mix) * 0.01, C_ACC2),
                (&IC_DLY, "DELAY", f32::from(fx.dly_mix) * 0.01, C_ACC),
                (&IC_CHORUS, "CHORUS", f32::from(fx.cho_mix) * 0.01, C_PURPLE),
                (
                    &IC_DLY,
                    DLY_TIME_NAMES[(fx.dly_time as usize) % 4],
                    f32::from(fx.dly_time) / 3.0,
                    C_AMBER,
                ),
            ]
        } else {
            [
                (&IC_REV, "DECAY", f32::from(fx.rev_decay) * 0.01, C_ACC2),
                (&IC_REV, "DAMP", f32::from(fx.rev_damp) * 0.01, C_BLUE),
                (&IC_DLY, "FDBK", f32::from(fx.dly_fb) / 88.0, C_AMBER),
                (&IC_KNOB, "TONE", state.master.lpf_hz / 20_000.0, C_GREEN),
            ]
        };
        for (i, &(ic, n, v, c)) in rows.iter().enumerate() {
            let y = BODY_Y + 24 + (i as i32) * 38;
            self.pill(4, y, 232, 34, C_PANEL);
            self.icon(10, y + 9, ic, c, 2);
            self.text(32, y + 10, n, C_TEXT, 2);
            self.bar(124, y + 11, 104, 12, v.clamp(0.0, 1.0), c);
        }
    }

    fn draw_perform(&mut self, state: &UiSnapshot) {
        self.draw_track_chips(state);
        for (i, &name) in PFX_NAMES.iter().enumerate() {
            let x = 4 + ((i % 3) as i32) * 78;
            let y = GRID_Y + ((i / 3) as i32) * 36;
            let on = (state.perf_fx_mask & (1 << i)) != 0;
            if on && state.beat_led {
                self.pill(x - 2, y - 2, 78, 37, C_WHITE);
            }
            self.pill(x, y, 74, 33, if on { C_ACC } else { C_PANEL });
            self.text_center(x, 74, y + 10, name, if on { C_DARK } else { C_TEXT }, 2);
        }
    }

    fn draw_master(&mut self, state: &UiSnapshot) {
        let m = &state.master;
        self.title(&IC_KNOB, "MASTER");
        if state.clip_guard {
            self.icon(214, BODY_Y + 2, &IC_WARN, C_AMBER, 2);
        }
        if state.master_page == 0 {
            let bands = [
                ("LO", m.eq_low_db),
                ("MID", m.eq_lm_db),
                ("HI", m.eq_hm_db),
                ("AIR", m.eq_air_db),
            ];
            for (i, &(lbl, db)) in bands.iter().enumerate() {
                let x = 4 + (i as i32) * 44;
                let norm = ((db + 12.0) / 24.0).clamp(0.0, 1.0);
                self.vbar(
                    x + 8,
                    BODY_Y + 24,
                    26,
                    120,
                    norm,
                    if db >= 0.0 { C_ACC2 } else { C_ACC },
                );
                self.fill_rect(x + 6, BODY_Y + 84, 30, 1, C_WHITE);
                self.text_center(x, 42, BODY_Y + 152, lbl, C_TEXT, 2);
            }
            self.vbar(186, BODY_Y + 24, 18, 120, m.tape_sat, C_AMBER);
            self.icon(187, BODY_Y + 152, &IC_TAPE, C_AMBER, 2);
            self.vbar(
                212,
                BODY_Y + 24,
                18,
                120,
                (state.gr_db / 18.0).clamp(0.0, 1.0),
                C_RED,
            );
            self.text(209, BODY_Y + 152, "GR", C_RED, 2);
        } else {
            let rows = [
                ("AIR", ((m.eq_air_db + 12.0) / 24.0).clamp(0.0, 1.0), C_ACC2),
                ("TONE", m.lpf_hz / 20_000.0, C_GREEN),
                ("CEIL", (m.lim_ceil_db + 6.0) / 6.0, C_RED),
                ("GAIN", m.makeup_db / 9.0, C_AMBER),
            ];
            for (i, &(n, v, c)) in rows.iter().enumerate() {
                let y = BODY_Y + 24 + (i as i32) * 38;
                self.pill(4, y, 232, 34, C_PANEL);
                self.text(12, y + 10, n, C_TEXT, 2);
                self.bar(124, y + 11, 104, 12, v.clamp(0.0, 1.0), c);
            }
        }
    }

    fn draw_scale(&mut self, state: &UiSnapshot) {
        self.text(
            6,
            BODY_Y + 4,
            NOTE_NAMES[(state.scale_root as usize) % 12],
            C_ACC,
            3,
        );
        self.text(
            62,
            BODY_Y + 8,
            SCALE_NAMES[(state.scale_type as usize) % 7],
            C_ACC2,
            2,
        );

        // One-octave piano: in-scale keys glow, the root is accent.
        const WHITE: [u8; 7] = [0, 2, 4, 5, 7, 9, 11];
        const BLACK: [(u8, i32); 5] = [(1, 1), (3, 2), (6, 4), (8, 5), (10, 6)];
        let (kx, ky, kw, kh) = (8, BODY_Y + 40, 32, 100);
        let key_c = |n: u8, base: u8| {
            if n == state.scale_root % 12 {
                C_ACC
            } else if scale_contains(state.scale_root, state.scale_type, n) {
                C_ACC2
            } else {
                base
            }
        };
        for (i, &n) in WHITE.iter().enumerate() {
            let x = kx + (i as i32) * kw;
            self.pill(x, ky, kw - 2, kh, key_c(n, C_TEXT));
        }
        for &(n, slot) in &BLACK {
            let x = kx + slot * kw - 11;
            self.fill_rect(x - 1, ky, 22, 60, C_BG);
            self.pill(x, ky, 20, 58, key_c(n, C_DARK));
        }
        const CN: [&str; 4] = ["OFF", "TRIAD", "7TH", "9TH"];
        self.icon(6, BODY_Y + 152, &IC_POLY, C_GREEN, 2);
        self.text(
            28,
            BODY_Y + 153,
            CN[(state.chord_mode as usize) % 4],
            C_GREEN,
            2,
        );
    }

    fn draw_mixer(&mut self, state: &UiSnapshot) {
        self.draw_track_chips(state);
        for i in 0..NTRACKS {
            let x = 2 + (i as i32) * 30;
            let t = &state.tracks[i];
            let sel = state.cur_track as usize == i;
            let col = if t.mute != 0 {
                C_MUTED
            } else if t.solo != 0 {
                C_AMBER
            } else if sel {
                C_ACC
            } else {
                C_GREEN
            };
            let (fy, fh) = (GRID_Y + 2, 112);
            self.vbar(x + 7, fy, 14, fh, t.vol / 1.25, col);
            let lvl = (t.level.clamp(0.0, 1.0) * (fh - 4) as f32) as i32;
            if lvl > 0 && t.mute == 0 {
                self.fill_rect(x + 10, fy + fh - 2 - lvl, 8, lvl, C_WHITE);
            }
            let (ic, c) = if t.solo != 0 {
                (&IC_SOLO, C_AMBER)
            } else if t.mute != 0 {
                (&IC_MUTE, C_RED)
            } else {
                (&IC_SPEAKER, C_MUTED)
            };
            self.icon(x + 6, fy + fh + 8, ic, c, 2);
        }
    }

    fn draw_session(&mut self, state: &UiSnapshot, now_ms: u32) {
        self.title(&IC_PLAY, "SCENES");
        let blink = (now_ms / 250).is_multiple_of(2);
        for (i, &name) in SCENE_NAMES.iter().enumerate() {
            let x = 4 + ((i % 2) as i32) * 118;
            let y = BODY_Y + 24 + ((i / 2) as i32) * 76;
            let act = state.scene_idx as usize == i;
            let q = state.queued_scene == i as i8;
            let bg = if act {
                C_ACC
            } else if q && blink {
                C_AMBER
            } else {
                C_PANEL
            };
            if act && state.playing && state.beat_led {
                self.pill(x - 2, y - 2, 118, 76, C_WHITE);
            }
            self.pill(x, y, 114, 72, bg);
            self.text_center(
                x,
                114,
                y + 29,
                name,
                if act || (q && blink) { C_DARK } else { C_TEXT },
                2,
            );
        }
    }

    fn draw_song(&mut self, state: &UiSnapshot, now_ms: u32) {
        self.title(&IC_LOOP, "SONG");
        self.pill(
            170,
            BODY_Y + 1,
            64,
            18,
            if state.song_mode { C_GREEN } else { C_PANEL },
        );
        self.text_center(
            170,
            64,
            BODY_Y + 3,
            if state.song_mode { "ON" } else { "OFF" },
            if state.song_mode { C_DARK } else { C_MUTED },
            2,
        );
        const SCN_C: [u8; 4] = [C_ACC2, C_ACC, C_PURPLE, C_RED];
        let pulse = state.playing && (now_ms / 250).is_multiple_of(2);
        for i in 0..8 {
            let x = 4 + ((i % 4) as i32) * 58;
            let y = BODY_Y + 26 + ((i / 4) as i32) * 62;
            let sc = (state.song_chain[i] as usize) % NPATTERNS;
            let sel = state.song_pos as usize == i;
            let in_len = i < (state.song_len as usize);
            if sel {
                self.pill(x - 2, y - 2, 60, 62, if pulse { C_WHITE } else { C_TEXT });
            }
            if in_len {
                self.pill(x, y, 56, 58, SCN_C[sc]);
                let initial = &SCENE_NAMES[sc][..1];
                self.text_center(x, 56, y + 19, initial, C_DARK, 3);
            } else {
                self.pill(x, y, 56, 58, C_DARK);
            }
        }
    }

    fn draw_edit(&mut self, state: &UiSnapshot) {
        let tr = state.cur_track as usize;
        let t = &state.tracks[tr];

        // Tabs labelled exactly like the black keys that select them.
        const TABS: [EditSection; 6] = [
            EditSection::Op1,
            EditSection::Op2,
            EditSection::Op3,
            EditSection::Op4,
            EditSection::Pitch,
            EditSection::Global,
        ];
        for (i, &sec) in TABS.iter().enumerate() {
            let x = 2 + (i as i32) * 40;
            let act = state.edit_sec == sec;
            let avail = sec.available_for(t.engine);
            let (bg, fg) = if act {
                (C_ACC, C_DARK)
            } else if avail {
                (C_PANEL, C_TEXT)
            } else {
                (C_DARK, C_GRID)
            };
            self.pill(x, BODY_Y, 38, 22, bg);
            self.text_center(x, 38, BODY_Y + 4, sec.label(), fg, 2);
        }

        let y0 = BODY_Y + 28;
        let card = |k: usize| (4 + ((k % 2) as i32) * 118, y0 + 20 + ((k / 2) as i32) * 66);
        self.text(
            6,
            y0,
            ENGINE_NAMES[t.engine as usize % NENGINES],
            C_MUTED,
            2,
        );

        if let Some(op) = state.edit_sec.op_index() {
            let mut rb = [0u8; 8];
            let rn = ratio_str(fm_ratio_of(t.fm_op(op, OpParam::Ratio)), &mut rb);
            let (x, y) = card(0);
            self.value_card(
                (x, y, 114, 62),
                "RATIO",
                core::str::from_utf8(&rb[..rn]).unwrap_or(""),
                C_WHITE,
            );
            for (k, (p, n)) in [
                (OpParam::Level, "LEVEL"),
                (OpParam::Attack, "ATK"),
                (OpParam::Decay, "DECAY"),
            ]
            .into_iter()
            .enumerate()
            {
                let (x, y) = card(k + 1);
                self.knob_card((x, y, 114, 62), n, t.fm_op(op, p), C_ACC);
            }
        } else if state.edit_sec == EditSection::Pitch {
            let mut b0 = [0u8; 6];
            let n0 = signed_str(i32::from(t.tune_semi), &mut b0);
            let mut b1 = [0u8; 6];
            let n1 = signed_str(i32::from(t.fine_cents), &mut b1);
            let mut b3 = [0u8; 4];
            let n3 = fmt_u32(u32::from(t.bend_range), &mut b3);
            let (x, y) = card(0);
            self.value_card(
                (x, y, 114, 62),
                "TUNE",
                core::str::from_utf8(&b0[..n0]).unwrap_or(""),
                C_WHITE,
            );
            let (x, y) = card(1);
            self.value_card(
                (x, y, 114, 62),
                "FINE",
                core::str::from_utf8(&b1[..n1]).unwrap_or(""),
                C_ACC2,
            );
            let (x, y) = card(2);
            self.knob_card((x, y, 114, 62), "GLIDE", t.glide, C_PURPLE);
            let (x, y) = card(3);
            self.value_card(
                (x, y, 114, 62),
                "BEND",
                core::str::from_utf8(&b3[..n3]).unwrap_or(""),
                C_AMBER,
            );
        } else {
            let base = (state.edit_page as usize) * 4;
            for k in 0..4 {
                let (x, y) = card(k);
                self.knob_card(
                    (x, y, 114, 62),
                    engine_param_name(t.engine, base + k),
                    t.eng_p[base + k],
                    C_ACC,
                );
            }
        }
    }

    fn draw_global(&mut self, state: &UiSnapshot) {
        self.title(&IC_KNOB, "SETUP");
        let mut mb = [0u8; 4];
        let midi = if state.midi_in_ch == 0 {
            "OMNI"
        } else {
            let n = fmt_u32(u32::from(state.midi_in_ch), &mut mb);
            core::str::from_utf8(&mb[..n]).unwrap_or("")
        };
        let mut bb = [0u8; 4];
        let bn = fmt_u32(u32::from(state.bpm), &mut bb);
        let mut sb = [0u8; 4];
        let sn = fmt_u32(u32::from(state.swing), &mut sb);
        let rows = [
            ("BPM", core::str::from_utf8(&bb[..bn]).unwrap_or(""), C_ACC),
            (
                "SWING",
                core::str::from_utf8(&sb[..sn]).unwrap_or(""),
                C_AMBER,
            ),
            ("THEME", PALETTE_NAMES[(state.palette as usize) % 3], C_ACC2),
            ("MIDI", midi, C_GREEN),
        ];
        for (i, &(n, v, c)) in rows.iter().enumerate() {
            let y = BODY_Y + 24 + (i as i32) * 32;
            self.pill(4, y, 232, 28, C_PANEL);
            self.text(12, y + 7, n, C_TEXT, 2);
            self.text_right(228, y + 7, v, c, 2);
        }
        // Health line: battery icon + 1× diagnostics tag (CPU peak / overruns).
        let y = BODY_Y + 156;
        self.icon(
            8,
            y,
            if state.battery_low {
                &IC_BAT_LOW
            } else {
                &IC_BAT
            },
            if state.battery_low { C_RED } else { C_GREEN },
            2,
        );
        self.text(32, y + 4, "CPU", C_MUTED, 1);
        self.text_u32(52, y + 4, state.max_cpu_pct, C_TEXT, 1);
        self.text(76, y + 4, "XRUN", C_MUTED, 1);
        self.text_u32(
            102,
            y + 4,
            state.overruns,
            if state.overruns == 0 { C_GREEN } else { C_RED },
            1,
        );
    }

    fn draw_save(&mut self, state: &UiSnapshot) {
        self.title(&IC_FLOPPY, "PROJECT");
        if !state.flash_ok {
            self.icon(214, BODY_Y + 2, &IC_WARN, C_AMBER, 2);
        }
        let rows: [(&Icon, &str, bool, u8); 5] = [
            (&IC_FLOPPY, "SAVE 1", state.save_slot == 0, C_ACC),
            (&IC_FLOPPY, "SAVE 2", state.save_slot == 1, C_ACC),
            (&IC_LOAD, "LOAD 1", false, C_ACC2),
            (&IC_LOAD, "LOAD 2", false, C_ACC2),
            (&IC_SPARKLE, "DEMO", false, C_GREEN),
        ];
        for (i, &(ic, n, sel, c)) in rows.iter().enumerate() {
            let y = BODY_Y + 24 + (i as i32) * 30;
            self.pill(4, y, 232, 27, if sel { C_ACC_DIM } else { C_PANEL });
            self.key_chip(8, y + 3, i as u32 + 1);
            self.icon(36, y + 6, ic, c, 2);
            self.text(60, y + 7, n, if sel { C_WHITE } else { C_TEXT }, 2);
        }
    }

    fn draw_mutate(&mut self, state: &UiSnapshot) {
        self.title(&IC_DICE, "MUTATE");
        for (i, &name) in MUTATE_NAMES.iter().enumerate() {
            let y = BODY_Y + 23 + (i as i32) * 22;
            let sel = state.mutate_sel as usize == i;
            self.pill(4, y, 232, 20, if sel { C_ACC } else { C_PANEL });
            self.key_chip_small(8, y + 2, i as u32 + 1);
            self.text(36, y + 3, name, if sel { C_DARK } else { C_TEXT }, 2);
        }
    }

    fn draw_fx_rack(&mut self, state: &UiSnapshot) {
        let t = &state.tracks[state.cur_track as usize];
        self.title(&IC_SPARKLE, "TRACK FX");
        if state.fx_auto_bypassed {
            self.icon(214, BODY_Y + 2, &IC_WARN, C_RED, 2);
        }
        const ROWS: [(&Icon, &str); 4] = [
            (&IC_STOP, "DRY"),
            (&IC_DLY, "DUB DELAY"),
            (&IC_TAPE, "LO-FI"),
            (&IC_CHORUS, "WIDE"),
        ];
        for (i, &(ic, n)) in ROWS.iter().enumerate() {
            let y = BODY_Y + 24 + (i as i32) * 30;
            let sel = (t.fx_chain as usize) == i;
            self.pill(4, y, 232, 27, if sel { C_ACC } else { C_PANEL });
            self.icon(10, y + 6, ic, if sel { C_DARK } else { C_ACC2 }, 2);
            self.text(34, y + 7, n, if sel { C_DARK } else { C_TEXT }, 2);
        }
        let y = BODY_Y + 148;
        let sends: [(&Icon, f32, u8); 3] = [
            (&IC_REV, t.rev_send, C_ACC2),
            (&IC_DLY, t.dly_send, C_ACC),
            (&IC_KNOB, t.cutoff, C_GREEN),
        ];
        for (i, &(ic, v, c)) in sends.iter().enumerate() {
            let x = 4 + (i as i32) * 78;
            self.pill(x, y, 74, 28, C_PANEL);
            self.icon(x + 4, y + 6, ic, c, 2);
            self.bar(x + 24, y + 9, 44, 10, v, c);
        }
    }

    /// White-key chip with a 2× number (which key to press).
    fn key_chip(&mut self, x: i32, y: i32, n: u32) {
        self.pill(x, y, 22, 21, C_TEXT);
        let mut b = [0u8; 4];
        let len = fmt_u32(n, &mut b);
        self.text_center(
            x,
            22,
            y + 4,
            core::str::from_utf8(&b[..len]).unwrap_or(""),
            C_DARK,
            2,
        );
    }

    fn key_chip_small(&mut self, x: i32, y: i32, n: u32) {
        self.pill(x, y, 22, 16, C_TEXT);
        let mut b = [0u8; 4];
        let len = fmt_u32(n, &mut b);
        self.text_center(
            x,
            22,
            y + 1,
            core::str::from_utf8(&b[..len]).unwrap_or(""),
            C_DARK,
            2,
        );
    }

    /// Ape mascot at `scale`; bounces on the beat and blinks every few seconds.
    fn draw_ape_mascot(&mut self, x: i32, y: i32, s: i32, state: &UiSnapshot, now_ms: u32) {
        let bob = if state.playing && (state.beat_led || state.peak_l > 0.35) {
            -2 * s
        } else {
            0
        };
        let yy = y + bob;
        let r = |g: &mut Self, rx: i32, ry: i32, w: i32, h: i32, c: u8| {
            g.fill_rect(x + rx * s, yy + ry * s, w * s, h * s, c)
        };
        r(self, 0, 4, 2, 4, C_ACC_DIM);
        r(self, 14, 4, 2, 4, C_ACC_DIM);
        r(self, 2, 1, 12, 11, C_ACC_DIM);
        r(self, 4, 3, 8, 7, C_ACC);
        let eye_c = if state.recording { C_RED } else { C_DARK };
        if now_ms % 3200 < 140 {
            r(self, 5, 6, 2, 1, eye_c);
            r(self, 9, 6, 2, 1, eye_c);
        } else {
            r(self, 5, 5, 2, 2, eye_c);
            r(self, 9, 5, 2, 2, eye_c);
        }
        r(self, 2, 0, 12, 2, C_ACC2);
        r(self, 1, 3, 2, 5, C_ACC2);
        r(self, 13, 3, 2, 5, C_ACC2);
        if state.playing {
            r(self, 6, 8, 4, 2, C_DARK); // singing
        } else {
            r(self, 6, 8, 4, 1, C_DARK);
        }
    }

    /// `GLO` held: big two-column cheat sheet (button tag + 2× action).
    fn draw_shift_overlay(&mut self) {
        self.fill_rect(0, BODY_Y - 2, 240, FOOTER_Y - BODY_Y + 1, C_DARK);
        const ROWS: [(&str, &str); 12] = [
            ("PLAY", "PANIC"),
            ("REC", "CATCH"),
            ("HOME", "SONG"),
            ("SEQ", "EUCLID"),
            ("ENV", "FILTER"),
            ("LFO", "ARP"),
            ("SEL", "SCALE"),
            ("FX", "LOCK"),
            ("EDIT", "MUTATE"),
            ("SAVE", "LOAD"),
            ("ARP", "FILL"),
            ("BLK", "PAGES"),
        ];
        for (i, &(k, v)) in ROWS.iter().enumerate() {
            let x = 4 + ((i % 2) as i32) * 118;
            let y = BODY_Y + 2 + ((i / 2) as i32) * 29;
            self.pill(x, y + 3, 30, 15, C_ACC);
            self.text_center(x, 30, y + 7, k, C_DARK, 1);
            self.text(x + 34, y + 4, v, C_TEXT, 2);
        }
    }

    fn draw_focus_hud(&mut self, state: &UiSnapshot) {
        let (x, y, w, h) = (14, 64, 212, 92);
        self.pill(x - 2, y - 2, w + 4, h + 4, C_ACC);
        self.pill(x, y, w, h, C_DARK);
        self.text_center(x, w, y + 8, state.hud_name.as_str(), C_ACC2, 2);
        let v = state.hud_val.as_str();
        let sc = if text_w(v, 3) <= w - 16 { 3 } else { 2 };
        self.text_center(x, w, y + 30, v, C_WHITE, sc);
        self.bar(x + 12, y + 64, w - 24, 14, state.hud_norm, C_ACC);
        let tx = x + 12 + (state.hud_def.clamp(0.0, 1.0) * (w - 25) as f32) as i32;
        self.fill_rect(tx, y + 61, 2, 20, C_WHITE);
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
