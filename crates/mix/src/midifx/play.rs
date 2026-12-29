//! Playing a track's chain, a block at a time on the audio thread: the notes of the clips from the [`Program`] made
//! ahead, and live input through a chain of its own. Both share the instrument, which ends notes by pitch, so a
//! pitch one of them still holds is not released for the other.

use super::ChainConfig;
use super::chain::{Chain, Chords, Ev};
use super::program::Program;
use crate::grid::play::CellBlock;
use crate::live_midi::LiveNotes;
use crate::midi::schedule_ctrls;
use crate::strip::{LiveInput, PluginSlot};
use crate::{Samples, Session, TICKS_PER_QUARTER, Track, midi_offset, midi_thru};
use soundcraft_dsp::{Plugin, PluginInfo};
use std::sync::Arc;

/// Live events of a block. Strikes past the first half are dropped, so there is always room for releases.
const MAX_LIVE: usize = 1024;
/// Notes a block sends. As above; the part kept for releases has room for every pitch of both sources besides.
const MAX_OUT: usize = 2048;

/// The two sources of notes.
const CLIPS: usize = 0;
const LIVE: usize = 1;

type Held = [bool; 128];

#[derive(Debug, Clone, Copy, PartialEq)]
enum Send {
    No,
    /// A release, sent before the controllers of its sample.
    Early,
    /// A strike, or the release of a note struck on the same sample.
    Late,
}

#[derive(Debug, Clone, Copy)]
struct Note {
    at: usize,
    /// Keeps the order of what falls on one sample.
    nth: usize,
    source: usize,
    ev: Ev,
    send: Send,
}

/// The notes of the block being played.
struct Block {
    notes: Vec<Note>,
    strikes: usize,
    /// What each source holds after the notes added so far.
    holds: [Held; 2],
}

impl Block {
    fn add(&mut self, source: usize, at: usize, ev: Ev) {
        let Some(holds) = self.holds.get_mut(source).and_then(|h| h.get_mut(usize::from(ev.pitch))) else { return };
        // A release of a note that was left out, or one more strike than there is room for.
        if ev.velocity == 0 && !*holds || ev.velocity > 0 && self.strikes >= (MAX_OUT - 256) / 2 || self.notes.len() >= MAX_OUT {
            return;
        }
        *holds = ev.velocity > 0;
        self.strikes += usize::from(ev.velocity > 0);
        self.notes.push(Note { at, nth: self.notes.len(), source, ev, send: Send::No });
    }

    fn release_all(&mut self, source: usize) {
        // Those it doesn't hold are left out.
        for pitch in 0..128 {
            self.add(source, 0, Ev { pitch, velocity: 0 });
        }
    }

    fn holds(&self, source: usize, pitch: u8) -> bool {
        self.holds.get(source).and_then(|h| h.get(usize::from(pitch))).is_some_and(|h| *h)
    }
}

/// What outlives a change of the chain or the clips.
struct State {
    chain: Chain,
    /// Who holds which key and pedal, and the live controllers.
    input: LiveNotes,
    live: Vec<(usize, Ev)>,
    block: Block,
    /// What each source holds on the instrument.
    sounds: [Held; 2],
    /// The live chain's clock while stopped, in ticks.
    ticks: f64,
    /// The time the live chain has got to.
    now: i64,
    playing: bool,
    /// The chain has other effects now: it starts over with the keys that are held.
    changed: bool,
    /// The clips play something else now.
    edited: bool,
}

/// A track's chain in its strip.
pub(crate) struct StripFx {
    pub(crate) key: u64,
    cfg: ChainConfig,
    program: Arc<Program>,
    state: Box<State>,
}

/// The block a chain plays.
pub(crate) struct PlayBlock<'a> {
    pub(crate) s: &'a Session,
    pub(crate) t: &'a Track,
    pub(crate) pos: Samples,
    pub(crate) frames: usize,
    pub(crate) live: &'a LiveInput<'a>,
    /// Playback starts here or jumped here, and the instrument is silent.
    pub(crate) jumped: bool,
    /// The clips' notes that began before the block are struck. So they are after a jump.
    pub(crate) strike: bool,
    /// The clips are silent: cells of the Clip Grid play.
    pub(crate) cells: bool,
}

/// Takes the live notes for the chain; everything else goes on to the instrument.
struct Into<'a> {
    live: &'a mut Vec<(usize, Ev)>,
    inst: &'a mut dyn Plugin,
}

impl Plugin for Into<'_> {
    fn info(&self) -> &'static PluginInfo {
        self.inst.info()
    }
    fn prepare(&mut self, _: f32, _: usize, _: usize) {}
    fn reset(&mut self) {}
    fn set_param(&mut self, _: &str, _: f32) -> bool {
        false
    }
    fn param(&self, _: &str) -> Option<f32> {
        None
    }
    fn process(&mut self, _: &mut [Vec<f32>], _: usize) {}
    fn note_on(&mut self, at: usize, pitch: u8, velocity: u8) {
        if self.live.len() < MAX_LIVE / 2 {
            self.live.push((at, Ev { pitch, velocity: velocity.max(1) }));
        }
    }
    fn note_off(&mut self, at: usize, pitch: u8) {
        if self.live.len() < MAX_LIVE {
            self.live.push((at, Ev { pitch, velocity: 0 }));
        }
    }
    fn midi(&mut self, at: usize, msg: [u8; 3]) {
        self.inst.midi(at, msg);
    }
}

/// Ticks and the samples of the block they fall on.
struct Clock<'a> {
    s: &'a Session,
    pos: Samples,
    /// Stopped: the tick the block starts at, and the samples in a tick.
    free: Option<(f64, f64)>,
}

impl Clock<'_> {
    fn sample(&self, tick: i64) -> i64 {
        match self.free {
            Some((start, per_tick)) => ((tick as f64 - start) * per_tick).round() as i64,
            None => self.s.tempo.tick_to_samples(tick, self.s.sample_rate).saturating_sub(self.pos),
        }
    }

    /// The first tick that falls on `at` or later.
    fn tick(&self, at: i64) -> i64 {
        let near = match self.free {
            Some((start, per_tick)) => (start + at as f64 / per_tick).floor() as i64,
            None => self.s.tempo.samples_to_ticks(self.pos.saturating_add(at), self.s.sample_rate),
        };
        let first = near.saturating_sub(2);
        (0..6).map(|n| first.saturating_add(n)).find(|t| self.sample(*t) >= at).unwrap_or(near)
    }
}

impl StripFx {
    pub(super) fn new(key: u64, cfg: ChainConfig, program: Arc<Program>) -> Box<StripFx> {
        let state = State {
            chain: Chain::new(&cfg),
            input: LiveNotes::default(),
            live: Vec::with_capacity(MAX_LIVE),
            block: Block { notes: Vec::with_capacity(MAX_OUT), strikes: 0, holds: [[false; 128]; 2] },
            sounds: [[false; 128]; 2],
            ticks: 0.0,
            now: i64::MIN,
            playing: false,
            changed: false,
            edited: false,
        };
        Box::new(StripFx { key, cfg, program, state: Box::new(state) })
    }

    /// Takes over from `old`, the same track's chain before an edit: what sounds and what is held goes on.
    pub(crate) fn take_over(&mut self, old: &mut StripFx) {
        std::mem::swap(&mut self.state, &mut old.state);
        self.state.changed |= self.cfg != old.cfg;
        self.state.edited |= self.key != old.key;
    }

    /// Forgets everything, as when the transport stops: the instrument was silenced.
    pub(crate) fn clear(&mut self) {
        let st = &mut *self.state;
        st.chain.set_up(&self.cfg);
        st.input.clear();
        st.sounds = [[false; 128]; 2];
        (st.changed, st.edited) = (false, false);
    }

    /// Whether a track that no longer plays live input still has something of it to end.
    pub(crate) fn touched(&self) -> bool {
        self.state.input.touched() || self.live_sounds()
    }

    /// Whether live input sounds, or a held key will.
    pub(crate) fn live_sounds(&self) -> bool {
        !self.state.chain.idle() || self.state.sounds.get(LIVE).is_some_and(|s| s.contains(&true))
    }

    /// The pitches held on the instrument.
    pub(crate) fn sounding(&self) -> impl Iterator<Item = u8> + '_ {
        (0..128u8).filter(|p| self.state.sounds.iter().any(|s| s.get(usize::from(*p)).is_some_and(|h| *h)))
    }

    pub(crate) fn input(&mut self) -> &mut LiveNotes {
        &mut self.state.input
    }

    /// Before the block: [`LiveNotes::reconcile`], for the keys played into the chain.
    pub(crate) fn begin_block(&mut self, t: &Track, live: &LiveInput<'_>, inst: &mut dyn Plugin) -> bool {
        let st = &mut *self.state;
        st.live.clear();
        midi_thru(t) && st.input.reconcile(t, live.midi_lost, live.ports, &mut Into { live: &mut st.live, inst })
    }

    /// Plays a block, after [`Self::begin_block`]. `auditions` holds the editor's notes on the same instrument. True
    /// when live input that ended had moved the instrument's controllers.
    ///
    /// The notes of `cell` go into the live chain: when they come is only known as they start.
    pub(crate) fn play(&mut self, b: &PlayBlock<'_>, inst: &mut PluginSlot, auditions: &LiveNotes, cell: Option<&mut CellBlock<'_>>) -> bool {
        let StripFx { cfg, program, state, .. } = self;
        let st = &mut **state;
        let playing = !b.live.monitor_only;
        let clips = playing && !b.cells;
        if b.jumped {
            st.sounds = [[false; 128]; 2];
        }
        st.block.notes.clear();
        st.block.strikes = 0;
        st.block.holds = st.sounds;

        // The clock moves to somewhere else, or the effects are others: held keys start over.
        let restart = b.jumped || st.playing != playing || std::mem::take(&mut st.changed);
        if !clips {
            st.block.release_all(CLIPS);
        }
        st.playing = playing;

        // Live input. Without it, whatever it left in the chain goes.
        let mut moved_controllers = false;
        let into = &mut Into { live: &mut st.live, inst: inst.plugin.as_mut() };
        if midi_thru(b.t) {
            st.input.play(b.t, into, b.live.midi, b.live.ports, b.frames);
        } else {
            moved_controllers = st.input.touched() && st.input.release(into);
            if b.cells {
                // Their notes stay.
            } else if !st.chain.idle() {
                st.chain.set_up(cfg);
            }
            if !b.cells {
                st.live.clear();
                st.block.release_all(LIVE);
            }
        }
        if let Some(cell) = cell {
            cell.play(&mut Into { live: &mut st.live, inst: inst.plugin.as_mut() }, None);
            st.live.sort_unstable_by_key(|(at, ev)| (*at, ev.velocity > 0));
        }

        let strike = b.strike || b.jumped;
        let edited = std::mem::take(&mut st.edited);
        let from = b.pos.saturating_sub(midi_offset(b.s, b.t));
        if clips {
            clip_notes(program, &Clock { s: b.s, pos: from, free: None }, b.frames, strike, edited, &mut st.block);
        }
        live_notes(st, cfg, &program.chords, b, restart);

        // One order for both sources: what ends a note depends on who else holds its pitch just then.
        let notes = &mut st.block.notes;
        notes.sort_unstable_by_key(|n| (n.at, n.nth));
        let mut struck = [usize::MAX; 128];
        for n in notes.iter_mut() {
            let i = usize::from(n.ev.pitch);
            if let Some(own) = st.sounds.get_mut(n.source).and_then(|s| s.get_mut(i)) {
                *own = n.ev.velocity > 0;
            }
            let Some(struck) = struck.get_mut(i) else { continue };
            n.send = if n.ev.velocity > 0 {
                *struck = n.at;
                Send::Late
            } else if auditions.holds(n.ev.pitch) || st.sounds.iter().any(|s| s.get(i).is_some_and(|h| *h)) {
                Send::No
            } else if *struck == n.at {
                Send::Late
            } else {
                Send::Early
            };
        }
        // As `schedule_notes` does: releases, controllers, strikes, and the pedals that go last.
        let end = from.saturating_add(b.frames as i64);
        for n in notes.iter().filter(|n| n.send == Send::Early) {
            inst.plugin.note_off(n.at, n.ev.pitch);
        }
        if clips {
            schedule_ctrls(b.s, b.t, from, end, inst, false);
        }
        for n in notes.iter().filter(|n| n.send == Send::Late) {
            if n.ev.velocity > 0 {
                inst.plugin.note_on(n.at, n.ev.pitch, n.ev.velocity);
            } else {
                inst.plugin.note_off(n.at, n.ev.pitch);
            }
        }
        if clips {
            schedule_ctrls(b.s, b.t, from, end, inst, true);
        }
        moved_controllers
    }
}

/// The clips' notes of a block of `frames`.
fn clip_notes(program: &Program, clock: &Clock<'_>, frames: usize, strike: bool, edited: bool, block: &mut Block) {
    let first = clock.tick(0);
    if strike || edited {
        let sounding = program.sounding(first);
        for (pitch, velocity) in (0..128u8).zip(sounding) {
            let holds = block.holds(CLIPS, pitch);
            // After an edit, a note that isn't there any more ends. One that is new waits for its next strike.
            if holds && velocity == 0 || strike && !holds && velocity > 0 {
                block.add(CLIPS, 0, Ev { pitch, velocity });
            }
        }
    }
    for e in program.from(first) {
        let at = usize::try_from(clock.sample(e.tick)).unwrap_or(0);
        if at >= frames {
            break;
        }
        block.add(CLIPS, at, e.ev);
    }
}

/// The live notes of a block, through the chain.
fn live_notes(st: &mut State, cfg: &ChainConfig, spans: &[super::chain::ChordSpan], b: &PlayBlock<'_>, restart: bool) {
    let State { chain, live, block, ticks, now, .. } = st;
    let last = b.frames.saturating_sub(1);
    let mut free = None;
    if b.live.monitor_only {
        let bpm = b.s.tempo.tempo_at_tick(b.s.tempo.samples_to_ticks(b.pos, b.s.sample_rate)).clamp(1.0, 10_000.0);
        let per_tick = b.s.sample_rate.as_f64() * 60.0 / (bpm * TICKS_PER_QUARTER as f64);
        if restart || chain.idle() {
            // The grid of a stopped transport begins with the first key.
            let first = if restart { 0 } else { live.first().map_or(0, |(at, _)| *at) };
            *ticks = -(first as f64) / per_tick;
            *now = i64::MIN;
        }
        free = Some((*ticks, per_tick));
        *ticks += b.frames as f64 / per_tick;
    }
    let clock = Clock { s: b.s, pos: b.pos, free };
    let chords = Chords { spans, fixed: b.live.monitor_only.then(|| b.s.tempo.samples_to_ticks(b.pos, b.s.sample_rate)) };
    if restart {
        block.release_all(LIVE);
        let keys = chain.keys();
        chain.set_up(cfg);
        *now = clock.tick(0);
        for ev in keys {
            chain.input(*now, ev, chords, &mut |ev| block.add(LIVE, 0, ev));
        }
    }
    let place = |tick: i64, latest: usize| usize::try_from(clock.sample(tick)).unwrap_or(0).min(latest);
    let mut at = 0;
    for (sample, ev) in live.iter() {
        at = (*sample).clamp(at, last.max(at));
        *now = clock.tick(at as i64).max(*now);
        chain.advance(*now, chords, &mut |tick, ev| block.add(LIVE, place(tick, at), ev));
        chain.input(*now, *ev, chords, &mut |ev| block.add(LIVE, at, ev));
    }
    *now = clock.tick(b.frames as i64).max(*now);
    chain.advance(*now, chords, &mut |tick, ev| block.add(LIVE, place(tick, last).max(at), ev));
}
