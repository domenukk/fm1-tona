# fm1-tona

[![CI](https://github.com/domenukk/fm1-tona/actions/workflows/ci.yml/badge.svg)](https://github.com/domenukk/fm1-tona/actions/workflows/ci.yml)

A cute pocket groovebox firmware for the **M-VAVE FM-1**, powered by **tonband**. It boots straight into a jam (*"Monkey Business"*), never clips, and is drawn for the FM-1's real 1.54" screen: big words, icons and a dancing ape instead of tiny menus.

Download ready-to-flash **`fm1-tona.fwsc`** builds from [GitHub Releases](https://github.com/domenukk/fm1-tona/releases).

![fm1-tona Home screen](docs/screenshots/home.png)

---

## Screenshots

| | | |
| :---: | :---: | :---: |
| ![Home](docs/screenshots/home.png)<br>**Home** — the ape dances, 4 knobs | ![Sequencer](docs/screenshots/seq.png)<br>**Sequencer** — 16 steps = 16 white keys | ![Edit OP2](docs/screenshots/edit.png)<br>**Edit** — tabs match the printed black keys |
| ![Pitch](docs/screenshots/pitch.png)<br>**PIT** — tune, fine, glide, bend | ![Mixer](docs/screenshots/mixer.png)<br>**Mixer** — mute & solo with the keys | ![Perform](docs/screenshots/perform.png)<br>**Perform** — hold a key for an effect |

---

## How to play

1. **Press `PLAY`.** A song starts. Turn **`MASTER`** for volume.
2. **Play the keys.** Hit harder for louder, press down for extra wobble. **`OCT-` / `OCT+`** shift up and down.
3. **Pick a track.** Turn **`SELECT`**, or on the Sequencer, Mixer and Perform screens tap black keys 1–8 (the little `OP1`…`GLO` tags on screen show which key is which track).
4. **Change the sound.** Turn **`KNOB 1–4`**; the screen shows what each one does. **`PRESETS`** = new sound, **`ALGORITHM`** = new instrument.
5. **Press `EDIT` for deep editing.** Now the black keys do what is printed on them:
   - **`OP1`–`OP4`** — the four FM operators (FM tracks): ratio, level, attack, decay.
   - **`PIT`** — tune, fine tune, glide, pitch-bend range.
   - **`GLO`** — the instrument's main knobs (tap `EDIT` again for page 2).
   - **`MONO` / `POLY`** — one smooth gliding voice, or chords. Works on every screen.
   - Tip: hold **`GLO`** and tap a black key to jump there from anywhere.
6. **Make a beat.** **`SEQ`** opens the step grid: white keys turn steps on/off. Hold a step and turn a knob to tweak just that hit.
7. **Jam live.** **`HOME`** again = scenes (Intro / Groove / Lift / Drop). **`FX` × 2** = Perform: hold white keys for stutter, filter sweeps, freeze and more.
8. **Save.** Press **`SAVE`**, then a white key: 1–2 save, 3–4 load, 5 = back to the demo song.

The keys light up to help you: lit steps, active pages, the `MONO`/`POLY` mode and the beat.

## Buttons

| Button | Tap | Hold **`GLO`** + button |
| :--- | :--- | :--- |
| **`PLAY`** | Play / stop | Stop everything |
| **`REC`** | Record what you play | Keep the last jam |
| **`HOME`** | Home → Scenes → Song | — |
| **`SEQ`** | Steps → Euclid circle | Euclid circle |
| **`ENV`** | Volume shape → Filter shape | — |
| **`LFO`** | Wobble → XY pad | — |
| **`FX`** | FX → Perform → Master | Lock the panel |
| **`SEL`** | Mixer → Track FX → Scale | — |
| **`EDIT`** | Edit pages (black keys pick the page) | Mutate pattern |
| **`ARP`** | Arpeggiator | Drum fill |
| **`SAVE`** | Save screen | Load |
| **`GLO`** | Setup (tempo, swing, colors, MIDI) | Shows all shortcuts |
| **`OCT-` + `OCT+`** | Hold 2 s: update mode | — |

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

To flash real hardware, hold **`OCT-` + `OCT+`** for 2 seconds to enter USB download mode and flash `fm1-tona.fwsc` (either built locally or downloaded from [GitHub Releases](https://github.com/domenukk/fm1-tona/releases)) with M-Flasher.

### Host Tests & Checks
```bash
cargo test -p tona-core
cargo clippy -p tona-core --all-targets -- -D warnings
cargo check -p tona-core --features mcu-lite
cargo run -p tona-core --release --example screens   # every screen -> target/screens/*.ppm
```

### Run in `fm1-live`
```bash
# Full headless QA suite (6 s benchmark, 20 s interactive torture, Audio QA, strict trap audit)
./tests/emulator_qa.sh
```

> **Flash storage note:** `fm1::storage` reserves 2 double-buffered CRC32-protected `4 KiB` project slots via `fm1-storage.x`. In `fm1-live --bin`, the emulator skips AC791N `SFC` boot register setup (`SFC & 1`, `SFC_BASE == 0x4000`), so `SAVE` safely reports `FLASH UNAVAIL`. On real hardware flashed with `fm1-tona.fwsc`, the bootloader configures both `SFC` and `app_area_head`.

</details>

<details>
<summary><b>Architecture, Tonband Upstream & Verified Metrics</b></summary>

- **Language & Heritage:** Pure `#![no_std]` + `alloc` Rust (`crates/tona-core`, `crates/tona-fm1`), running on M-VAVE FM-1 (JieLi AC791N / WL82, 240 MHz PI32v2, `fprev1` FPU, `JL_EQ`, `JL_FFT`, ST7789 240×240 LCD, TRS MIDI IN). UI concepts and `"Monkey Business"` adapted from [`rp2350_sampler_firmware`](https://github.com/domenukk/rp2350_sampler_firmware).
- **Real `tonband 0.2.2` engines:** Direct `GraphNode` runner (`TonaGraph`) driving `SamplerNode` (T1), `PolySynthNode` (T2), `DrumMachineNode::with_config` (T3), `SynthNode` (T4), and `FmSynthNode` (T5), plus per-track `BitcrusherNode` + `LofiFilter`, `StereoChorusNode`, Dattorro `PlateReverbNode`, `AuxDelayNode`, `PerformFxNode`, `TapeWarmthNode`, async ping-pong `JL_EQ`, and a 32-sample lookahead `MasterLimiterNode` (always on).
- **Hybrid DSP pipeline:** Half-rate (`22,058.8 Hz`) synthesis/aux lifted via 2× linear upsampling to full `44,117.6 Hz` (`256` frames / `5.80 ms` per `ALNK0` DMA half) for `PerformFx`, `Tape`, `JL_EQ`, `MasterLimiter`, scope, and `JL_FFT`, protected by a two-tier cycle budget guard (`23%` slot / `36%` FX, re-checked before each aux stage and tape warmth).
- **Lock-free RTICX tasks:** Priority 4 `ALNK0` audio (exclusive `TonaCore`), Priority 3 `TIMER5` panel/LED PWM (10 kHz), Priority 1 `SPI1` + async draw (`JL_FFT`, dirty-strip LCD DMA, `UART1` TRS MIDI IN, flash `SAVE`/`LOAD`).
- **Upstream `tonband` directly from git:** Pulls `tonband` straight from [`domenukk/tona`](https://github.com/domenukk/tona) (`main`, locked at `1fac0c64`, including `mcu-lite` from [`#1`](https://github.com/domenukk/tona/pull/1), MCU DSP hot-path optimizations from [`#5`](https://github.com/domenukk/tona/pull/5), and FM pitch-slew decimation) — zero local vendoring or patches.

| Metric | Value |
| :--- | :--- |
| **Firmware `text` / `data` / `bss`** | `681,634 B` / `0 B` / `455,268 B` |
| **Flash usage (`flash-storage`)** | `app.bin = 681,604 B` (~`666 KiB`), **`212,992 B` (`208 KiB`) free** |
| **Host tests / Clippy / `mcu-lite`** | `tona-core`: **`13/13`** unit tests (incl. black-key legends → engine params, save v2→v3 compatibility) + `heap_audit` (`344.26 KiB` est. embedded peak), `0` clippy warnings (`-D warnings`), `mcu-lite` check clean |
| **6 s `"Monkey Business"` (`fm1-live`)** | **`starved: 0`** · **`steady: 1.56x` real time** · `263,424` frames |
| **6 s Audio QA (`check_audio.py`)** | **`AUDIO QA: PASS`** · RMS `-22.00 / -22.44 dBFS` (`-22.22 dBFS` avg) · Peak **`-5.21 dBFS`** · DC **`0.00001`** · Stereo diff `-31.97 dBFS` (`0.02521`) |
| **20 s interactive torture (`fm1-live`)** | Every page + black-key legends (OP2 ratio, PIT tune/glide, MONO/POLY, GLO), live FM notes with glide, Mixer/Perform/Session/LFO/ENV while playing: **`starved: 0`** · **`steady: 1.53x`** · `881,152` frames · **`AUDIO QA: PASS`** (Peak `-3.61 dBFS`, RMS `-21.97 dBFS`, DC `0.00002`, Stereo diff `-31.50 dBFS`) |
| **Strict HW audit (`FM1_STRICT=1`, 2.2 s)** | Exit `0` · `0` misaligned accesses · `0` traps · `0` panics |
| **Real-size UI check** | All 20 screens + shortcut overlay rendered at native 240×240 (`cargo run -p tona-core --release --example screens`) and checked at device scale; readable text is ≥ 2× font (≥ 14 px ≈ 2.2 mm) |
| **Black keys in `fm1-live`** | `SEQ` → black key 5 (FM track) → `EDIT` → `OP2` → `KNOB1` shows `RATIO 5X`; `MONO` key → `MONO LEGATO`, key LEDs light the active page + mode |

</details>
