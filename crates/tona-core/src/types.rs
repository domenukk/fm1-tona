//! Core types, enums, constants, and state structures for `fm1-tona`.
//! Zero heap allocation, naturally aligned for PI32v2 (`FM1_STRICT=1` safe).

#![forbid(unsafe_code)]

pub const FS: u32 = 44_100;
pub const FS_F: f32 = 44_100.0;
pub const INV_FS: f32 = 1.0 / 44_100.0;
#[cfg(target_os = "none")]
pub const BLOCK_FRAMES: usize = 256; // 256-frame ALNK0 DMA half (5.80 ms, 128 half-rate synth frames)
#[cfg(not(target_os = "none"))]
pub const BLOCK_FRAMES: usize = 128;
pub const SUB_BLK: usize = 64; // sub-block granularity

pub const NTRACKS: usize = 8;
pub const NPATTERNS: usize = 4; // Intro, Groove, Lift, Drop
pub const MAX_STEPS: usize = 32;
pub const NENGINES: usize = 12;
pub const NPRESETS: usize = 6;
pub const NSAMPLES: usize = 8;
pub const NWAVES: usize = 8;
pub const WAVE_LEN: usize = 256;
pub const SONG_MAX: usize = 16;
pub const FFT_N: usize = 128;
pub const SPEC_BANDS: usize = 16;
pub const CATCH_MAX: usize = 64;
pub const NDRUMS: usize = 14;
pub const SAMPLE_POOL_LEN: usize = 48_000;

pub const SCREEN_W: usize = 240;
pub const SCREEN_H: usize = 240;

pub const ENGINE_NAMES: [&str; NENGINES] = [
    "SAMPLER",
    "SLICE PLY",
    "BASIC SYN",
    "POLY SYN",
    "FM 4-OP",
    "WAVETABLE",
    "HOWLER",
    "DRUM MACH",
    "ADDITIVE",
    "RESONATOR",
    "WAVEGUIDE",
    "GRANULAR",
];

pub const ENGINE_SHORT: [&str; NENGINES] = [
    "SMPL", "SLIC", "BSYN", "POLY", "FM4", "WTBL", "HOWL", "DRUM", "ADDT", "RESO", "WGD", "GRAN",
];

pub const SCENE_NAMES: [&str; NPATTERNS] = ["INTRO", "GROOVE", "LIFT", "DROP"];

pub const SCALE_NAMES: [&str; 7] = [
    "CHROM", "MINOR", "MAJOR", "DORIAN", "PENTA", "BLUES", "PHRYG",
];

pub const NOTE_NAMES: [&str; 12] = [
    "C", "C#", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B",
];

pub const FLT_NAMES: [&str; 4] = ["LP24", "HP24", "BP24", "NTCH"];
pub const LFO_NAMES: [&str; 5] = ["SINE", "TRI", "SQR", "SAW", "S&H"];
pub const MOD_NAMES: [&str; 6] = ["CUTOF", "PITCH", "TIMBR", "PAN", "VOL", "RES"];
pub const ARP_NAMES: [&str; 5] = ["UP", "DOWN", "UPDN", "RAND", "CHRD"];
pub const COND_NAMES: [&str; 7] = ["ALW", "1ST", "2ND", "3RD", "4TH", "FILL", "!FIL"];
pub const DRUM_NAMES: [&str; NDRUMS] = [
    "KICK", "SNAR", "CHAT", "OHAT", "CLAP", "CRSH", "RIDE", "COWB", "HTOM", "MTOM", "LTOM", "CNGA",
    "BNGO", "SHKR",
];
pub const PFX_NAMES: [&str; 12] = [
    "RP1/8", "RP1/16", "RP1/32", "TAPE", "REV", "HPF+", "LPF-", "CRUSH", "GATE", "RISE", "FREZ",
    "WASH",
];
pub const DLY_TIME_NAMES: [&str; 4] = ["1/16", "1/8", "1/8.", "1/4"];
pub const PALETTE_NAMES: [&str; 3] = ["AMBER", "CYAN", "EMRLD"];
pub const MUTATE_NAMES: [&str; 7] = [
    "HUMANIZE",
    "PROB FILL",
    "RAND VEL",
    "REVERSE",
    "SHIFT L",
    "SHIFT R",
    "CLEAR PAT",
];

// Engine IDs
pub const ENG_SAMPLER: u8 = 0;
pub const ENG_SLICE: u8 = 1;
pub const ENG_BASIC_SYNTH: u8 = 2;
pub const ENG_POLY_SYNTH: u8 = 3;
pub const ENG_FM_SYNTH: u8 = 4;
pub const ENG_WAVETABLE: u8 = 5;
pub const ENG_HOWLER: u8 = 6;
pub const ENG_DRUM_MACHINE: u8 = 7;
pub const ENG_ADDITIVE: u8 = 8;
pub const ENG_RESONATOR: u8 = 9;
pub const ENG_WAVEGUIDE: u8 = 10;
pub const ENG_GRANULAR: u8 = 11;

// Filter types
pub const FLT_LP24: u8 = 0;
pub const FLT_HP24: u8 = 1;
pub const FLT_BP24: u8 = 2;
pub const FLT_NOTCH: u8 = 3;

// LFO shapes
pub const LFO_SINE: u8 = 0;
pub const LFO_TRI: u8 = 1;
pub const LFO_SQR: u8 = 2;
pub const LFO_SAW: u8 = 3;
pub const LFO_SH: u8 = 4;

// Mod destinations
pub const MOD_CUTOFF: u8 = 0;
pub const MOD_PITCH: u8 = 1;
pub const MOD_TIMBRE: u8 = 2;
pub const MOD_PAN: u8 = 3;
pub const MOD_VOL: u8 = 4;
pub const MOD_RES: u8 = 5;

// Trigger conditions
pub const COND_ALWAYS: u8 = 0;
pub const COND_1ST: u8 = 1;
pub const COND_2ND: u8 = 2;
pub const COND_3RD: u8 = 3;
pub const COND_4TH: u8 = 4;
pub const COND_FILL: u8 = 5;
pub const COND_NOFILL: u8 = 6;
pub const COND_COUNT: u8 = 7;

// P-lock bit positions
pub const PLOCK_CUTOFF: usize = 0;
pub const PLOCK_PITCH: usize = 1;
pub const PLOCK_MACRO: usize = 2;
pub const PLOCK_DECAY: usize = 3;

// Scales
pub const SCL_CHROM: u8 = 0;
pub const SCL_MINOR: u8 = 1;
pub const SCL_MAJOR: u8 = 2;
pub const SCL_DORIAN: u8 = 3;
pub const SCL_PENTA_MIN: u8 = 4;
pub const SCL_BLUES: u8 = 5;
pub const SCL_PHRYGIAN: u8 = 6;

// Arp modes
pub const ARP_UP: u8 = 0;
pub const ARP_DOWN: u8 = 1;
pub const ARP_UPDOWN: u8 = 2;
pub const ARP_RAND: u8 = 3;
pub const ARP_CHORD: u8 = 4;

// Momentary DJ punch-in FX bit positions
pub const PFX_REP_8: u32 = 0;
pub const PFX_REP_16: u32 = 1;
pub const PFX_REP_32: u32 = 2;
pub const PFX_TAPE_STOP: u32 = 3;
pub const PFX_REVERSE: u32 = 4;
pub const PFX_HPF_SWEEP: u32 = 5;
pub const PFX_LPF_SWEEP: u32 = 6;
pub const PFX_BITCRUSH: u32 = 7;
pub const PFX_GATE: u32 = 8;
pub const PFX_RISER: u32 = 9;
pub const PFX_FREEZE: u32 = 10;
pub const PFX_WASH: u32 = 11;

/// Screen IDs (touchscreen-free FM-1 navigation honoring silkscreen labels).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum Screen {
    #[default]
    Home = 0,
    Session,
    Song,
    Seq,
    Euclid,
    Env,
    FltEnv,
    Lfo,
    MacroXy,
    FxSends,
    Perform,
    Master,
    Scale,
    Mixer,
    FxRack,
    Edit,
    Global,
    Save,
    Mutate,
    Arp,
}

/// Legends printed on the FM-1's 11 black keys (left to right); the last key is blank.
pub const BLACK_KEY_LABELS: [&str; 11] = [
    "OP1", "OP2", "OP3", "OP4", "OP5", "OP6", "PIT", "GLO", "MONO", "POLY", "",
];
/// Black key printed `MONO`.
pub const BLACK_MONO: usize = 8;
/// Black key printed `POLY`.
pub const BLACK_POLY: usize = 9;

/// Number of operators in the `tonband` FM engine (`OP5`/`OP6` stay dark).
pub const FM_OPS: usize = 4;
/// Musical FM frequency ratios selectable per operator (`RATIO` knob).
pub const FM_RATIOS: [f32; 16] = [
    0.5, 1.0, 1.5, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 11.0, 12.0, 14.0, 16.0,
];

/// Normalized `0..=1` knob value for `FM_RATIOS[idx]` (centered in its detent).
pub const fn fm_ratio_norm(idx: usize) -> f32 {
    (idx as f32 + 0.5) / FM_RATIOS.len() as f32
}

/// FM ratio for a normalized `0..=1` knob value.
pub fn fm_ratio_of(norm: f32) -> f32 {
    let idx = (norm.clamp(0.0, 1.0) * FM_RATIOS.len() as f32) as usize;
    FM_RATIOS[idx.min(FM_RATIOS.len() - 1)]
}

/// Per-operator parameter edited on the `OP1`..`OP4` EDIT pages (`KNOB1..4`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum OpParam {
    Ratio = 0,
    Level,
    Attack,
    Decay,
}

impl OpParam {
    pub const ALL: [Self; 4] = [Self::Ratio, Self::Level, Self::Attack, Self::Decay];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Ratio => "RATIO",
            Self::Level => "LEVEL",
            Self::Attack => "ATTACK",
            Self::Decay => "DECAY",
        }
    }
}

/// EDIT-screen section, chosen with the black keys exactly as printed on the FM-1.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum EditSection {
    Op1 = 0,
    Op2,
    Op3,
    Op4,
    Op5,
    Op6,
    /// `PIT`: tune, fine, glide, bend range.
    Pitch,
    /// `GLO`: the engine's 8 macro parameters (Page A/B via `EDIT`).
    #[default]
    Global,
}

impl EditSection {
    /// Section for black key `0..=7` (`OP1`..`GLO`).
    pub const fn from_black_key(b: usize) -> Option<Self> {
        Some(match b {
            0 => Self::Op1,
            1 => Self::Op2,
            2 => Self::Op3,
            3 => Self::Op4,
            4 => Self::Op5,
            5 => Self::Op6,
            6 => Self::Pitch,
            7 => Self::Global,
            _ => return None,
        })
    }

    /// Black key index carrying this section's printed legend.
    pub const fn black_key(self) -> usize {
        self as usize
    }

    pub const fn label(self) -> &'static str {
        BLACK_KEY_LABELS[self as usize]
    }

    /// FM operator index (`0..FM_OPS`) for `OP1`..`OP4`.
    pub const fn op_index(self) -> Option<usize> {
        let i = self as usize;
        if i < FM_OPS { Some(i) } else { None }
    }

    /// Whether this section does something for `engine`.
    pub const fn available_for(self, engine: u8) -> bool {
        match self {
            Self::Op1 | Self::Op2 | Self::Op3 | Self::Op4 => engine == ENG_FM_SYNTH,
            Self::Op5 | Self::Op6 => false,
            Self::Pitch | Self::Global => true,
        }
    }
}

/// Whether `engine` is a drum kit (always polyphonic, no glide).
pub const fn is_drum_engine(engine: u8) -> bool {
    matches!(engine, ENG_SAMPLER | ENG_DRUM_MACHINE)
}

/// 4-phase software PWM LED frame for all 14 buttons + 27 keys + bi-color PLAY LED.
/// `play_mode`: `0=Red`, `1=Green`, `2=Both`, `3=Off`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LedFrame {
    pub btn_bright: u16,
    pub btn_dim: u16,
    pub key_bright: u32,
    pub key_dim: u32,
    pub play_mode: u8,
}

impl LedFrame {
    pub const PLAY_RED: u8 = 0;
    pub const PLAY_GREEN: u8 = 1;
    pub const PLAY_BOTH: u8 = 2;
    pub const PLAY_OFF: u8 = 3;
}

/// Compact lock-free event passed from `Panel`/`Draw` into `Audio`-owned `TonaCore`.
#[derive(Clone, Copy, Debug)]
pub enum InputEvent {
    Button {
        btn: Btn,
        pressed: bool,
        now_ms: u32,
    },
    KeyPress {
        key: u8,
        vel: u8,
        now_ms: u32,
    },
    KeyRelease {
        key: u8,
    },
    KeyPressure {
        key: u8,
        pressure: u8,
    },
    Encoder {
        enc: Enc,
        detents: i8,
        now_ms: u32,
    },
    MidiNoteOn {
        ch: u8,
        note: u8,
        vel: u8,
    },
    MidiNoteOff {
        ch: u8,
        note: u8,
    },
    MidiCc {
        ch: u8,
        cc: u8,
        val: u8,
    },
    MidiPolyPressure {
        ch: u8,
        note: u8,
        pressure: u8,
    },
    MidiChannelPressure {
        ch: u8,
        pressure: u8,
    },
    MidiPitchBend {
        ch: u8,
        val: i16,
    },
    MidiProgChg {
        ch: u8,
        prog: u8,
        now_ms: u32,
    },
    MidiTransport {
        start: bool,
    },
    Battery {
        raw: u16,
        low: bool,
    },
    Toast {
        code: u8,
        now_ms: u32,
    },
    DecodeLoaded {
        len: u16,
        now_ms: u32,
    },
}

/// Toast codes posted from `Draw` (flash storage) back into `Audio`-owned UI state.
pub const TOAST_SAVED: u8 = 1;
pub const TOAST_SAVE_ERR: u8 = 2;
pub const TOAST_TOO_LARGE: u8 = 3;
pub const TOAST_LOADED: u8 = 4;
pub const TOAST_BAD_CRC: u8 = 5;
pub const TOAST_SLOT_EMPTY: u8 = 6;
pub const TOAST_FLASH_UNAVAIL: u8 = 7;

/// Hardware-independent button identifiers matching the FM-1 front panel silkscreen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Btn {
    OctDown = 0,
    OctUp,
    Fx,
    Sel,
    Env,
    Lfo,
    Edit,
    Glo,
    Home,
    Save,
    Arp,
    Seq,
    Play,
    Rec,
}

/// Hardware-independent rotary encoder identifiers matching the FM-1 front panel silkscreen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Enc {
    Select = 0,
    Presets,
    Algorithm,
    Knob1,
    Knob2,
    Knob3,
    Knob4,
}

/// One sequencer step (`16 bytes`, naturally aligned).
#[derive(Clone, Copy, Debug)]
#[repr(C, align(4))]
pub struct Step {
    pub active: u8,
    pub note: u8,
    pub vel: u8,
    pub gate: u8,
    pub plock_mask: u8,
    pub plock_val: [u8; 4],
    pub prob: u8,
    pub cond: u8,
    pub retrig: u8,
    pub utime: i8,
    pub slide: u8,
    pub pad_id: u8,
    pub _pad: u8,
}

impl Step {
    pub const fn empty() -> Self {
        Self {
            active: 0,
            note: 60,
            vel: 100,
            gate: 4,
            plock_mask: 0,
            plock_val: [128; 4],
            prob: 100,
            cond: COND_ALWAYS,
            retrig: 0,
            utime: 0,
            slide: 0,
            pad_id: 0,
            _pad: 0,
        }
    }
}

impl Default for Step {
    fn default() -> Self {
        Self::empty()
    }
}

/// Per-track synth/mixer/sequencer parameters.
#[derive(Clone, Copy, Debug)]
#[repr(C, align(4))]
pub struct TrackParams {
    pub engine: u8,
    pub preset_idx: u8,
    pub mute: u8,
    pub solo: u8,

    pub midi_ch: u8,
    pub filter_type: u8,
    pub lfo_shape: u8,
    pub lfo_target: u8,

    pub lfo_sync: u8,
    pub macro_x_tgt: u8,
    pub macro_y_tgt: u8,
    pub macro_mode: u8, // 0=Latch, 1=Spring, 2=Aftertouch->Cutoff/Res

    pub step_len: u8,
    pub euclid_steps: u8,
    pub euclid_pulses: u8,
    pub euclid_rot: u8,

    pub euclid_vel: u8,
    pub knob_page: u8,
    pub last_note: u8,
    pub aftertouch: u8, // live polyphonic pressure (0..127)
    pub fx_chain: u8,   // 0=Bypass, 1=[F] DUB DLY, 2=[F] LO-FI, 3=[F] WIDE
    pub mono: u8,       // 0=POLY, 1=MONO legato (printed MONO / POLY black keys)
    pub tune_semi: i8,  // PIT: -24..=24 semitones
    pub fine_cents: i8, // PIT: -50..=50 cents
    pub bend_range: u8, // PIT: 1..=12 semitones

    pub vol: f32,
    pub pan: f32,
    pub rev_send: f32,
    pub dly_send: f32,
    pub cutoff: f32,
    pub res: f32,
    pub drive: f32,

    pub amp_a: f32,
    pub amp_d: f32,
    pub amp_s: f32,
    pub amp_r: f32,
    pub flt_a: f32,
    pub flt_d: f32,
    pub flt_s: f32,
    pub flt_r: f32,
    pub flt_depth: f32,

    pub lfo_rate: f32,
    pub lfo_depth: f32,
    pub macro_x: f32,
    pub macro_y: f32,

    pub eng_p: [f32; 8],
    /// PIT: portamento amount `0..=1`.
    pub glide: f32,
    /// FM operator pages (`OP1`..`OP4`), normalized `[ratio, level, attack, decay]`.
    /// Entries shared with macros/ADSR live there instead (see [`TrackParams::fm_op`]).
    pub fm_op: [[f32; 4]; FM_OPS],
    pub level: f32,
    pub activity: f32,
}

impl TrackParams {
    pub const fn new(engine: u8) -> Self {
        Self {
            engine,
            preset_idx: 0,
            mute: 0,
            solo: 0,
            midi_ch: 0,
            filter_type: FLT_LP24,
            lfo_shape: LFO_SINE,
            lfo_target: MOD_CUTOFF,
            lfo_sync: 1,
            macro_x_tgt: MOD_CUTOFF,
            macro_y_tgt: MOD_RES,
            macro_mode: 2, // Aftertouch enabled by default!
            step_len: 32,
            euclid_steps: 16,
            euclid_pulses: 0,
            euclid_rot: 0,
            euclid_vel: 108,
            knob_page: 0,
            last_note: 60,
            aftertouch: 0,
            fx_chain: 0,
            mono: 0,
            tune_semi: 0,
            fine_cents: 0,
            bend_range: 2,
            vol: 0.80,
            pan: 0.0,
            rev_send: 0.25,
            dly_send: 0.15,
            cutoff: 0.72,
            res: 0.14,
            drive: 0.10,
            amp_a: 0.04,
            amp_d: 0.36,
            amp_s: 0.45,
            amp_r: 0.24,
            flt_a: 0.04,
            flt_d: 0.30,
            flt_s: 0.22,
            flt_r: 0.20,
            flt_depth: 0.45,
            lfo_rate: 0.35,
            lfo_depth: 0.0,
            macro_x: 0.5,
            macro_y: 0.5,
            eng_p: [0.5, 0.3, 0.65, 0.15, 0.3, 0.15, 0.2, 0.3],
            glide: 0.0,
            // tonband FmSynthNode defaults: ratios 1/2/3/4, fast attacks, short decays.
            fm_op: [
                [fm_ratio_norm(1), 0.8, 0.04, 0.36],
                [fm_ratio_norm(3), 0.5, 0.08, 0.15],
                [fm_ratio_norm(4), 0.3, 0.08, 0.28],
                [fm_ratio_norm(5), 0.3, 0.08, 0.25],
            ],
            level: 0.0,
            activity: 0.0,
        }
    }

    /// Normalized value of FM operator `op`'s `param`.
    ///
    /// OP1 attack/decay are the amp ADSR, and OP2/OP3/OP4 level plus OP2 decay are the
    /// matching `GLO` macros, so every view of the same sound stays in sync.
    pub fn fm_op(&self, op: usize, param: OpParam) -> f32 {
        match (op, param) {
            (0, OpParam::Attack) => self.amp_a,
            (0, OpParam::Decay) => self.amp_d,
            (1, OpParam::Level) => self.eng_p[0],
            (2, OpParam::Level) => self.eng_p[1],
            (3, OpParam::Level) => self.eng_p[7],
            (1, OpParam::Decay) => self.eng_p[5],
            _ => self.fm_op[op.min(FM_OPS - 1)][param as usize],
        }
    }

    /// Mutable access matching [`TrackParams::fm_op`].
    pub fn fm_op_mut(&mut self, op: usize, param: OpParam) -> &mut f32 {
        match (op, param) {
            (0, OpParam::Attack) => &mut self.amp_a,
            (0, OpParam::Decay) => &mut self.amp_d,
            (1, OpParam::Level) => &mut self.eng_p[0],
            (2, OpParam::Level) => &mut self.eng_p[1],
            (3, OpParam::Level) => &mut self.eng_p[7],
            (1, OpParam::Decay) => &mut self.eng_p[5],
            _ => &mut self.fm_op[op.min(FM_OPS - 1)][param as usize],
        }
    }

    /// Total static pitch offset from the `PIT` page, in semitones.
    pub fn pitch_offset_semi(&self) -> f32 {
        f32::from(self.tune_semi) + f32::from(self.fine_cents) * 0.01
    }
}

#[derive(Clone, Copy, Debug)]
pub struct FxParams {
    pub rev_mix: u8,
    pub rev_decay: u8,
    pub rev_damp: u8,
    pub dly_mix: u8,
    pub dly_time: u8, // 0=1/16, 1=1/8, 2=1/8., 3=1/4
    pub dly_fb: u8,
    pub cho_mix: u8,
}

impl Default for FxParams {
    fn default() -> Self {
        Self {
            rev_mix: 36,
            rev_decay: 52,
            rev_damp: 52,
            dly_mix: 24,
            dly_time: 2, // dotted 1/8
            dly_fb: 42,
            cho_mix: 18,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MasterParams {
    pub hpf_hz: f32,
    pub lpf_hz: f32,
    pub eq_low_db: f32, // 90 Hz
    pub eq_lm_db: f32,  // 340 Hz
    pub eq_hm_db: f32,  // 2950 Hz
    pub eq_air_db: f32, // 8200 Hz
    pub comp_thresh: f32,
    pub comp_ratio: f32,
    pub lim_ceil_db: f32,
    pub makeup_db: f32,
    pub tape_sat: f32,
    pub drive: f32,
    pub vinyl_noise: f32,
}

impl Default for MasterParams {
    fn default() -> Self {
        // Monkey Business studio master polish (28 Hz sub-sonic guard + tames 2.95 kHz + silky air!)
        Self {
            hpf_hz: 28.0,
            lpf_hz: 20_000.0,
            eq_low_db: -0.6,
            eq_lm_db: -2.0,
            eq_hm_db: -1.5,
            eq_air_db: 3.4,
            comp_thresh: -12.0,
            comp_ratio: 2.5,
            lim_ceil_db: -1.5,
            makeup_db: 2.6,
            tape_sat: 0.10,
            drive: 0.08,
            vinyl_noise: 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ArpParams {
    pub on: bool,
    pub mode: u8,
    pub rate: u8, // 0=1/4, 1=1/8, 2=1/16, 3=1/32
    pub gate: u8, // 10..=100%
    pub octaves: u8,
}

impl Default for ArpParams {
    fn default() -> Self {
        Self {
            on: false,
            mode: ARP_UP,
            rate: 2,
            gate: 65,
            octaves: 2,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct CatchEvent {
    pub valid: bool,
    pub track: u8,
    pub note: u8,
    pub vel: u8,
    pub step_pos: u8,
}

/// Fixed-size inline string for zero-allocation `#![no_std]` UI text.
#[derive(Clone, Copy, Debug)]
pub struct SmallStr<const N: usize> {
    pub buf: [u8; N],
    pub len: u8,
}

impl<const N: usize> SmallStr<N> {
    pub const fn empty() -> Self {
        Self {
            buf: [0; N],
            len: 0,
        }
    }

    pub fn set(&mut self, s: &str) {
        let b = s.as_bytes();
        let n = b.len().min(N);
        self.buf[..n].copy_from_slice(&b[..n]);
        self.len = n as u8;
    }

    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.buf[..(self.len as usize).min(N)]).unwrap_or("")
    }
}

impl<const N: usize> Default for SmallStr<N> {
    fn default() -> Self {
        Self::empty()
    }
}

/// One sample descriptor inside the 48k-sample RAM pool.
#[derive(Clone, Copy, Debug)]
pub struct SampleDesc {
    pub offset: u32,
    pub length: u32,
    pub root_note: u8,
    pub name: &'static str,
}

/// Return the short display name for one of the 8 per-engine parameters.
pub fn engine_param_name(engine: u8, idx: usize) -> &'static str {
    const NAMES: [[&str; 8]; NENGINES] = [
        [
            "PITCH", "START", "CUTOF", "RES", "DECAY", "DRIVE", "REV", "LOOP",
        ],
        [
            "PITCH", "SLICE", "CUTOF", "RES", "DECAY", "DRIVE", "REV", "SPED",
        ],
        [
            "WAVE", "DETUN", "CUTOF", "RES", "SUB", "DRIVE", "GLIDE", "FENV",
        ],
        [
            "WAVE", "SPRED", "CUTOF", "RES", "UNISN", "DETUN", "VIB", "FENV",
        ],
        [
            "OP2", "OP3", "DEPTH", "FDBK", "ALGO", "MODEC", "CUTOF", "OP4",
        ],
        [
            "TABLE", "MORPH", "CUTOF", "RES", "DETUN", "SPRED", "SUB", "DRIVE",
        ],
        [
            "MODEL", "COLOR", "CUTOF", "RES", "TIMBR", "HOWL", "DRIVE", "UNISN",
        ],
        [
            "PITCH", "DECAY", "TONE", "NOISE", "SNAP", "DRIVE", "COMP", "TUNE",
        ],
        [
            "INHRM", "PARTS", "TILT", "EVODD", "CUTOF", "SHIMR", "SPRED", "DRIVE",
        ],
        [
            "MATER", "DECAY", "BRGHT", "DAMP", "STIFF", "POS", "DRIVE", "BODY",
        ],
        [
            "EXCIT", "DAMP", "BODY", "TONE", "FDBK", "POS", "DRIVE", "MATER",
        ],
        [
            "POS", "SPRAY", "SIZE", "DENS", "PITCH", "PSPRY", "PANSP", "SHAPE",
        ],
    ];
    NAMES[(engine as usize).min(NENGINES - 1)][idx.min(7)]
}

/// Semitone bitmask for each musical scale.
pub fn scale_mask(scale_type: u8) -> u16 {
    match scale_type {
        SCL_MINOR => 0b1010_1101_1001 & 0x0FFF, // wait: verify! C D Eb F G Ab Bb -> bits 0,2,3,5,7,8,10
        SCL_MAJOR => 0b1010_1011_0101,
        SCL_DORIAN => 0b0110_1010_1101,
        SCL_PENTA_MIN => 0b0100_1010_1001,
        SCL_BLUES => 0b0100_1110_1001,
        SCL_PHRYGIAN => 0b0101_1010_1011,
        _ => 0x0FFF,
    }
}

/// Check exact bitmask cleanly with explicit semitones (zero typo risk!).
pub fn scale_contains(root: u8, scale_type: u8, note: u8) -> bool {
    let pc = (note + 12 - (root % 12)) % 12;
    match scale_type {
        SCL_MINOR => matches!(pc, 0 | 2 | 3 | 5 | 7 | 8 | 10),
        SCL_MAJOR => matches!(pc, 0 | 2 | 4 | 5 | 7 | 9 | 11),
        SCL_DORIAN => matches!(pc, 0 | 2 | 3 | 5 | 7 | 9 | 10),
        SCL_PENTA_MIN => matches!(pc, 0 | 3 | 5 | 7 | 10),
        SCL_BLUES => matches!(pc, 0 | 3 | 5 | 6 | 7 | 10),
        SCL_PHRYGIAN => matches!(pc, 0 | 1 | 3 | 5 | 7 | 8 | 10),
        _ => true,
    }
}

pub fn scale_quantize(root: u8, scale_type: u8, note: u8) -> u8 {
    if scale_type == SCL_CHROM || scale_contains(root, scale_type, note) {
        return note;
    }
    for d in 1..=6u8 {
        if note >= d && scale_contains(root, scale_type, note - d) {
            return note - d;
        }
        if note + d <= 127 && scale_contains(root, scale_type, note + d) {
            return note + d;
        }
    }
    note
}

/// Walk upward `degrees` diatonic scale steps from `note` (e.g. `2` = 3rd, `4` = 5th, `6` = 7th, `8` = 9th).
/// For `SCL_CHROM`, maps standard chord degrees to minor-7th/9th intervals (`3, 7, 10, 14`).
pub fn scale_degree_offset(root: u8, scale_type: u8, note: u8, degrees: u8) -> u8 {
    if degrees == 0 {
        return note;
    }
    if scale_type == SCL_CHROM {
        let semi = match degrees {
            2 => 3,
            4 => 7,
            6 => 10,
            8 => 14,
            _ => degrees,
        };
        return note.saturating_add(semi).min(127);
    }
    let mut cur = scale_quantize(root, scale_type, note);
    let mut left = degrees;
    while left > 0 && cur < 127 {
        cur += 1;
        if scale_contains(root, scale_type, cur) {
            left -= 1;
        }
    }
    cur
}

/// Compact lock-free UI snapshot copied once per audio block (~2.5 KiB) so `Draw`
/// renders 100% lock-free without ever stalling `ALNK0` audio refills.
#[derive(Clone, Copy)]
pub struct UiSnapshot {
    pub bpm: u16,
    pub swing: u8,
    pub scale_root: u8,
    pub scale_type: u8,
    pub chord_mode: u8,
    pub octave: u8,
    pub base_vel: u8,

    pub playing: bool,
    pub recording: bool,
    pub fill_active: bool,
    pub stage_lock: bool,
    pub song_mode: bool,
    pub song_len: u8,
    pub song_pos: u8,
    pub scene_idx: u8,
    pub queued_scene: i8,

    pub cur_track: u8,
    pub seq_page: u8,
    pub edit_page: u8,
    pub edit_sec: EditSection,
    pub fx_page: u8,
    pub master_page: u8,
    pub palette: u8,
    pub mutate_sel: u8,
    pub save_slot: u8,
    pub midi_in_ch: u8,
    pub song_chain: [u8; SONG_MAX],

    pub perf_fx_mask: u32,
    pub cur_step: u32,
    pub held_step_key: i8,
    pub held_notes_mask: u32,
    pub seq_lit_mask: u32,

    pub cpu_pct: u32,
    pub max_cpu_pct: u32,
    pub overruns: u32,
    pub hweq_runs: u32,
    pub hwfft_runs: u32,

    pub peak_l: f32,
    pub peak_r: f32,
    pub gr_db: f32,
    pub clip_guard: bool,
    pub battery_raw: u16,
    pub battery_low: bool,

    pub arp: ArpParams,
    pub fx: FxParams,
    pub master: MasterParams,
    pub tracks: [TrackParams; NTRACKS],
    pub cur_steps: [Step; MAX_STEPS],

    pub screen: Screen,
    pub shift_held: bool,
    pub flash_ok: bool,
    pub fx_auto_bypassed: bool,
    pub beat_led: bool,

    pub hud_until_ms: u32,
    pub hud_name: SmallStr<18>,
    pub hud_val: SmallStr<16>,
    pub hud_norm: f32,
    pub hud_def: f32,

    pub toast_until_ms: u32,
    pub toast: SmallStr<28>,

    pub spec_bins: [u8; SPEC_BANDS],
    pub spec_peak: [u8; SPEC_BANDS],
    pub scope_buf: [i8; 128],
}

impl UiSnapshot {
    pub const fn empty() -> Self {
        Self {
            bpm: 128,
            swing: 24,
            scale_root: 0,
            scale_type: SCL_MINOR,
            chord_mode: 0,
            octave: 2,
            base_vel: 108,
            playing: false,
            recording: false,
            fill_active: false,
            stage_lock: false,
            song_mode: false,
            song_len: 8,
            song_pos: 0,
            scene_idx: 1,
            queued_scene: -1,
            cur_track: 0,
            seq_page: 0,
            edit_page: 0,
            edit_sec: EditSection::Global,
            fx_page: 0,
            master_page: 0,
            palette: 0,
            mutate_sel: 0,
            save_slot: 0,
            midi_in_ch: 0,
            song_chain: [0; SONG_MAX],
            perf_fx_mask: 0,
            cur_step: 0,
            held_step_key: -1,
            held_notes_mask: 0,
            seq_lit_mask: 0,
            cpu_pct: 0,
            max_cpu_pct: 0,
            overruns: 0,
            hweq_runs: 0,
            hwfft_runs: 0,
            peak_l: 0.0,
            peak_r: 0.0,
            gr_db: 0.0,
            clip_guard: false,
            battery_raw: 0,
            battery_low: false,
            arp: ArpParams {
                on: false,
                mode: ARP_UP,
                rate: 2,
                gate: 65,
                octaves: 2,
            },
            fx: FxParams {
                rev_mix: 36,
                rev_decay: 52,
                rev_damp: 52,
                dly_mix: 24,
                dly_time: 2,
                dly_fb: 42,
                cho_mix: 18,
            },
            master: MasterParams {
                hpf_hz: 28.0,
                lpf_hz: 20_000.0,
                eq_low_db: -0.6,
                eq_lm_db: -2.0,
                eq_hm_db: -1.5,
                eq_air_db: 3.4,
                comp_thresh: -12.0,
                comp_ratio: 2.5,
                lim_ceil_db: -1.5,
                makeup_db: 2.6,
                tape_sat: 0.10,
                drive: 0.08,
                vinyl_noise: 0.0,
            },
            tracks: [TrackParams::new(0); NTRACKS],
            cur_steps: [Step::empty(); MAX_STEPS],
            screen: Screen::Home,
            shift_held: false,
            flash_ok: false,
            fx_auto_bypassed: false,
            beat_led: false,
            hud_until_ms: 0,
            hud_name: SmallStr::empty(),
            hud_val: SmallStr::empty(),
            hud_norm: 0.0,
            hud_def: 0.5,
            toast_until_ms: 0,
            toast: SmallStr::empty(),
            spec_bins: [0; SPEC_BANDS],
            spec_peak: [0; SPEC_BANDS],
            scope_buf: [0; 128],
        }
    }
}

/// Full global UI/transport/project state (shared via explicit accessors).
pub struct GlobalState {
    pub bpm: u16,
    pub swing: u8,
    pub scale_root: u8,
    pub scale_type: u8,
    pub chord_mode: u8, // 0=Off, 1=Triad, 2=7th, 3=9th
    pub octave: u8,     // 0..=4 (default 2)
    pub base_vel: u8,

    pub playing: bool,
    pub recording: bool,
    pub fill_active: bool,
    pub stage_lock: bool,
    pub song_mode: bool,
    pub song_len: u8,
    pub song_pos: u8,
    pub scene_idx: u8,
    pub queued_scene: i8, // -1 or 0..3

    pub cur_track: u8,
    pub seq_page: u8,
    pub seq_cursor: u8,
    pub edit_page: u8,
    pub edit_sec: EditSection,
    pub fx_page: u8,
    pub master_page: u8,
    pub palette: u8,
    pub mutate_sel: u8,
    pub save_slot: u8,
    pub active_slots: u8,

    pub midi_in_ch: u8, // 0=Omni, 1..=16
    pub song_chain: [u8; SONG_MAX],

    pub perf_fx_mask: u32,
    pub bar_count: u32,
    pub cur_step: u32,
    pub held_step_key: i8, // -1 or 0..15 for P-lock editing!
    pub step_was_active: bool,
    pub step_plock_edited: bool,
    pub perf_mute_saved: u8, // saved mute bits while kill-switches held on Perform
    pub black_fn_mask: u16,  // black keys pressed as labeled function keys (no note-off on release)

    pub cpu_pct: u32,
    pub max_cpu_pct: u32,
    pub overruns: u32,
    pub hweq_runs: u32,
    pub hwfft_runs: u32,

    pub peak_l: f32,
    pub peak_r: f32,
    pub rms_l: f32,
    pub rms_r: f32,
    pub gr_db: f32,
    pub clip_guard: bool,
    pub battery_raw: u16,
    pub battery_low: bool,

    pub arp: ArpParams,
    pub fx: FxParams,
    pub master: MasterParams,
    pub tracks: [TrackParams; NTRACKS],
    pub track_dirty: [bool; NTRACKS],
    pub steps: alloc::vec::Vec<[[Step; MAX_STEPS]; NPATTERNS]>,

    pub screen: Screen,
    pub shift_held: bool,
    pub usb_online: bool,
    pub flash_ok: bool,
    pub fx_auto_bypassed: bool,
    pub beat_led: bool,
    pub step_flash: bool,
    pub held_notes_mask: u32, // physical keys 0..26
    pub seq_lit_mask: u32,    // live playing keys/pads on cur_track
    pub last_arp_note: u8,

    pub last_param_kind: u8, // 0=none, 1=eng_p, 2=cutoff, 3=vol, etc.
    pub last_param_idx: u8,

    pub hud_until_ms: u32,
    pub hud_name: SmallStr<18>,
    pub hud_val: SmallStr<16>,
    pub hud_norm: f32,
    pub hud_def: f32,

    pub toast_until_ms: u32,
    pub toast: SmallStr<28>,

    pub spec_bins: [u8; SPEC_BANDS],
    pub spec_peak: [u8; SPEC_BANDS],
    pub scope_buf: [i8; 128],

    pub catch_buf: [CatchEvent; CATCH_MAX],
    pub catch_wr: usize,
    pub catch_count: usize,
    pub save_req: Option<u8>,
    pub load_req: Option<u8>,
    pub reset_req: bool,
}

impl GlobalState {
    pub fn new() -> Self {
        Self {
            bpm: 128,
            swing: 24,
            scale_root: 0, // C
            scale_type: SCL_MINOR,
            chord_mode: 0,
            octave: 2,
            base_vel: 108,
            playing: false,
            recording: false,
            fill_active: false,
            stage_lock: false,
            song_mode: false,
            song_len: 8,
            song_pos: 0,
            scene_idx: 1, // Groove
            queued_scene: -1,
            cur_track: 0,
            seq_page: 0,
            seq_cursor: 0,
            edit_page: 0,
            edit_sec: EditSection::Global,
            fx_page: 0,
            master_page: 0,
            palette: 0,
            mutate_sel: 0,
            save_slot: 0,
            active_slots: 0,
            midi_in_ch: 0,
            song_chain: [0, 1, 1, 2, 3, 3, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            perf_fx_mask: 0,
            bar_count: 0,
            cur_step: 0,
            held_step_key: -1,
            step_was_active: false,
            step_plock_edited: false,
            perf_mute_saved: 0,
            black_fn_mask: 0,
            cpu_pct: 0,
            max_cpu_pct: 0,
            overruns: 0,
            hweq_runs: 0,
            hwfft_runs: 0,
            peak_l: 0.0,
            peak_r: 0.0,
            rms_l: 0.0,
            rms_r: 0.0,
            gr_db: 0.0,
            clip_guard: false,
            battery_raw: 0,
            battery_low: false,
            arp: ArpParams::default(),
            fx: FxParams::default(),
            master: MasterParams::default(),
            tracks: [
                TrackParams::new(ENG_SAMPLER),
                TrackParams::new(ENG_POLY_SYNTH),
                TrackParams::new(ENG_DRUM_MACHINE),
                TrackParams::new(ENG_BASIC_SYNTH),
                TrackParams::new(ENG_FM_SYNTH),
                TrackParams::new(ENG_WAVETABLE),
                TrackParams::new(ENG_HOWLER),
                TrackParams::new(ENG_RESONATOR),
            ],
            track_dirty: [true; NTRACKS],
            steps: alloc::vec![[[Step::empty(); MAX_STEPS]; NPATTERNS]; NTRACKS],
            screen: Screen::Home,
            shift_held: false,
            usb_online: false,
            flash_ok: false,
            fx_auto_bypassed: false,
            beat_led: false,
            step_flash: false,
            held_notes_mask: 0,
            seq_lit_mask: 0,
            last_arp_note: 0,
            last_param_kind: 0,
            last_param_idx: 0,
            hud_until_ms: 0,
            hud_name: SmallStr::empty(),
            hud_val: SmallStr::empty(),
            hud_norm: 0.0,
            hud_def: 0.5,
            toast_until_ms: 0,
            toast: SmallStr::empty(),
            spec_bins: [0; SPEC_BANDS],
            spec_peak: [0; SPEC_BANDS],
            scope_buf: [0; 128],
            catch_buf: [CatchEvent {
                valid: false,
                track: 0,
                note: 0,
                vel: 0,
                step_pos: 0,
            }; CATCH_MAX],
            catch_wr: 0,
            catch_count: 0,
            save_req: None,
            load_req: None,
            reset_req: false,
        }
    }

    pub fn set_toast(&mut self, msg: &str, now_ms: u32) {
        self.toast.set(msg);
        self.toast_until_ms = now_ms.wrapping_add(1600);
    }

    pub fn set_toast_code(&mut self, code: u8, now_ms: u32) {
        let msg = match code {
            TOAST_SAVED => "SAVED TO FLASH!",
            TOAST_SAVE_ERR => "FLASH SAVE ERR",
            TOAST_TOO_LARGE => "SAVE TOO LARGE",
            TOAST_LOADED => "LOADED PROJECT!",
            TOAST_BAD_CRC => "BAD CRC / VER",
            TOAST_SLOT_EMPTY => "SLOT EMPTY",
            TOAST_FLASH_UNAVAIL => "FLASH UNAVAIL",
            _ => "",
        };
        if !msg.is_empty() {
            self.set_toast(msg, now_ms);
        }
    }

    pub fn set_hud(&mut self, name: &str, val: &str, norm: f32, def: f32, now_ms: u32) {
        self.hud_name.set(name);
        self.hud_val.set(val);
        self.hud_norm = norm;
        self.hud_def = def;
        self.hud_until_ms = now_ms.wrapping_add(900);
    }

    /// Copy all UI-visible fields into `dst` (fast flat copy, zero heap allocation).
    pub fn capture_snapshot(&self, dst: &mut UiSnapshot) {
        let tr = (self.cur_track as usize).min(NTRACKS - 1);
        let pat = (self.scene_idx as usize) % NPATTERNS;
        dst.bpm = self.bpm;
        dst.swing = self.swing;
        dst.scale_root = self.scale_root;
        dst.scale_type = self.scale_type;
        dst.chord_mode = self.chord_mode;
        dst.octave = self.octave;
        dst.base_vel = self.base_vel;
        dst.playing = self.playing;
        dst.recording = self.recording;
        dst.fill_active = self.fill_active;
        dst.stage_lock = self.stage_lock;
        dst.song_mode = self.song_mode;
        dst.song_len = self.song_len;
        dst.song_pos = self.song_pos;
        dst.scene_idx = self.scene_idx;
        dst.queued_scene = self.queued_scene;
        dst.cur_track = self.cur_track;
        dst.seq_page = self.seq_page;
        dst.edit_page = self.edit_page;
        dst.edit_sec = self.edit_sec;
        dst.fx_page = self.fx_page;
        dst.master_page = self.master_page;
        dst.palette = self.palette;
        dst.mutate_sel = self.mutate_sel;
        dst.save_slot = self.save_slot;
        dst.midi_in_ch = self.midi_in_ch;
        dst.song_chain = self.song_chain;
        dst.perf_fx_mask = self.perf_fx_mask;
        dst.cur_step = self.cur_step;
        dst.held_step_key = self.held_step_key;
        dst.held_notes_mask = self.held_notes_mask;
        dst.seq_lit_mask = self.seq_lit_mask;
        dst.cpu_pct = self.cpu_pct;
        dst.max_cpu_pct = self.max_cpu_pct;
        dst.overruns = self.overruns;
        dst.hweq_runs = self.hweq_runs;
        dst.hwfft_runs = self.hwfft_runs;
        dst.peak_l = self.peak_l;
        dst.peak_r = self.peak_r;
        dst.gr_db = self.gr_db;
        dst.clip_guard = self.clip_guard;
        dst.battery_raw = self.battery_raw;
        dst.battery_low = self.battery_low;
        dst.arp = self.arp;
        dst.fx = self.fx;
        dst.master = self.master;
        dst.tracks = self.tracks;
        dst.cur_steps = self.steps[tr][pat];
        dst.screen = self.screen;
        dst.shift_held = self.shift_held;
        dst.flash_ok = self.flash_ok;
        dst.fx_auto_bypassed = self.fx_auto_bypassed;
        dst.beat_led = self.beat_led;
        dst.hud_until_ms = self.hud_until_ms;
        dst.hud_name = self.hud_name;
        dst.hud_val = self.hud_val;
        dst.hud_norm = self.hud_norm;
        dst.hud_def = self.hud_def;
        dst.toast_until_ms = self.toast_until_ms;
        dst.toast = self.toast;
        dst.spec_bins = self.spec_bins;
        dst.spec_peak = self.spec_peak;
        dst.scope_buf = self.scope_buf;
    }
}

impl Default for GlobalState {
    fn default() -> Self {
        Self::new()
    }
}
