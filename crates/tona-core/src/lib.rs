//! `tona-core`: Pure `#![no_std]` + `alloc` Rust groovebox core for the M-VAVE FM-1,
//! powered by **real `tonband = "0.2.2"` `GraphNode`s** and the **Monkey Groovebox**
//! architecture from `rp2350_sampler_firmware`.
//!
//! Architecture:
//! - `TonaCore`: audio-owned state + math + real `tonband 0.2.2` graph + sequencer.
//! - `TonaGfx` + `HwFft`: display-owned lock-free 240×240 renderer + hardware `JL_FFT`.
//! - `TonaSystem`: convenience wrapper combining both for host tests.

#![no_std]

extern crate alloc;

pub mod audio_graph;
pub mod gfx;
pub mod hwdsp;
pub mod math;
pub mod persist;
pub mod plate_reverb;
pub mod seq;
pub mod types;
pub mod ui;

use alloc::boxed::Box;
use audio_graph::TonaGraph;
use gfx::TonaGfx;
use hwdsp::HwFft;
use math::MathTables;
use seq::Sequencer;
use types::*;

/// Audio-thread-owned groovebox engine (no `TonaGfx` or `HwFft` so `Audio` & `Draw`
/// run completely decoupled and lock-free on FM-1).
pub struct TonaCore {
    pub state: GlobalState,
    pub math: MathTables,
    pub graph: Box<TonaGraph>,
    pub seq: Sequencer,
}

impl TonaCore {
    /// Allocate and initialize `TonaCore` on the heap (keeps PI32v2 stack usage tiny).
    pub fn new_boxed() -> Box<Self> {
        let mut math = MathTables::new();
        math.init();
        let graph = TonaGraph::new(&math);
        let mut core = Box::new(Self {
            state: GlobalState::new(),
            math,
            graph,
            seq: Sequencer::new(),
        });
        core.seq.load_monkey_business(&mut core.state);
        core.graph.sync_all_tracks(&core.state.tracks, &core.math);
        core.state.track_dirty = [false; NTRACKS];
        core
    }

    /// Render one stereo block in signed Q23 format (`-(1<<23)..=(1<<23)-1`).
    pub fn render_block_q23(&mut self, out: &mut [[i32; 2]]) {
        self.render_block_q23_budgeted(out, &|| false, &|| false);
    }

    pub fn render_block_q23_budgeted(
        &mut self,
        out: &mut [[i32; 2]],
        fx_budget_hot: &dyn Fn() -> bool,
        slot_budget_hot: &dyn Fn() -> bool,
    ) {
        self.seq
            .tick_block(&mut self.state, &mut self.graph, out.len());
        self.graph.render_block_q23_budgeted(
            &mut self.state,
            &self.math,
            out,
            fx_budget_hot,
            slot_budget_hot,
        );
    }

    /// Copy the latest 128-sample mono window from the FFT ring buffer.
    pub fn copy_fft_window(&self, dst: &mut [i16; FFT_N]) {
        let wr = self.graph.fft_wr;
        for (i, sample) in dst.iter_mut().enumerate() {
            *sample = self.graph.fft_ring[wr.wrapping_add(i) & (FFT_N - 1)];
        }
    }

    pub fn apply_input_event(&mut self, ev: InputEvent) {
        match ev {
            InputEvent::Button {
                btn,
                pressed,
                now_ms,
            } => {
                ui::handle_button(
                    &mut self.state,
                    &mut self.seq,
                    &mut self.graph,
                    btn,
                    pressed,
                    now_ms,
                );
            }
            InputEvent::KeyPress { key, vel, now_ms } => {
                ui::handle_key_press(
                    &mut self.state,
                    &mut self.seq,
                    &mut self.graph,
                    key,
                    vel,
                    now_ms,
                );
            }
            InputEvent::KeyRelease { key } => {
                ui::handle_key_release(&mut self.state, &mut self.seq, &mut self.graph, key);
            }
            InputEvent::KeyPressure { key, pressure } => {
                ui::handle_key_pressure(&mut self.state, &mut self.graph, key, pressure);
            }
            InputEvent::Encoder {
                enc,
                detents,
                now_ms,
            } => {
                ui::handle_encoder(&mut self.state, &mut self.seq, enc, detents, now_ms);
                let tr = self.state.cur_track as usize;
                self.state.track_dirty[tr] = true;
            }
            InputEvent::MidiNoteOn { ch, note, vel } => {
                if self.state.midi_in_ch == 0 || self.state.midi_in_ch == ch {
                    let tr = self.state.cur_track as usize;
                    let pad =
                        if matches!(self.state.tracks[tr].engine, ENG_SAMPLER | ENG_DRUM_MACHINE) {
                            (note.wrapping_sub(35) % 8) + 1
                        } else {
                            0
                        };
                    self.graph
                        .note_on(&mut self.state.tracks, tr, note, vel, pad);
                    self.seq.record_hit_pad(&mut self.state, tr, note, vel, pad);
                }
            }
            InputEvent::MidiNoteOff { ch, note } => {
                if self.state.midi_in_ch == 0 || self.state.midi_in_ch == ch {
                    let tr = self.state.cur_track as usize;
                    let eng = self.state.tracks[tr].engine;
                    self.graph.note_off(tr, eng, note);
                }
            }
            InputEvent::MidiCc { ch, cc, val } => {
                if self.state.midi_in_ch == 0 || self.state.midi_in_ch == ch {
                    let tr = self.state.cur_track as usize;
                    self.graph.on_midi_cc(&mut self.state, tr, cc, val);
                }
            }
            InputEvent::MidiPolyPressure { ch, note, pressure } => {
                if self.state.midi_in_ch == 0 || self.state.midi_in_ch == ch {
                    let tr = self.state.cur_track as usize;
                    self.graph
                        .set_pressure(&mut self.state.tracks, tr, note, pressure);
                    self.state.track_dirty[tr] = true;
                }
            }
            InputEvent::MidiChannelPressure { ch, pressure } => {
                if self.state.midi_in_ch == 0 || self.state.midi_in_ch == ch {
                    let tr = self.state.cur_track as usize;
                    self.graph
                        .on_midi_channel_pressure(&mut self.state, tr, pressure);
                }
            }
            InputEvent::MidiPitchBend { ch, val } => {
                if self.state.midi_in_ch == 0 || self.state.midi_in_ch == ch {
                    let tr = self.state.cur_track as usize;
                    self.graph.on_midi_pitch_bend(&mut self.state, tr, val);
                }
            }
            InputEvent::MidiProgChg { ch, prog, now_ms } => {
                if self.state.midi_in_ch == 0 || self.state.midi_in_ch == ch {
                    let tr = self.state.cur_track as usize;
                    TonaGraph::apply_preset(&mut self.state.tracks[tr], prog as usize);
                    self.state.track_dirty[tr] = true;
                    self.state.set_toast("MIDI PROG CHG", now_ms);
                }
            }
            InputEvent::MidiTransport { start } => {
                if start {
                    self.state.playing = true;
                    self.seq.reset_clock();
                } else {
                    self.state.playing = false;
                    self.state.fill_active = false;
                    self.state.seq_lit_mask = 0;
                    self.graph.all_notes_off();
                    self.seq.arp_clear();
                }
            }
            InputEvent::Battery { raw, low } => {
                self.state.battery_raw = raw;
                self.state.battery_low = low;
            }
            InputEvent::Toast { code, now_ms } => {
                self.state.set_toast_code(code, now_ms);
            }
            InputEvent::DecodeLoaded { .. } => {
                // Handled by firmware Audio task which holds the static SAVE_BUF reference.
            }
        }
    }

    pub fn factory_reset(&mut self, now_ms: u32) {
        self.graph.all_notes_off();
        self.seq.load_monkey_business(&mut self.state);
        self.graph.apply_monkey_business_patches();
        self.graph.sync_all_tracks(&self.state.tracks, &self.math);
        self.state.track_dirty = [false; NTRACKS];
        self.state.set_toast("MONKEY BUSINESS!", now_ms);
    }

    pub fn shed_voice_if_hot(&mut self) {
        self.graph.shed_oldest_voice();
    }
}

/// Complete self-contained groovebox runtime for host tests and tools.
pub struct TonaSystem {
    pub state: GlobalState,
    pub math: MathTables,
    pub graph: Box<TonaGraph>,
    pub seq: Sequencer,
    pub hwfft: HwFft,
    pub gfx: TonaGfx,
}

impl TonaSystem {
    pub fn new_boxed() -> Box<Self> {
        let mut math = MathTables::new();
        math.init();
        let graph = TonaGraph::new(&math);
        let mut hwfft = HwFft::new();
        hwfft.init();
        let mut sys = Box::new(Self {
            state: GlobalState::new(),
            math,
            graph,
            seq: Sequencer::new(),
            hwfft,
            gfx: TonaGfx::new(),
        });
        sys.seq.load_monkey_business(&mut sys.state);
        sys.graph.sync_all_tracks(&sys.state.tracks, &sys.math);
        sys.state.track_dirty = [false; NTRACKS];
        sys
    }

    pub fn render_block_q23(&mut self, out: &mut [[i32; 2]]) {
        self.seq
            .tick_block(&mut self.state, &mut self.graph, out.len());
        self.graph
            .render_block_q23(&mut self.state, &self.math, out);
    }

    pub fn copy_fft_window(&self, dst: &mut [i16; FFT_N]) {
        let wr = self.graph.fft_wr;
        for (i, sample) in dst.iter_mut().enumerate() {
            *sample = self.graph.fft_ring[wr.wrapping_add(i) & (FFT_N - 1)];
        }
    }

    pub fn apply_spectrum(&mut self, bins: &[u8; SPEC_BANDS], peak: &[u8; SPEC_BANDS], runs: u32) {
        self.state.spec_bins.copy_from_slice(bins);
        self.state.spec_peak.copy_from_slice(peak);
        self.state.hwfft_runs = runs;
    }

    pub fn update_spectrum(&mut self) {
        let mut mono = [0i16; FFT_N];
        self.copy_fft_window(&mut mono);
        self.hwfft
            .compute_spectrum(&mono, &mut self.state.spec_bins, &mut self.state.spec_peak);
        self.state.hwfft_runs = self.hwfft.runs;
    }

    pub fn draw_frame(&mut self, now_ms: u32) {
        self.gfx.render(&self.state, &self.math, now_ms);
    }

    pub fn on_button(&mut self, btn: Btn, pressed: bool, now_ms: u32) {
        ui::handle_button(
            &mut self.state,
            &mut self.seq,
            &mut self.graph,
            btn,
            pressed,
            now_ms,
        );
    }

    pub fn on_encoder(&mut self, enc: Enc, detents: i8, now_ms: u32) {
        ui::handle_encoder(&mut self.state, &mut self.seq, enc, detents, now_ms);
        let tr = self.state.cur_track as usize;
        self.state.track_dirty[tr] = true;
        let t = self.state.tracks[tr];
        self.graph.sync_track_params_with_math(&t, tr, &self.math);
    }

    pub fn on_key_press(&mut self, key_idx: u8, vel: u8, now_ms: u32) {
        ui::handle_key_press(
            &mut self.state,
            &mut self.seq,
            &mut self.graph,
            key_idx,
            vel,
            now_ms,
        );
    }

    pub fn on_key_release(&mut self, key_idx: u8) {
        ui::handle_key_release(&mut self.state, &mut self.seq, &mut self.graph, key_idx);
    }

    pub fn on_key_pressure(&mut self, key_idx: u8, pressure: u8) {
        ui::handle_key_pressure(&mut self.state, &mut self.graph, key_idx, pressure);
    }

    pub fn shed_voice_if_hot(&mut self) {
        self.graph.shed_oldest_voice();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_5_tonband_starter_engines_produce_audio() {
        let mut sys = TonaSystem::new_boxed();
        let mut block = [[0i32; 2]; BLOCK_FRAMES];

        for &tr in &[0usize, 1, 2, 3, 4] {
            sys.graph.all_notes_off();
            for (i, track) in sys.state.tracks.iter_mut().enumerate() {
                track.mute = if i == tr { 0 } else { 1 };
            }
            let note = if tr == 0 || tr == 2 { 36 } else { 60 };
            sys.graph.note_on(
                &mut sys.state.tracks,
                tr,
                note,
                112,
                if tr == 0 { 1 } else { 0 },
            );

            let mut max_abs = 0i32;
            for _ in 0..32 {
                sys.render_block_q23(&mut block);
                for &[l, r] in &block {
                    max_abs = max_abs.max(l.abs()).max(r.abs());
                }
            }
            assert!(
                max_abs > 5_000,
                "tonband starter track {} ({}) produced silence (max={})",
                tr,
                ENGINE_NAMES[sys.state.tracks[tr].engine as usize],
                max_abs
            );
        }
    }

    #[test]
    fn monkey_business_tonband_renders_clean_stereo_mix() {
        let mut sys = TonaSystem::new_boxed();
        sys.state.playing = true;
        let mut block = [[0i32; 2]; BLOCK_FRAMES];

        let mut sum_sq_l = 0.0f64;
        let mut sum_sq_r = 0.0f64;
        let mut sum_diff_sq = 0.0f64;
        let mut sum_l = 0.0f64;
        let mut peak = 0i32;
        let n_blocks = 1200; // ~3.5 seconds

        for _ in 0..n_blocks {
            sys.render_block_q23(&mut block);
            for &[l, r] in &block {
                let lf = (l as f64) / 8_388_607.0;
                let rf = (r as f64) / 8_388_607.0;
                sum_sq_l += lf * lf;
                sum_sq_r += rf * rf;
                sum_diff_sq += (lf - rf) * (lf - rf);
                sum_l += lf;
                peak = peak.max(l.abs()).max(r.abs());
            }
        }
        let n = (n_blocks * BLOCK_FRAMES) as f64;
        let rms_l = (sum_sq_l / n).sqrt();
        let rms_r = (sum_sq_r / n).sqrt();
        let stereo_diff = (sum_diff_sq / n).sqrt();
        let dc = (sum_l / n).abs();

        assert!(
            rms_l > 0.02 && rms_r > 0.02,
            "mix too quiet: rms=({rms_l}, {rms_r})"
        );
        assert!(
            peak < 8_110_000,
            "limiter failed to hold -0.3 dBFS ceiling: peak={peak}"
        );
        assert!(stereo_diff > 0.002, "mix is mono: diff={stereo_diff}");
        assert!(dc < 0.01, "excessive DC offset: dc={dc}");

        sys.update_spectrum();
        let energy: u32 = sys.state.spec_bins.iter().map(|&b| u32::from(b)).sum();
        assert!(energy > 10, "FFT spectrum stayed empty: energy={energy}");
        assert!(sys.state.hweq_runs > 100);
    }

    #[test]
    fn zero_clip_torture_test() {
        let mut sys = TonaSystem::new_boxed();
        sys.state.playing = true;
        sys.state.perf_fx_mask = 1 << PFX_WASH;
        sys.state.fx.rev_mix = 100;
        sys.state.fx.dly_mix = 100;
        sys.state.fx.cho_mix = 80;
        sys.state.master.eq_low_db = 12.0;
        sys.state.master.eq_lm_db = 12.0;
        sys.state.master.eq_hm_db = 12.0;
        sys.state.master.eq_air_db = 12.0;
        sys.state.master.tape_sat = 1.0;
        sys.state.master.makeup_db = 9.0;
        for t in &mut sys.state.tracks {
            t.mute = 0;
            t.vol = 1.25;
            t.rev_send = 1.0;
            t.dly_send = 1.0;
            t.fx_chain = 2; // LO-FI insert
        }
        let mut block = [[0i32; 2]; BLOCK_FRAMES];
        let mut peak = 0i32;
        let mut sum_l = 0.0f64;
        let mut max_gr = 0.0f32;
        let n_blocks = 240;
        for b in 0..n_blocks {
            if b % 16 == 0 {
                for tr in 0..5 {
                    sys.graph
                        .note_on(&mut sys.state.tracks, tr, 48 + tr as u8 * 7, 127, 1);
                }
            }
            sys.render_block_q23(&mut block);
            max_gr = max_gr.max(sys.state.gr_db);
            for &[l, r] in &block {
                peak = peak.max(l.abs()).max(r.abs());
                sum_l += (l as f64) / 8_388_607.0;
            }
        }
        let dc = (sum_l / ((n_blocks * BLOCK_FRAMES) as f64)).abs();
        let max_allowed = (0.97_f32 * 8_388_607.0) as i32;
        assert!(
            peak <= max_allowed,
            "torture test clipped! peak={peak} > {max_allowed}"
        );
        assert!(dc < 0.02, "torture test DC offset too high: dc={dc}");
        assert!(
            max_gr > 1.0,
            "expected limiter GR to engage under torture load, got {max_gr}"
        );
    }

    #[test]
    fn all_features_wired_test() {
        let mut sys = TonaSystem::new_boxed();

        // Diatonic chord helper in C minor: C -> Eb -> G -> Bb -> D
        assert_eq!(scale_degree_offset(0, SCL_MINOR, 60, 2), 63);
        assert_eq!(scale_degree_offset(0, SCL_MINOR, 60, 4), 67);
        assert_eq!(scale_degree_offset(0, SCL_MINOR, 60, 6), 70);
        assert_eq!(scale_degree_offset(0, SCL_MINOR, 60, 8), 74);

        // Stopped-transport Arp + ARP_CHORD works without pressing Play
        sys.state.cur_track = 1; // PolySynth
        sys.state.arp.on = true;
        sys.state.arp.mode = ARP_CHORD;
        sys.state.arp.rate = 2; // 1/16
        sys.state.arp.gate = 50;
        sys.on_key_press(7, 100, 10);
        sys.on_key_press(11, 100, 12);
        let mut block = [[0i32; 2]; BLOCK_FRAMES];
        let mut arp_peak = 0i32;
        for _ in 0..80 {
            sys.render_block_q23(&mut block);
            for &[l, r] in &block {
                arp_peak = arp_peak.max(l.abs()).max(r.abs());
            }
        }
        assert!(
            arp_peak > 5_000,
            "stopped-transport ARP_CHORD stayed silent"
        );
        sys.on_key_release(7);
        sys.on_key_release(11);
        sys.state.arp.on = false;

        // Non-destructive Seq P-lock hold editing + step_len clamp <= MAX_STEPS
        sys.on_button(Btn::Seq, true, 100);
        sys.state.cur_track = 0;
        sys.state.scene_idx = 1;
        sys.state.steps[0][1][0].active = 1;
        sys.on_key_press(0, 100, 110); // Hold active step 0
        sys.on_encoder(Enc::Knob2, 2, 120); // Edit cutoff P-lock
        sys.on_encoder(Enc::Algorithm, 3, 125); // Edit note
        sys.on_key_release(0); // Release must NOT delete step because edited!
        assert_eq!(sys.state.steps[0][1][0].active, 1);
        assert_ne!(sys.state.steps[0][1][0].plock_mask & (1 << PLOCK_CUTOFF), 0);

        // Simple tap on active step WITHOUT editing MUST toggle it off
        sys.on_key_press(0, 100, 130);
        sys.on_key_release(0);
        assert_eq!(sys.state.steps[0][1][0].active, 0);

        // step_len clamps strictly to MAX_STEPS
        sys.on_encoder(Enc::Knob3, 50, 140);
        assert!(sys.state.tracks[0].step_len <= MAX_STEPS as u8);

        // MIDI CC / PitchBend / ChannelPressure & Chorus
        sys.graph.on_midi_cc(&mut sys.state, 1, 74, 60);
        sys.graph.on_midi_pitch_bend(&mut sys.state, 1, 4096);
        sys.graph.on_midi_channel_pressure(&mut sys.state, 1, 90);
        sys.state.fx.cho_mix = 60;
        sys.render_block_q23(&mut block);

        // Screen::Arp & Shift combos render cleanly
        sys.on_button(Btn::Glo, true, 200);
        sys.on_button(Btn::Lfo, true, 210);
        assert_eq!(sys.state.screen, Screen::Arp);
        sys.on_button(Btn::Glo, false, 220);
        sys.draw_frame(220);
    }

    #[test]
    fn led_pwm_choreography_test() {
        let mut sys = TonaSystem::new_boxed();
        sys.state.playing = true;
        sys.state.cur_step = 0;
        sys.state.beat_led = true;
        let f = ui::compute_led_frame(&sys.state, 0);
        assert_eq!(f.play_mode, LedFrame::PLAY_BOTH); // downbeat flash

        sys.state.shift_held = true;
        let f_shift = ui::compute_led_frame(&sys.state, 100);
        assert_ne!(f_shift.btn_dim, 0); // shift combos lit dim
        assert_ne!(f_shift.btn_bright & (1 << (Btn::Glo as u16)), 0);
        sys.state.shift_held = false;

        sys.state.screen = Screen::Scale;
        let f_scale = ui::compute_led_frame(&sys.state, 200);
        assert_ne!(f_scale.key_bright, 0); // root notes bright
        assert_ne!(f_scale.key_dim, 0); // in-scale notes dim
    }

    #[test]
    fn persist_round_trip_and_crc_validation() {
        let mut sys = TonaSystem::new_boxed();
        sys.state.bpm = 136;
        sys.state.swing = 38;
        sys.state.palette = 2;
        sys.state.song_mode = true;
        sys.state.arp.on = true;
        sys.state.arp.mode = ARP_CHORD;
        sys.state.arp.gate = 45;
        sys.state.tracks[3].cutoff = 0.42;
        sys.state.tracks[3].fx_chain = 2;
        sys.state.tracks[2].solo = 1;
        sys.state.master.hpf_hz = 120.0;
        sys.state.master.lpf_hz = 9500.0;
        sys.state.steps[2][1][0].cond = COND_FILL;

        let mut buf = [0u8; persist::MAX_SAVE_LEN];
        let n = persist::encode_project(&sys.state, &mut buf).expect("encode fits in slot");
        assert!(n < persist::MAX_SAVE_LEN);

        let mut loaded = GlobalState::new();
        assert!(persist::decode_project(&buf[..n], &mut loaded));
        assert_eq!(loaded.bpm, 136);
        assert_eq!(loaded.swing, 38);
        assert_eq!(loaded.palette, 2);
        assert!(loaded.song_mode);
        assert!(loaded.arp.on);
        assert_eq!(loaded.arp.mode, ARP_CHORD);
        assert_eq!(loaded.arp.gate, 45);
        assert_eq!(loaded.tracks[3].fx_chain, 2);
        assert_eq!(loaded.tracks[2].solo, 1);
        assert!((loaded.tracks[3].cutoff - 0.42).abs() < 0.02);
        assert!((loaded.master.hpf_hz - 120.0).abs() < 1.0);
        assert!((loaded.master.lpf_hz - 9500.0).abs() < 1.0);
        assert_eq!(loaded.steps[2][1][0].cond, COND_FILL);

        buf[n / 2] ^= 0x55;
        assert!(!persist::decode_project(&buf[..n], &mut loaded));
    }

    #[test]
    fn scale_and_euclid_work() {
        assert_eq!(scale_quantize(0, SCL_MINOR, 61), 60);
        assert!(scale_contains(0, SCL_MINOR, 63));
        assert!(!scale_contains(0, SCL_MINOR, 64));

        let mut state = GlobalState::new();
        state.tracks[5].euclid_steps = 16;
        state.tracks[5].euclid_pulses = 5;
        state.tracks[5].euclid_rot = 0;
        Sequencer::euclid_generate(&mut state, 5);
        let hits: usize = state.steps[5][1][..16]
            .iter()
            .filter(|s| s.active != 0)
            .count();
        assert_eq!(hits, 5);
    }

    #[test]
    fn ui_navigation_and_dirty_strip_rendering() {
        let mut sys = TonaSystem::new_boxed();
        let mut strip = [0u8; SCREEN_W * 8 * 2];

        sys.on_button(Btn::Seq, true, 100);
        assert_eq!(sys.state.screen, Screen::Seq);
        sys.draw_frame(100);

        let mut dirty_first = 0;
        for y in (0..SCREEN_H).step_by(8) {
            if sys
                .gfx
                .encode_strip_if_dirty(y, sys.state.palette, &mut strip)
            {
                dirty_first += 1;
            }
        }
        assert_eq!(dirty_first, SCREEN_H / 8);

        let mut dirty_second = 0;
        for y in (0..SCREEN_H).step_by(8) {
            if sys
                .gfx
                .encode_strip_if_dirty(y, sys.state.palette, &mut strip)
            {
                dirty_second += 1;
            }
        }
        assert_eq!(dirty_second, 0);

        sys.on_button(Btn::Fx, true, 200);
        assert_eq!(sys.state.screen, Screen::FxSends);
        sys.on_button(Btn::Fx, true, 250);
        assert_eq!(sys.state.screen, Screen::Perform);
        let (btns, _keys, _green) = ui::compute_led_masks(&sys.state);
        assert_ne!(btns, 0);

        // Shift Overlay HUD renders cleanly
        sys.on_button(Btn::Glo, true, 300);
        assert!(sys.state.shift_held);
        sys.draw_frame(300);
        sys.on_button(Btn::Glo, false, 350);
    }

    #[test]
    fn fx_rack_chains_produce_clean_audio() {
        let mut sys = TonaSystem::new_boxed();
        let mut block = [[0i32; 2]; BLOCK_FRAMES];
        for chain in 1u8..=3u8 {
            sys.state.tracks[1].fx_chain = chain;
            sys.graph.note_on(&mut sys.state.tracks, 1, 60, 108, 0);
            let mut peak = 0i32;
            for _ in 0..16 {
                sys.render_block_q23(&mut block);
                for &[l, r] in &block {
                    peak = peak.max(l.abs()).max(r.abs());
                }
            }
            assert!(
                peak > 5_000,
                "FX chain {chain} produced silence (peak={peak})"
            );
        }
        sys.on_button(Btn::Sel, true, 100);
        assert_eq!(sys.state.screen, Screen::Mixer);
        sys.on_button(Btn::Sel, true, 150);
        assert_eq!(sys.state.screen, Screen::FxRack);
        sys.draw_frame(150);
    }

    #[test]
    fn stack_budget_and_perform_fx_clean() {
        let sys_sz = core::mem::size_of::<TonaSystem>();
        let core_sz = core::mem::size_of::<TonaCore>();
        let graph_sz = core::mem::size_of::<TonaGraph>();
        let snap_sz = core::mem::size_of::<UiSnapshot>();
        assert!(sys_sz <= 8192, "TonaSystem too large on stack: {sys_sz}");
        assert!(core_sz <= 8192, "TonaCore too large on stack: {core_sz}");
        assert!(graph_sz <= 8192, "TonaGraph too large on stack: {graph_sz}");
        assert!(snap_sz <= 3584, "UiSnapshot too large: {snap_sz}");

        let mut sys = TonaSystem::new_boxed();
        sys.state.playing = true;
        let mut block = [[0i32; 2]; BLOCK_FRAMES];
        for _ in 0..16 {
            sys.render_block_q23(&mut block);
        }
        for bit in 0..12u32 {
            sys.state.perf_fx_mask = 1 << bit;
            for _ in 0..8 {
                sys.render_block_q23(&mut block);
                for &[l, r] in &block {
                    assert!(l.abs() <= (1 << 23) && r.abs() <= (1 << 23));
                }
            }
        }
        sys.state.perf_fx_mask = 0;
        for _ in 0..8 {
            sys.render_block_q23(&mut block);
        }
    }

    #[test]
    fn all_screen_controls_and_key_release_hygiene() {
        let mut sys = TonaSystem::new_boxed();

        // 1. GLO+SAVE enters Save then triggers load_req on active save_slot
        sys.state.save_slot = 1;
        sys.on_button(Btn::Glo, true, 10);
        sys.on_button(Btn::Save, true, 20);
        assert_eq!(sys.state.screen, Screen::Save);
        assert_eq!(sys.state.load_req, None);
        sys.on_button(Btn::Save, true, 30);
        assert_eq!(sys.state.load_req, Some(1));
        sys.on_button(Btn::Glo, false, 40);

        // 2. Euclid black key selects track (matching Seq/Mixer and lit LED)
        sys.state.screen = Screen::Euclid;
        sys.state.cur_track = 0;
        sys.on_key_press(ui::key_of_black(3), 100, 50);
        assert_eq!(sys.state.cur_track, 3);

        // 3. Mutate white key 3 updates mutate_sel; white key 10 does NOT clear pattern
        sys.state.screen = Screen::Mutate;
        sys.state.cur_track = 0;
        let pat = (sys.state.scene_idx as usize) % NPATTERNS;
        let active_before: usize = sys.state.steps[0][pat]
            .iter()
            .filter(|s| s.active != 0)
            .count();
        assert!(active_before > 0);
        sys.on_key_press(ui::key_of_white(3), 100, 60);
        assert_eq!(sys.state.mutate_sel, 3);
        let active_after_rev: usize = sys.state.steps[0][pat]
            .iter()
            .filter(|s| s.active != 0)
            .count();
        assert_eq!(
            active_after_rev, active_before,
            "reverse must preserve hit count"
        );
        sys.on_key_press(ui::key_of_white(10), 100, 70);
        let active_after_k10: usize = sys.state.steps[0][pat]
            .iter()
            .filter(|s| s.active != 0)
            .count();
        assert_eq!(
            active_after_k10, active_before,
            "white key 10 must not run CLEAR PAT"
        );

        // 4. Session lights Quick FX white keys 12..16 (dim idle, bright active)
        sys.state.screen = Screen::Session;
        sys.state.perf_fx_mask = 0;
        let leds_idle = ui::compute_led_frame(&sys.state, 100);
        let qfx_k12 = 1u32 << ui::key_of_white(12);
        let qfx_k15 = 1u32 << ui::key_of_white(15);
        assert_ne!(leds_idle.key_dim & qfx_k12, 0);
        assert_ne!(leds_idle.key_dim & qfx_k15, 0);
        assert_eq!(leds_idle.key_bright & qfx_k12, 0);
        sys.on_key_press(ui::key_of_white(12), 100, 110);
        let leds_active = ui::compute_led_frame(&sys.state, 120);
        assert_ne!(leds_active.key_bright & qfx_k12, 0);
        sys.on_key_release(ui::key_of_white(12));
        assert_eq!(sys.state.perf_fx_mask, 0);

        // 5. Key release on UI control screens never drops a held arp note
        sys.state.arp.on = true;
        sys.state.cur_track = 1;
        let arp_key = ui::key_of_white(0);
        let arp_note = types::scale_quantize(
            sys.state.scale_root,
            sys.state.scale_type,
            (sys.state.octave * 12 + 29 + arp_key).clamp(24, 108),
        );
        for (scr, k) in [
            (Screen::Seq, arp_key),
            (Screen::Euclid, arp_key),
            (Screen::Mixer, arp_key),
            (Screen::Session, arp_key),
            (Screen::Song, arp_key),
            (Screen::Save, arp_key),
            (Screen::FxRack, arp_key),
            (Screen::Mutate, arp_key),
        ] {
            sys.state.screen = scr;
            sys.seq.arp_clear();
            sys.seq.arp_note_on(arp_note);
            assert!(sys.seq.arp_held_len() > 0);
            sys.on_key_release(k);
            assert_eq!(
                sys.seq.arp_held_len(),
                1,
                "releasing control key on {scr:?} must not drop held arp note"
            );
        }
    }

    #[test]
    fn printed_black_key_legends_drive_real_features() {
        use tonband::graph::GraphNode;
        let ctrl = |n: &dyn GraphNode, name: &str| match n.get_parameter(name) {
            Some(tonband::DataValue::Control(v)) => v,
            other => panic!("{name}: {other:?}"),
        };
        let mut sys = TonaSystem::new_boxed();
        let fm = 4;
        sys.state.tracks[fm] = TrackParams::new(ENG_FM_SYNTH);
        sys.state.cur_track = fm as u8;
        sys.state.screen = Screen::Edit;

        // EDIT + OP2 key opens the OP2 page; KNOB1 steps the ratio and reaches the FM node.
        let op2 = ui::key_of_black(1);
        sys.on_key_press(op2, 100, 10);
        assert_eq!(sys.state.edit_sec, EditSection::Op2);
        assert_eq!(sys.seq.arp_held_len(), 0, "legend keys never play notes");
        sys.on_key_release(op2);
        let before = fm_ratio_of(sys.state.tracks[fm].fm_op(1, OpParam::Ratio));
        sys.on_encoder(Enc::Knob1, 2, 20);
        let after = fm_ratio_of(sys.state.tracks[fm].fm_op(1, OpParam::Ratio));
        assert!(after > before, "ratio {before} -> {after}");
        sys.graph
            .sync_track_params_with_math(&sys.state.tracks[fm], fm, &sys.math);
        assert!((ctrl(sys.graph.fm_synth.as_ref(), "op2_ratio") - after).abs() < 1e-4);

        // OP level on OP2 is the same storage as the GLO macro (no hidden duplicate state).
        sys.on_encoder(Enc::Knob2, 3, 30);
        assert_eq!(
            sys.state.tracks[fm].fm_op(1, OpParam::Level),
            sys.state.tracks[fm].eng_p[0]
        );

        // PIT page: tune + glide reach the engine.
        sys.on_key_press(ui::key_of_black(6), 100, 40);
        sys.on_key_release(ui::key_of_black(6));
        assert_eq!(sys.state.edit_sec, EditSection::Pitch);
        sys.on_encoder(Enc::Knob1, 5, 50);
        sys.on_encoder(Enc::Knob3, 8, 60);
        assert_eq!(sys.state.tracks[fm].tune_semi, 5);
        assert!(sys.state.tracks[fm].glide > 0.0);
        sys.graph
            .sync_track_params_with_math(&sys.state.tracks[fm], fm, &sys.math);
        assert!(ctrl(sys.graph.fm_synth.as_ref(), "glide") > 0.0);
        assert!((ctrl(sys.graph.fm_synth.as_ref(), "pitch") - 5.0).abs() < 0.01);

        // MONO / POLY keys set legato; LED shows the mode.
        sys.on_key_press(ui::key_of_black(BLACK_MONO), 100, 70);
        sys.on_key_release(ui::key_of_black(BLACK_MONO));
        assert_eq!(sys.state.tracks[fm].mono, 1);
        let leds = ui::compute_led_frame(&sys.state, 80);
        assert_ne!(leds.key_bright & (1 << ui::key_of_black(BLACK_MONO)), 0);
        assert_ne!(
            leds.key_bright & (1 << ui::key_of_black(6)),
            0,
            "active section lit"
        );
        sys.graph
            .sync_track_params_with_math(&sys.state.tracks[fm], fm, &sys.math);
        assert!(ctrl(sys.graph.fm_synth.as_ref(), "legato") > 0.5);
        sys.on_key_press(ui::key_of_black(BLACK_POLY), 100, 90);
        sys.on_key_release(ui::key_of_black(BLACK_POLY));
        assert_eq!(sys.state.tracks[fm].mono, 0);

        // OP pages are refused on non-FM tracks; drum kits stay poly.
        sys.state.tracks[0] = TrackParams::new(ENG_DRUM_MACHINE);
        sys.state.cur_track = 0;
        sys.state.edit_sec = EditSection::Global;
        sys.on_key_press(ui::key_of_black(0), 100, 100);
        sys.on_key_release(ui::key_of_black(0));
        assert_eq!(sys.state.edit_sec, EditSection::Global);
        sys.on_key_press(ui::key_of_black(BLACK_MONO), 100, 110);
        sys.on_key_release(ui::key_of_black(BLACK_MONO));
        assert_eq!(sys.state.tracks[0].mono, 0);

        // GLO held + PIT from the Seq screen jumps straight into EDIT/PIT.
        sys.state.cur_track = fm as u8;
        sys.state.screen = Screen::Seq;
        sys.on_button(Btn::Glo, true, 120);
        sys.on_key_press(ui::key_of_black(6), 100, 130);
        sys.on_key_release(ui::key_of_black(6));
        sys.on_button(Btn::Glo, false, 140);
        assert_eq!(sys.state.screen, Screen::Edit);
        assert_eq!(sys.state.edit_sec, EditSection::Pitch);
        // EDIT returns to GLO first.
        sys.on_button(Btn::Edit, true, 150);
        assert_eq!(sys.state.edit_sec, EditSection::Global);
    }

    #[test]
    fn persist_v3_round_trip_and_v2_compat() {
        let mut sys = TonaSystem::new_boxed();
        sys.state.tracks[4].mono = 1;
        sys.state.tracks[4].tune_semi = -7;
        sys.state.tracks[4].fine_cents = 12;
        sys.state.tracks[4].bend_range = 7;
        sys.state.tracks[4].glide = 0.5;
        sys.state.tracks[4].fm_op[2][0] = fm_ratio_norm(9);
        let mut buf = [0u8; persist::MAX_SAVE_LEN];
        let n = persist::encode_project(&sys.state, &mut buf).expect("fits");
        let mut loaded = GlobalState::new();
        assert!(persist::decode_project(&buf[..n], &mut loaded));
        let t = &loaded.tracks[4];
        assert_eq!(
            (t.mono, t.tune_semi, t.fine_cents, t.bend_range),
            (1, -7, 12, 7)
        );
        assert!((t.glide - 0.5).abs() < 0.01);
        assert_eq!(fm_ratio_of(t.fm_op[2][0]), FM_RATIOS[9]);

        // Projects saved by older firmware (v2) still load, with defaults for the new pages.
        let mut v2 = [0u8; persist::MAX_SAVE_LEN];
        let n2 = persist::encode_project_v2(&sys.state, &mut v2).expect("fits");
        assert!(n2 < n);
        let mut old = GlobalState::new();
        old.tracks[4].mono = 1;
        assert!(persist::decode_project(&v2[..n2], &mut old));
        assert_eq!(
            old.tracks[4].mono, 0,
            "v2 projects load with default voice mode"
        );
        assert_eq!(old.bpm, sys.state.bpm);
    }
}
