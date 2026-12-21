# fm1-tona

Pure **`#![no_std]` + `alloc` Rust** groovebox firmware for the **M-VAVE FM-1** pocket synthesizer (JieLi AC791N / WL82, 240 MHz PI32v2 with `fprev1` FPU, `JL_EQ` 64-biquad hardware EQ, `JL_FFT` hardware FFT/vector DSP, 240×240 ST7789 IPS LCD, 27 LED keys with strike velocity & polyphonic aftertouch, 14 LED buttons, 7 encoders, `MASTER` pot, and TRS MIDI IN).

Powered by **real `tonband = "0.2.2"` `GraphNode`s** (vendored under `vendor/tonband` with a clean opt-in **`mcu-lite`** Cargo feature and runtime-configurable **`DrumMachineNode`**) and faithfully preserving the concepts, UI language, and `"Monkey Business"` starter project from [`rp2350_sampler_firmware`](https://github.com/domenukk/rp2350_sampler_firmware) ("Monkey Groovebox").

---

## Architecture & Heritage

### Real `tonband = "0.2.2"` Direct-`GraphNode` Runner
`crates/tona-core/src/audio_graph.rs` drives `tonband 0.2.2` nodes directly via `TonaGraph` (bypassing `AudioThreadState`'s ~280 KiB DAW scheduler/telemetry overhead so the real DSP engines fit comfortably inside FM-1's 496 KiB SRAM and `fm1-assets.ld` XIP window):

- **All 5 starter engines (real `tonband 0.2.2` nodes):**
  - **T1 (`SamplerNode::new_embedded`):** 8-pad RAM kit (mono decay-matched lengths on FM-1: `44 KiB`; full stereo on host).
  - **T2 (`PolySynthNode`):** Velvety Juno/Rhodes pad (host unison `0.66`, hardware unison `0.0` with `detune = 0.16`, `spread = 0.80`).
  - **T3 (`DrumMachineNode::with_config`):** Tight 52 Hz UKG kick, snare, hats, and organic percussion (`max_synth_voices: 2`, `max_active_samples: 4`, `DrumOutputMode::MixOnly` on FM-1; `16`/`32` on host).
  - **T4 (`SynthNode`):** Warm Moog/Juno sub-funk bass.
  - **T5 (`FmSynthNode`):** 4-operator FM electric-bell hook (1× native rate under `mcu-lite`; 2× oversampled on host).
  - Tracks T6–T8 (`WAVETABLE`, `HOWLER`, `RESONATOR`) share the closest live `tonband` slot with tailored presets; all 12 engine slots remain browsable on the `ALGORITHM` encoder.
- **Per-track Factory FX Rack (`SEL` → `SEL`):**
  - `0 BYPASS` — Direct dry signal (zero-copy mixed straight from `tonband`'s `AudioBuffer`)
  - `1 [F] DUB DLY` — Boosted ping-pong dub delay & plate reverb aux sends
  - `2 [F] LO-FI` — Real `tonband::BitcrusherNode` → compact zero-stack stereo 2-pole Chamberlin SVF lowpass (`LofiFilter`)
  - `3 [F] WIDE` — M/S stereo widening + lush Dattorro plate send
  - Soft auto-bypass engages automatically under CPU load (`!BYP CPU` badge).
- **Master & Aux Chain:**
  - **Chorus (`StereoChorusNode`):** Compact `1024`-frame `i16` quadrature stereo chorus (`4 KiB` heap).
  - **Aux 1 (`PlateReverbNode`):** Ported JAES 1997 Jon Dattorro Figure-8 Plate Reverb (`i16`, `0.55×` = ~37 KiB on FM-1), with silent-tail gating.
  - **Aux 2 (`AuxDelayNode`):** Sub-rate `i16` stereo ping-pong dub delay (`16 KiB`, `0.02..=0.35 s` covering dotted 1/8 @ 128 BPM).
  - **Performance (`PerformFxNode`):** 12 live DJ punch-in FX on a compact `i16` ring (stutter 1/8, 1/16, 1/32, tape brake, reverse, HPF+/LPF− sweeps, bitcrush, trance gate, pitch riser, freeze, wash). Skips idle `feed_dry` off `Screen::Perform`.
  - **Tape (`TapeWarmthNode`):** Zero-heap even-harmonic analog saturation + DC blocker.
  - **Hardware EQ (`HwEqNode`):** FM-1 dedicated **`JL_EQ`** silicon running **ping-pong double-buffered 1-block async DMA** (zero intermediate copy, `0.0%` busy-poll) across the active non-bypass sections of the 6-biquad mastering chain (28 Hz sub-sonic HPF guard, LPF, 90 Hz low shelf, 340 Hz peak, 2.95 kHz peak, 8.2 kHz air shelf) at full `44.1 kHz` — never bypassed.
  - **Limiter (`MasterLimiterNode`):** Zero-clip **32-sample lookahead true-peak limiter** with O(1) amortized window max, always-on 20 Hz DC blocker, asymptotic soft-knee safety cap (`-0.3 dBFS` ceiling), NaN guards, live `GR` meter, and `LIM: SAFE`/`ACTIVE` guard badge — never bypassed.

### Clean `tonband 0.2.2` Improvements (`vendor/tonband`, exported as [`tonband-mcu-lite.patch`](./tonband-mcu-lite.patch) · upstreamed in [`domenukk/tona#1`](https://github.com/domenukk/tona/pull/1))
All embedded optimizations are cleanly separated behind an opt-in **`mcu-lite`** Cargo feature (leaving desktop/host quality 100% untouched) or exposed as runtime configuration:
1. **`mcu-lite` feature (`vendor/tonband/Cargo.toml`):**
   - `modules/fm/operators.rs` — 1× FM operator synthesis path (skips 2× oversample buffer & downsampler).
   - `modules/poly_synth/voices/oscillator_voice/filter/{mod,oversample}.rs` — fully gates out 2× nonlinear-filter oversampling (verified unlinked via `llvm-nm`).
   - `dsp/sinc_interp/mod.rs` — 4-point Hermite interpolator in place of 32/8-tap sinc (saves ~42 KiB `.rodata`, verified unlinked).
   - `dsp/blep.rs` — 2-point quadratic `PolyBLEP` in place of the 8-point 7th-order septic B-spline residual.
   - `dsp/oscillator/mod.rs` — direct `f32` wrapping phase accumulator via `wrap_unit_phase` (skips `u64`↔`f32` conversions per sample on scalar paths).
   - `modules/poly_synth/voices/oscillator_voice/waveforms/mod.rs` — `#[inline(never)]` on 9 complex patch generators, shrinking `generate_waveform_scalar_with_frac` **7.2×** (`41.1 KiB → 5.7 KiB`) for XIP icache locality.
   - `graph/data_value.rs` — skips redundant batch non-finite sanitization (handled at `tona-core` boundary & limiter).
2. **Runtime-configurable `DrumMachineNode` (`modules/drum_machine/{mod,params,render,tests}.rs`):**
   - `DrumPadBank` per-slot arrays converted to right-sized `Vec`s allocated once at construction.
   - New strongly typed `DrumMachineConfig` + `DrumOutputMode::{AllPads, MixOnly}` via `DrumMachineNode::with_config(config)` (recycles per-pad outputs immediately instead of populating 16 unused ports), covered by `with_config_caps_polyphony_and_mix_only_outputs`.
   - O(1) `PadCvBuffers::has_any` fast-path skips scanning 80 CV slots when no pad CV cables are connected.
3. **`AudioBufferPool` & double-zeroing cleanup (`buffer_pool/pool.rs`, `modules/synth/mod.rs`, `modules/fm/mod.rs`):** Reuses same-length pooled buffers via `vec.fill(0.0)` instead of `clear() + resize()`, and removes redundant `.fill(0.0)` calls immediately after `pool.get_audio_buffer(...)`.

### Half-Rate-to-44.1 kHz Hybrid DSP Pipeline & Two-Tier Budget Guard
- Synthesis engines, per-track FX Rack, `StereoChorusNode`, `PlateReverbNode`, and `AuxDelayNode` run at **half-rate (`22,058.8 Hz`, `128` frames per `256`-frame DAC half)** on `target_os = "none"`.
- A phase-continuous backward in-place **2× linear upsampler** lifts the stereo mix to full **`44,117.6 Hz`** (`256` frames / `5.80 ms` per `ALNK0` DMA half).
- `PerformFxNode`, `TapeWarmthNode`, async hardware **`JL_EQ`**, 32-sample lookahead `MasterLimiterNode`, oscilloscope capture, and the **`JL_FFT`** ring buffer all run at full `44,117.6 Hz`.
- **Two-tier real-time cycle budget guard (`render_block_q23_budgeted`):** Renders slots in priority order alternating `PolySynth`/`FmSynth` fairness per block (`[2, 0, 3, 1, 4]` / `[2, 0, 3, 4, 1]`). Defers a melodic slot if elapsed cycles exceed `23%` (`AUDIO_SLOT_BUDGET_TICKS`) and sheds optional FX (`Chorus`, `Reverb`, `Delay`, `Tape`) above `36%` (`AUDIO_FX_BUDGET_TICKS`), keeping worst-case block time strictly below the `87.5%` (`5.08 ms`) `Refill::Late` cliff.
- Round-robin track parameter sync (max 1 dirty track/block), quiet-slot retirement after 2 blocks, and pre-warmed `AudioBufferPool` eliminate peak spikes.

### Monkey Groovebox Concepts Preserved
- **Exact `"Monkey Business"` 4-scene starter groove** (128 BPM C-minor, `24%` pocket swing): *Intro*, *Groove* (active at boot), *Lift*, and *Drop*, complete with Neo-Soul Cm9/Abmaj7/Fm9/G7sus4 voicings, P-locks, and pre-seeded Euclidean pattern on T6.
- **240×240 OLED UI (`crates/tona-core/src/gfx.rs`):** 4-bit packed framebuffer (`28.1 KiB`) with per-row FNV dirty hashing streaming only changed 8-row RGB565 strips over SPI1 DMA.
- Includes animated pixel-art **Ape mascot** with cyan headphones, **Focus HUD** (large popup on encoder turns), **Shift Overlay HUD** (hold `GLO`), `Screen::Arp`, `FxSends` & `Master` Page A/B, live oscilloscope (`SCOPE`), live 16-band **`HW FFT`** spectrum analyzer, battery monitor, and 3 color themes.

---

## FM-1 Hardware Mapping (Touchscreen-Free)

### Encoders & Pot
| Control | Default (`HOME`/`EDIT`) | Context-Specific Behavior |
|---|---|---|
| `SELECT` | Track `1..8` | `Mutate`: op · `Save`: slot · `Song`: position |
| `PRESETS` | Engine preset `1..6` | `Seq`/`Session`: scene · `FxRack`: chain · `FxSends`/`Master`: Air EQ · `Song`: slot scene |
| `ALGORITHM` | Engine slot `1..12` | `Seq`/`Euclid`: swing · `MacroXy`: XY/Aftertouch mode · `FxSends`/`Perform`/`Master`: Master HPF · `Global`: BPM |
| `KNOB1..4` | Active track params (Page A/B via `EDIT`) | `Env`/`FltEnv`: ADSR · `Lfo`: shape/rate/depth/tgt · `Mixer`: vol/pan/rev/dly · `FxSends`: rev/dly/time/cho (Page A/B) · `Master`: 90/340/2.9k EQ + tape / limiter ceiling/makeup (Page A/B) · `Global`: BPM/swing/theme/MIDI ch · `Seq`: cutoff/res/len/BPM (or P-Locks while holding a step key!) |
| `MASTER` | Smooth Q10 hardware output gain ramp | Always live (interrupt-safe) |

### Buttons & `GLO` Shift Combos
| Button | Tap Action | Hold `GLO` + Button |
|---|---|---|
| `HOME` | `Home` → `Session` → `Song` | Song arranger / scenes |
| `SEQ` | `Seq` → `Euclid` | `GLO+SEQ`: Euclidean generator |
| `ENV` | `Env` (Amp) → `FltEnv` (Filter) | — |
| `LFO` | `Lfo` → `MacroXy` | — |
| `FX` | `FxSends` → `Perform` → `Master (JL_EQ)` | `GLO+FX`: Stage Lock toggle |
| `SEL` | `Mixer` → `FxRack` → `Scale` | — |
| `EDIT` | `Edit` (toggles knob Page A/B) | `GLO+EDIT`: Pattern Mutate |
| `GLO` | `Global` settings (hold for Shift Overlay HUD) | Shift modifier |
| `SAVE` | `Save` manager (2nd tap saves active slot) | `GLO+SAVE`: Load / Factory reset |
| `ARP` | `Arp` toggle & settings | `GLO+ARP`: Hold Fill condition |
| `PLAY` | Play / Stop (amber stop / green beat LED) | `GLO+PLAY`: Stop All Panic |
| `REC` | Arm live recording | `GLO+REC`: Catch Jam |
| `OCT-` / `OCT+` | Octave down/up (`Seq`: bar page 1/2, `Song`: pos) | Hold both for **2 s**: USB download mode |

### 27 Velocity & Polyphonic-Aftertouch Keys (`F3..G5`)
- **Play screens:** Real `PianoTouch` strike velocity & polyphonic aftertouch routed directly to `tonband` (`MidiEvent::NoteOn` + `MidiEvent::PolyPressure`) and live cutoff/resonance expression when `macro_mode == 2`.
- **Black-key shortcuts:** Instant track select/mute across `Seq`/`Mixer`/`Perform` screens.
- **`Seq`:** 16 white keys toggle steps (mirrored on key LEDs). Hold a step key + turn `KNOB1..4` to write **P-Locks** (velocity, cutoff, probability, trigger condition).
- **`Mixer`:** White keys 1–8 toggle track mute, 9–16 toggle solo (LEDs show active tracks).
- **`Session`:** White keys 1–4 launch/queue scenes.
- **`Perform`:** White keys 1–12 trigger momentary DJ punch-in FX; keys 13–16 launch/queue scenes; black keys 1–8 kill tracks.
- **`FxRack`:** White keys 1–4 select track FX chain (`BYPASS`, `DUB DLY`, `LO-FI`, `WIDE`).
- **`Mutate`:** White keys 1–7 apply pattern mutations.
- **`Save`:** White keys 1/2 save Slot 1/2 · 3/4 load Slot 1/2 · 5 reloads `"Monkey Business"` (Persist v2 with CRC32).
- **`Scale`:** Key LEDs highlight in-scale notes.

### Lock-Free RTICX Tasks (`crates/tona-fm1/src/main.rs`)
- **Priority 4 (`ALNK0`, 5.80 ms / 256 frames):** `Audio` — **exclusively owns `TonaCore`** (`tonband 0.2.2` graph + sequencer + mastering + async **`JL_EQ`** + 32-sample lookahead limiter). Never preempted by `Panel`, never blocks on `Draw` or `JL_FFT`, and advances `NOW_MS` accurately from sample count.
- **Priority 3 (`TIMER5`, 10 kHz):** `Panel` — scans 41 switches, 7 encoders, `MASTER` pot, `TouchControls` (velocity + poly-aftertouch), battery divider, and drives all 41 LEDs with **4-phase flicker-free software PWM** (`OFF`/`DIM`/`BRIGHT` + bi-color `PLAY`).
- **Priority 1 (`SPI1` + async `Draw`, ~25 FPS / instant input wake):** Exclusively owns `TonaGfx` + `HwFft`. Copies a compact `UiSnapshot` + `fft_snap` in `< 12 µs`, then runs hardware **`JL_FFT`** 128-pt spectrum analysis, dirty-strip SPI1 DMA, full **TRS MIDI IN (`UART1`)** (Note/PolyPressure/CC/ProgChg/ChannelPressure/PitchBend/Transport), and lock-free flash `SAVE`/`LOAD` completely outside audio locks.
- **Zero-stack `.bss` statics:** `AUDIO_BLOCK`, `STRIP_BUF`, `DRAW_FFT`, `DRAW_MATH`, `SHARED_SNAP`, `LOCAL_SNAP`, and `SAVE_BUF` live in `.bss` so stacks stay well inside FM-1's dual 8 KiB limits.

---

## Build, Test, Emulate & Flash

### Prerequisites
- `pi32v2-rustc` / `pi32v2-llvm` toolchain (default `/home/antigravity/fm1-toolchain`)
- [`fm1-rust`](https://github.com/fm1-rust/fm1-rust) checkout + `fm1` CLI (default `/home/antigravity/fm1-rust`)
- [`fm1-emu`](https://github.com/joakimeriksson/fm1-emu) (`fm1-live` release binary)

### Host Tests & Lint
```bash
cargo test -p tona-core
cargo clippy -p tona-core --all-targets -- -D warnings
cargo check -p tona-core --features mcu-lite
```

### Build Pure-Rust PI32v2 Firmware
```bash
./scripts/build-fm1.sh flash-storage
```
Outputs in `target/firmware/`:
- `fm1-tona.fwsc` — M-Flasher package for real FM-1 hardware (`fm1-assets.ld` + `fm1-storage.x`)
- `fm1-tona_xip.bin` — XIP image with valid 32-byte `app_area_head` header for `fm1-live --bin`
- `fm1-tona.bin` / `fm1-tona.elf`

### Run in `fm1-live` Emulator
```bash
# Interactive / headless benchmark playing Monkey Business
FM1_BENCH_KEYS="600:PLAY,660:PLAY^" \
FM1_BENCH_WAV=build/monkey_business.raw \
/home/antigravity/fm1-emu/target/release/fm1-live \
  --bin target/firmware/fm1-tona_xip.bin --entry 0x02000120 --bench 6000

# Verify stereo audio quality
python3 tests/check_audio.py build/monkey_business.raw build/monkey_business.wav

# Strict alignment/trap hardware audit
FM1_STRICT=1 FM1_STRICT_LOG=1 FM1_BENCH_KEYS="600:PLAY,660:PLAY^" \
/home/antigravity/fm1-emu/target/release/fm1-live \
  --bin target/firmware/fm1-tona_xip.bin --entry 0x02000120 --bench 2200
```

> **Note on Flash Storage in `fm1-live --bin`:** `fm1::storage` reserves 2 double-buffered CRC32-protected `4 KiB` project slots via `fm1-storage.x` (round-trip & bit-flip rejection verified in host tests). In `fm1-live --bin`, the emulator does not initialize the AC791N `SFC` boot registers (`SFC & 1`, `SFC_BASE == 0x4000`) checked by `fm1/runtime/storage.c:166`, so pressing `SAVE` safely reports `FLASH UNAVAIL`. On real FM-1 hardware flashed via `fm1-tona.fwsc`, the bootloader configures both `SFC` and `app_area_head`.

---

## Verified Metrics

| Metric | Value |
|---|---|
| **Firmware `text` / `data` / `bss`** | `691,342 B` / `0 B` / `454,948 B` (`444.3 KiB` of `480 KiB` SRAM) |
| **Flash usage (`flash-storage`)** | `app.bin = 691,312 B`, `assets.bin = 32 B`, **`204,800 B` (`200 KiB`) free** |
| **Build profile overrides** | Default `"z"` · `tonband = "s"` · `tona-core = "s"` · `libm = 2` · `wide = 2` |
| **Dead-code verification (`llvm-nm`)** | `oversampled_2x`, `SINC_TABLE_BANDLIMITED_HALF`, `SINC_TABLE_256X8` unlinked; `generate_waveform_scalar_with_frac` `5.7 KiB` (7.2× smaller) |
| **Heap budget (`heap_audit`)** | `<= 371 KiB` estimated FM-1 peak inside `424 KiB` `HEAP_MEM` |
| **Host tests / Clippy / `mcu-lite`** | `tona-core`: `10/10` unit tests + `heap_audit`, `0` clippy warnings (`-D warnings`), `mcu-lite` check · `tonband`: `drum_machine` (`46`) / `oscillator` (`110`) / `blep` (`7`) + `with_config_caps_polyphony_and_mix_only_outputs` passing |
| **6000 ms Showcase Benchmark (`fm1-live`)** | **`starved = 0`** · **`OVRN = 0`** · `263,424` real audio frames · **`1.45x`–`1.73x` steady real time** · **`37%` idle** · `56,342` icache decodes |
| **6000 ms Showcase Audio QA (`check_audio.py`)** | **`AUDIO QA: PASS`** · RMS `-21.92 / -22.36 dBFS` (`-22.14 dBFS` avg) · Peak **`-5.22 dBFS`** (zero clip) · DC **`0.00003`** · Stereo diff `-31.83 dBFS` (`0.02562`) |
| **Live 5-track LCD CPU gauge (`diag_glo6`)** | **`43%` steady (green)** · **`77%` peak** (well below `87.5%` cliff) · `JL_EQ: 1007` (ping-pong async, `0.0%` busy-wait) · `JL_FFT: 39` · `LIM: SAFE` |
| **Strict HW audit (`FM1_STRICT=1`, 2.2 s `PLAY`)** | Exit `0` · `94,976` frames · **`0` misaligned accesses / `0` traps / `0` panics** |
| **UI tour (all 20/20 screens during live `PLAY`)** | All 20 `Screen` views + `GLO` Shift Overlay visually inspected in `fm1-live` — **all `starved = 0`** |

> **Optimization Progression (6000 ms Monkey Business benchmark):** `starved: 608 → 331 → 180 → 149 → 105 → 103 → 71 → 40 → 11 → 0` · steady CPU `93% → 75% → 58% → 44% → 43%` · peak CPU `136% → 126% → 123% → 117% → 96% → 89% → 87% → 84% → 77%` · `app.bin` `836.6 KiB → 691.3 KiB` (`+145.3 KiB` reclaimed) · `icache` decodes `125,605 → 56,342`.
