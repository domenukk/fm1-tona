//! Pure `#![no_std]` + `alloc` Rust M-VAVE FM-1 groovebox firmware (`fm1-tona`).
//!
//! Lock-free, priority-clean RTICX architecture powered by **real `tonband = "0.2.2"`**
//! and the **Monkey Groovebox** concepts from `rp2350_sampler_firmware`:
//! - **Priority 4 (`ALNK0`, 5.80 ms / 256 frames):** `Audio` **exclusively owns `TonaCore`**
//!   (`tonband 0.2.2` graph + sequencer + mastering + `JL_EQ` + 32-sample lookahead limiter).
//!   Never preempted by `Panel` and never blocks on `Draw` or `JL_FFT`!
//! - **Priority 3 (`TIMER5`, 10 kHz):** `Panel` scans 41 switches, 7 encoders, `MASTER` pot,
//!   strike velocity & polyphonic key aftertouch (`TouchControls`), battery divider, and drives
//!   all 41 LEDs with 4-phase flicker-free software PWM (`OFF`/`DIM`/`BRIGHT` + bi-color `PLAY`).
//! - **Priority 1 (`SPI1` + async `Draw`, ~25 FPS):** Exclusively owns `TonaGfx` + `HwFft` (`JL_FFT`).
//!   Copies a compact `UiSnapshot` + `fft_snap` in `< 12 µs`, then runs FFT, rendering, and
//!   dirty-strip SPI1 DMA **100% lock-free**. Also parses full TRS MIDI IN and handles flash I/O.

#![cfg_attr(target_os = "none", no_std)]
#![cfg_attr(target_os = "none", no_main)]

#[cfg(target_os = "none")]
#[fm1_rticx::app(dispatchers = [SOFT0])]
mod app {
    extern crate alloc;

    use alloc::boxed::Box;
    use core::{
        mem::MaybeUninit,
        sync::atomic::{AtomicBool, AtomicU8, AtomicU16, AtomicU32, Ordering},
    };
    use embedded_alloc::LlffHeap as Heap;
    use fm1_audio::{FRAME_RATE, MasterLevel, Refill, Stats, Stream};
    use fm1_controls::TapHold;
    use fm1_rticx::{
        bsp::{
            Board, Cpu0,
            display::{DisplayPort, SpiClock, on_spi1_interrupt},
            enter_download_mode,
            panel::{Button, Encoder, Event, Leds, PianoKey, PlayLedState, Switch, TouchControls},
            time::{Timers, cycles, ticks},
            trs_midi::TrsMidiRx,
        },
        rticx::asynchronous::{
            channel::{Receiver, Sender},
            make_channel,
        },
        time::{Clock, Timer5},
    };
    use tona_core::{
        TonaCore,
        gfx::TonaGfx,
        hwdsp::HwFft,
        math::MathTables,
        types::{
            BLOCK_FRAMES, Btn, Enc, FFT_N, InputEvent, LedFrame, SCREEN_H, SCREEN_W, TOAST_BAD_CRC,
            TOAST_FLASH_UNAVAIL, TOAST_LOADED, TOAST_SAVE_ERR, TOAST_SAVED, TOAST_SLOT_EMPTY,
            TOAST_TOO_LARGE, UiSnapshot,
        },
        ui::compute_led_frame,
    };

    const AUDIO_FRAMES: usize = BLOCK_FRAMES; // 256 frames per DMA half (5.80 ms @ 44.1 kHz)
    const AUDIO_BLOCK_TICKS: u32 = (AUDIO_FRAMES as u32) * FRAME_RATE.1;
    const AUDIO_FX_BUDGET_TICKS: u32 = (AUDIO_BLOCK_TICKS * 36) / 100;
    const AUDIO_SLOT_BUDGET_TICKS: u32 = (AUDIO_BLOCK_TICKS * 23) / 100;
    const Q23_MIN: i32 = -(1 << 23);
    const Q23_MAX: i32 = (1 << 23) - 1;

    // SRAM budget: 496 KiB (0x7C000) minus 16 KiB stacks minus ~20 KiB statics ≈ 460 KiB.
    // Reserve 424 KiB for embedded-alloc heap (TonaCore + tonband 0.2.2 + 44 KiB kit + 37 KiB plate + 4 KiB chorus + 16 KiB PFX + 28 KiB 4bpp fb).
    const HEAP_BYTES: usize = 424 * 1024;
    static mut HEAP_MEM: [MaybeUninit<u8>; HEAP_BYTES] = [MaybeUninit::uninit(); HEAP_BYTES];

    #[global_allocator]
    static HEAP: Heap = Heap::empty();

    #[used]
    #[unsafe(link_section = ".fm1_assets.keep")]
    static FM1_TONA_ASSET_TAG: [u8; 32] = *b"FM1-TONA v2.0 | TONBAND 0.2.2   ";

    // Zero-stack .bss buffers (keeps all RTIC stacks tiny inside dual 8 KiB SRAM stacks).
    static mut AUDIO_BLOCK: [[i32; 2]; AUDIO_FRAMES] = [[0; 2]; AUDIO_FRAMES];
    static mut STRIP_BUF: [u8; SCREEN_W * 8 * 2] = [0; SCREEN_W * 8 * 2];
    static mut DRAW_FFT: HwFft = HwFft::new();
    static mut DRAW_MATH: MathTables = MathTables::new();
    static mut SHARED_SNAP: UiSnapshot = UiSnapshot::empty();
    static mut LOCAL_SNAP: UiSnapshot = UiSnapshot::empty();
    #[cfg(feature = "flash-storage")]
    static mut SAVE_BUF: [u8; tona_core::persist::MAX_SAVE_LEN] =
        [0; tona_core::persist::MAX_SAVE_LEN];

    static DRAW_CLAIMED: AtomicBool = AtomicBool::new(false);
    static AUDIO_PAUSED: AtomicBool = AtomicBool::new(false);
    static NOW_MS: AtomicU32 = AtomicU32::new(0);

    // Lock-free flash SAVE_BUF ownership state machine:
    // 0 = idle (Audio may encode/request), 1 = save encoded (Draw writes),
    // 2 = load requested (Draw reads), 3 = load ready in SAVE_BUF (Audio decodes).
    const FLASH_IDLE: u8 = 0;
    const FLASH_SAVE_READY: u8 = 1;
    const FLASH_LOAD_REQ: u8 = 2;
    const FLASH_LOAD_READY: u8 = 3;
    static FLASH_CMD: AtomicU8 = AtomicU8::new(FLASH_IDLE);
    static FLASH_SLOT: AtomicU8 = AtomicU8::new(0);
    static FLASH_LEN: AtomicU16 = AtomicU16::new(0);

    // Lock-free spectrum feedback from Draw (prio 1) -> Audio snapshot (prio 3)
    static FFT_RUNS: AtomicU32 = AtomicU32::new(0);
    static mut SPEC_BINS_OUT: [u8; tona_core::types::SPEC_BANDS] =
        [0; tona_core::types::SPEC_BANDS];
    static mut SPEC_PEAK_OUT: [u8; tona_core::types::SPEC_BANDS] =
        [0; tona_core::types::SPEC_BANDS];
    static SPEC_DIRTY: AtomicBool = AtomicBool::new(false);

    /// Fixed 32-entry ring buffer for lock-free Panel/MIDI -> Audio event handoff.
    const INPUT_Q_LEN: usize = 32;
    pub struct InputQueue {
        buf: [InputEvent; INPUT_Q_LEN],
        rd: usize,
        wr: usize,
    }

    impl InputQueue {
        const fn new() -> Self {
            Self {
                buf: [InputEvent::KeyRelease { key: 0 }; INPUT_Q_LEN],
                rd: 0,
                wr: 0,
            }
        }

        fn push(&mut self, ev: InputEvent) {
            let next = (self.wr + 1) & (INPUT_Q_LEN - 1);
            if next != self.rd {
                self.buf[self.wr] = ev;
                self.wr = next;
            }
        }

        fn pop(&mut self) -> Option<InputEvent> {
            if self.rd == self.wr {
                return None;
            }
            let ev = self.buf[self.rd];
            self.rd = (self.rd + 1) & (INPUT_Q_LEN - 1);
            Some(ev)
        }
    }

    fn apply_master_gain(block: &mut [[i32; 2]; AUDIO_FRAMES], from: MasterLevel, to: MasterLevel) {
        let fixed = |level: MasterLevel| {
            let raw = i32::from(level.raw());
            raw + (raw >> 9) // 0..=1023 -> Q10 including exact unity 1024
        };
        let from = fixed(from);
        let to = fixed(to);
        if from == 1024 && to == 1024 {
            for frame in block.iter_mut() {
                frame[0] = frame[0].clamp(Q23_MIN, Q23_MAX);
                frame[1] = frame[1].clamp(Q23_MIN, Q23_MAX);
            }
            return;
        }
        let mut gain = from * (AUDIO_FRAMES as i32);
        let shift = 10 + AUDIO_FRAMES.ilog2();
        for frame in block.iter_mut() {
            gain += to - from;
            for ch in frame.iter_mut() {
                let scaled = (i64::from(*ch) * i64::from(gain)) >> shift;
                *ch = scaled.clamp(i64::from(Q23_MIN), i64::from(Q23_MAX)) as i32;
            }
        }
    }

    #[inline(never)]
    fn boot_system() -> (&'static mut TonaCore, &'static mut TonaGfx) {
        // Initialize embedded-alloc heap ONCE before any tonband 0.2.2 allocation.
        // SAFETY: called once single-threaded from #[init] before interrupts/tasks start.
        unsafe {
            let ptr = core::ptr::addr_of_mut!(HEAP_MEM) as *mut u8;
            HEAP.init(ptr as usize, HEAP_BYTES);
        }
        let core = Box::leak(TonaCore::new_boxed());
        let gfx = Box::leak(Box::new(TonaGfx::new()));
        (core, gfx)
    }

    #[shared]
    struct Shared {
        input_q: InputQueue,
        ui_snap: &'static mut UiSnapshot,
        fft_snap: [i16; FFT_N],
        leds: LedFrame,
        master_level: MasterLevel,
        audio_stats: Stats,
    }

    #[init]
    fn init() -> (Shared, TaskInits) {
        let board = Board::take().expect("CPU0 board");
        let (core, gfx) = boot_system();
        core.state.flash_ok = cfg!(feature = "flash-storage");

        #[cfg(feature = "flash-storage")]
        let storage = board.take_storage();

        let trs = board.take_trs_midi();
        let mut controls = board.panel.into_touch_controls();
        controls.enable_battery();
        let stream: Cpu0<Stream<'static, AUDIO_FRAMES>> = board
            .audio
            .into_stream_with_frames::<AUDIO_FRAMES>()
            .expect("ALNK0 audio start")
            .into();
        let timer = Clock::start(board.timers.with_panel_scan_rate());
        let delay = timer.clock();
        let (dirty_tx, dirty_rx) = make_channel!((), 1);

        // SAFETY: #[init] runs once single-threaded before interrupts/tasks start.
        let audio_block = unsafe { &mut *core::ptr::addr_of_mut!(AUDIO_BLOCK) };
        // SAFETY: #[init] runs once single-threaded before interrupts/tasks start.
        let shared_snap = unsafe { &mut *core::ptr::addr_of_mut!(SHARED_SNAP) };
        core.state.capture_snapshot(shared_snap);
        let init_leds = compute_led_frame(&core.state, 0);

        (
            Shared {
                input_q: InputQueue::new(),
                ui_snap: shared_snap,
                fft_snap: [0; FFT_N],
                leds: init_leds,
                master_level: MasterLevel::MAX,
                audio_stats: Stats::default(),
            },
            TaskInits {
                panel: Panel {
                    controls: controls.into(),
                    timer,
                    leds: Leds::default(),
                    octave_hold: TapHold::new(2 * Timers::TICK_HZ),
                    dirty_tx,
                    pwm_phase: 0,
                    last_bat_raw: 0,
                    last_bat_low: false,
                },
                audio: Audio {
                    stream,
                    core,
                    block: audio_block,
                    gain: MasterLevel::MIN,
                    stats: Stats::default(),
                    pub_div: 0,
                    ms_rem: 0,
                    real_overruns: 0,
                },
                draw: Draw {
                    port: Some(board.display.into()),
                    gfx: Some(gfx),
                    dirty_rx,
                    delay,
                    trs: trs.map(Cpu0::from),
                    midi_status: 0,
                    midi_d1: 0,
                    midi_have_d1: false,
                    #[cfg(feature = "flash-storage")]
                    storage: storage.map(Cpu0::from),
                },
            },
        )
    }

    #[post_init]
    fn start() {
        Draw::spawn(()).expect("draw starts once");
    }

    fn map_button(b: Button) -> Btn {
        match b {
            Button::OctaveDown => Btn::OctDown,
            Button::OctaveUp => Btn::OctUp,
            Button::Fx => Btn::Fx,
            Button::Sel => Btn::Sel,
            Button::Env => Btn::Env,
            Button::Lfo => Btn::Lfo,
            Button::Edit => Btn::Edit,
            Button::Glo => Btn::Glo,
            Button::Home => Btn::Home,
            Button::Save => Btn::Save,
            Button::Arp => Btn::Arp,
            Button::Seq => Btn::Seq,
            Button::Play => Btn::Play,
            Button::Rec => Btn::Rec,
        }
    }

    fn map_encoder(e: Encoder) -> Enc {
        match e {
            Encoder::Select => Enc::Select,
            Encoder::Presets => Enc::Presets,
            Encoder::Algorithm => Enc::Algorithm,
            Encoder::Knob1 => Enc::Knob1,
            Encoder::Knob2 => Enc::Knob2,
            Encoder::Knob3 => Enc::Knob3,
            Encoder::Knob4 => Enc::Knob4,
        }
    }

    #[task(binds = TIMER5, priority = 3, shared = [input_q, leds, master_level])]
    struct Panel {
        controls: Cpu0<TouchControls>,
        timer: Timer5,
        leds: Leds,
        octave_hold: TapHold,
        dirty_tx: Sender<'static, (), 1>,
        pwm_phase: u8,
        last_bat_raw: u16,
        last_bat_low: bool,
    }

    impl RticTask for Panel {
        fn exec(&mut self) {
            self.timer.on_interrupt();
            let Some((scan, touch)) = self.controls.scan(&self.leds) else {
                return;
            };
            let now_ms = NOW_MS.load(Ordering::Relaxed);

            // Safe recovery chord: hold OCT- + OCT+ for 2 s -> USB download mode
            let rescue = scan.is_down(Button::OctaveDown) && scan.is_down(Button::OctaveUp);
            if self.octave_hold.update_level(rescue, ticks()) {
                enter_download_mode();
            }

            let mut changed = false;
            let mut new_master: Option<MasterLevel> = None;
            let bat_raw = scan.battery_raw();
            let bat_low = scan.battery_low();
            let bat_changed = match (bat_raw, bat_low) {
                (Some(r), Some(l)) => r.abs_diff(self.last_bat_raw) >= 4 || l != self.last_bat_low,
                (Some(r), None) => r.abs_diff(self.last_bat_raw) >= 8,
                _ => false,
            };

            // Tiny < 1 µs lock to enqueue events
            self.shared().input_q.lock(|q| {
                for ev in scan.events() {
                    changed = true;
                    match ev {
                        Event::Pressed(Switch::Button(b)) => {
                            q.push(InputEvent::Button {
                                btn: map_button(b),
                                pressed: true,
                                now_ms,
                            });
                        }
                        Event::Released(Switch::Button(b)) => {
                            q.push(InputEvent::Button {
                                btn: map_button(b),
                                pressed: false,
                                now_ms,
                            });
                        }
                        Event::Pressed(Switch::Piano(k)) => {
                            let vel = touch.velocity(k).unwrap_or(108);
                            q.push(InputEvent::KeyPress {
                                key: k.index(),
                                vel,
                                now_ms,
                            });
                        }
                        Event::Released(Switch::Piano(k)) => {
                            q.push(InputEvent::KeyRelease { key: k.index() });
                        }
                        Event::Turned { encoder, detents } => {
                            q.push(InputEvent::Encoder {
                                enc: map_encoder(encoder),
                                detents,
                                now_ms,
                            });
                        }
                        Event::MasterChanged(Some(level)) => {
                            new_master = Some(level);
                        }
                        Event::MasterChanged(None) => {}
                    }
                }
                for (key, pressure) in touch.pressure_changes() {
                    q.push(InputEvent::KeyPressure {
                        key: key.index(),
                        pressure,
                    });
                    changed = true;
                }
                if bat_changed {
                    let r = bat_raw.unwrap_or(self.last_bat_raw);
                    let l = bat_low.unwrap_or(self.last_bat_low);
                    self.last_bat_raw = r;
                    self.last_bat_low = l;
                    q.push(InputEvent::Battery { raw: r, low: l });
                }
            });

            if let Some(level) = new_master {
                self.shared().master_level.lock(|m| *m = level);
            }

            // 4-phase flicker-free software PWM across all 41 LEDs (227 Hz @ 25% dim duty)
            let lf = self.shared().leds.lock(|l| *l);
            self.pwm_phase = (self.pwm_phase + 1) & 3;
            let dim_on = self.pwm_phase == 0;
            let btn_lit = lf.btn_bright | if dim_on { lf.btn_dim } else { 0 };
            let key_lit = lf.key_bright | if dim_on { lf.key_dim } else { 0 };

            for b in Button::ALL {
                if b == Button::Play {
                    continue;
                }
                self.leds.set(b, (btn_lit & (1 << (b as u16))) != 0);
            }
            self.leds.set_play(match lf.play_mode {
                LedFrame::PLAY_GREEN => PlayLedState::Green,
                LedFrame::PLAY_BOTH => PlayLedState::Both,
                LedFrame::PLAY_OFF => PlayLedState::Off,
                _ => PlayLedState::Red,
            });
            for k in PianoKey::all() {
                self.leds.set(k, (key_lit & (1 << k.index())) != 0);
            }

            if changed {
                let _ = self.dirty_tx.try_send(());
            }
        }
    }

    #[task(binds = ALNK0, priority = 4, shared = [input_q, ui_snap, fft_snap, leds, master_level, audio_stats])]
    struct Audio {
        stream: Cpu0<Stream<'static, AUDIO_FRAMES>>,
        core: &'static mut TonaCore,
        block: &'static mut [[i32; 2]; AUDIO_FRAMES],
        gain: MasterLevel,
        stats: Stats,
        pub_div: u8,
        ms_rem: u32,
        real_overruns: u32,
    }

    impl RticTask for Audio {
        fn exec(&mut self) {
            if AUDIO_PAUSED.load(Ordering::Relaxed) {
                let block = &mut self.block;
                let res = self.stream.try_write_with(|| {
                    block.fill([0; 2]);
                    &**block
                });
                if res != Refill::WouldBlock {
                    self.ms_rem += (AUDIO_FRAMES as u32) * 1000;
                    let inc = self.ms_rem / 44_100;
                    self.ms_rem %= 44_100;
                    NOW_MS.fetch_add(inc, Ordering::Relaxed);
                }
                return;
            }
            let started = cycles();
            let now_ms = NOW_MS.load(Ordering::Relaxed);
            let master = self.shared().master_level.lock(|m| *m);
            let prev_gain = self.gain;

            // Drain Panel/MIDI/Toast events quickly without locking during DSP
            let mut had_input = false;
            self.shared().input_q.lock(|q| {
                while let Some(ev) = q.pop() {
                    had_input = true;
                    self.core.apply_input_event(ev);
                }
            });
            let prev_step = self.core.state.cur_step;

            // Handle lock-free flash requests owned by Audio side
            #[cfg(feature = "flash-storage")]
            {
                let fcmd = FLASH_CMD.load(Ordering::Acquire);
                if fcmd == FLASH_LOAD_READY {
                    let len = FLASH_LEN.load(Ordering::Relaxed) as usize;
                    // SAFETY: FLASH_CMD == FLASH_LOAD_READY grants Audio exclusive access to SAVE_BUF.
                    let buf = unsafe { &*core::ptr::addr_of!(SAVE_BUF) };
                    if len <= buf.len()
                        && tona_core::persist::decode_project(&buf[..len], &mut self.core.state)
                    {
                        self.core.state.set_toast_code(TOAST_LOADED, now_ms);
                    } else {
                        self.core.state.set_toast_code(TOAST_BAD_CRC, now_ms);
                    }
                    FLASH_CMD.store(FLASH_IDLE, Ordering::Release);
                } else if fcmd == FLASH_IDLE {
                    if let Some(slot) = self.core.state.save_req.take() {
                        // SAFETY: FLASH_CMD == FLASH_IDLE grants Audio exclusive access to SAVE_BUF.
                        let buf = unsafe { &mut *core::ptr::addr_of_mut!(SAVE_BUF) };
                        if let Some(n) = tona_core::persist::encode_project(&self.core.state, buf) {
                            FLASH_SLOT.store(slot, Ordering::Relaxed);
                            FLASH_LEN.store(n as u16, Ordering::Relaxed);
                            FLASH_CMD.store(FLASH_SAVE_READY, Ordering::Release);
                        } else {
                            self.core.state.set_toast_code(TOAST_TOO_LARGE, now_ms);
                        }
                    } else if let Some(slot) = self.core.state.load_req.take() {
                        FLASH_SLOT.store(slot, Ordering::Relaxed);
                        FLASH_CMD.store(FLASH_LOAD_REQ, Ordering::Release);
                    }
                }
            }
            #[cfg(not(feature = "flash-storage"))]
            {
                let _ = self.core.state.save_req.take();
                let _ = self.core.state.load_req.take();
            }

            if core::mem::take(&mut self.core.state.reset_req) {
                self.core.factory_reset(now_ms);
            }

            // Copy latest spectrum computed lock-free by Draw (if ready)
            if SPEC_DIRTY.swap(false, Ordering::AcqRel) {
                // SAFETY: Draw only writes SPEC_BINS_OUT/SPEC_PEAK_OUT before setting SPEC_DIRTY=true.
                let bins = unsafe { &*core::ptr::addr_of!(SPEC_BINS_OUT) };
                let peaks = unsafe { &*core::ptr::addr_of!(SPEC_PEAK_OUT) };
                self.core.state.spec_bins.copy_from_slice(bins);
                self.core.state.spec_peak.copy_from_slice(peaks);
                self.core.state.hwfft_runs = FFT_RUNS.load(Ordering::Relaxed);
            }

            // Exclusively render tonband 0.2.2 graph -> JL_EQ -> 32-sample lookahead limiter (ZERO locks held!)
            let result = self.stream.try_write_with(|| {
                self.core.render_block_q23_budgeted(
                    self.block,
                    &|| cycles().wrapping_sub(started) >= AUDIO_FX_BUDGET_TICKS,
                    &|| cycles().wrapping_sub(started) >= AUDIO_SLOT_BUDGET_TICKS,
                );
                apply_master_gain(self.block, prev_gain, master);
                &*self.block
            });

            if result == Refill::Written {
                self.gain = master;
            }
            let ended = cycles();
            if result != Refill::WouldBlock {
                self.ms_rem += (AUDIO_FRAMES as u32) * 1000;
                let inc = self.ms_rem / 44_100;
                self.ms_rem %= 44_100;
                NOW_MS.fetch_add(inc, Ordering::Relaxed);

                let elapsed = ended.wrapping_sub(started);
                let pct = (elapsed.saturating_mul(100)) / AUDIO_BLOCK_TICKS.max(1);
                self.core.state.cpu_pct = pct;
                if pct > self.core.state.max_cpu_pct {
                    self.core.state.max_cpu_pct = pct;
                }
                if pct >= 68 {
                    self.core.shed_voice_if_hot();
                }
                if result == Refill::Late {
                    self.real_overruns = self.real_overruns.saturating_add(1);
                }
                let _ = self.stats.record_with_refill(started, ended, result);
                self.core.state.overruns = self.real_overruns;
                self.shared().audio_stats.lock(|s| *s = self.stats);

                // Publish LedFrame (~86 Hz) and FFT/UiSnapshot (~43 Hz), or immediately on input/step
                self.pub_div = self.pub_div.wrapping_add(1);
                let urgent = had_input || self.core.state.cur_step != prev_step;
                if urgent || (self.pub_div & 1) == 0 {
                    let new_leds = compute_led_frame(&self.core.state, now_ms);
                    self.shared().leds.lock(|l| *l = new_leds);
                }
                if urgent || (self.pub_div & 3) == 0 {
                    self.shared()
                        .fft_snap
                        .lock(|f| self.core.copy_fft_window(f));
                    self.shared()
                        .ui_snap
                        .lock(|s| self.core.state.capture_snapshot(s));
                }
            }
        }
    }

    #[task(binds = SPI1, priority = 1, init = generated)]
    struct SpiDone;
    impl RticTask for SpiDone {
        fn exec(&mut self) {
            on_spi1_interrupt();
        }
    }

    #[async_task(priority = 1, shared = [input_q, ui_snap, fft_snap])]
    struct Draw {
        port: Option<Cpu0<DisplayPort>>,
        gfx: Option<&'static mut TonaGfx>,
        dirty_rx: Receiver<'static, (), 1>,
        delay: fm1_rticx::time::Clock,
        trs: Option<Cpu0<TrsMidiRx>>,
        midi_status: u8,
        midi_d1: u8,
        midi_have_d1: bool,
        #[cfg(feature = "flash-storage")]
        storage: Option<Cpu0<fm1::storage::StoragePort>>,
    }

    impl Draw {
        fn poll_trs_midi(&mut self, now_ms: u32) {
            let mut raw = [0u8; 24];
            let mut n = 0usize;
            if let Some(rx) = self.trs.as_mut() {
                use embedded_hal_nb::serial::Read;
                while n < raw.len() {
                    match rx.read() {
                        Ok(byte) => {
                            raw[n] = byte;
                            n += 1;
                        }
                        Err(embedded_hal_nb::nb::Error::WouldBlock) => break,
                        Err(_) => {
                            self.midi_status = 0;
                            self.midi_have_d1 = false;
                            break;
                        }
                    }
                }
            }
            if n == 0 {
                return;
            }
            self.shared().input_q.lock(|q| {
                for &byte in &raw[..n] {
                    // System Real-Time transport messages
                    if byte >= 0xF8 {
                        match byte {
                            0xFA | 0xFB => q.push(InputEvent::MidiTransport { start: true }),
                            0xFC => q.push(InputEvent::MidiTransport { start: false }),
                            _ => {}
                        }
                        continue;
                    }
                    if byte & 0x80 != 0 {
                        self.midi_status = byte;
                        self.midi_have_d1 = false;
                        continue;
                    }
                    let status = self.midi_status;
                    let st = status & 0xF0;
                    let ch = (status & 0x0F) + 1;
                    match st {
                        0x90 | 0x80 => {
                            if !self.midi_have_d1 {
                                self.midi_d1 = byte;
                                self.midi_have_d1 = true;
                            } else {
                                let note = self.midi_d1;
                                let vel = byte;
                                self.midi_have_d1 = false;
                                if st == 0x90 && vel > 0 {
                                    q.push(InputEvent::MidiNoteOn { ch, note, vel });
                                } else {
                                    q.push(InputEvent::MidiNoteOff { ch, note });
                                }
                            }
                        }
                        0xA0 => {
                            if !self.midi_have_d1 {
                                self.midi_d1 = byte;
                                self.midi_have_d1 = true;
                            } else {
                                let note = self.midi_d1;
                                self.midi_have_d1 = false;
                                q.push(InputEvent::MidiPolyPressure {
                                    ch,
                                    note,
                                    pressure: byte,
                                });
                            }
                        }
                        0xB0 => {
                            if !self.midi_have_d1 {
                                self.midi_d1 = byte;
                                self.midi_have_d1 = true;
                            } else {
                                let cc = self.midi_d1;
                                self.midi_have_d1 = false;
                                q.push(InputEvent::MidiCc { ch, cc, val: byte });
                            }
                        }
                        0xC0 => {
                            q.push(InputEvent::MidiProgChg {
                                ch,
                                prog: byte,
                                now_ms,
                            });
                        }
                        0xD0 => {
                            q.push(InputEvent::MidiChannelPressure { ch, pressure: byte });
                        }
                        0xE0 => {
                            if !self.midi_have_d1 {
                                self.midi_d1 = byte;
                                self.midi_have_d1 = true;
                            } else {
                                let raw14 = (i16::from(byte) << 7) | i16::from(self.midi_d1);
                                self.midi_have_d1 = false;
                                q.push(InputEvent::MidiPitchBend {
                                    ch,
                                    val: raw14 - 8192,
                                });
                            }
                        }
                        _ => {}
                    }
                }
            });
        }

        fn handle_flash(&mut self, now_ms: u32) {
            #[cfg(feature = "flash-storage")]
            {
                let cmd = FLASH_CMD.load(Ordering::Acquire);
                if cmd != FLASH_SAVE_READY && cmd != FLASH_LOAD_REQ {
                    return;
                }
                let Some(mut port) = self.storage.take() else {
                    FLASH_CMD.store(FLASH_IDLE, Ordering::Release);
                    return;
                };
                let slot = FLASH_SLOT.load(Ordering::Relaxed);
                // SAFETY: FLASH_CMD is FLASH_SAVE_READY or FLASH_LOAD_REQ -> Draw owns SAVE_BUF exclusively.
                let buf = unsafe { &mut *core::ptr::addr_of_mut!(SAVE_BUF) };
                AUDIO_PAUSED.store(true, Ordering::Relaxed);
                // SAFETY: single-core CPU0 image with audio paused during blocking flash I/O.
                let opened = unsafe { port.open(*b"TONA") };
                let mut toast_code = 0u8;
                let mut keep_load_ready = false;
                match opened {
                    Ok(mut store) => {
                        if cmd == FLASH_SAVE_READY {
                            let len = (FLASH_LEN.load(Ordering::Relaxed) as usize).min(buf.len());
                            let _ = store.reclaim(slot);
                            toast_code = if store.save(slot, &buf[..len]).is_ok() {
                                TOAST_SAVED
                            } else {
                                TOAST_SAVE_ERR
                            };
                        } else {
                            match store.load(slot, buf) {
                                Ok(Some(n)) => {
                                    FLASH_LEN.store(n as u16, Ordering::Relaxed);
                                    FLASH_CMD.store(FLASH_LOAD_READY, Ordering::Release);
                                    keep_load_ready = true;
                                }
                                _ => {
                                    toast_code = TOAST_SLOT_EMPTY;
                                }
                            }
                        }
                    }
                    Err(_) => {
                        toast_code = TOAST_FLASH_UNAVAIL;
                    }
                }
                AUDIO_PAUSED.store(false, Ordering::Relaxed);
                self.storage = Some(port);
                if !keep_load_ready {
                    FLASH_CMD.store(FLASH_IDLE, Ordering::Release);
                }
                if toast_code != 0 {
                    self.shared().input_q.lock(|q| {
                        q.push(InputEvent::Toast {
                            code: toast_code,
                            now_ms,
                        });
                    });
                }
            }
            #[cfg(not(feature = "flash-storage"))]
            let _ = now_ms;
        }
    }

    impl RticAsyncTask for Draw {
        type SpawnInput = ();
        async fn exec(&mut self, (): ()) {
            use embedded_hal_async::delay::DelayNs;
            let mut lcd = self
                .port
                .take()
                .expect("one LCD")
                .into_inner()
                .init_with_clock(SpiClock::Div1)
                .expect("LCD init");
            let gfx = self.gfx.take().expect("one gfx");

            assert!(
                !DRAW_CLAIMED.swap(true, Ordering::AcqRel),
                "Draw spawned once"
            );
            // SAFETY: DRAW_CLAIMED guarantees exclusive single-instance access in Draw::exec.
            let strip = unsafe { &mut *core::ptr::addr_of_mut!(STRIP_BUF) };
            // SAFETY: DRAW_CLAIMED guarantees exclusive single-instance access in Draw::exec.
            let fft = unsafe { &mut *core::ptr::addr_of_mut!(DRAW_FFT) };
            // SAFETY: DRAW_CLAIMED guarantees exclusive single-instance access in Draw::exec.
            let math = unsafe { &mut *core::ptr::addr_of_mut!(DRAW_MATH) };
            // SAFETY: DRAW_CLAIMED guarantees exclusive single-instance access in Draw::exec.
            let snap = unsafe { &mut *core::ptr::addr_of_mut!(LOCAL_SNAP) };
            fft.init();
            math.init();
            {
                let mut async_lcd = lcd.as_async(&mut self.delay).expect("async LCD");
                let _ = async_lcd
                    .fill_rect(0, 0, SCREEN_W as u16, SCREEN_H as u16, 0)
                    .await;
                let _ = async_lcd.flush().await;
            }

            loop {
                let now_ms = NOW_MS.load(Ordering::Relaxed);
                self.poll_trs_midi(now_ms);
                self.handle_flash(now_ms);

                // Tiny < 12 µs snapshot copy; everything below runs 100% LOCK-FREE!
                let mut mono = [0i16; FFT_N];
                self.shared().fft_snap.lock(|f| mono = *f);
                self.shared().ui_snap.lock(|s| {
                    // Copy in-place without putting UiSnapshot on the stack
                    unsafe {
                        // SAFETY: both pointers refer to distinct static UiSnapshot structs.
                        core::ptr::copy_nonoverlapping(
                            *s as *const UiSnapshot,
                            snap as *mut UiSnapshot,
                            1,
                        );
                    }
                });

                // Run hardware JL_FFT 128-pt spectrum analyzer lock-free
                fft.compute_spectrum(&mono, &mut snap.spec_bins, &mut snap.spec_peak);
                if !SPEC_DIRTY.load(Ordering::Acquire) {
                    // SAFETY: Audio only reads SPEC_BINS_OUT/SPEC_PEAK_OUT when SPEC_DIRTY is true.
                    unsafe {
                        (*core::ptr::addr_of_mut!(SPEC_BINS_OUT)).copy_from_slice(&snap.spec_bins);
                        (*core::ptr::addr_of_mut!(SPEC_PEAK_OUT)).copy_from_slice(&snap.spec_peak);
                    }
                    FFT_RUNS.store(fft.runs, Ordering::Relaxed);
                    SPEC_DIRTY.store(true, Ordering::Release);
                }

                // Render 240×240 frame & stream ONLY dirty 8-row RGB565 strips over SPI1 DMA
                gfx.render_snapshot(snap, math, now_ms);
                let pal = snap.palette;
                let mut y = 0usize;
                while y < SCREEN_H {
                    if gfx.encode_strip_if_dirty(y, pal, strip) {
                        let mut async_lcd = lcd.as_async(&mut self.delay).expect("async LCD");
                        let _ = async_lcd
                            .write_rect_buffered(0, y as u16, SCREEN_W as u16, 8, strip)
                            .await;
                        let _ = async_lcd.flush().await;
                    }
                    y += 8;
                }

                // ~25 FPS steady pacing; wakes immediately on panel events
                let _ = self.dirty_rx.try_recv();
                let mut wait_ms = 40u32;
                while wait_ms > 0 {
                    self.delay.delay_us(10_000).await;
                    wait_ms = wait_ms.saturating_sub(10);
                    if !self.dirty_rx.is_empty() {
                        break;
                    }
                }
            }
        }
    }

    #[panic_handler]
    fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
        let _ = AUDIO_FRAMES;
        enter_download_mode()
    }
}

#[cfg(not(target_os = "none"))]
fn main() {
    println!("Build tona-fm1 for PI32v2 with ./scripts/build-fm1.sh");
}
