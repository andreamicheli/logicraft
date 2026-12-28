//! The Clip Grid in the document: scenes and cells ([`soundcraft_mix::Cell`]), and a performance of it written into the
//! tracks area. What plays is beside the document, in [`Live`].

use crate::cmd::extension::{self, Scope};
use crate::cmd::more_util::remove_playlist;
use crate::edit::{self, TimeCtx, split_clip};
use crate::pattern::clip_ticks;
use crate::selection_repeat::copy_settings;
use crate::warp::{self, Clock, WarpClip};
use crate::{Engine, Result, live_loop};
use serde::{Deserialize, Serialize};
use soundcraft_mix::{CELL_KEY, Cell, GRID_KEY, GridEvent, GridEventKind, GridFeed, Quantize, cell_playlist, cells, find_cell, has_cells};
use soundcraft_model::{Clip, ClipContent, ClipId, Playlist, Session, Track, TrackId, TrackKind};
use soundcraft_time::{Range, Samples, TICKS_PER_QUARTER};
use std::collections::HashMap;
use std::sync::Arc;

/// The name of the playlist that keeps a track's cells, as builds without the grid show it.
const PLAYLIST: &str = "Clip Grid";
/// The scenes of a session that never changed them.
const FIRST_SCENES: u64 = 8;
pub const MAX_SCENES: usize = 256;
/// The most regions one performance of a track is written as.
const MAX_ROUNDS: usize = 20_000;

/// A column of the grid. One without a name shows its number.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Scene {
    pub id: u64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// When its cells start and stop as it is started, by the id of a [`Quantize`]. `None`: as each of them does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quantize: Option<String>,
}

/// A note of a MIDI controller and the place in the grid it stands for: a cell's, a scene, a track to stop, or, with
/// neither, all of them to stop.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pad {
    pub note: u8,
    /// 1 to 16, `None` for any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track: Option<TrackId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scene: Option<u64>,
}

impl Pad {
    pub fn hears(&self, channel: u8, note: u8) -> bool {
        self.note == note && self.channel.is_none_or(|own| own == channel)
    }

    /// Whether some note would play both.
    pub(crate) fn hears_as(&self, other: &Pad) -> bool {
        self.note == other.note && self.channel.zip(other.channel).is_none_or(|(a, b)| a == b)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Settings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    quantize: Option<String>,
    #[serde(default = "first_scenes")]
    scenes: Vec<Scene>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pads: Vec<Pad>,
}

fn first_scenes() -> Vec<Scene> {
    (1..=FIRST_SCENES).map(|id| Scene { id, name: String::new(), quantize: None }).collect()
}

fn settings(s: &Session) -> Settings {
    let kept = extension::get::<Settings>(s, Scope::Session, GRID_KEY).ok().flatten();
    kept.unwrap_or_else(|| Settings { quantize: None, scenes: first_scenes(), pads: Vec::new() })
}

pub fn scenes(s: &Session) -> Vec<Scene> {
    settings(s).scenes
}

pub fn pads(s: &Session) -> Vec<Pad> {
    settings(s).pads
}

pub(crate) fn set_pads(s: &mut Session, mut pads: Vec<Pad>) -> Result<bool> {
    // Those of tracks and scenes that are gone go, too.
    let known = scenes(s);
    pads.retain(|p| p.track.is_none_or(|t| s.track(t).is_some()) && p.scene.is_none_or(|id| known.iter().any(|x| x.id == id)));
    let now = Settings { pads, ..settings(s) };
    extension::set(s, Scope::Session, GRID_KEY, Some(&now))
}

pub(crate) fn set_scenes(s: &mut Session, scenes: Vec<Scene>) -> Result<bool> {
    let now = Settings { scenes, ..settings(s) };
    extension::set(s, Scope::Session, GRID_KEY, Some(&now))
}

pub(crate) fn set_quantize(s: &mut Session, q: Quantize) -> Result<bool> {
    let now = Settings { quantize: Some(q.id().to_string()), ..settings(s) };
    extension::set(s, Scope::Session, GRID_KEY, Some(&now))
}

/// The cell of `t` in a scene.
pub fn cell_in(t: &Track, scene: u64) -> Option<(&Clip, Cell)> {
    cells(t).find(|(_, cell)| cell.scene == scene)
}

/// The track and settings of a cell.
pub fn cell(s: &Session, id: ClipId) -> Option<(TrackId, &Clip, Cell)> {
    s.tracks.iter().find_map(|t| find_cell(t, id).map(|(clip, cell)| (t.id, clip, cell)))
}

/// Why `clip` can't be a cell of `t`.
pub fn refusal(s: &Session, clip: &Clip, t: TrackId) -> Option<String> {
    let track = s.track(t)?;
    let fits = match clip.content {
        ClipContent::Audio { .. } => track.kind == TrackKind::Audio,
        ClipContent::Midi { .. } => matches!(track.kind, TrackKind::Instrument | TrackKind::Midi),
        ClipContent::Video { .. } => false,
    };
    if !has_cells(track.kind) || !fits {
        return Some(format!("{} can't play {}", track.name, clip.name));
    }
    clip.source().and_then(|source| edit::source_refusal(s, source, t))
}

/// A new number for `clip`, a copy of the clip whose number it had, with the settings of that one.
pub(crate) fn renew(s: &mut Session, clip: &mut Clip) {
    let id = s.new_clip_id();
    copy_settings(s, clip.id, id);
    clip.id = id;
}

/// The settings a region gets as a cell. A length close to a sixteenth is one: it was cut in samples.
pub(crate) fn cell_of(s: &Session, clip: &Clip, scene: u64) -> Cell {
    let cell = cell_of_length(clip_ticks(s, clip).1, scene);
    Cell { follow: clip.is_audio().then_some(cell.looped), ..cell }
}

pub(crate) fn cell_of_length(ticks: i64, scene: u64) -> Cell {
    let step = TICKS_PER_QUARTER / 4;
    let near = ticks.saturating_add(step / 2).div_euclid(step).saturating_mul(step);
    let whole = near > 0 && near.abs_diff(ticks) <= 8;
    Cell { looped: whole, ..Cell::new(scene, if whole { near } else { ticks }) }
}

/// Puts `clip` into the cell of `t` in the cell's scene, in place of what is there.
pub(crate) fn put(s: &mut Session, t: TrackId, mut clip: Clip, cell: Cell) -> ClipId {
    let id = clip.id;
    let ticks = clip_ticks(s, &clip).1;
    if cell.follow == Some(true)
        && !clip.extensions.contains_key(warp::KEY)
        && let Some(w) = WarpClip::new(s, &clip, &Clock::new(s))
    {
        // In the bars it lies in now, and not those at the start.
        w.write(&mut clip);
    }
    clip.start = 0;
    if matches!(clip.content, ClipContent::Midi { .. }) {
        clip.length = s.tempo.tick_to_samples(ticks, s.sample_rate).max(1);
    }
    (clip.group, clip.loop_id, clip.time_locked) = (None, None, false);
    live_loop::make_ordinary(&mut clip);
    clip.extensions.insert(CELL_KEY.into(), cell.to_value());
    if let Some(track) = s.track_mut(t) {
        let at = cell_playlist(track).unwrap_or_else(|| {
            track.playlists.push(Playlist::new(PLAYLIST));
            track.playlists.len() - 1
        });
        if let Some(pl) = track.playlists.get_mut(at) {
            pl.clips.retain(|c| Cell::of(&c.extensions).is_none_or(|other| other.scene != cell.scene));
            pl.clips.push(clip);
            pl.sort();
        }
    }
    id
}

/// Keeps the cells with notes as many bars long as they were when the tempo changes. Those with audio are Warp's.
pub(crate) fn follow(before: &Session, doc: &mut Arc<Session>) {
    if (before.tempo.tempos(), before.sample_rate) == (doc.tempo.tempos(), doc.sample_rate) {
        return;
    }
    let midi = |c: &Clip| matches!(c.content, ClipContent::Midi { .. });
    let was: HashMap<ClipId, (Samples, i64)> =
        before.tracks.iter().flat_map(cells).filter(|(c, _)| midi(c)).map(|(c, _)| (c.id, (c.length, clip_ticks(before, c).1))).collect();
    if was.is_empty() {
        return;
    }
    let s = Arc::make_mut(doc);
    let (tempo, rate) = (&s.tempo, s.sample_rate);
    for track in &mut s.tracks {
        let Some(pl) = cell_playlist(track).and_then(|at| track.playlists.get_mut(at)) else { continue };
        for c in &mut pl.clips {
            if let Some((_, ticks)) = was.get(&c.id).filter(|(length, _)| *length == c.length) {
                c.length = tempo.tick_to_samples(*ticks, rate).max(1);
            }
        }
    }
}

/// Takes cells out of the grid.
pub(crate) fn clear(s: &mut Session, gone: impl Fn(&Clip, &Cell) -> bool) -> usize {
    let mut n = 0;
    for t in s.tracks.iter().map(|t| t.id).collect::<Vec<_>>() {
        let Some(track) = s.track_mut(t) else { continue };
        let Some(at) = cell_playlist(track) else { continue };
        let Some(pl) = track.playlists.get_mut(at) else { continue };
        let before = pl.clips.len();
        pl.clips.retain(|c| !Cell::of(&c.extensions).is_some_and(|cell| gone(c, &cell)));
        n += before - pl.clips.len();
        if pl.clips.is_empty() {
            remove_playlist(s, t, at);
        }
    }
    n
}

/// A region that plays what `id` does from the sample `at` on, for `length` ticks.
pub(crate) fn region(s: &mut Session, id: ClipId, at: Samples, length: i64) -> Vec<Clip> {
    let here = s.tempo.samples_to_ticks(at, s.sample_rate);
    let to = s.tempo.tick_to_samples(here.saturating_add(length), s.sample_rate);
    let Some((_, _, cell)) = cell(s, id) else { return Vec::new() };
    rounds(s, &Span { cell: id, began: here, anchor: at.saturating_sub(long(s, here, cell.start)), from: at, to })
}

/// How many samples `ticks` last from the tick `at` on.
fn long(s: &Session, at: i64, ticks: i64) -> Samples {
    s.tempo.tick_to_samples(at.saturating_add(ticks), s.sample_rate).saturating_sub(s.tempo.tick_to_samples(at, s.sample_rate))
}

/// A stretch of a performance in which one cell played.
struct Span {
    cell: ClipId,
    /// The tick the cell's first round began at.
    began: i64,
    /// Where the clip of the first round starts.
    anchor: Samples,
    from: Samples,
    to: Samples,
}

/// The regions that play what the span did: one for each round.
fn rounds(s: &mut Session, span: &Span) -> Vec<Clip> {
    let Some((_, clip, cell)) = cell(s, span.cell) else { return Vec::new() };
    let mut clip = clip.clone();
    clip.extensions.remove(CELL_KEY);
    let midi = matches!(clip.content, ClipContent::Midi { .. });
    let ticks = clip_ticks(s, &clip).1;
    let mut out = Vec::new();
    for round in 0..MAX_ROUNDS as i64 {
        let began = span.began.saturating_add(cell.length.saturating_mul(round));
        let start = s.tempo.tick_to_samples(began, s.sample_rate);
        if start >= span.to || round > 0 && !cell.looped {
            break;
        }
        let end = s.tempo.tick_to_samples(began.saturating_add(cell.length), s.sample_rate).min(span.to);
        let from = if round == 0 { span.from } else { start.max(span.from) };
        let mut c = clip.clone();
        c.start = if midi {
            s.tempo.tick_to_samples(began.saturating_sub(cell.start), s.sample_rate)
        } else if round == 0 {
            span.anchor
        } else {
            start.saturating_sub(long(s, began, cell.start))
        };
        if midi {
            let last = s.tempo.tick_to_samples(began.saturating_sub(cell.start).saturating_add(ticks), s.sample_rate);
            c.length = last.saturating_sub(c.start).max(1);
        }
        if c.end() <= from || c.start >= end {
            continue;
        }
        if c.start < from {
            match split_clip(&c, from, c.id, TimeCtx::of(s)) {
                Some((_, right)) => c = right,
                None => continue,
            }
        }
        if c.end() > end {
            match split_clip(&c, end, c.id, TimeCtx::of(s)) {
                Some((left, _)) => c = left,
                None => continue,
            }
        }
        c.id = s.new_clip_id();
        copy_settings(s, span.cell, c.id);
        out.push(c);
    }
    out
}

/// Writes what `events`, in order of time, say was played into the tracks area, up to `end`: the regions of a track give
/// way wherever its cells were on. Gives the regions made.
pub(crate) fn write_performance(s: &mut Session, events: &[GridEvent], end: Samples) -> Vec<ClipId> {
    let mut made = Vec::new();
    for t in s.tracks.iter().map(|t| t.id).collect::<Vec<_>>() {
        let mut on: Option<Samples> = None;
        let mut playing: Option<Span> = None;
        let mut spans = Vec::new();
        let mut silences = Vec::new();
        for e in events.iter().filter(|e| e.track == t) {
            if let Some(span) = playing.take() {
                spans.push(Span { to: e.at, ..span });
            }
            // Over the end of a cycle, the time goes back.
            if let Some(from) = on.replace(e.at).filter(|from| *from < e.at) {
                silences.push(Range::new(from, e.at));
            }
            match e.kind {
                GridEventKind::Start { cell: id, into } => {
                    let here = tick_at(s, e.at);
                    let start = cell(s, id).map_or(0, |(_, _, cell)| cell.start);
                    let anchor = e.at.saturating_sub(long(s, here, start.saturating_add(into)));
                    playing = Some(Span { cell: id, began: here.saturating_sub(into), anchor, from: e.at, to: end });
                }
                GridEventKind::Stop => {}
                GridEventKind::Regions => on = None,
            }
        }
        spans.extend(playing);
        silences.extend(on.filter(|from| *from < end).map(|from| Range::new(from, end)));
        // In order, as a later pass of a cycle writes over an earlier one.
        for r in silences {
            edit::clear_range(s, t, r, false);
        }
        for span in spans.iter().filter(|span| span.from < span.to) {
            edit::clear_range(s, t, Range::new(span.from, span.to), false);
            for mut clip in rounds(s, span) {
                if let Some(track) = s.track(t) {
                    warp::settle_on(track, &mut clip);
                }
                made.push(clip.id);
                edit::place_clip(s, t, clip);
            }
        }
    }
    made
}

/// The first tick at `at` or later, as the player counts.
pub(crate) fn tick_at(s: &Session, at: Samples) -> i64 {
    let mut tick = s.tempo.samples_to_ticks(at, s.sample_rate).saturating_sub(4);
    let last = tick.saturating_add(8);
    while s.tempo.tick_to_samples(tick, s.sample_rate) < at && tick < last {
        tick = tick.saturating_add(1);
    }
    tick
}

/// The grid as it plays now.
#[derive(Default)]
pub(crate) struct Live {
    pub(crate) feed: Arc<GridFeed>,
    /// What each track did last, to know what it plays when a take begins.
    last: HashMap<TrackId, GridEvent>,
    /// The performance being recorded.
    take: Option<Vec<GridEvent>>,
    lost: bool,
    /// The cell being recorded.
    pub(crate) cell: Option<crate::grid_take::CellTake>,
}

impl Engine {
    /// The line to the player of the Clip Grid, for the host to hand over.
    pub fn grid_feed(&self) -> &Arc<GridFeed> {
        &self.grid.feed
    }

    pub fn grid_recording(&self) -> bool {
        self.grid.take.is_some()
    }

    /// Takes in what the player did. The host calls this in every frame.
    pub fn grid_poll(&mut self) {
        while let Some(e) = self.grid.feed.event() {
            self.grid.last.insert(e.track, e);
            if let Some(take) = &mut self.grid.take {
                take.push(e);
            }
        }
        self.grid.lost |= self.grid.feed.take_lost();
    }

    pub(crate) fn grid_begin_take(&mut self) {
        self.grid_poll();
        self.grid.lost = false;
        let at = self.transport.position;
        // What plays already is taken from here on.
        let on = self.grid.last.values().filter(|e| !matches!(e.kind, GridEventKind::Regions));
        let on = on.map(|e| match e.kind {
            GridEventKind::Start { cell, into } if e.at < at => {
                let s = self.session();
                GridEvent {
                    at,
                    kind: GridEventKind::Start { cell, into: into.saturating_add(tick_at(s, at).saturating_sub(tick_at(s, e.at))) },
                    ..*e
                }
            }
            _ => GridEvent { at: at.max(e.at), ..*e },
        });
        self.grid.take = Some(on.collect());
    }

    /// The take, and whether some of it is missing.
    pub(crate) fn grid_end_take(&mut self) -> Option<(Vec<GridEvent>, bool)> {
        self.grid_poll();
        let take = self.grid.take.take()?;
        Some((take, std::mem::take(&mut self.grid.lost)))
    }
}
