//! The effects themselves: a chain of stages that notes go through in time order. Nothing here allocates.
//!
//! Between stages a pitch is never struck twice without a release, and never released when it isn't held ([`Voices`]).
//! That is what keeps notes from hanging: when every note that went in is let go, every stage lets go of its own.

use super::{ChainConfig, Config, Kind, MAX_MIDI_FX, hash, in_scale, scale, spread};

/// A note going through a chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ev {
    pub(crate) pitch: u8,
    /// 0: a release.
    pub(crate) velocity: u8,
}

/// A chord of the chord track, in ticks of the session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ChordSpan {
    pub(crate) at: i64,
    pub(crate) end: i64,
    /// Pitch class of the root (C: 0).
    pub(crate) root: u8,
    /// Bit n: n semitones above the root.
    pub(crate) intervals: u16,
}

impl ChordSpan {
    /// The chord's notes upwards from the nearest root at or below `pitch`.
    fn notes(self, pitch: u8) -> impl Iterator<Item = u8> {
        let base = i32::from(pitch) - (i32::from(pitch) - i32::from(self.root)).rem_euclid(12);
        (0..16).filter(move |i| self.intervals & (1 << i) != 0).filter_map(move |i| midi_note(base + i))
    }
}

/// The chord track as the effects set to follow it hear it.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Chords<'a> {
    /// In order of time, none overlapping.
    pub(crate) spans: &'a [ChordSpan],
    /// While stopped the chain's clock is not the session's: the chord is the one at this tick.
    pub(crate) fixed: Option<i64>,
}

impl Chords<'_> {
    fn at(&self, t: i64) -> Option<ChordSpan> {
        let t = self.fixed.unwrap_or(t);
        let i = self.spans.partition_point(|c| c.at <= t).checked_sub(1)?;
        self.spans.get(i).copied().filter(|c| t < c.end)
    }
}

/// Where a stage's notes go.
type Out<'a> = &'a mut dyn FnMut(Ev);

/// Keys an arpeggiator or a note repeat keeps track of; further ones don't join in.
const MAX_KEYS: usize = 32;

/// The held notes of a stream in which one pitch can be struck by several notes at once.
#[derive(Debug, Clone, Copy)]
struct Voices {
    count: [u8; 128],
    /// When each was struck last.
    at: [i64; 128],
}

impl Voices {
    const NONE: Voices = Voices { count: [0; 128], at: [i64::MIN; 128] };

    fn on(&mut self, t: i64, ev: Ev, out: Out<'_>) {
        let i = usize::from(ev.pitch);
        let (Some(count), Some(at)) = (self.count.get_mut(i), self.at.get_mut(i)) else { return };
        let held = *count > 0;
        *count = count.saturating_add(1);
        // Two notes that meet on one pitch at one time are one strike.
        if held && *at == t {
            return;
        }
        *at = t;
        if held {
            out(Ev { velocity: 0, ..ev });
        }
        out(ev);
    }

    fn off(&mut self, pitch: u8, out: Out<'_>) {
        let Some(count) = self.count.get_mut(usize::from(pitch)).filter(|c| **c > 0) else { return };
        *count -= 1;
        if *count == 0 {
            out(Ev { pitch, velocity: 0 });
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct Key {
    pitch: u8,
    velocity: u8,
    /// False when only a latch still holds it.
    down: bool,
    /// Times a note repeat has struck it.
    struck: i32,
}

/// The stepping part of the arpeggiator and the note repeat.
#[derive(Debug, Clone, Copy)]
struct Stepper {
    /// In the order they were pressed.
    keys: [Key; MAX_KEYS],
    len: usize,
    /// Steps played since the pattern began.
    step: usize,
    /// When the next step plays, and its place on the grid. `i64::MAX`: no step to come.
    next: i64,
    index: i64,
    /// Notes to release: when (`i64::MAX`: a free place), and which.
    offs: [(i64, u8); MAX_KEYS],
}

impl Stepper {
    const IDLE: Stepper = Stepper {
        keys: [Key { pitch: 0, velocity: 0, down: false, struck: 0 }; MAX_KEYS],
        len: 0,
        step: 0,
        next: i64::MAX,
        index: 0,
        offs: [(i64::MAX, 0); MAX_KEYS],
    };

    fn held(&self) -> &[Key] {
        self.keys.get(..self.len).unwrap_or(&[])
    }

    fn held_mut(&mut self) -> &mut [Key] {
        self.keys.get_mut(..self.len).unwrap_or(&mut [])
    }

    fn remove(&mut self, at: usize) {
        if at < self.len {
            self.keys.copy_within(at + 1..self.len, at);
            self.len -= 1;
        }
    }
}

/// Where step `k` of the grid falls: every second one is late by the swing, a third of a step at 100.
fn line(rate: i64, swing: i32, k: i64) -> i64 {
    let late = if k.rem_euclid(2) == 1 { rate * i64::from(swing) / 300 } else { 0 };
    k.saturating_mul(rate).saturating_add(late)
}

/// The last step of the grid at or before `t`.
fn line_before(rate: i64, swing: i32, t: i64) -> i64 {
    let k = t.div_euclid(rate);
    if line(rate, swing, k) <= t { k } else { k - 1 }
}

#[derive(Debug, Clone, Copy)]
struct Stage {
    cfg: Config,
    voices: Voices,
    /// The randomizer: what each held key became.
    became: [u8; 128],
    /// A chord taken from the chord track: the intervals each held key became, above `became`. 0: none.
    chord: [u16; 128],
    step: Stepper,
}

const NOTHING: u8 = u8::MAX;

impl Stage {
    fn new(cfg: Config) -> Stage {
        Stage { cfg, voices: Voices::NONE, became: [NOTHING; 128], chord: [0; 128], step: Stepper::IDLE }
    }

    fn input(&mut self, t: i64, ev: Ev, chords: Chords<'_>, out: Out<'_>) {
        match self.cfg.kind {
            Kind::Velocity => out(if ev.velocity == 0 { ev } else { Ev { velocity: self.new_velocity(ev.velocity), ..ev } }),
            Kind::Transposer => {
                if let Some(pitch) = self.moved(ev.pitch) {
                    self.voice(t, Ev { pitch, ..ev }, out);
                }
            }
            Kind::Chord => {
                if self.cfg.follows_chords() && self.track_chord(t, ev, chords, out) {
                    return;
                }
                for i in 0..self.cfg.list().len() {
                    if let Some(pitch) = self.chord_note(ev.pitch, i) {
                        self.voice(t, Ev { pitch, ..ev }, out);
                    }
                }
            }
            Kind::Randomizer => self.randomize(t, ev, out),
            Kind::Arpeggiator | Kind::Repeat => {
                if ev.velocity == 0 {
                    self.key_up(ev.pitch);
                } else {
                    self.key_down(t, ev, out);
                }
            }
        }
    }

    fn voice(&mut self, t: i64, ev: Ev, out: Out<'_>) {
        if ev.velocity == 0 { self.voices.off(ev.pitch, out) } else { self.voices.on(t, ev, out) }
    }

    fn new_velocity(&self, v: u8) -> u8 {
        let (scale, offset, min, max) = (self.cfg.value(0), self.cfg.value(1), self.cfg.value(2), self.cfg.value(3));
        (i32::from(v) * scale / 100 + offset).min(max).max(min).clamp(1, 127) as u8
    }

    fn moved(&self, pitch: u8) -> Option<u8> {
        let (key, notes) = (self.cfg.value(1), scale(self.cfg.value(2)));
        let n = i32::from(pitch) + self.cfg.value(0);
        // Down first: of two notes as near, the lower one.
        let near = (0..12).find_map(|d| match self.cfg.value(3) {
            1 => in_scale(n - d, key, notes).then_some(n - d),
            2 => in_scale(n + d, key, notes).then_some(n + d),
            _ => in_scale(n - d, key, notes).then_some(n - d).or_else(|| in_scale(n + d, key, notes).then_some(n + d)),
        });
        midi_note(near?)
    }

    /// Plays or releases the chord track's chord for a key. False when there is none: the effect's own chord plays.
    fn track_chord(&mut self, t: i64, ev: Ev, chords: Chords<'_>, out: Out<'_>) -> bool {
        let key = usize::from(ev.pitch);
        let (Some(root), Some(intervals)) = (self.became.get(key).copied(), self.chord.get(key).copied()) else { return false };
        // A release ends what the strike played, whatever chord sounds by now.
        let playing =
            if ev.velocity == 0 { (intervals != 0).then_some(ChordSpan { at: 0, end: 0, root: root % 12, intervals }) } else { chords.at(t) };
        let Some(playing) = playing else {
            if let Some(c) = self.chord.get_mut(key) {
                *c = 0;
            }
            return false;
        };
        let from = if ev.velocity == 0 { root } else { ev.pitch };
        for pitch in playing.notes(from) {
            self.voice(t, Ev { pitch, ..ev }, out);
        }
        if let (Some(b), Some(c)) = (self.became.get_mut(key), self.chord.get_mut(key)) {
            let root = playing.notes(from).next().unwrap_or(from);
            (*b, *c) = if ev.velocity == 0 { (NOTHING, 0) } else { (root, playing.intervals) };
        }
        true
    }

    /// The `i`th note of the chord on `pitch`.
    fn chord_note(&self, pitch: u8, i: usize) -> Option<u8> {
        let by = *self.cfg.list().get(i)?;
        if self.cfg.value(0) == 0 {
            return midi_note(i32::from(pitch) + by);
        }
        // Scale steps count from the played note, or from the next one below when it isn't in the scale.
        let (key, notes) = (self.cfg.value(1), scale(self.cfg.value(2)));
        let mut n = (0..12).map(|d| i32::from(pitch) - d).find(|n| in_scale(*n, key, notes))?;
        for _ in 0..by.abs() {
            n = (1..=12).map(|d| n + d * by.signum()).find(|n| in_scale(*n, key, notes))?;
        }
        midi_note(n)
    }

    fn randomize(&mut self, t: i64, ev: Ev, out: Out<'_>) {
        let Some(slot) = self.became.get_mut(usize::from(ev.pitch)) else { return };
        if ev.velocity == 0 {
            let was = std::mem::replace(slot, NOTHING);
            if was != NOTHING {
                self.voices.off(was, out);
            }
            return;
        }
        let (velocity, pitch, chance, seed) = (self.cfg.value(0), self.cfg.value(1), self.cfg.value(2), self.cfg.value(3));
        let dice = |salt: u64| hash(seed, t, salt << 8 | u64::from(ev.pitch));
        if i32::try_from(dice(1) % 100).unwrap_or(0) >= chance {
            return;
        }
        let Some(p) = midi_note(i32::from(ev.pitch) + spread(dice(2), pitch)) else { return };
        *slot = p;
        let v = (i32::from(ev.velocity) + spread(dice(3), velocity)).clamp(1, 127) as u8;
        self.voices.on(t, Ev { pitch: p, velocity: v }, out);
    }

    // ---- stepping ----------------------------------------------------------------------------

    fn swing(&self) -> i32 {
        self.cfg.value(2)
    }

    fn latches(&self) -> bool {
        self.cfg.kind == Kind::Arpeggiator && self.cfg.value(5) == 1
    }

    fn key_down(&mut self, t: i64, ev: Ev, out: Out<'_>) {
        // The first key after all were let go starts a new latched chord.
        if self.latches() && self.step.held().iter().all(|k| !k.down) {
            self.step.len = 0;
            self.step.step = 0;
        }
        let key = Key { pitch: ev.pitch, velocity: ev.velocity, down: true, struck: 0 };
        if let Some(k) = self.step.held_mut().iter_mut().find(|k| k.pitch == ev.pitch) {
            *k = key;
        } else if let Some(k) = self.step.keys.get_mut(self.step.len) {
            *k = key;
            self.step.len += 1;
        } else {
            return;
        }
        let (rate, swing) = (self.cfg.rate(), self.swing());
        let last = line_before(rate, swing, t);
        // Played a little late, it still belongs to the step it missed.
        let just_missed = t - line(rate, swing, last) <= rate / 4;
        if self.step.next == i64::MAX {
            self.step.step = 0;
            self.step.index = if just_missed { last } else { last + 1 };
            self.step.next = if just_missed { t } else { line(rate, swing, last + 1) };
        } else if self.cfg.kind == Kind::Repeat && just_missed && self.step.index == last + 1 {
            // The rest of a chord whose first key already played the step.
            if let Some(i) = self.step.held().iter().position(|k| k.pitch == ev.pitch) {
                self.strike_key(t, last, i, out);
            }
        }
    }

    fn key_up(&mut self, pitch: u8) {
        let Some(i) = self.step.held().iter().position(|k| k.pitch == pitch) else { return };
        if self.latches() {
            if let Some(k) = self.step.keys.get_mut(i) {
                k.down = false;
            }
            return;
        }
        self.step.remove(i);
        if self.step.len == 0 {
            self.step.next = i64::MAX;
        }
    }

    /// When the stage next does something of its own accord, and whether that is a step (true) or a release.
    fn due(&self) -> (i64, bool) {
        let off = self.step.offs.iter().map(|(at, _)| *at).min().unwrap_or(i64::MAX);
        if off <= self.step.next { (off, false) } else { (self.step.next, true) }
    }

    /// Releases what ends at `t` or before.
    fn release_due(&mut self, t: i64, out: Out<'_>) {
        for (at, pitch) in self.step.offs.iter_mut().filter(|(at, _)| *at <= t) {
            *at = i64::MAX;
            self.voices.off(*pitch, out);
        }
    }

    /// Plays the step that is due at `t`.
    fn play_step(&mut self, t: i64, chords: Chords<'_>, out: Out<'_>) {
        let (rate, swing, k) = (self.cfg.rate(), self.swing(), self.step.index);
        if self.cfg.kind == Kind::Repeat {
            for i in 0..self.step.len {
                self.strike_key(t, k, i, out);
            }
        } else if let Some(ev) = self.arpeggio_note(k, chords.at(t).filter(|_| self.cfg.follows_chords())) {
            self.strike(t, k, ev, out);
        }
        self.step.step = self.step.step.wrapping_add(1);
        self.step.index = k + 1;
        self.step.next = line(rate, swing, k + 1);
    }

    /// The note of step `k` of the grid. With a `chord` of the chord track, its notes above the lowest held key stand in
    /// for the held keys.
    fn arpeggio_note(&self, k: i64, chord: Option<ChordSpan>) -> Option<Ev> {
        let mut n = self.step.len;
        let mut keys = self.step.keys;
        if let Some(chord) = chord
            && let Some(low) = self.step.held().iter().min_by_key(|k| k.pitch).copied()
        {
            n = 0;
            for (slot, pitch) in keys.iter_mut().zip(chord.notes(low.pitch)) {
                *slot = Key { pitch, ..low };
                n += 1;
            }
        }
        let held = keys.get_mut(..n).filter(|h| !h.is_empty())?;
        let order = self.cfg.value(3);
        if order != 4 {
            held.sort_unstable_by_key(|k| k.pitch);
        }
        let len = n * usize::try_from(self.cfg.value(4)).unwrap_or(1).max(1);
        let step = self.step.step;
        let i = match order {
            1 => len - 1 - step % len,
            2 => {
                let i = step % (len * 2 - 2).max(1);
                if i < len { i } else { len * 2 - 2 - i }
            }
            3 => usize::try_from(hash(self.cfg.value(6), k, 7) % len as u64).unwrap_or(0),
            _ => step % len,
        };
        let key = held.get(i % n)?;
        let pitch = midi_note(i32::from(key.pitch) + 12 * i32::try_from(i / n).unwrap_or(0))?;
        Some(Ev { pitch, velocity: key.velocity })
    }

    fn strike_key(&mut self, t: i64, k: i64, i: usize, out: Out<'_>) {
        let (ramp, most) = (self.cfg.value(3), self.cfg.value(4));
        let Some(key) = self.step.keys.get_mut(i) else { return };
        if most > 0 && key.struck >= most {
            return;
        }
        let by = (1.0 + f64::from(ramp) / 100.0).powi(key.struck.min(256));
        key.struck = key.struck.saturating_add(1);
        let ev = Ev { pitch: key.pitch, velocity: (f64::from(key.velocity) * by).clamp(1.0, 127.0) as u8 };
        self.strike(t, k, ev, out);
    }

    /// Plays `ev` on step `k`, to be released when the gate closes.
    fn strike(&mut self, t: i64, k: i64, ev: Ev, out: Out<'_>) {
        let (rate, swing) = (self.cfg.rate(), self.swing());
        let end = (line(rate, swing, k) + rate * i64::from(self.cfg.value(1)) / 100).min(line(rate, swing, k + 1)).max(t + 1);
        // Without a place for its release it would never end.
        if let Some(free) = self.step.offs.iter_mut().find(|(at, _)| *at == i64::MAX) {
            *free = (end, ev.pitch);
            self.voices.on(t, ev, out);
        }
    }
}

fn midi_note(n: i32) -> Option<u8> {
    u8::try_from(n).ok().filter(|n| *n < 128)
}

/// `ev` through `stages`, and what comes out to `out`.
fn feed(stages: &mut [Stage], t: i64, ev: Ev, chords: Chords<'_>, out: Out<'_>) {
    match stages.split_first_mut() {
        Some((first, rest)) => first.input(t, ev, chords, &mut |ev| feed(rest, t, ev, chords, out)),
        None => out(ev),
    }
}

/// A track's chain at work. Times are ticks and never go back.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Chain {
    stages: [Stage; MAX_MIDI_FX],
    len: usize,
    entry: Voices,
    /// How hard each held key was pressed.
    pressed: [u8; 128],
}

impl Chain {
    pub(crate) fn new(cfg: &ChainConfig) -> Chain {
        let mut c = Chain { stages: [Stage::new(Config::default()); MAX_MIDI_FX], len: 0, entry: Voices::NONE, pressed: [0; 128] };
        c.set_up(cfg);
        c
    }

    /// Starts over with the effects of `cfg`, with nothing held.
    pub(crate) fn set_up(&mut self, cfg: &ChainConfig) {
        self.len = 0;
        for (stage, fx) in self.stages.iter_mut().zip(cfg.effects()) {
            *stage = Stage::new(*fx);
            self.len += 1;
        }
        self.entry = Voices::NONE;
    }

    fn stages(&mut self) -> &mut [Stage] {
        self.stages.get_mut(..self.len).unwrap_or(&mut [])
    }

    /// The keys held at the entry, with their velocities.
    pub(crate) fn keys(&self) -> impl Iterator<Item = Ev> + use<> {
        let (count, pressed) = (self.entry.count, self.pressed);
        (0..128u8).filter_map(move |pitch| {
            let held = count.get(usize::from(pitch)).is_some_and(|n| *n > 0);
            held.then(|| Ev { pitch, velocity: pressed.get(usize::from(pitch)).copied().unwrap_or(1).max(1) })
        })
    }

    /// Whether nothing is held and nothing is to come.
    pub(crate) fn idle(&self) -> bool {
        self.entry.count.iter().all(|n| *n == 0) && self.stages.iter().take(self.len).all(|s| s.due().0 == i64::MAX)
    }

    /// A note arrives at `t`. [`Self::advance`] to `t` first; then the releases of `t`, then its strikes.
    pub(crate) fn input(&mut self, t: i64, ev: Ev, chords: Chords<'_>, out: Out<'_>) {
        // What ends now ends before anything new.
        self.release_due(t, chords, out);
        if ev.velocity > 0
            && let Some(v) = self.pressed.get_mut(usize::from(ev.pitch))
        {
            *v = ev.velocity;
        }
        let Chain { stages, len, entry, .. } = self;
        let stages = stages.get_mut(..*len).unwrap_or(&mut []);
        let into = &mut |ev| feed(stages, t, ev, chords, out);
        if ev.velocity == 0 { entry.off(ev.pitch, into) } else { entry.on(t, ev, into) }
    }

    /// When the next step of any effect plays; `i64::MAX` when there is none.
    pub(crate) fn next_step(&self) -> i64 {
        self.stages.iter().take(self.len).map(|s| s.step.next).min().unwrap_or(i64::MAX)
    }

    fn release_due(&mut self, t: i64, chords: Chords<'_>, out: Out<'_>) {
        for i in 0..self.len {
            if let Some((stage, rest)) = self.stages().get_mut(i..).and_then(<[Stage]>::split_first_mut) {
                stage.release_due(t, &mut |ev| feed(rest, t, ev, chords, out));
            }
        }
    }

    /// Plays what the effects do of their own accord before `until`, each with its time.
    pub(crate) fn advance(&mut self, until: i64, chords: Chords<'_>, out: &mut dyn FnMut(i64, Ev)) {
        // Releases go before steps, and an effect before those after it.
        while let Some(((t, step), i)) = self.stages().iter().enumerate().map(|(i, s)| (s.due(), i)).min().filter(|((t, _), _)| *t < until) {
            let Some((stage, rest)) = self.stages().get_mut(i..).and_then(<[Stage]>::split_first_mut) else { return };
            let next = &mut |ev| feed(rest, t, ev, chords, &mut |ev| out(t, ev));
            if step { stage.play_step(t, chords, next) } else { stage.release_due(t, next) }
        }
    }

    /// No more steps after this; the notes still sounding end as they would have.
    pub(crate) fn finish(&mut self, chords: Chords<'_>, out: &mut dyn FnMut(i64, Ev)) {
        for s in self.stages() {
            s.step.next = i64::MAX;
            s.step.len = 0;
        }
        self.advance(i64::MAX, chords, out);
    }
}
