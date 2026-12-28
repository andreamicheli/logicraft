//! Playing the grid. A block never crosses a start, a stop or the end of a cell: the host asks
//! [`MixEngine::grid_ahead`] how far the next block may go, and every strip then has one thing to play in it.
//!
//! The grid counts ticks on its own clock, which goes on when the timeline jumps back at the end of a cycle:
//! `clock = tick of the timeline + shift`.

use super::{Cell, GridAsk, GridEvent, GridEventKind, GridFeed, PlayFrom, Quantize, Then, TrackState, find_cell, global_quantize, ticks_long};
use crate::clips::{ClipFx, OTHER_HAND, Ramp, clip_fx_params, render_clip_ramped};
use crate::live_midi::LiveNotes;
use crate::midi::{ctrl_message, midi_offset};
use crate::region::{Rtp, Shape};
use crate::strip::{Block, HELD_NOTES, Strip};
use crate::{ClipContent, CtrlKind, MixEngine, Plugin, Samples, Session, Track, TrackId, TrackKind};
use soundcraft_model::ClipId;
use std::collections::HashMap;
use std::sync::Arc;

/// How long what a start or stop cuts off fades, in seconds.
const FADE_SECONDS: f64 = 0.004;
/// Blocks a launch waits for its cell: the session that has it may still be on its way.
const PATIENCE: usize = 400;
/// Cells a track knows the last stop of.
const STOPS: usize = 16;
const NOT_HELD: i64 = i64::MIN;

/// A cell that plays.
#[derive(Debug, Clone, Copy)]
struct Voice {
    id: ClipId,
    cell: Cell,
    /// The clock when this round of it began.
    began: i64,
    /// Where in the clip the block starts, in samples.
    at: Samples,
    level: f32,
    /// Which of the two sets of Clip Effects it plays through: the round before may still fade out through the other.
    hand: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Next {
    Cell(ClipId),
    Silence,
    Regions,
}

#[derive(Debug, Clone, Copy)]
struct Queued {
    next: Next,
    quantize: Quantize,
    /// On the clock. Worked out when the transport runs.
    at: Option<i64>,
}

/// What a strip knows of the grid.
#[derive(Debug)]
pub(crate) struct StripGrid {
    cells: bool,
    voice: Option<Voice>,
    /// The cell before, fading out.
    tail: Option<Voice>,
    /// How loud the regions are: they fade when the cells take over.
    regions: f32,
    queued: Option<Queued>,
    /// The cell that starts with the transport.
    held: Option<ClipId>,
    /// The cell started last and the clock when it was, until something else is asked of the track: what follows it counts
    /// from there.
    since: Option<(ClipId, i64)>,
    /// The tick the cell that waits is taken to have begun at.
    join: Option<i64>,
    /// Something else plays from this block on.
    turn: bool,
    /// The cell starts over in this block.
    round: bool,
    shift: i64,
    /// How much later than the timeline its notes play, in samples: the track's MIDI offset.
    offset: Samples,
    /// The ticks of the block, on the clock.
    from: i64,
    to: i64,
    /// The ticks before the block that a cell missed which begins in it: their notes play at once.
    late: i64,
    /// When the notes of the cell that sound end, by pitch.
    offs: [i64; 128],
    pedal: bool,
    stops: [(ClipId, i64); STOPS],
    next_stop: usize,
}

impl StripGrid {
    pub(crate) fn new() -> Self {
        StripGrid {
            cells: false,
            voice: None,
            tail: None,
            regions: 1.0,
            queued: None,
            held: None,
            since: None,
            join: None,
            turn: false,
            round: false,
            shift: 0,
            offset: 0,
            from: 0,
            to: 0,
            late: 0,
            offs: [NOT_HELD; 128],
            pedal: false,
            stops: [(ClipId(0), 0); STOPS],
            next_stop: 0,
        }
    }

    /// The track plays its cells and not its regions.
    pub(crate) fn cells(&self) -> bool {
        self.cells
    }

    /// A cell plays, which a jump of the timeline doesn't stop.
    pub(crate) fn goes_on(&self) -> bool {
        self.voice.is_some()
    }

    /// The audio of the track is not just its regions.
    pub(crate) fn mixes(&self) -> bool {
        self.cells || self.regions < 1.0 || self.tail.is_some()
    }

    /// What played before has to be let go of. The controllers are those of the cell again, too.
    pub(crate) fn start_over(&mut self) {
        self.turn = true;
    }

    pub(crate) fn turns(&self) -> bool {
        self.turn
    }

    fn step(&mut self, frames: usize, fade: f32) {
        let by = frames as f32 / fade;
        let on = i64::try_from(frames).unwrap_or(0);
        if let Some(v) = &mut self.voice {
            v.at = v.at.saturating_add(on);
            v.level = (v.level + by).min(1.0);
        }
        if let Some(v) = &mut self.tail {
            v.at = v.at.saturating_add(on);
            v.level -= by;
        }
        self.tail = self.tail.filter(|v| v.level > 0.0);
        self.regions = (self.regions + if self.cells { -by } else { by }).clamp(0.0, 1.0);
        (self.turn, self.round, self.late) = (false, false, 0);
    }

    fn remember_stop(&mut self, v: &Voice) {
        let into = self.from.saturating_sub(v.began).rem_euclid(v.cell.length.max(1));
        let known = self.stops.iter().position(|(id, _)| *id == v.id).unwrap_or_else(|| {
            self.next_stop = (self.next_stop + 1) % STOPS;
            self.next_stop
        });
        if let Some(stop) = self.stops.get_mut(known) {
            *stop = (v.id, into);
        }
    }

    /// Stopped: what played waits to go on with the transport.
    fn halt(&mut self) -> bool {
        let played = self.voice.take();
        if let Some(v) = played
            && self.queued.is_none()
        {
            self.queued = Some(Queued { next: Next::Cell(v.id), quantize: Quantize::Global, at: None });
        }
        if let Some(q) = &mut self.queued {
            q.at = None;
        }
        self.tail = None;
        self.since = None;
        self.regions = if self.cells { 0.0 } else { 1.0 };
        self.offs = [NOT_HELD; 128];
        self.pedal = false;
        self.turn = true;
        played.is_some()
    }
}

/// The grid of a [`MixEngine`].
#[derive(Default)]
pub(crate) struct GridPlayer {
    feed: Option<Arc<GridFeed>>,
    /// Something was asked for once: until then a block costs nothing.
    used: bool,
    shift: i64,
    /// The clock at the end of the last block.
    to: i64,
    /// Where the last block ended, `None` when the transport starts anew.
    end: Option<Samples>,
    frames: usize,
    waited: usize,
}

/// The first tick of the timeline that falls on `at` or later.
pub(super) fn tick_at(s: &Session, at: Samples) -> i64 {
    let sample = |tick| s.tempo.tick_to_samples(tick, s.sample_rate);
    let near = s.tempo.samples_to_ticks(at, s.sample_rate);
    // More than one tick a sample only happens at tempos nobody plays.
    let mut tick = near.saturating_sub(4);
    while sample(tick) < at && tick < near.saturating_add(4) {
        tick = tick.saturating_add(1);
    }
    tick
}

impl GridPlayer {
    pub(crate) fn restart(&mut self, strips: &mut HashMap<TrackId, Strip>) {
        if !self.used {
            return;
        }
        for (id, strip) in strips.iter_mut() {
            if strip.grid.halt()
                && let (Some(feed), Some(at)) = (&self.feed, self.end)
            {
                let at = at.saturating_sub(strip.grid.offset).max(0);
                feed.say(GridEvent { track: *id, at, kind: GridEventKind::Stop });
            }
        }
        self.end = None;
        self.frames = 0;
    }

    fn take(&mut self, strips: &mut HashMap<TrackId, Strip>, s: &Session, playing: bool) {
        let Some(feed) = &self.feed else { return };
        while let Some(ask) = feed.next_ask() {
            let cell = |id| s.track(ask.track()).and_then(|t| find_cell(t, id)).map(|(_, cell)| cell);
            let strip = strips.get_mut(&ask.track());
            let ready = strip.is_some()
                && !matches!(ask, GridAsk::Launch { cell: id, .. } | GridAsk::Join { cell: id, .. } | GridAsk::Queue { cell: Some(id), .. } if cell(id).is_none());
            if !ready && self.waited < PATIENCE {
                self.waited += 1;
                return;
            }
            self.waited = 0;
            feed.taken();
            let Some(strip) = strip.filter(|_| ready) else { continue };
            self.used = true;
            let g = &mut strip.grid;
            let own = |id| cell(id).map_or(Quantize::Global, |c| c.quantize);
            let current = g.voice.map_or(Quantize::Global, |v| own(v.id));
            let queue = |next, quantize| Some(Queued { next, quantize, at: None });
            if let GridAsk::Queue { cell: held, .. } = ask {
                g.held = held;
                // What played when the transport stopped waits for it, too.
                g.queued = g.queued.filter(|q| playing || !matches!(q.next, Next::Cell(_)));
                continue;
            }
            // Another cell that starts now leaves it for later.
            let other = matches!(ask, GridAsk::Launch { cell: id, .. } if Some(id) != g.held);
            g.held = g.held.filter(|_| playing && other);
            g.join = None;
            match ask {
                GridAsk::Queue { .. } => {}
                GridAsk::Join { cell: id, began, .. } => {
                    g.queued = queue(Next::Cell(id), Quantize::Off);
                    g.join = Some(began);
                }
                GridAsk::Launch { cell: id, quantize, .. } => {
                    g.queued = queue(Next::Cell(id), if quantize == Quantize::Global { own(id) } else { quantize });
                }
                GridAsk::Cancel { .. } => g.queued = None,
                GridAsk::Stop { quantize, .. } => {
                    let quantize = if quantize == Quantize::Global { current } else { quantize };
                    g.queued = if g.voice.is_some() { queue(Next::Silence, quantize) } else { None };
                }
                GridAsk::Regions { quantize, .. } => {
                    g.queued = if g.cells { queue(Next::Regions, quantize) } else { None };
                }
                GridAsk::Cells { quantize, .. } if !g.cells => g.queued = queue(Next::Silence, quantize),
                GridAsk::Cells { .. } => {}
            }
            // Nothing to wait for while stopped.
            if !playing && let Some(Queued { next: next @ (Next::Silence | Next::Regions), .. }) = g.queued {
                g.queued = None;
                g.cells = next == Next::Silence;
                g.regions = if g.cells { 0.0 } else { 1.0 };
                g.turn = true;
            }
        }
    }

    /// Brings every strip to `pos`, and gives how many of the `n` frames from there on the next block may have.
    pub(crate) fn ahead(&mut self, strips: &mut HashMap<TrackId, Strip>, s: &Session, pos: Samples, n: usize, playing: bool) -> usize {
        if self.feed.is_none() && !self.used {
            return n;
        }
        let fade = (s.sample_rate.as_f64() * FADE_SECONDS).max(1.0) as f32;
        let played = std::mem::take(&mut self.frames);
        if played > 0 {
            strips.values_mut().for_each(|strip| strip.grid.step(played, fade));
        }
        self.take(strips, s, playing);
        if !self.used || !playing {
            self.tell(strips, s);
            return n;
        }
        let here = tick_at(s, pos);
        for (id, strip) in strips.iter_mut() {
            strip.grid.offset = s.track(*id).filter(|t| t.kind != TrackKind::Audio).map_or(0, |t| midi_offset(s, t));
        }
        let goes_on = self.end == Some(pos);
        match self.end {
            Some(end) if end == pos => {}
            Some(end) if strips.values().any(|strip| strip.grid.goes_on()) => {
                // The end of a cycle: the cells keep their beat, and a performance goes on where the timeline does.
                self.shift = self.to.saturating_sub(here);
                self.say_jump(strips, end, pos);
            }
            _ => {
                self.shift = 0;
                let starts = self.end.is_none();
                for g in strips.values_mut().map(|strip| &mut strip.grid) {
                    g.since = None;
                    if let Some(id) = g.held.take_if(|_| starts) {
                        // All of them together, whatever each cell's own quantize is.
                        g.queued = Some(Queued { next: Next::Cell(id), quantize: Quantize::Global, at: None });
                    }
                    if let Some(q) = &mut g.queued {
                        q.at = None;
                    }
                }
            }
        }
        let mut limit: Option<Samples> = None;
        for (id, strip) in strips.iter_mut() {
            let own = own_tick(s, here, pos, strip.grid.offset);
            let was = strip.grid.to;
            strip.grid.from = own.saturating_add(self.shift);
            let retimed = goes_on && was != strip.grid.from;
            strip.grid.shift = self.shift;
            self.bring(s, *id, strip, (pos, here), retimed);
            let g = &strip.grid;
            let ends = g.voice.map(|v| v.began.saturating_add(v.cell.length));
            let follows = s.track(*id).and_then(|t| g.follows(s, t)).map(|(at, ..)| at).filter(|at| *at > g.from);
            for at in ends.into_iter().chain(g.queued.and_then(|q| q.at)).chain(follows) {
                let at = s.tempo.tick_to_samples(at.saturating_sub(self.shift), s.sample_rate).saturating_add(g.offset);
                let away = at.saturating_sub(pos).max(1);
                limit = Some(limit.map_or(away, |l| l.min(away)));
            }
        }
        let n = limit.and_then(|l| usize::try_from(l).ok()).map_or(n, |l| l.min(n)).max(1);
        let end = pos.saturating_add(i64::try_from(n).unwrap_or(0));
        self.to = tick_at(s, end).saturating_add(self.shift);
        for g in strips.values_mut().map(|strip| &mut strip.grid) {
            g.to = own_tick(s, self.to.saturating_sub(self.shift), end, g.offset).saturating_add(self.shift);
        }
        self.end = Some(end);
        self.frames = n;
        self.tell(strips, s);
        n
    }

    /// What starts and stops on `strip` at the start of the block, which is at the sample `pos` and the tick `here`. With
    /// `retimed` the tempo or the track's MIDI offset changed since the last one.
    fn bring(&self, s: &Session, id: TrackId, strip: &mut Strip, (pos, here): (Samples, i64), retimed: bool) {
        let Some(t) = s.track(id) else { return };
        // On the timeline, as if the notes had no offset.
        let pos = pos.saturating_sub(strip.grid.offset);
        let say_at = |at: Samples, kind| {
            if let Some(feed) = &self.feed {
                feed.say(GridEvent { track: id, at: at.max(0), kind });
            }
        };
        let say = |kind| say_at(pos, kind);
        let g = &mut strip.grid;
        // The cell may have been edited, or be gone.
        if let Some(v) = &mut g.voice {
            match find_cell(t, v.id) {
                Some((_, cell)) => v.cell = cell,
                None => {
                    g.voice = None;
                    g.turn = true;
                    say(GridEventKind::Stop);
                }
            }
        }
        if let Some((at, id, cell)) = g.follows(s, t).filter(|(at, ..)| *at <= g.from) {
            g.since = None;
            let chance = at.unsigned_abs() ^ id.0.rotate_left(32);
            let next = cell.then.after(s, t, (id, cell), chance).map_or(Next::Silence, Next::Cell);
            g.queued = Some(Queued { next, quantize: Quantize::Off, at: Some(g.from) });
        }
        if let Some(q) = &mut g.queued {
            let quantize = if q.quantize == Quantize::Global { global_quantize(s) } else { q.quantize };
            let bar = s.tempo.meter_at_tick(here).ticks_per_bar().max(1);
            let bars = self.shift.saturating_add(bar / 2).div_euclid(bar);
            let round = g.voice.filter(|_| quantize == Quantize::CellEnd).map(|v| v.began.saturating_add(v.cell.length));
            let at = *q.at.get_or_insert_with(|| round.unwrap_or_else(|| quantize.line(s, here, bars).saturating_add(self.shift)));
            if at <= g.from {
                let next = q.next;
                g.queued = None;
                match next {
                    Next::Cell(cell) => {
                        if let Some((clip, cell)) = find_cell(t, cell) {
                            // Notes that play ahead of the timeline are past the line when it was chosen too late for them.
                            g.late = if g.offset < 0 { g.from.saturating_sub(at) } else { 0 };
                            let began = here_of(g, at);
                            let pos = if g.late > 0 { s.tempo.tick_to_samples(began, s.sample_rate) } else { pos };
                            say_at(pos, GridEventKind::Start { cell: clip.id, into: start(s, g, clip.id, cell, began) });
                        }
                    }
                    Next::Silence => {
                        g.since = None;
                        g.end_voice();
                        g.cells = true;
                        say(GridEventKind::Stop);
                    }
                    Next::Regions => {
                        g.since = None;
                        g.end_voice();
                        g.cells = false;
                        strip.chase = true;
                        say(GridEventKind::Regions);
                    }
                }
            }
        }
        let g = &mut strip.grid;
        let Some(v) = &mut g.voice else { return };
        if retimed {
            // The timeline has other ticks here now: the cell goes on where it is in its beat, in audio that may be new.
            let past = g.from.saturating_sub(v.began);
            if v.cell.looped {
                v.began = g.from.saturating_sub(past.rem_euclid(v.cell.length.max(1)));
            }
            let past = g.from.saturating_sub(v.began).max(0);
            v.at = ticks_long(s, here, v.cell.start.saturating_add(past));
        }
        let past = g.from.saturating_sub(v.began);
        if past >= v.cell.length {
            if v.cell.looped {
                v.began = g.from.saturating_sub(past.rem_euclid(v.cell.length.max(1)));
                v.at = ticks_long(s, here, v.cell.start);
                v.hand = !v.hand;
                g.round = true;
            } else {
                g.end_voice();
                say(GridEventKind::Stop);
            }
        }
    }

    fn say_jump(&self, strips: &HashMap<TrackId, Strip>, end: Samples, pos: Samples) {
        let Some(feed) = &self.feed else { return };
        for (id, strip) in strips {
            if let Some(v) = strip.grid.voice {
                let own = |at: Samples| at.saturating_sub(strip.grid.offset).max(0);
                feed.say(GridEvent { track: *id, at: own(end), kind: GridEventKind::Stop });
                feed.say(GridEvent {
                    track: *id,
                    at: own(pos),
                    kind: GridEventKind::Start { cell: v.id, into: strip.grid.to.saturating_sub(v.began) },
                });
            }
        }
    }

    fn tell(&self, strips: &HashMap<TrackId, Strip>, s: &Session) {
        let Some(feed) = &self.feed else { return };
        for (i, t) in s.tracks.iter().enumerate() {
            let state = strips.get(&t.id).map_or(TrackState::default(), |strip| {
                let g = &strip.grid;
                let next = g.queued.map(|q| q.next);
                TrackState {
                    cells: g.cells,
                    playing: g.voice.map(|v| v.id),
                    into: g.voice.map_or(0, |v| g.from.saturating_sub(v.began)),
                    queued: next.and_then(|n| if let Next::Cell(id) = n { Some(id) } else { None }),
                    held: g.held,
                    stopping: g.voice.is_some() && matches!(next, Some(Next::Silence | Next::Regions)),
                    switching: next == Some(Next::Regions) || next == Some(Next::Silence) && !g.cells,
                }
            });
            feed.tell(i, t.id, state);
        }
        feed.tell_tracks(s.tracks.len());
    }
}

impl StripGrid {
    /// When something follows the cell started last, by the clock, and that cell. Not while the track waits for what was
    /// asked for.
    fn follows(&self, s: &Session, t: &Track) -> Option<(i64, ClipId, Cell)> {
        let (id, since) = self.since.filter(|_| self.queued.is_none())?;
        let (_, cell) = find_cell(t, id).filter(|(_, cell)| cell.then != Then::Nothing)?;
        let bar = s.tempo.meter_at_tick(since.saturating_sub(self.shift)).ticks_per_bar().max(1);
        Some((since.saturating_add(bar.saturating_mul(cell.after)), id, cell))
    }

    /// The cell stops: it fades out, or its notes end.
    fn end_voice(&mut self) {
        if let Some(v) = self.voice.take() {
            self.remember_stop(&v);
            self.tail = Some(v);
        }
        self.turn = true;
    }
}

/// The tick of the timeline that notes `offset` samples late are at when the timeline is at `here`, the sample `pos`.
fn own_tick(s: &Session, here: i64, pos: Samples, offset: Samples) -> i64 {
    if offset == 0 { here } else { tick_at(s, pos.saturating_sub(offset)) }
}

/// The tick of the timeline a cell begins at that waited for the tick `at` of the clock.
fn here_of(g: &StripGrid, at: i64) -> i64 {
    if g.late > 0 { at.saturating_sub(g.shift) } else { g.from.saturating_sub(g.shift) }
}

/// Starts `cell` at `here` on the timeline, and gives how far in.
fn start(s: &Session, g: &mut StripGrid, id: ClipId, cell: Cell, here: i64) -> i64 {
    let into = match cell.from {
        _ if g.join.is_some() => g.join.take().map_or(0, |began| here.saturating_sub(began)),
        PlayFrom::Start => 0,
        PlayFrom::StopPosition => g.stops.iter().find(|(stopped, _)| *stopped == id).map_or(0, |(_, into)| *into),
        PlayFrom::PlayheadPosition => here,
        PlayFrom::PlayingPosition => g.voice.map_or(0, |v| g.from.saturating_sub(g.late).saturating_sub(v.began)),
    };
    let into = into.rem_euclid(cell.length.max(1));
    g.end_voice();
    g.cells = true;
    g.since = Some((id, g.from.saturating_sub(g.late)));
    let hand = g.tail.is_some_and(|v| !v.hand);
    let at = ticks_long(s, here, cell.start.saturating_add(into));
    g.voice = Some(Voice { id, cell, began: g.from.saturating_sub(g.late).saturating_sub(into), at, level: if at == 0 { 1.0 } else { 0.0 }, hand });
    into
}

/// Mixes the cells of an audio track into the strip, which holds its regions already.
pub(crate) fn mix_audio(s: &Session, t: &Track, strip: &mut Strip, blk: Block) {
    let g = &strip.grid;
    let step = (1.0 / (s.sample_rate.as_f64() * FADE_SECONDS).max(1.0)) as f32;
    let regions = Ramp { from: g.regions, step: if g.cells { -step } else { step } };
    if g.cells || g.regions < 1.0 {
        for c in &mut strip.buf {
            c.iter_mut().take(blk.frames).enumerate().for_each(|(i, x)| *x *= regions.at(i));
        }
    }
    let voices = g.tail.map(|v| (v, -step)).into_iter().chain(g.voice.map(|v| (v, step)));
    for (v, step) in voices {
        if let Some((clip, _)) = find_cell(t, v.id).filter(|(clip, _)| !clip.muted) {
            let ramp = Ramp { from: v.level, step };
            let pos = clip.start.saturating_add(v.at);
            let Some(params) = clip_fx_params(s, v.id.0) else {
                render_clip_ramped(s, clip, pos, blk.frames, &mut strip.buf, ramp);
                continue;
            };
            let nch = strip.buf.len();
            let key = if v.hand { v.id.0 | OTHER_HAND } else { v.id.0 };
            let new = usize::from(!strip.clip_fx.contains_key(&key));
            let fx = strip.clip_fx.entry(key).or_insert_with(|| ClipFx::new(s.sample_rate.as_f64() as f32, nch));
            strip.clip_fx_made = strip.clip_fx_made.wrapping_add(new + fx.configure(params));
            strip.make_clipbuf(blk.frames);
            let Some(fx) = strip.clip_fx.get_mut(&key) else { continue };
            fx.render_from(s, clip, pos, blk.frames, &mut strip.clipbuf);
            for (d, c) in strip.buf.iter_mut().zip(&strip.clipbuf) {
                d.iter_mut().zip(c).take(blk.frames).enumerate().for_each(|(i, (x, y))| *x += *y * ramp.at(i));
            }
        }
    }
}

/// The clips of an audio track whose cell comes next or starts over soon: their audio is read ahead.
pub(crate) fn hint(s: &Session, t: &Track, g: &StripGrid) {
    let queued = g.queued.and_then(|q| if let Next::Cell(id) = q.next { Some(id) } else { None });
    let again =
        g.voice.filter(|v| v.cell.looped && v.began.saturating_add(v.cell.length).saturating_sub(g.from) < soundcraft_time::TICKS_PER_QUARTER);
    for id in queued.into_iter().chain(again.map(|v| v.id)) {
        if let Some((clip, _)) = find_cell(t, id) {
            crate::stream::hint_upcoming(s, clip);
        }
    }
}

/// The notes of a track's cells in a block.
pub(crate) struct CellBlock<'a> {
    pub(crate) s: &'a Session,
    pub(crate) t: &'a Track,
    pub(crate) pos: Samples,
    pub(crate) frames: usize,
    pub(crate) grid: &'a mut StripGrid,
}

impl CellBlock<'_> {
    /// The frame of the block a tick of the clock falls on.
    fn frame(&self, clock: i64) -> usize {
        let at = self.s.tempo.tick_to_samples(clock.saturating_sub(self.grid.shift), self.s.sample_rate);
        let at = at.saturating_add(self.grid.offset).saturating_sub(self.pos);
        usize::try_from(at).unwrap_or(0).min(self.frames.saturating_sub(1))
    }

    /// Sends the notes and controllers to `out`. On the instrument itself, `hand` has the notes that sound on it, and what
    /// is played on it by hand: a pitch still held there does not end with the cell's note.
    pub(crate) fn play(&mut self, out: &mut dyn Plugin, mut hand: Option<(&mut Vec<u8>, &mut LiveNotes)>) {
        // What sounds may be of the regions.
        let sounding: [bool; 128] = std::array::from_fn(|p| hand.as_ref().is_some_and(|(held, _)| held.iter().any(|h| usize::from(*h) == p)));
        let mut end = |out: &mut dyn Plugin, at: usize, pitch: u8| {
            if let Some((held, live)) = &mut hand {
                held.retain(|p| *p != pitch);
                if live.holds(pitch) {
                    live.clip_off_held_back(pitch, at);
                    return;
                }
            }
            out.note_off(at, pitch);
        };
        let turn = std::mem::take(&mut self.grid.turn);
        if turn {
            for ((pitch, off), sounds) in (0..128u8).zip(&mut self.grid.offs).zip(sounding) {
                if std::mem::replace(off, NOT_HELD) != NOT_HELD || sounds {
                    end(out, 0, pitch);
                }
            }
        }
        for pitch in 0..128u8 {
            let off = self.grid.offs.get(usize::from(pitch)).copied().unwrap_or(NOT_HELD);
            if off != NOT_HELD && off < self.grid.to {
                end(out, self.frame(off), pitch);
                if let Some(off) = self.grid.offs.get_mut(usize::from(pitch)) {
                    *off = NOT_HELD;
                }
            }
        }
        if (turn || self.grid.round) && std::mem::take(&mut self.grid.pedal) {
            out.midi(0, [0xB0, 64, 0]);
        }
        let Some(v) = self.grid.voice else { return };
        let Some((clip, cell)) = find_cell(self.t, v.id).filter(|(c, _)| !c.muted) else { return };
        let ClipContent::Midi { sequence } = &clip.content else { return };
        // Where on the timeline the cell's tick 0 sounds, for notes that follow the chord track.
        let zero = v.began.saturating_add(self.grid.late).saturating_sub(cell.start).saturating_sub(self.grid.shift);
        let shape = Shape::new(self.s, clip, Rtp::of(self.s, self.t.id)).heard_at(zero);
        // From the clock to ticks of the clip.
        let into_clip = cell.start.saturating_sub(v.began);
        let from = self.grid.from.saturating_sub(self.grid.late).saturating_add(into_clip);
        let last = cell.start.saturating_add(cell.length);
        let to = self.grid.to.saturating_add(into_clip).min(last);
        if turn {
            out.midi(0, [0xB0, 121, 0]);
            for c in sequence.ctrls.iter().filter(|c| c.tick >= 0 && shape.tick(c.tick) < from && !matches!(c.kind, CtrlKind::PolyPressure(_))) {
                // In order of time, so the last value stays.
                self.control(out, 0, c, &shape);
            }
        }
        for c in sequence.ctrls.iter().filter(|c| c.tick >= 0 && (from..to).contains(&shape.tick(c.tick))) {
            self.control(out, self.frame(shape.tick(c.tick).saturating_sub(into_clip)), c, &shape);
        }
        for n in sequence.notes.iter().filter(|n| !soundcraft_midi::is_muted(n)) {
            let n = shape.note(n);
            if n.start < from || n.start >= to {
                continue;
            }
            let on = self.frame(n.start.saturating_sub(into_clip));
            let off = n.start.saturating_add(n.length.max(1)).min(last).saturating_sub(into_clip);
            let Some(sounding) = self.grid.offs.get(usize::from(n.pitch)) else { continue };
            if *sounding != NOT_HELD {
                end(out, on, n.pitch);
            }
            out.note_on(on, n.pitch, n.velocity);
            // One that is over on the sample it began ends with the next block.
            let ends = off < self.grid.to && self.frame(off) > on;
            if ends {
                end(out, self.frame(off), n.pitch);
            }
            if let Some(sounding) = self.grid.offs.get_mut(usize::from(n.pitch)) {
                *sounding = if ends { NOT_HELD } else { off };
            }
        }
        if let Some((held, _)) = hand {
            held.clear();
            held.extend((0..128u8).zip(&self.grid.offs).filter(|(_, off)| **off != NOT_HELD).map(|(pitch, _)| pitch).take(HELD_NOTES));
        }
    }

    fn control(&mut self, out: &mut dyn Plugin, at: usize, c: &soundcraft_midi::CtrlEvent, shape: &Shape<'_>) {
        if matches!(c.kind, CtrlKind::Cc(64)) {
            self.grid.pedal = c.value >= 64;
        }
        out.midi(at, ctrl_message(c.kind, c.value, |key| shape.key(key)));
    }
}

impl MixEngine {
    /// Plays the grid as `feed` asks, and tells there what it does. Gives back the feed from before.
    pub fn set_grid(&mut self, feed: Arc<GridFeed>) -> Option<Arc<GridFeed>> {
        feed.attach(true);
        self.grid.feed.replace(feed)
    }

    /// Goes on with the feed of `old`. What plays there stops.
    pub fn take_grid(&mut self, old: &mut MixEngine) {
        self.grid.feed = old.grid.feed.take();
    }

    /// How many of the `n` frames from `pos` the next block may have, so that nothing in the grid changes within it.
    /// To be asked right before [`MixEngine::render`], with whether the transport runs.
    pub fn grid_ahead(&mut self, s: &Session, pos: Samples, n: usize, playing: bool) -> usize {
        self.grid.ahead(&mut self.strips, s, pos, n, playing)
    }
}
