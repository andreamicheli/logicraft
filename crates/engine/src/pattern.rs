//! Pattern regions: a step pattern kept in a MIDI clip's extensions, whose notes and controller events are
//! generated into the clip. Playback, bounce and every other build only ever see ordinary MIDI.
//!
//! The pattern repeats to fill the clip, from `offset` ticks into its own time, so trimming the start, splitting or
//! lengthening a region keeps each part playing what it played. [`follow`] does that after every edit, and detaches
//! the pattern when the notes were changed by hand instead of overwriting them. See `docs/studio/patterns.md`.

pub mod lanes;

use serde::{Deserialize, Serialize};
use soundcraft_midi::{CtrlEvent, CtrlKind, Note, Sequence, XorShift};
use soundcraft_model::{Clip, ClipContent, ClipId, Session};
use std::collections::{BTreeMap, HashMap};

/// The key in [`Clip::extensions`].
pub const KEY: &str = "studio.pattern";

pub const MAX_STEPS: u16 = 256;
pub const MAX_ROWS: usize = 128;
/// Most notes and controller events one region is given.
pub const MAX_EVENTS: usize = 100_000;
/// Most step positions of one row looked at, so an enormous region can't hang the caller.
const MAX_POSITIONS: i64 = 400_000;

pub const DETACHED_MESSAGE: &str = "The notes of a pattern region were edited by hand, so its pattern is detached. The notes are kept as edited.";

/// How long one step is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Rate {
    #[serde(rename = "1/4")]
    Quarter,
    #[serde(rename = "1/4T")]
    QuarterTriplet,
    #[serde(rename = "1/8")]
    Eighth,
    #[serde(rename = "1/8T")]
    EighthTriplet,
    #[default]
    #[serde(rename = "1/16")]
    Sixteenth,
    #[serde(rename = "1/16T")]
    SixteenthTriplet,
    #[serde(rename = "1/32")]
    ThirtySecond,
    #[serde(rename = "1/32T")]
    ThirtySecondTriplet,
    #[serde(rename = "1/64")]
    SixtyFourth,
    #[serde(rename = "1/64T")]
    SixtyFourthTriplet,
}

impl Rate {
    pub const ALL: [Self; 10] = [
        Self::Quarter,
        Self::QuarterTriplet,
        Self::Eighth,
        Self::EighthTriplet,
        Self::Sixteenth,
        Self::SixteenthTriplet,
        Self::ThirtySecond,
        Self::ThirtySecondTriplet,
        Self::SixtyFourth,
        Self::SixtyFourthTriplet,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Quarter => "1/4",
            Self::QuarterTriplet => "1/4T",
            Self::Eighth => "1/8",
            Self::EighthTriplet => "1/8T",
            Self::Sixteenth => "1/16",
            Self::SixteenthTriplet => "1/16T",
            Self::ThirtySecond => "1/32",
            Self::ThirtySecondTriplet => "1/32T",
            Self::SixtyFourth => "1/64",
            Self::SixtyFourthTriplet => "1/64T",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|r| r.id().eq_ignore_ascii_case(s))
    }

    /// Length in ticks (960 to a quarter note).
    pub const fn ticks(self) -> i64 {
        match self {
            Self::Quarter => 960,
            Self::QuarterTriplet => 640,
            Self::Eighth => 480,
            Self::EighthTriplet => 320,
            Self::Sixteenth => 240,
            Self::SixteenthTriplet => 160,
            Self::ThirtySecond => 120,
            Self::ThirtySecondTriplet => 80,
            Self::SixtyFourth => 60,
            Self::SixtyFourthTriplet => 40,
        }
    }
}

/// The order a row's steps play in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Forward,
    Backward,
    PingPong,
    Random,
}

impl Mode {
    pub const ALL: [Self; 4] = [Self::Forward, Self::Backward, Self::PingPong, Self::Random];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Forward => "forward",
            Self::Backward => "backward",
            Self::PingPong => "ping_pong",
            Self::Random => "random",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.id() == s)
    }
}

/// A scale: per-step note offsets count its degrees.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scale {
    #[default]
    Chromatic,
    Major,
    Minor,
    HarmonicMinor,
    Dorian,
    Phrygian,
    Mixolydian,
    MajorPentatonic,
    MinorPentatonic,
    Blues,
}

impl Scale {
    pub const ALL: [Self; 10] = [
        Self::Chromatic,
        Self::Major,
        Self::Minor,
        Self::HarmonicMinor,
        Self::Dorian,
        Self::Phrygian,
        Self::Mixolydian,
        Self::MajorPentatonic,
        Self::MinorPentatonic,
        Self::Blues,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Chromatic => "chromatic",
            Self::Major => "major",
            Self::Minor => "minor",
            Self::HarmonicMinor => "harmonic_minor",
            Self::Dorian => "dorian",
            Self::Phrygian => "phrygian",
            Self::Mixolydian => "mixolydian",
            Self::MajorPentatonic => "major_pentatonic",
            Self::MinorPentatonic => "minor_pentatonic",
            Self::Blues => "blues",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|x| x.id() == s)
    }

    pub const fn degrees(self) -> &'static [i32] {
        match self {
            Self::Chromatic => &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11],
            Self::Major => &[0, 2, 4, 5, 7, 9, 11],
            Self::Minor => &[0, 2, 3, 5, 7, 8, 10],
            Self::HarmonicMinor => &[0, 2, 3, 5, 7, 8, 11],
            Self::Dorian => &[0, 2, 3, 5, 7, 9, 10],
            Self::Phrygian => &[0, 1, 3, 5, 7, 8, 10],
            Self::Mixolydian => &[0, 2, 4, 5, 7, 9, 10],
            Self::MajorPentatonic => &[0, 2, 4, 7, 9],
            Self::MinorPentatonic => &[0, 3, 5, 7, 10],
            Self::Blues => &[0, 3, 5, 6, 7, 10],
        }
    }

    /// `pitch` moved by `steps` degrees of this scale on `root` (0 = C). A pitch between two degrees counts from the
    /// one below it; zero steps leave it as it is.
    pub fn transpose(self, pitch: i32, root: i32, steps: i32) -> i32 {
        if steps == 0 {
            return pitch;
        }
        let d = self.degrees();
        let n = d.len() as i32;
        let rel = pitch - root;
        let (octave, class) = (rel.div_euclid(12), rel.rem_euclid(12));
        let at = d.iter().rposition(|x| *x <= class).unwrap_or(0) as i32;
        let to = octave * n + at + steps;
        root + to.div_euclid(n) * 12 + d.get(to.rem_euclid(n) as usize).copied().unwrap_or(0)
    }
}

/// What a row plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Target {
    Note {
        pitch: u8,
    },
    /// A controller; a step's `velocity` is its value.
    Cc {
        number: u8,
    },
    /// Pitch bend; a step's `velocity` 64 is the middle.
    PitchBend,
    /// Channel pressure; a step's `velocity` is its value.
    Pressure,
    /// The automation lane that [`Row::lane`] names; a step's `velocity` is its value.
    Automation,
}

/// A value of one step, as the edit modes show them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Param {
    On,
    Velocity,
    Gate,
    Note,
    Octave,
    Repeat,
    Chance,
    Tie,
    StartOffset,
    Skip,
}

impl Param {
    pub const ALL: [Self; 10] =
        [Self::On, Self::Velocity, Self::Gate, Self::Note, Self::Octave, Self::Repeat, Self::Chance, Self::Tie, Self::StartOffset, Self::Skip];

    pub const fn id(self) -> &'static str {
        match self {
            Self::On => "on",
            Self::Velocity => "velocity",
            Self::Gate => "gate",
            Self::Note => "note",
            Self::Octave => "octave",
            Self::Repeat => "repeat",
            Self::Chance => "chance",
            Self::Tie => "tie",
            Self::StartOffset => "start_offset",
            Self::Skip => "skip",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.id() == s)
    }

    pub const fn is_switch(self) -> bool {
        matches!(self, Self::On | Self::Tie | Self::Skip)
    }

    /// Smallest and largest value.
    pub const fn range(self) -> (i32, i32) {
        match self {
            Self::On | Self::Tie | Self::Skip => (0, 1),
            Self::Velocity => (0, 127),
            Self::Gate => (5, 400),
            Self::Note => (-24, 24),
            Self::Octave => (-4, 4),
            Self::Repeat => (1, 8),
            Self::Chance => (0, 100),
            Self::StartOffset => (-50, 50),
        }
    }
}

/// One step of a row. A step left at its defaults is not stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Step {
    #[serde(skip_serializing_if = "is_false")]
    pub on: bool,
    #[serde(skip_serializing_if = "is_default_velocity")]
    pub velocity: u8,
    /// Note length, percent of the step (or of one repeat).
    #[serde(skip_serializing_if = "is_default_gate")]
    pub gate: u16,
    /// Degrees of the scale above the row's note.
    #[serde(skip_serializing_if = "is_zero")]
    pub note: i8,
    #[serde(skip_serializing_if = "is_zero")]
    pub octave: i8,
    #[serde(skip_serializing_if = "is_one")]
    pub repeat: u8,
    /// Percent of the repetitions this step plays in.
    #[serde(skip_serializing_if = "is_certain")]
    pub chance: u8,
    /// Joins the note before it instead of striking again.
    #[serde(skip_serializing_if = "is_false")]
    pub tie: bool,
    /// Left out of the row: it takes no time.
    #[serde(skip_serializing_if = "is_false")]
    pub skip: bool,
    /// Start moved by this percentage of the step.
    #[serde(skip_serializing_if = "is_zero")]
    pub start_offset: i8,
}

/// Which fields are at their defaults, so a file doesn't list them.
mod skips {
    pub fn is_false(v: &bool) -> bool {
        !*v
    }
    pub fn is_zero(v: &i8) -> bool {
        *v == 0
    }
    pub fn is_one(v: &u8) -> bool {
        *v == 1
    }
    pub fn is_default_velocity(v: &u8) -> bool {
        *v == 100
    }
    pub fn is_default_gate(v: &u16) -> bool {
        *v == 90
    }
    pub fn is_certain(v: &u8) -> bool {
        *v == 100
    }
}
use skips::{is_certain, is_default_gate, is_default_velocity, is_false, is_one, is_zero};

impl Default for Step {
    fn default() -> Self {
        Self { on: false, velocity: 100, gate: 90, note: 0, octave: 0, repeat: 1, chance: 100, tie: false, skip: false, start_offset: 0 }
    }
}

impl Step {
    pub fn get(&self, p: Param) -> i32 {
        match p {
            Param::On => i32::from(self.on),
            Param::Velocity => i32::from(self.velocity),
            Param::Gate => i32::from(self.gate),
            Param::Note => i32::from(self.note),
            Param::Octave => i32::from(self.octave),
            Param::Repeat => i32::from(self.repeat),
            Param::Chance => i32::from(self.chance),
            Param::Tie => i32::from(self.tie),
            Param::StartOffset => i32::from(self.start_offset),
            Param::Skip => i32::from(self.skip),
        }
    }

    /// Store `v`, kept in the parameter's range.
    pub fn put(&mut self, p: Param, v: i32) {
        let (lo, hi) = p.range();
        let v = v.clamp(lo, hi);
        match p {
            Param::On => self.on = v != 0,
            Param::Velocity => self.velocity = v as u8,
            Param::Gate => self.gate = v as u16,
            Param::Note => self.note = v as i8,
            Param::Octave => self.octave = v as i8,
            Param::Repeat => self.repeat = v as u8,
            Param::Chance => self.chance = v as u8,
            Param::Tie => self.tie = v != 0,
            Param::StartOffset => self.start_offset = v as i8,
            Param::Skip => self.skip = v != 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Row {
    /// Stable within its pattern; commands name rows by it.
    pub id: u32,
    pub name: String,
    pub color: [u8; 3],
    pub target: Target,
    #[serde(default)]
    pub channel: u8,
    #[serde(default, skip_serializing_if = "is_false")]
    pub mute: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub solo: bool,
    /// Own length in steps; the pattern's when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate: Option<Rate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<Mode>,
    /// Seeds the random order and the chance of steps.
    #[serde(default)]
    pub seed: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub octave: i8,
    /// Semitones.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub transpose: i8,
    /// What a row with [`Target::Automation`] writes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lane: Option<lanes::Lane>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub steps: BTreeMap<u16, Step>,
}

impl Row {
    pub fn new(id: u32, name: impl Into<String>, color: [u8; 3], target: Target) -> Self {
        Self {
            id,
            name: name.into(),
            color,
            target,
            channel: 0,
            mute: false,
            solo: false,
            length: None,
            rate: None,
            mode: None,
            seed: u64::from(id) + 1,
            octave: 0,
            transpose: 0,
            lane: None,
            steps: BTreeMap::new(),
        }
    }

    pub fn step(&self, i: u16) -> Step {
        self.steps.get(&i).copied().unwrap_or_default()
    }

    /// Change one step, dropping it when it is back at its defaults.
    pub fn edit_step(&mut self, i: u16, edit: impl FnOnce(&mut Step)) {
        let mut s = self.step(i);
        edit(&mut s);
        if s == Step::default() {
            self.steps.remove(&i);
        } else {
            self.steps.insert(i, s);
        }
    }
}

fn default_length() -> u16 {
    16
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pattern {
    #[serde(default = "default_length")]
    pub length: u16,
    #[serde(default)]
    pub rate: Rate,
    /// Percent: 100 delays every second step by a third of a step.
    #[serde(default)]
    pub swing: u8,
    /// 0 = C.
    #[serde(default)]
    pub root: u8,
    #[serde(default)]
    pub scale: Scale,
    #[serde(default)]
    pub mode: Mode,
    #[serde(default)]
    pub rows: Vec<Row>,
}

impl Default for Pattern {
    fn default() -> Self {
        Self { length: 16, rate: Rate::default(), swing: 0, root: 0, scale: Scale::default(), mode: Mode::default(), rows: Vec::new() }
    }
}

/// What a clip keeps.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PatternClip {
    // Not flattened: serde can't read the steps' number keys through a flattened field.
    pub pattern: Pattern,
    /// Ticks into the pattern's own time at which the clip starts.
    #[serde(default)]
    pub offset: i64,
    /// The notes were edited by hand: nothing is generated until the pattern is attached again.
    #[serde(default, skip_serializing_if = "is_false")]
    pub detached: bool,
}

impl PatternClip {
    pub fn read(clip: &Clip) -> Option<Self> {
        let mut p = Self::deserialize(clip.extensions.get(KEY)?).ok()?;
        p.pattern.sanitize();
        p.offset = p.offset.clamp(0, 1 << 40);
        Some(p)
    }

    /// Put into `clip`, without generating its notes.
    pub fn write(&self, clip: &mut Clip) {
        if let Ok(v) = serde_json::to_value(self) {
            clip.extensions.insert(KEY.to_string(), v);
        }
    }
}

impl Pattern {
    /// Keep values read from a file or a template within what commands allow.
    pub fn sanitize(&mut self) {
        self.length = self.length.clamp(1, MAX_STEPS);
        self.swing = self.swing.min(100);
        self.root %= 12;
        self.rows.truncate(MAX_ROWS);
        self.rows.retain(|r| r.target != Target::Automation || r.lane.as_ref().is_some_and(lanes::Lane::is_sound));
        let mut used = std::collections::BTreeSet::new();
        for r in &mut self.rows {
            while !used.insert(r.id) {
                r.id = r.id.wrapping_add(1);
            }
            r.channel = r.channel.min(15);
            r.octave = r.octave.clamp(-4, 4);
            r.transpose = r.transpose.clamp(-48, 48);
            r.length = r.length.map(|l| l.clamp(1, MAX_STEPS));
            r.steps.retain(|i, _| *i < MAX_STEPS);
            for s in r.steps.values_mut() {
                for p in Param::ALL {
                    s.put(p, s.get(p));
                }
            }
            match &mut r.target {
                Target::Note { pitch } => *pitch = (*pitch).min(127),
                Target::Cc { number } => *number = (*number).min(127),
                Target::PitchBend | Target::Pressure | Target::Automation => {}
            }
        }
    }

    pub fn row(&self, id: u32) -> Option<&Row> {
        self.rows.iter().find(|r| r.id == id)
    }

    pub fn row_mut(&mut self, id: u32) -> Option<&mut Row> {
        self.rows.iter_mut().find(|r| r.id == id)
    }

    pub fn next_row_id(&self) -> u32 {
        (0..).find(|i| self.rows.iter().all(|r| r.id != *i)).unwrap_or(0)
    }

    pub fn row_length(&self, r: &Row) -> u16 {
        r.length.unwrap_or(self.length).clamp(1, MAX_STEPS)
    }

    pub fn row_rate(&self, r: &Row) -> Rate {
        r.rate.unwrap_or(self.rate)
    }

    pub fn row_mode(&self, r: &Row) -> Mode {
        r.mode.unwrap_or(self.mode)
    }

    /// The pitch a step of `r` sounds.
    pub fn pitch_of(&self, r: &Row, s: &Step) -> Option<u8> {
        let Target::Note { pitch } = r.target else { return None };
        let base = self.scale.transpose(i32::from(pitch), i32::from(self.root), i32::from(s.note));
        let p = base + i32::from(r.transpose) + 12 * (i32::from(r.octave) + i32::from(s.octave));
        Some(p.clamp(0, 127) as u8)
    }

    /// The step `r` plays at position `k` of its own time (position 0 is the pattern's start). `None` when every step
    /// is skipped.
    pub fn step_at(&self, r: &Row, k: i64) -> Option<u16> {
        let live = self.live_steps(r);
        let (cycle, p) = self.cycle_of(r, live.len() as i64, k)?;
        let order = self.order(r, &live, cycle);
        order.get(p as usize).copied()
    }

    fn live_steps(&self, r: &Row) -> Vec<u16> {
        (0..self.row_length(r)).filter(|i| !r.step(*i).skip).collect()
    }

    /// Which repetition position `k` is in, and where in it.
    fn cycle_of(&self, r: &Row, n: i64, k: i64) -> Option<(i64, i64)> {
        let period = match self.row_mode(r) {
            Mode::PingPong if n > 1 => 2 * n - 2,
            _ => n,
        };
        (period > 0).then(|| (k.div_euclid(period), k.rem_euclid(period)))
    }

    /// The order one repetition plays the steps in.
    fn order(&self, r: &Row, live: &[u16], cycle: i64) -> Vec<u16> {
        let mut v = live.to_vec();
        match self.row_mode(r) {
            Mode::Forward => {}
            Mode::Backward => v.reverse(),
            Mode::PingPong => v.extend(live.iter().rev().skip(1).take(live.len().saturating_sub(2))),
            Mode::Random => {
                let mut rng = XorShift::new(mix(&[r.seed, cycle as u64, 0x5EED]));
                for i in (1..v.len()).rev() {
                    v.swap(i, (rng.next_u64() % (i as u64 + 1)) as usize);
                }
            }
        }
        v
    }

    fn audible(&self, r: &Row) -> bool {
        !r.mute && (r.solo || !self.rows.iter().any(|x| x.solo))
    }

    /// The notes and controller events of the stretch `[offset, offset + span)` of the pattern's time, with ticks
    /// counted from `offset`. The same input always gives the same output.
    pub fn generate(&self, offset: i64, span: i64) -> Sequence {
        let mut seq = Sequence::default();
        for r in &self.rows {
            if self.audible(r) {
                self.generate_row(r, offset, span.max(0), &mut seq);
            }
        }
        seq.sort();
        no_overlaps(&mut seq.notes);
        seq
    }

    /// The positions of `r`'s own time that can start inside `[offset, offset + span)`: offsets and swing move a step by
    /// less than itself.
    fn positions(&self, r: &Row, offset: i64, span: i64) -> std::ops::RangeInclusive<i64> {
        let len = self.row_rate(r).ticks();
        let first = (offset.div_euclid(len) - 1).max(0);
        first..=offset.saturating_add(span).div_euclid(len).saturating_add(1).min(first.saturating_add(MAX_POSITIONS))
    }

    /// Where the step `s` at position `k` starts, in the pattern's time.
    fn start_of(&self, r: &Row, s: &Step, k: i64) -> i64 {
        let len = self.row_rate(r).ticks();
        let swing = if k % 2 == 1 { len * i64::from(self.swing) / 300 } else { 0 };
        k * len + swing + len * i64::from(s.start_offset) / 100
    }

    /// The position of `r` whose place, its own offset aside, is nearest to `tick` of the pattern's time.
    pub fn nearest(&self, r: &Row, tick: i64) -> i64 {
        let k = tick.div_euclid(self.row_rate(r).ticks()).max(0);
        let away = |k: &i64| (self.start_of(r, &Step::default(), *k) - tick).abs();
        (k..=k + 1).min_by_key(away).unwrap_or(k)
    }

    fn generate_row(&self, r: &Row, offset: i64, span: i64, out: &mut Sequence) {
        if r.target == Target::Automation {
            return;
        }
        let len = self.row_rate(r).ticks();
        let mut walk = Walk::new(self, r);
        // The last note struck, which a tie carries on: its place in `out.notes`.
        let mut held: Option<usize> = None;
        for k in self.positions(r, offset, span) {
            let Some((_, s)) = walk.lit(k) else {
                held = None;
                continue;
            };
            let at = self.start_of(r, &s, k) - offset;
            let hits = i64::from(s.repeat.max(1));
            let part = (len / hits).max(1);
            for h in 0..hits {
                let start = at + h * part;
                if !(0..span).contains(&start) || out.notes.len() + out.ctrls.len() >= MAX_EVENTS {
                    continue;
                }
                let length = (part * i64::from(s.gate) / 100).clamp(1, span - start);
                let Some(pitch) = self.pitch_of(r, &s) else {
                    out.ctrls.push(control(r, start, s.velocity));
                    continue;
                };
                if s.tie
                    && h == 0
                    && let Some(prev) = held.and_then(|j| out.notes.get_mut(j))
                {
                    if prev.pitch == pitch {
                        prev.length = prev.length.max(start + length - prev.start);
                        continue;
                    }
                    // A tie to another pitch is legato: the note before lasts until this one starts.
                    prev.length = prev.length.max(start - prev.start + 1);
                }
                held = Some(out.notes.len());
                let velocity = s.velocity.clamp(1, 127);
                out.notes.push(Note { pitch, velocity, release_velocity: 64, channel: r.channel, start, length });
            }
        }
    }
}

/// Finds the steps a row plays, remembering the order of the repetition it is in.
struct Walk<'a> {
    pattern: &'a Pattern,
    row: &'a Row,
    live: Vec<u16>,
    order: Option<(i64, Vec<u16>)>,
}

impl<'a> Walk<'a> {
    fn new(pattern: &'a Pattern, row: &'a Row) -> Self {
        Self { pattern, row, live: pattern.live_steps(row), order: None }
    }

    /// The step that plays at position `k`; none where the row rests, or chance leaves the step out.
    fn lit(&mut self, k: i64) -> Option<(u16, Step)> {
        let (cycle, p) = self.pattern.cycle_of(self.row, self.live.len() as i64, k)?;
        if self.order.as_ref().is_none_or(|o| o.0 != cycle) {
            self.order = Some((cycle, self.pattern.order(self.row, &self.live, cycle)));
        }
        let i = self.order.as_ref()?.1.get(p as usize).copied()?;
        let s = self.row.step(i);
        let chance = || mix(&[self.row.seed, cycle as u64, u64::from(i), p as u64]) % 100 < u64::from(s.chance);
        (s.on && (s.chance >= 100 || chance())).then_some((i, s))
    }
}

fn control(r: &Row, tick: i64, value: u8) -> CtrlEvent {
    let (kind, value) = match r.target {
        Target::Cc { number } => (CtrlKind::Cc(number), i32::from(value)),
        Target::PitchBend => (CtrlKind::PitchBend, ((i32::from(value) - 64) * 128).clamp(-8192, 8191)),
        Target::Pressure | Target::Note { .. } | Target::Automation => (CtrlKind::ChannelPressure, i32::from(value)),
    };
    CtrlEvent { tick, channel: r.channel, kind, value }
}

/// A note ends where the next one of its pitch and channel starts.
fn no_overlaps(notes: &mut Vec<Note>) {
    let mut next: HashMap<(u8, u8), i64> = HashMap::new();
    for n in notes.iter_mut().rev() {
        if let Some(at) = next.insert((n.pitch, n.channel), n.start) {
            n.length = n.length.min(at - n.start);
        }
    }
    notes.retain(|n| n.length > 0);
}

/// A well-mixed number from a few (splitmix64).
fn mix(parts: &[u64]) -> u64 {
    parts.iter().fold(0x9E37_79B9_7F4A_7C15, |h, p| {
        let mut z = (h ^ p).wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    })
}

/// Where `clip` starts and how long it is, in ticks.
pub fn clip_ticks(s: &Session, clip: &Clip) -> (i64, i64) {
    let start = s.tempo.samples_to_ticks(clip.start, s.sample_rate);
    (start, s.tempo.samples_to_ticks(clip.end(), s.sample_rate).saturating_sub(start))
}

/// The notes and controller events of `clip` that start inside it, moved `by` ticks earlier. SysEx is not compared.
fn window(seq: &Sequence, by: i64, span: i64) -> (Vec<Note>, Vec<CtrlEvent>) {
    let inside = |t: i64| (0..span).contains(&(t - by));
    let mut notes: Vec<Note> = seq.notes.iter().filter(|n| inside(n.start)).map(|n| Note { start: n.start - by, ..*n }).collect();
    let mut ctrls: Vec<CtrlEvent> = seq.ctrls.iter().filter(|c| inside(c.tick)).map(|c| CtrlEvent { tick: c.tick - by, ..*c }).collect();
    notes.sort_by_key(|n| (n.start, n.pitch, n.channel));
    ctrls.sort_by_key(|c| (c.tick, c.channel, c.value));
    (notes, ctrls)
}

fn sequence(clip: &Clip) -> Option<&Sequence> {
    match &clip.content {
        ClipContent::Midi { sequence } => Some(sequence),
        ClipContent::Audio { .. } | ClipContent::Video { .. } => None,
    }
}

/// Every clip of every playlist that keeps a pattern.
fn pattern_clips(s: &Session) -> impl Iterator<Item = &Clip> {
    s.all_clips().filter(|c| c.extensions.contains_key(KEY))
}

/// What [`follow`] does to one clip.
enum Change {
    Regenerate { offset: i64 },
    Detach,
}

/// After an edit of `before` gave `after`: regenerate the pattern regions whose place or length changed, and detach
/// those whose notes were edited by hand. Returns the changes to make, so an unchanged document is not copied.
fn changes(before: &Session, after: &Session) -> Vec<(ClipId, Change)> {
    let old: Vec<&Clip> = pattern_clips(before).collect();
    let by_id: HashMap<ClipId, &Clip> = old.iter().map(|c| (c.id, *c)).collect();
    let same_tempo = before.tempo == after.tempo && before.sample_rate == after.sample_rate;
    let mut out = Vec::new();
    for clip in pattern_clips(after) {
        let previous = by_id.get(&clip.id).copied();
        if same_tempo && previous == Some(clip) {
            continue;
        }
        let (Some(data), Some(seq)) = (PatternClip::read(clip), sequence(clip)) else { continue };
        if data.detached {
            continue;
        }
        let (start, span) = clip_ticks(after, clip);
        let now = window(seq, 0, span);
        let as_made = window(&data.pattern.generate(data.offset, span), 0, span) == now && seq.notes.len() == now.0.len();
        // The clip this one was made from: itself, or for a half of a split or a pasted copy, one with the same data.
        let parent = previous.or_else(|| {
            let same = |p: &&&Clip| p.extensions.get(KEY) == clip.extensions.get(KEY);
            old.iter().filter(same).find(|p| p.start <= clip.start && clip.end() <= p.end()).or_else(|| old.iter().find(same)).copied()
        });
        let change = match parent.and_then(|p| Some((p, sequence(p)?))) {
            Some((p, was)) => {
                // Only an edge that moved shifts where the pattern starts; a region moved as a whole takes it along.
                let inside = p.start <= clip.start && clip.end() <= p.end();
                let trimmed = if previous.is_some() { p.length != clip.length } else { inside };
                let by = if trimmed { start - clip_ticks(before, p).0 } else { 0 };
                // The rows that make no notes need the new start as well.
                if as_made && by == 0 {
                    continue;
                }
                if window(was, by, span) == now { Change::Regenerate { offset: data.offset.saturating_add(by).max(0) } } else { Change::Detach }
            }
            None if as_made => continue,
            None => Change::Detach,
        };
        out.push((clip.id, change));
    }
    out
}

/// Keep the pattern regions of `doc` in step with the edit that made it from `before`, in that same document, so one
/// undo step holds both. Returns whether a pattern was detached.
pub(crate) fn follow(before: &Session, doc: &mut std::sync::Arc<Session>) -> bool {
    let todo = changes(before, doc);
    if todo.is_empty() {
        return false;
    }
    let s = std::sync::Arc::make_mut(doc);
    let mut detached = false;
    for (id, change) in todo {
        let Some(mut data) = s.all_clips().find(|c| c.id == id).and_then(PatternClip::read) else { continue };
        match change {
            Change::Detach => {
                data.detached = true;
                detached = true;
                if let Some(c) = clip_mut(s, id) {
                    data.write(c);
                }
            }
            Change::Regenerate { offset } => {
                data.offset = offset;
                apply(s, id, &data);
            }
        }
    }
    detached
}

/// A clip on any playlist, alternates included.
pub fn clip_mut(s: &mut Session, id: ClipId) -> Option<&mut Clip> {
    s.tracks.iter_mut().flat_map(|t| &mut t.playlists).find_map(|p| p.clip_mut(id))
}

/// Keep `data` on the clip and, unless it is detached, generate its MIDI from it.
pub fn apply(s: &mut Session, id: ClipId, data: &PatternClip) {
    let Some(span) = s.all_clips().find(|c| c.id == id).map(|c| clip_ticks(s, c).1) else { return };
    let Some(clip) = clip_mut(s, id) else { return };
    data.write(clip);
    if data.detached {
        return;
    }
    if let ClipContent::Midi { sequence } = &mut clip.content {
        let made = data.pattern.generate(data.offset, span);
        sequence.notes = made.notes;
        sequence.ctrls = made.ctrls;
    }
}

/// The pattern that plays what `seq`, a region of `span` ticks, plays, as near as steps of `rate` allow: a row for
/// each pitch and controller, notes moved to steps with their offset from them kept.
pub fn from_sequence(seq: &Sequence, span: i64, rate: Rate, palette: &[[u8; 3]]) -> Result<Pattern, String> {
    let len = rate.ticks();
    let steps = (span.max(1) + len - 1) / len;
    if steps > i64::from(MAX_STEPS) {
        return Err(format!("the region is {steps} steps of {} long; a pattern holds {MAX_STEPS}", rate.id()));
    }
    if !seq.sysex.is_empty() {
        return Err("the region holds system-exclusive data, which a pattern can't".into());
    }
    let mut p = Pattern { length: steps.max(1) as u16, rate, ..Pattern::default() };
    let mut keys: Vec<(Target, u8)> = Vec::new();
    for n in &seq.notes {
        keys.push((Target::Note { pitch: n.pitch }, n.channel));
    }
    // Higher pitches first, as a piano roll lists them.
    keys.sort_by_key(|(t, c)| match t {
        Target::Note { pitch } => (std::cmp::Reverse(*pitch), *c),
        _ => (std::cmp::Reverse(0), *c),
    });
    keys.dedup();
    for c in &seq.ctrls {
        let target = match c.kind {
            CtrlKind::Cc(number) => Target::Cc { number },
            CtrlKind::PitchBend => Target::PitchBend,
            CtrlKind::ChannelPressure => Target::Pressure,
            CtrlKind::PolyPressure(_) | CtrlKind::Program => {
                return Err("the region holds program or key pressure changes, which a pattern can't".into());
            }
        };
        if !keys.contains(&(target, c.channel)) {
            keys.push((target, c.channel));
        }
    }
    if keys.len() > MAX_ROWS {
        return Err(format!("the region uses more than {MAX_ROWS} pitches and controllers"));
    }
    for (i, (target, channel)) in keys.iter().enumerate() {
        let color = palette.get(i % palette.len().max(1)).copied().unwrap_or([128, 128, 128]);
        let mut row = Row::new(i as u32, target_name(*target), color, *target);
        row.channel = *channel;
        p.rows.push(row);
    }
    let place = |tick: i64| {
        let k = ((tick + len / 2) / len).clamp(0, steps - 1);
        (k as u16, ((tick - k * len) * 100 / len).clamp(-50, 50) as i32)
    };
    for n in &seq.notes {
        let key = (Target::Note { pitch: n.pitch }, n.channel);
        let Some(row) = keys.iter().position(|k| *k == key).and_then(|i| p.rows.get_mut(i)) else { continue };
        let (i, off) = place(n.start);
        let muted = soundcraft_midi::is_muted(n);
        row.edit_step(i, |s| {
            if s.on && muted {
                return;
            }
            if s.on {
                // A second note in the step is a repeat of it.
                s.put(Param::Repeat, s.get(Param::Repeat) + 1);
                return;
            }
            // A muted note is a step that is off and keeps its values.
            s.on = !muted;
            s.put(Param::Velocity, i32::from(n.velocity));
            s.put(Param::Gate, (n.length * 100 / len).min(400) as i32);
            s.put(Param::StartOffset, off);
        });
    }
    for c in &seq.ctrls {
        let value = match c.kind {
            CtrlKind::PitchBend => c.value / 128 + 64,
            _ => c.value,
        };
        let found = keys.iter().position(|(t, ch)| {
            *ch == c.channel
                && match (t, c.kind) {
                    (Target::Cc { number }, CtrlKind::Cc(n)) => *number == n,
                    (Target::PitchBend, CtrlKind::PitchBend) | (Target::Pressure, CtrlKind::ChannelPressure) => true,
                    _ => false,
                }
        });
        let Some(row) = found.and_then(|i| p.rows.get_mut(i)) else { continue };
        let (i, off) = place(c.tick);
        row.edit_step(i, |s| {
            s.on = true;
            s.put(Param::Velocity, value);
            s.put(Param::StartOffset, off);
        });
    }
    Ok(p)
}

/// The name a row takes from what it plays.
pub fn target_name(t: Target) -> String {
    match t {
        Target::Note { pitch } => soundcraft_midi::note_name(pitch),
        Target::Cc { number } => format!("CC {number}"),
        Target::PitchBend => "Pitch Bend".into(),
        Target::Pressure => "Pressure".into(),
        Target::Automation => "Automation".into(),
    }
}
