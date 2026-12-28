//! MIDI effects: a chain per track that changes the notes on their way to the instrument.
//!
//! The chain is kept in the track's extension data under [`MIDI_FX_KEY`]. One implementation of the effects
//! ([`chain::Chain`]) serves everything that sounds:
//!
//! - The notes of the clips go through it ahead of time ([`program::Program`]): off the audio thread in realtime use,
//!   when a session is sent to playback ([`MidiPlans`]), and by the engine itself in an offline render. What plays at
//!   a position depends only on the session, so a bounce, a jump and a round of a loop give the same notes.
//! - Notes played live go through a second instance in each block ([`play::StripFx`]), which allocates nothing.
//!
//! The chain works in ticks; notes reach the instrument at the sample their tick falls on.

mod chain;
mod play;
mod program;

pub(crate) use play::{PlayBlock, StripFx};
pub use program::{MidiPlan, MidiPlans};
pub(crate) use program::{fingerprint, make};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use soundcraft_model::Extensions;

/// Where a track keeps its chain, a list of [`MidiFx`].
pub const MIDI_FX_KEY: &str = "midifx.chain";

/// Longest chain of a track.
pub const MAX_MIDI_FX: usize = 8;

/// Most notes of a chord.
const MAX_LIST: usize = 8;
const MAX_PARAMS: usize = 8;

/// One effect of a track's chain, as the session keeps it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MidiFx {
    /// Unique in the chain.
    pub id: u64,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub bypass: bool,
    /// The parameters that were set; the others have their defaults.
    #[serde(default)]
    pub params: Map<String, Value>,
}

/// What a parameter of an effect takes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FxValue {
    Int {
        min: i32,
        max: i32,
        default: i32,
    },
    Switch {
        default: bool,
    },
    Choice {
        of: &'static [&'static str],
        default: usize,
    },
    /// Up to eight numbers.
    List {
        min: i32,
        max: i32,
        default: &'static [i32],
    },
}

/// A parameter of an effect type.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FxParam {
    pub id: &'static str,
    pub label: &'static str,
    pub value: FxValue,
}

/// An effect type.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FxType {
    pub id: &'static str,
    pub label: &'static str,
    pub about: &'static str,
    pub params: &'static [FxParam],
    pub(crate) kind: Kind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(crate) enum Kind {
    Arpeggiator,
    Chord,
    Repeat,
    #[default]
    Transposer,
    Velocity,
    Randomizer,
}

const fn int(id: &'static str, label: &'static str, min: i32, max: i32, default: i32) -> FxParam {
    FxParam { id, label, value: FxValue::Int { min, max, default } }
}

const fn choice(id: &'static str, label: &'static str, of: &'static [&'static str], default: usize) -> FxParam {
    FxParam { id, label, value: FxValue::Choice { of, default } }
}

/// Step lengths: `t` is a triplet, `d` a dotted one.
pub const RATES: &[&str] =
    &["1/1", "1/2d", "1/1t", "1/2", "1/4d", "1/2t", "1/4", "1/8d", "1/4t", "1/8", "1/16d", "1/8t", "1/16", "1/32d", "1/16t", "1/32", "1/32t", "1/64"];
/// The rates in ticks.
const RATE_TICKS: [i64; 18] = [3840, 2880, 2560, 1920, 1440, 1280, 960, 720, 640, 480, 360, 320, 240, 180, 160, 120, 80, 60];

const ORDERS: &[&str] = &["up", "down", "up_down", "random", "as_played"];
const KEYS: &[&str] = &["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
pub const SCALES: &[&str] = &[
    "chromatic",
    "major",
    "minor",
    "harmonic_minor",
    "melodic_minor",
    "dorian",
    "phrygian",
    "lydian",
    "mixolydian",
    "locrian",
    "major_pentatonic",
    "minor_pentatonic",
    "blues",
    "whole_tone",
];
/// The notes of the scales: bit `n` for `n` semitones above the key.
const SCALE_NOTES: [u16; 14] = [
    0b1111_1111_1111,
    0b1010_1011_0101,
    0b0101_1010_1101,
    0b1001_1010_1101,
    0b1010_1010_1101,
    0b0110_1010_1101,
    0b0101_1010_1011,
    0b1010_1101_0101,
    0b0110_1011_0101,
    0b0101_0110_1011,
    0b0010_1001_0101,
    0b0100_1010_1001,
    0b0100_1110_1001,
    0b0101_0101_0101,
];

const RATE: FxParam = choice("rate", "Rate", RATES, 12);
const GATE: FxParam = int("gate", "Gate (%)", 1, 100, 80);
const SWING: FxParam = int("swing", "Swing (%)", 0, 100, 0);
const KEY: FxParam = choice("key", "Key", KEYS, 0);
const SEED: FxParam = int("seed", "Seed", 0, 999_999, 1);
const FROM_CHORDS: FxParam = FxParam { id: "from_chord_track", label: "From chord track", value: FxValue::Switch { default: false } };

/// Every effect type.
pub const MIDI_FX_TYPES: &[FxType] = &[
    FxType {
        id: "arpeggiator",
        label: "Arpeggiator",
        about: "Plays the held notes one after the other. Steps fall on the beat grid",
        params: &[
            RATE,
            GATE,
            SWING,
            choice("order", "Order", ORDERS, 0),
            int("octaves", "Octaves", 1, 4, 1),
            FxParam { id: "latch", label: "Latch", value: FxValue::Switch { default: false } },
            SEED,
            FROM_CHORDS,
        ],
        kind: Kind::Arpeggiator,
    },
    FxType {
        id: "chord",
        label: "Chord Trigger",
        about: "Plays a chord for each note: fixed intervals in semitones, or steps of a scale",
        params: &[
            choice("mode", "Mode", &["fixed", "scale"], 0),
            KEY,
            choice("scale", "Scale", SCALES, 1),
            FxParam { id: "intervals", label: "Intervals (semitones)", value: FxValue::List { min: -48, max: 48, default: &[0, 4, 7] } },
            FxParam { id: "steps", label: "Scale steps", value: FxValue::List { min: -24, max: 24, default: &[0, 2, 4] } },
            FROM_CHORDS,
        ],
        kind: Kind::Chord,
    },
    FxType {
        id: "note_repeat",
        label: "Note Repeat",
        about: "Strikes the held notes again on every step of the beat grid",
        params: &[
            RATE,
            GATE,
            SWING,
            int("ramp", "Velocity change per repeat (%)", -50, 50, 0),
            int("repeats", "Most strikes of a note (0: while it is held)", 0, 64, 0),
        ],
        kind: Kind::Repeat,
    },
    FxType {
        id: "transposer",
        label: "Transposer",
        about: "Moves notes by semitones, then onto a scale. Notes that leave the MIDI range are not played",
        params: &[
            int("semitones", "Semitones", -48, 48, 0),
            KEY,
            choice("scale", "Scale", SCALES, 0),
            choice("snap", "Snap", &["nearest", "down", "up"], 0),
        ],
        kind: Kind::Transposer,
    },
    FxType {
        id: "velocity",
        label: "Velocity Processor",
        about: "Scales velocities, then shifts them, then keeps them in a range",
        params: &[
            int("scale", "Scale (%)", 0, 400, 100),
            int("offset", "Offset", -127, 127, 0),
            int("min", "Lowest", 1, 127, 1),
            int("max", "Highest", 1, 127, 127),
        ],
        kind: Kind::Velocity,
    },
    FxType {
        id: "randomizer",
        label: "Randomizer",
        about: "Varies notes by chance. The same seed gives the same notes at the same place, in playback and in a bounce",
        params: &[
            int("velocity", "Velocity (+/-)", 0, 127, 10),
            int("pitch", "Pitch (+/- semitones)", 0, 24, 0),
            int("chance", "Chance a note plays (%)", 0, 100, 100),
            SEED,
        ],
        kind: Kind::Randomizer,
    },
];

/// The effect type called `id`.
pub fn midi_fx_type(id: &str) -> Option<&'static FxType> {
    MIDI_FX_TYPES.iter().find(|t| t.id == id)
}

impl FxValue {
    pub fn default_value(&self) -> Value {
        match self {
            FxValue::Int { default, .. } => Value::from(*default),
            FxValue::Switch { default } => Value::from(*default),
            FxValue::Choice { of, default } => of.get(*default).map_or(Value::Null, |c| Value::from(*c)),
            FxValue::List { default, .. } => Value::from(default.to_vec()),
        }
    }

    /// `Err` says what the parameter takes.
    pub fn check(&self, v: &Value) -> Result<(), String> {
        let whole = |v: &Value, min: i32, max: i32| v.as_i64().is_some_and(|n| (i64::from(min)..=i64::from(max)).contains(&n));
        let (ok, takes) = match self {
            FxValue::Int { min, max, .. } => (whole(v, *min, *max), format!("a whole number from {min} to {max}")),
            FxValue::Switch { .. } => (v.is_boolean(), "true or false".to_string()),
            FxValue::Choice { of, .. } => (v.as_str().is_some_and(|c| of.contains(&c)), format!("one of {}", of.join(", "))),
            FxValue::List { min, max, .. } => (
                v.as_array().is_some_and(|l| (1..=MAX_LIST).contains(&l.len()) && l.iter().all(|v| whole(v, *min, *max))),
                format!("a list of 1 to {MAX_LIST} whole numbers from {min} to {max}"),
            ),
        };
        if ok { Ok(()) } else { Err(format!("must be {takes}")) }
    }
}

/// An effect's settings as plain numbers, for the audio thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(crate) struct Config {
    kind: Kind,
    /// By place in [`FxType::params`]; a choice is its index.
    values: [i32; MAX_PARAMS],
    list: [i32; MAX_LIST],
    list_len: usize,
}

impl Config {
    /// None for a type this build does not have. A value that doesn't fit counts as the default.
    fn of(fx: &MidiFx) -> Option<Config> {
        let ty = midi_fx_type(&fx.kind)?;
        let mut c = Config { kind: ty.kind, ..Config::default() };
        let mut lists: [&[i32]; 2] = [&[]; 2];
        let mut set: [Vec<i32>; 2] = Default::default();
        let mut nth = 0;
        for (i, p) in ty.params.iter().enumerate() {
            let v = fx.params.get(p.id).filter(|v| p.value.check(v).is_ok());
            let n = match p.value {
                FxValue::Int { default, .. } => v.and_then(Value::as_i64).and_then(|n| i32::try_from(n).ok()).unwrap_or(default),
                FxValue::Switch { default } => i32::from(v.and_then(Value::as_bool).unwrap_or(default)),
                FxValue::Choice { of, default } => {
                    let at = v.and_then(Value::as_str).and_then(|v| of.iter().position(|c| *c == v)).unwrap_or(default);
                    i32::try_from(at).unwrap_or(0)
                }
                FxValue::List { default, .. } => {
                    if let (Some(slot), Some(own)) = (lists.get_mut(nth), set.get_mut(nth)) {
                        *slot = default;
                        own.extend(v.and_then(Value::as_array).into_iter().flatten().filter_map(|n| i32::try_from(n.as_i64()?).ok()));
                    }
                    nth += 1;
                    0
                }
            };
            if let Some(slot) = c.values.get_mut(i) {
                *slot = n;
            }
        }
        // A chord uses the list of its mode, the first parameter.
        let pick = if ty.kind == Kind::Chord { usize::from(c.value(0) == 1) } else { 0 };
        let list = set.get(pick).filter(|l| !l.is_empty()).map(Vec::as_slice).or_else(|| lists.get(pick).copied()).unwrap_or_default();
        for (slot, n) in c.list.iter_mut().zip(list) {
            *slot = *n;
            c.list_len += 1;
        }
        Some(c)
    }

    /// Whether the effect takes its notes from the chord track.
    fn follows_chords(&self) -> bool {
        match self.kind {
            Kind::Arpeggiator => self.value(7) == 1,
            Kind::Chord => self.value(5) == 1,
            _ => false,
        }
    }

    fn value(&self, i: usize) -> i32 {
        self.values.get(i).copied().unwrap_or(0)
    }

    fn list(&self) -> &[i32] {
        self.list.get(..self.list_len).unwrap_or(&[])
    }

    fn rate(&self) -> i64 {
        usize::try_from(self.value(0)).ok().and_then(|i| RATE_TICKS.get(i)).copied().unwrap_or(240)
    }
}

/// The effects of a chain that are on, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(crate) struct ChainConfig {
    fx: [Config; MAX_MIDI_FX],
    len: usize,
}

impl ChainConfig {
    /// None when nothing is on. Allocates.
    pub(crate) fn of(x: &Extensions) -> Option<ChainConfig> {
        let mut c = ChainConfig::default();
        for fx in read_midi_fx(x).iter().filter(|fx| !fx.bypass) {
            if let (Some(slot), Some(config)) = (c.fx.get_mut(c.len), Config::of(fx)) {
                *slot = config;
                c.len += 1;
            }
        }
        (c.len > 0).then_some(c)
    }

    pub(crate) fn uses_chords(&self) -> bool {
        self.effects().iter().any(Config::follows_chords)
    }

    fn effects(&self) -> &[Config] {
        self.fx.get(..self.len).unwrap_or(&[])
    }
}

/// The chain kept in the extension data `x` of a track, without entries that can't be read.
pub fn read_midi_fx(x: &Extensions) -> Vec<MidiFx> {
    let list = x.get(MIDI_FX_KEY).and_then(Value::as_array);
    list.into_iter().flatten().filter_map(|v| MidiFx::deserialize(v).ok()).collect()
}

/// `n` in the scale `notes` (bits above `key`)?
fn in_scale(n: i32, key: i32, notes: u16) -> bool {
    notes & (1 << (n - key).rem_euclid(12)) != 0
}

fn scale(i: i32) -> u16 {
    usize::try_from(i).ok().and_then(|i| SCALE_NOTES.get(i)).copied().unwrap_or(0xFFF)
}

/// A number that looks random and depends on nothing but its arguments.
fn hash(seed: i32, at: i64, salt: u64) -> u64 {
    let mut x = (at as u64) ^ (u64::from(seed.unsigned_abs()) << 40) ^ salt.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    for m in [0xBF58_476D_1CE4_E5B9u64, 0x94D0_49BB_1331_11EB] {
        x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
        x = (x ^ (x >> 30)).wrapping_mul(m);
        x ^= x >> 27;
    }
    x ^ (x >> 31)
}

/// `hash` spread over `-by..=by`.
fn spread(h: u64, by: i32) -> i32 {
    let span = u64::from(by.unsigned_abs()) * 2 + 1;
    i32::try_from(h % span).unwrap_or(0) - by
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rates_and_scales_mean_what_their_names_say() {
        for (name, ticks) in RATES.iter().zip(RATE_TICKS) {
            let plain = name.trim_end_matches(['t', 'd']);
            let whole = 3840 / plain.strip_prefix("1/").unwrap().parse::<i64>().unwrap();
            let want = if name.ends_with('t') {
                whole * 2 / 3
            } else if name.ends_with('d') {
                whole * 3 / 2
            } else {
                whole
            };
            assert_eq!(ticks, want, "{name}");
        }
        assert!(RATES.len() == RATE_TICKS.len() && SCALES.len() == SCALE_NOTES.len());
        let notes = |name: &str| {
            let bits = SCALE_NOTES[SCALES.iter().position(|s| *s == name).unwrap()];
            (0..12).filter(|n| bits & (1 << n) != 0).collect::<Vec<_>>()
        };
        assert_eq!(notes("major"), [0, 2, 4, 5, 7, 9, 11]);
        assert_eq!(notes("minor"), [0, 2, 3, 5, 7, 8, 10]);
        assert_eq!(notes("harmonic_minor"), [0, 2, 3, 5, 7, 8, 11]);
        assert_eq!(notes("melodic_minor"), [0, 2, 3, 5, 7, 9, 11]);
        assert_eq!(notes("dorian"), [0, 2, 3, 5, 7, 9, 10]);
        assert_eq!(notes("phrygian"), [0, 1, 3, 5, 7, 8, 10]);
        assert_eq!(notes("lydian"), [0, 2, 4, 6, 7, 9, 11]);
        assert_eq!(notes("mixolydian"), [0, 2, 4, 5, 7, 9, 10]);
        assert_eq!(notes("locrian"), [0, 1, 3, 5, 6, 8, 10]);
        assert_eq!(notes("major_pentatonic"), [0, 2, 4, 7, 9]);
        assert_eq!(notes("minor_pentatonic"), [0, 3, 5, 7, 10]);
        assert_eq!(notes("blues"), [0, 3, 5, 6, 7, 10]);
        assert_eq!(notes("whole_tone"), [0, 2, 4, 6, 8, 10]);
    }

    #[test]
    fn every_default_is_a_value_its_parameter_takes() {
        for t in MIDI_FX_TYPES {
            assert!(t.params.len() <= MAX_PARAMS, "{}", t.id);
            for p in t.params {
                assert_eq!(p.value.check(&p.value.default_value()), Ok(()), "{} {}", t.id, p.id);
            }
        }
    }
}
