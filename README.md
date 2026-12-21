# fm1-tona

A pocket groovebox firmware for the **M-VAVE FM-1**, powered by **tonband**. It ships ready to jam with **"Monkey Business"**, a built-in anti-clipping limiter, expressive velocity + aftertouch keys, and color-coded LEDs—designed from the ground up to need zero touchscreen.

![fm1-tona Home screen running live on the M-VAVE FM-1](docs/screenshots/home.png)

---

## Screenshots

| | | |
| :---: | :---: | :---: |
| ![Home](docs/screenshots/home.png)<br>**Home** — Mascot, live scope, spectrum & knobs | ![Sequencer](docs/screenshots/seq.png)<br>**Sequencer** — 16-step pattern grid & playhead | ![Mixer](docs/screenshots/mixer.png)<br>**Mixer** — 8-track levels, mute & solo |
| ![Session](docs/screenshots/session.png)<br>**Session** — Scene launcher & Quick FX keys | ![Perform](docs/screenshots/perform.png)<br>**Perform** — 12 live punch-in DJ effects | ![Master](docs/screenshots/master.png)<br>**Master** — EQ bands, tape warmth & limiter |

---

## Quick Start

1. **Jam right away.** Press **`PLAY`** to launch *"Monkey Business"* (128 BPM). Turn **`MASTER`** for volume—a built-in limiter keeps output clean and stops clipping automatically.
2. **Pick tracks & play.** Turn **`SELECT`** to jump between tracks 1–8 and play the 27 LED keys (they respond to both how hard you hit and how hard you press). Use **`OCT-`** / **`OCT+`** to shift octaves.
3. **Shape your sound.** Turn **`KNOB 1–4`** for the controls shown on screen. Press **`EDIT`** to flip between Page A and Page B. Use **`PRESETS`** to browse sounds and **`ALGORITHM`** to swap synth engines.
4. **Build beats & jam live.**
   - **`SEQ`** opens the 16-step grid where the white keys toggle steps on and off (lit keys show active steps). Hold any step key while turning **`KNOB 1–4`** to customize just that hit.
   - **`SEL`** opens the 8-track **Mixer**—white keys 1–8 mute tracks, and 9–16 solo them. Press **`SEL`** again for per-track FX (`BYPASS`, `DUB DLY`, `LO-FI`, `WIDE`).
   - **`HOME` × 2** opens **Session**—white keys 1–4 switch between *Intro*, *Groove*, *Lift*, and *Drop*, while white keys 13–16 toggle Quick FX (lit bright when active).
   - **`FX` × 2** opens **Perform**—hold white keys 1–12 for momentary stutter, brake, reverse, filter sweeps, freeze, and wash effects. Black keys 1–8 kill individual tracks.
5. **Save & reset.** Press **`SAVE`**, turn **`SELECT`** to choose Slot 1 or 2, and press **`SAVE`** again. Hold **`GLO` + `SAVE`** to load the active slot. On the Save screen, white keys 1/2 save, 3/4 load, and 5 resets to *"Monkey Business"*.

---

## Button Guide

| Button | Tap | Hold **`GLO`** + Button |
| :--- | :--- | :--- |
| **`PLAY`** | Play / Stop | Stop All Panic |
| **`REC`** | Arm live recording | Catch Jam |
| **`HOME`** | Home → Session → Song | — |
| **`SEQ`** | Step Sequencer → Euclidean | Euclidean generator |
| **`ENV`** | Amp Env → Filter Env | — |
| **`LFO`** | LFO → Macro XY | — |
| **`FX`** | FX Sends → Perform → Master EQ | Stage Lock toggle |
| **`SEL`** | Mixer → FX Rack → Scale | — |
| **`EDIT`** | Flip knob Page A / B | Pattern Mutate |
| **`ARP`** | Arpeggiator on / off & settings | Hold Fill |
| **`SAVE`** | Save screen (tap again to save) | Load active slot |
| **`GLO`** | Global settings (BPM, swing, theme, MIDI) | Shows shift shortcut overlay |
| **`OCT-` / `OCT+`** | Octave down / up (or page / song step) | Hold both for **2 s**: USB flash mode |

> **Tip:** Black keys 1–8 work as instant track shortcuts on the Sequencer, Euclidean, Mixer, and Perform screens.

---

<details>
<summary><b>Flashing, Building & Emulator (Technical Details)</b></summary>

### Prerequisites
- `pi32v2-rustc` / `pi32v2-llvm` toolchain (default `/home/antigravity/fm1-toolchain`)
- [`fm1-rust`](https://github.com/fm1-rust/fm1-rust) checkout + `fm1` CLI (default `/home/antigravity/fm1-rust`)
- [`fm1-emu`](https://github.com/joakimeriksson/fm1-emu) (`fm1-live` release binary)

### Build Firmware
```bash
./scripts/build-fm1.sh flash-storage
```
Outputs in `target/firmware/`:
- `fm1-tona.fwsc` — M-Flasher package for real FM-1 hardware (`fm1-assets.ld` + `fm1-storage.x`)
- `fm1-tona_xip.bin` — XIP image with 32-byte `app_area_head` header for `fm1-live --bin`
- `fm1-tona.bin` / `fm1-tona.elf`

To flash real hardware, hold **`OCT-` + `OCT+`** for 2 seconds to enter USB download mode and flash `target/firmware/fm1-tona.fwsc` with M-Flasher.

### Host Tests & Checks
```bash
cargo test -p tona-core
cargo clippy -p tona-core --all-targets -- -D warnings
cargo check -p tona-core --features mcu-lite
```

### Run in `fm1-live`
```bash
# 6 s headless benchmark playing Monkey Business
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

> **Flash storage note:** `fm1::storage` reserves 2 double-buffered CRC32-protected `4 KiB` project slots via `fm1-storage.x`. In `fm1-live --bin`, the emulator skips AC791N `SFC` boot register setup (`SFC & 1`, `SFC_BASE == 0x4000`), so `SAVE` safely reports `FLASH UNAVAIL`. On real hardware flashed with `fm1-tona.fwsc`, the bootloader configures both `SFC` and `app_area_head`.

</details>

<details>
<summary><b>Architecture, Tonband Upstream & Verified Metrics</b></summary>

- **Language & Heritage:** Pure `#![no_std]` + `alloc` Rust (`crates/tona-core`, `crates/tona-fm1`), running on M-VAVE FM-1 (JieLi AC791N / WL82, 240 MHz PI32v2, `fprev1` FPU, `JL_EQ`, `JL_FFT`, ST7789 240×240 LCD, TRS MIDI IN). UI concepts and `"Monkey Business"` adapted from [`rp2350_sampler_firmware`](https://github.com/domenukk/rp2350_sampler_firmware).
- **Real `tonband 0.2.2` engines:** Direct `GraphNode` runner (`TonaGraph`) driving `SamplerNode` (T1), `PolySynthNode` (T2), `DrumMachineNode::with_config` (T3), `SynthNode` (T4), and `FmSynthNode` (T5), plus per-track `BitcrusherNode` + `LofiFilter`, `StereoChorusNode`, Dattorro `PlateReverbNode`, `AuxDelayNode`, `PerformFxNode`, `TapeWarmthNode`, async ping-pong `JL_EQ`, and a 32-sample lookahead `MasterLimiterNode` (always on).
- **Hybrid DSP pipeline:** Half-rate (`22,058.8 Hz`) synthesis/aux lifted via 2× linear upsampling to full `44,117.6 Hz` (`256` frames / `5.80 ms` per `ALNK0` DMA half) for `PerformFx`, `Tape`, `JL_EQ`, `MasterLimiter`, scope, and `JL_FFT`, protected by a two-tier cycle budget guard (`23%` slot / `36%` FX).
- **Lock-free RTICX tasks:** Priority 4 `ALNK0` audio (exclusive `TonaCore`), Priority 3 `TIMER5` panel/LED PWM (10 kHz), Priority 1 `SPI1` + async draw (`JL_FFT`, dirty-strip LCD DMA, `UART1` TRS MIDI IN, flash `SAVE`/`LOAD`).
- **Upstream `tonband` patch:** Opt-in `mcu-lite` feature and strongly typed `DrumMachineConfig` / `DrumOutputMode` exported as [`tonband-mcu-lite.patch`](./tonband-mcu-lite.patch) and submitted in [`domenukk/tona#1`](https://github.com/domenukk/tona/pull/1).

| Metric | Value |
| :--- | :--- |
| **Firmware `text` / `data` / `bss`** | `691,514 B` / `0 B` / `454,948 B` |
| **Flash usage (`flash-storage`)** | `app.bin = 691,484 B`, `assets.bin = 32 B`, **`204,800 B` (`200 KiB`) free** |
| **Host tests / Clippy / `mcu-lite`** | `tona-core`: **`11/11`** unit tests + `heap_audit`, `0` clippy warnings (`-D warnings`), `mcu-lite` check clean |
| **6 s `"Monkey Business"` (`fm1-live`)** | **`starved: 0`** · **`steady: 1.51x` real time** · `263,424` frames · `55,205` icache decodes (`913.4M` instrs) · **`37%` idle** |
| **6 s Audio QA (`check_audio.py`)** | **`AUDIO QA: PASS`** · RMS `-21.92 / -22.36 dBFS` (`-22.14 dBFS` avg) · Peak **`-5.22 dBFS`** · DC **`0.00003`** · Stereo diff `-31.83 dBFS` (`0.02562`) |
| **20 s interactive torture (`fm1-live`)** | **`starved: 0`** · `881,152` frames · `CPU: 50% / PK: 79%` · `OVRN: 0` · `LIM: SAFE` · **`AUDIO QA: PASS`** (Peak `-1.96 dBFS`) |
| **Strict HW audit (`FM1_STRICT=1`, 2.2 s)** | Exit `0` · `0` misaligned accesses · `0` traps · `0` panics |
| **All 20/20 screens during live `PLAY`** | All 20 `Screen` views + `GLO` Shift Overlay visually inspected in `fm1-live` — **all `starved: 0`** |

</details>
