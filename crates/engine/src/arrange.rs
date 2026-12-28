//! What the pointer does to regions in the tracks area: move, copy, resize, join edges, split, delete and select, under
//! a drag mode that says what happens where regions meet.
//!
//! Every function takes a [`Session`], so an interface can show on a copy of it what the command will do.

mod stretch;

pub use stretch::{Stretch, stretch};

use crate::edit::{self as ops, TimeCtx, locked, trim_start};
use soundcraft_model::{AutoParam, AutomationPoint, Clip, ClipId, Fade, FadeShape, Session, Track, TrackId};
use soundcraft_time::{Range, Samples};
use std::collections::HashSet;

/// What happens to the regions around one that is moved, resized or deleted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DragMode {
    /// MIDI regions keep their borders and play together. Of two audio regions only the later one is heard, so the
    /// earlier one ends where it starts.
    #[default]
    Overlap,
    /// The earlier of two regions ends where the later one starts.
    NoOverlap,
    /// Two audio regions that overlap crossfade over the time they share.
    CrossFade,
    /// Moves, resizes and deletes keep the regions together, closing up to the right.
    ShuffleRight,
    /// The same to the left.
    ShuffleLeft,
}

impl DragMode {
    pub const ALL: [Self; 5] = [Self::Overlap, Self::NoOverlap, Self::CrossFade, Self::ShuffleRight, Self::ShuffleLeft];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Overlap => "overlap",
            Self::NoOverlap => "no_overlap",
            Self::CrossFade => "x_fade",
            Self::ShuffleRight => "shuffle_right",
            Self::ShuffleLeft => "shuffle_left",
        }
    }

    /// The mode's name in English, the key of its translation.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Overlap => "Overlap",
            Self::NoOverlap => "No Overlap",
            Self::CrossFade => "X-Fade",
            Self::ShuffleRight => "Shuffle Right",
            Self::ShuffleLeft => "Shuffle Left",
        }
    }

    const fn flag(self) -> &'static str {
        match self {
            Self::Overlap => "arrange.drag.overlap",
            Self::NoOverlap => "arrange.drag.no_overlap",
            Self::CrossFade => "arrange.drag.x_fade",
            Self::ShuffleRight => "arrange.drag.shuffle_right",
            Self::ShuffleLeft => "arrange.drag.shuffle_left",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.id() == s)
    }

    /// The session's mode, which it keeps among its view flags.
    pub fn of(s: &Session) -> Self {
        Self::ALL.into_iter().find(|m| s.edit.flag(m.flag())).unwrap_or_default()
    }

    pub(crate) fn set(self, s: &mut Session) {
        for m in Self::ALL {
            s.edit.set_flag(m.flag(), m == self && m != Self::Overlap);
        }
    }

    const fn shuffles(self) -> bool {
        matches!(self, Self::ShuffleLeft | Self::ShuffleRight)
    }
}

const LOCKED: &str = "a locked region is in the way: unlock it first";

/// A move or copy of regions.
#[derive(Clone, Debug)]
pub struct Move {
    pub clips: Vec<ClipId>,
    pub by: Samples,
    /// The track one of them is on, and the one it goes to; the others keep their distance.
    pub track: Option<(TrackId, TrackId)>,
    /// The region that goes exactly `by`; without it the first one does.
    pub anchor: Option<ClipId>,
    pub copy: bool,
    pub mode: DragMode,
}

fn clips_mut(s: &mut Session, track: TrackId) -> Option<&mut Vec<Clip>> {
    s.track_mut(track).and_then(|t| t.playlist_mut()).map(|p| &mut p.clips)
}

fn sort(s: &mut Session, track: TrackId) {
    if let Some(p) = s.track_mut(track).and_then(|t| t.playlist_mut()) {
        p.sort();
    }
}

/// The tracks that hold one of `ids`.
fn tracks_of(s: &Session, ids: &HashSet<ClipId>) -> Vec<TrackId> {
    s.tracks.iter().filter(|t| t.clips().iter().any(|c| ids.contains(&c.id))).map(|t| t.id).collect()
}

/// Moves or copies the regions; returns the ones that lie at the new place.
pub fn move_regions(s: &mut Session, m: &Move) -> Result<Vec<ClipId>, String> {
    let dest = match m.track {
        Some((from, to)) if from != to => {
            ops::destinations(s, &m.clips, from, to).ok_or("the regions can't go there: past the last track, or on a track that can't hold them")?
        }
        _ => Vec::new(),
    };
    if let Some(why) = ops::move_refusal(s, &m.clips, &dest) {
        return Err(why);
    }
    let moving: HashSet<ClipId> = m.clips.iter().copied().filter(|id| s.find_clip(*id).is_some_and(|(_, c)| !locked(c))).collect();
    if moving.is_empty() {
        return Err("the regions are locked: unlock them first".into());
    }
    let stays = dest.iter().all(|(a, b)| a == b);
    if m.mode.shuffles() && stays && !m.copy {
        return shuffle_move(s, m, &moving);
    }
    let targets: Vec<TrackId> = tracks_of(s, &moving).into_iter().map(|t| ops::lands(&dest, t)).collect();
    // The engine's moves clear what they land on. Here the mode decides, so what stays is put back as it was.
    let others: Vec<(TrackId, Vec<Clip>)> = targets
        .iter()
        .filter_map(|t| Some((*t, s.track(*t)?.clips().iter().filter(|c| m.copy || !moving.contains(&c.id)).cloned().collect())))
        .collect();
    let landed: Vec<ClipId> = if m.copy {
        ops::copy_clips(s, &m.clips, m.by, &dest, m.anchor).0
    } else {
        ops::move_clips_counted(s, &m.clips, m.by, &dest, m.anchor);
        m.clips.iter().copied().filter(|id| moving.contains(id)).collect()
    };
    if landed.is_empty() {
        return Ok(landed);
    }
    let there: HashSet<ClipId> = landed.iter().copied().collect();
    for (track, others) in others {
        if let Some(clips) = clips_mut(s, track) {
            clips.retain(|c| there.contains(&c.id));
            clips.extend(others);
        }
        sort(s, track);
        if m.mode.shuffles() {
            make_way(s, track, &there, m.mode)?;
        } else {
            resolve(s, track, &there, m.mode);
        }
    }
    Ok(landed)
}

/// Settle where the regions `placed` on `track` lie over others, as `mode` says.
fn resolve(s: &mut Session, track: TrackId, placed: &HashSet<ClipId>, mode: DragMode) {
    let Some(clips) = clips_mut(s, track) else { return };
    let (mut mine, mut others): (Vec<Clip>, Vec<Clip>) = std::mem::take(clips).into_iter().partition(|c| placed.contains(&c.id));
    for m in &mut mine {
        others.retain_mut(|c| settle(m, c, mode));
    }
    clips.extend(mine);
    clips.extend(others);
    sort(s, track);
}

/// Settle where `m`, which was just placed, lies over `c`. False when nothing is left of `c`.
fn settle(m: &mut Clip, c: &mut Clip, mode: DragMode) -> bool {
    if !m.range().overlaps(&c.range()) || locked(c) {
        return true;
    }
    let sounds_alone = m.is_audio() || m.is_video();
    if !sounds_alone && matches!(mode, DragMode::Overlap | DragMode::CrossFade) {
        return true;
    }
    if m.start == c.start {
        if m.end() >= c.end() {
            return false;
        }
        trim_start(c, m.end());
        c.clamp_fades();
        return true;
    }
    let (early, late) = if m.start < c.start { (m, c) } else { (c, m) };
    if mode == DragMode::CrossFade && early.is_audio() {
        early.trim_end_to(early.end().min(late.end()));
        let shared = early.end().saturating_sub(late.start);
        let fade = |old: Fade| Fade { len: shared, shape: if old.len > 0 { old.shape } else { FadeShape::EqualPower }, curvature: old.curvature };
        (early.fade_out, late.fade_in) = (fade(early.fade_out), fade(late.fade_in));
    } else {
        early.trim_end_to(late.start);
    }
    early.clamp_fades();
    late.clamp_fades();
    true
}

/// Shuffle on another track, or with a copy: the block takes the nearest edge, and what it would cover moves over.
fn make_way(s: &mut Session, track: TrackId, placed: &HashSet<ClipId>, mode: DragMode) -> Result<(), String> {
    let Some(clips) = clips_mut(s, track) else { return Ok(()) };
    let (mut mine, mut others): (Vec<Clip>, Vec<Clip>) = std::mem::take(clips).into_iter().partition(|c| placed.contains(&c.id));
    let block = span(&mine).unwrap_or_default();
    // A region the block covers from its first half on moves over; one it only reaches the end of comes first.
    let follows = |c: &Clip| c.start.saturating_add(c.length / 2) > block.start;
    let before = others.iter().filter(|c| !follows(c)).map(Clip::end).max().unwrap_or(0);
    let hits = others.iter().any(|c| c.range().overlaps(&block));
    let at = if hits || mode == DragMode::ShuffleLeft { before } else { block.start };
    let next = others.iter().filter(|c| follows(c)).map(|c| c.start).min();
    let at = match next {
        Some(next) if !hits && mode == DragMode::ShuffleRight => next.saturating_sub(block.len()).max(before),
        _ => at,
    };
    for c in &mut mine {
        c.start = c.start.saturating_add(at.saturating_sub(block.start));
    }
    let push = next.map_or(0, |next| at.saturating_add(block.len()).saturating_sub(next).max(0));
    if push > 0 {
        for c in others.iter_mut().filter(|c| follows(c)) {
            if locked(c) {
                return Err(LOCKED.into());
            }
            c.start = c.start.saturating_add(push);
        }
    }
    clips.extend(mine);
    clips.extend(others);
    sort(s, track);
    Ok(())
}

fn span<'a>(clips: impl IntoIterator<Item = &'a Clip>) -> Option<Range> {
    clips.into_iter().map(Clip::range).reduce(|a, b| Range::new(a.start.min(b.start), a.end.max(b.end)))
}

/// Shuffle on the same track: the block goes to the end of the region beside it, and changes places with the ones it is
/// dragged over.
fn shuffle_move(s: &mut Session, m: &Move, moving: &HashSet<ClipId>) -> Result<Vec<ClipId>, String> {
    for track in tracks_of(s, moving) {
        let Some(clips) = clips_mut(s, track) else { continue };
        let Some(block) = span(clips.iter().filter(|c| moving.contains(&c.id))) else { continue };
        let to = Range::new(block.start.saturating_add(m.by).max(0), block.start.saturating_add(m.by).max(0).saturating_add(block.len()));
        let right = m.by > 0;
        let mid = |c: &Clip| c.start.saturating_add(c.length / 2);
        // The regions it was dragged past the middle of.
        let passed = |c: &Clip| {
            !moving.contains(&c.id) && if right { c.start >= block.end && mid(c) < to.end } else { c.end() <= block.start && mid(c) > to.start }
        };
        let over = span(clips.iter().filter(|c| passed(c)));
        let (shift, at) = match over {
            Some(over) if right => (block.start.saturating_sub(over.start), over.end.saturating_add(block.start).saturating_sub(over.start)),
            Some(over) => {
                let shift = block.end.saturating_sub(over.end);
                (shift, over.start.saturating_add(shift).saturating_sub(block.len()))
            }
            None => {
                let before = clips.iter().filter(|c| !moving.contains(&c.id) && c.end() <= block.start).map(Clip::end).max();
                let after = clips.iter().filter(|c| !moving.contains(&c.id) && c.start >= block.end).map(|c| c.start).min();
                let at = match m.mode {
                    DragMode::ShuffleLeft if !right => before.unwrap_or(0),
                    DragMode::ShuffleRight if right => after.map_or(to.start, |a| a.saturating_sub(block.len())),
                    _ => to.start,
                };
                let at = at.max(before.unwrap_or(0));
                (0, after.map_or(at, |a| at.min(a.saturating_sub(block.len()))))
            }
        };
        if clips.iter().any(|c| passed(c) && locked(c)) {
            return Err(LOCKED.into());
        }
        for c in clips.iter_mut() {
            if moving.contains(&c.id) {
                c.start = c.start.saturating_add(at.saturating_sub(block.start));
            } else if over.is_some() && passed(c) {
                c.start = c.start.saturating_add(shift);
            }
        }
        sort(s, track);
    }
    Ok(m.clips.iter().copied().filter(|id| moving.contains(id)).collect())
}

/// A drag of one edge of regions.
#[derive(Clone, Debug)]
pub struct Resize {
    pub clips: Vec<ClipId>,
    /// The region whose edge goes to `to`; the others' edges go as far.
    pub clip: ClipId,
    pub start: bool,
    pub to: Samples,
    /// Every region gets the length of `clip` instead.
    pub same_length: bool,
    pub mode: DragMode,
}

/// The clip `id` with an edge at `to`, as far as its material goes. Other regions don't stop it.
fn resized(s: &Session, id: ClipId, start: bool, to: Samples) -> Option<(TrackId, Clip, Samples)> {
    let (track, c) = s.find_clip(id)?;
    let to = if start { to.clamp(0, c.end().saturating_sub(1).max(0)) } else { to.max(c.start.saturating_add(1)) };
    let all: Vec<ClipId> = s.track(track)?.clips().iter().map(|c| c.id).collect();
    let (a, b) = if start { (Some(to), None) } else { (None, Some(to)) };
    let (clip, cut) = ops::trimmed_with(s, id, a, b, false, &all)?;
    Some((track, clip, cut))
}

fn put_back(s: &mut Session, clip: Clip, cut: Samples) {
    ops::trim_kept_performance(s, clip.id, cut);
    if let Some(c) = s.find_clip_mut(clip.id) {
        *c = clip;
    }
}

pub fn resize(s: &mut Session, r: &Resize) -> Result<Range, String> {
    let (_, was) = s.find_clip(r.clip).map(|(t, c)| (t, c.range())).ok_or("no such region")?;
    let (_, first, _) = resized(s, r.clip, r.start, r.to).ok_or("the region is locked: unlock it first")?;
    let by = if r.start { first.start.saturating_sub(was.start) } else { first.end().saturating_sub(was.end) };
    let mut done: Vec<(TrackId, ClipId, Range, Range)> = Vec::new();
    for id in std::iter::once(&r.clip).chain(r.clips.iter().filter(|c| **c != r.clip)) {
        let Some((_, c)) = s.find_clip(*id) else { continue };
        let old = c.range();
        let to = match (r.same_length, r.start) {
            (true, true) => old.end.saturating_sub(first.length),
            (true, false) => old.start.saturating_add(first.length),
            (false, true) => old.start.saturating_add(by),
            (false, false) => old.end.saturating_add(by),
        };
        if let Some((track, clip, cut)) = resized(s, *id, r.start, to) {
            done.push((track, *id, old, clip.range()));
            put_back(s, clip, cut);
        }
    }
    settle_edges(s, &done, &Edges { mode: r.mode, start: r.start });
    s.find_clip(r.clip).map(|(_, c)| c.range()).ok_or_else(|| "no such region".into())
}

/// Which edges of regions moved, and what that does to the regions beside them.
struct Edges {
    mode: DragMode,
    start: bool,
}

/// Deals with what lies beside regions with a new edge: their track, their ranges before and now.
fn settle_edges(s: &mut Session, done: &[(TrackId, ClipId, Range, Range)], r: &Edges) {
    let ids: HashSet<ClipId> = done.iter().map(|d| d.1).collect();
    let mut tracks: Vec<TrackId> = done.iter().map(|d| d.0).collect();
    tracks.dedup();
    for track in tracks {
        sort(s, track);
        let ripples = matches!((r.mode, r.start), (DragMode::ShuffleLeft, false) | (DragMode::ShuffleRight, true));
        if !ripples {
            let mode = if r.mode.shuffles() { DragMode::NoOverlap } else { r.mode };
            resolve(s, track, &ids, mode);
            continue;
        }
        // In place of a gap or an overlap, what lies on that side moves by the change.
        let mut mine: Vec<(Range, Range)> = done.iter().filter(|d| d.0 == track).map(|d| (d.2, d.3)).collect();
        mine.sort_by_key(|(old, _)| old.start);
        let Some(clips) = clips_mut(s, track) else { continue };
        let shift = |c: &Clip| -> Samples {
            let here = done.iter().find(|d| d.1 == c.id).map_or(c.range(), |d| d.2);
            if r.start {
                mine.iter().filter(|(old, _)| here.end <= old.start).map(|(old, new)| new.start - old.start).sum()
            } else {
                mine.iter().filter(|(old, _)| here.start >= old.end).map(|(old, new)| new.end - old.end).sum()
            }
        };
        // Moving left stops at the start of the song.
        let floor = clips.iter().filter(|c| shift(c) < 0).map(|c| c.start).min().unwrap_or(0);
        let shifts: Vec<Samples> = clips.iter().map(|c| if locked(c) { 0 } else { shift(c).max(-floor) }).collect();
        for (c, by) in clips.iter_mut().zip(shifts) {
            c.start = c.start.saturating_add(by);
        }
        sort(s, track);
    }
}

/// Moves the edge two regions share, as far as both have material.
pub fn move_junction(s: &mut Session, left: ClipId, right: ClipId, to: Samples) -> Result<Samples, String> {
    const NONE: &str = "the regions are locked, or not next to each other on one track";
    let (Some((a, l)), Some((b, r))) = (s.find_clip(left), s.find_clip(right)) else { return Err(NONE.into()) };
    if a != b || l.start >= r.start || locked(l) || locked(r) {
        return Err(NONE.into());
    }
    let mut at = to.clamp(l.start.saturating_add(1), r.end().saturating_sub(1).max(l.start.saturating_add(1)));
    // Each side may stop it, and then the other meets it there.
    for _ in 0..2 {
        at = resized(s, left, false, at).map_or(at, |(_, c, _)| c.end().min(at));
        at = resized(s, right, true, at).map_or(at, |(_, c, _)| c.start.max(at));
    }
    for (id, start) in [(left, false), (right, true)] {
        if let Some((_, mut c, cut)) = resized(s, id, start, at) {
            if start {
                c.fade_in = Fade::default();
            } else {
                c.fade_out = Fade::default();
            }
            put_back(s, c, cut);
        }
    }
    sort(s, a);
    Ok(at)
}

/// The positions a split of `ids` at `at` cuts at: with `repeat`, on in steps of the first piece of the region there.
pub fn split_points(s: &Session, ids: &[ClipId], at: Samples, repeat: bool) -> Vec<Samples> {
    let ranges = || ids.iter().filter_map(|id| s.find_clip(*id)).map(|(_, c)| c.range());
    let Some(r) = ranges().find(|r| r.start < at && at < r.end).filter(|_| repeat) else { return vec![at] };
    let end = ranges().map(|r| r.end).max().unwrap_or(r.end);
    let step = at.saturating_sub(r.start).max(1);
    (0..1000).map(|k| at.saturating_add(step.saturating_mul(k))).take_while(|p| *p < end).collect()
}

/// Cuts the regions `ids`; returns how many cuts were made.
pub fn split(s: &mut Session, ids: &[ClipId], points: &[Samples]) -> usize {
    let ids: HashSet<ClipId> = ids.iter().copied().collect();
    tracks_of(s, &ids).into_iter().map(|t| ops::separate_clips(s, t, points, &ids)).sum()
}

/// Cuts `ids` at both ends of `r`; returns the pieces inside it.
pub fn cut_out(s: &mut Session, ids: &[ClipId], r: Range) -> Vec<ClipId> {
    let tracks: HashSet<TrackId> = ids.iter().filter_map(|id| s.find_clip(*id)).map(|(t, _)| t).collect();
    let others: HashSet<ClipId> = s.tracks.iter().flat_map(|t| t.clips()).map(|c| c.id).filter(|id| !ids.contains(id)).collect();
    split(s, ids, &[r.start, r.end]);
    let inside = |c: &Clip| !others.contains(&c.id) && c.start >= r.start && c.end() <= r.end;
    s.tracks.iter().filter(|t| tracks.contains(&t.id)).flat_map(|t| t.clips()).filter(|c| inside(c)).map(|c| c.id).collect()
}

/// Deletes the regions; in a Shuffle mode the rest of each track closes the gap.
pub fn delete(s: &mut Session, ids: &[ClipId], mode: DragMode) -> usize {
    let ids: HashSet<ClipId> = ids.iter().copied().collect();
    let gaps: Vec<(TrackId, Range)> =
        s.tracks.iter().flat_map(|t| t.clips().iter().filter(|c| ids.contains(&c.id)).map(move |c| (t.id, c.range()))).collect();
    let n = ops::remove_clips(s, &ids.iter().copied().collect::<Vec<_>>(), false);
    if mode.shuffles() {
        for t in &mut s.tracks {
            let gaps: Vec<Range> = gaps.iter().filter(|g| g.0 == t.id).map(|g| g.1).collect();
            let Some(p) = t.playlist_mut().filter(|_| !gaps.is_empty()) else { continue };
            for c in p.clips.iter_mut().filter(|c| !locked(c)) {
                let by: Samples = if mode == DragMode::ShuffleLeft {
                    -gaps.iter().filter(|g| g.start < c.start).map(Range::len).sum::<Samples>()
                } else {
                    gaps.iter().filter(|g| g.start > c.start).map(Range::len).sum()
                };
                c.start = c.start.saturating_add(by);
            }
            p.sort();
        }
    }
    s.edit.selected_clips.retain(|c| !ids.contains(c));
    n
}

/// Ends overlaps of the regions `ids`. The earlier region is shortened, or the later one when only the earlier is named.
pub fn remove_overlaps(s: &mut Session, ids: &[ClipId]) -> usize {
    let ids: HashSet<ClipId> = ids.iter().copied().collect();
    let mut n = 0;
    for track in tracks_of(s, &ids) {
        let Some(clips) = clips_mut(s, track) else { continue };
        clips.sort_by_key(|c| (c.start, c.id.0));
        for i in 0..clips.len() {
            for j in i + 1..clips.len() {
                let Ok([early, late]) = clips.get_disjoint_mut([i, j]) else { continue };
                let named = (ids.contains(&early.id), ids.contains(&late.id));
                if named == (false, false) || early.end() <= late.start || early.start == late.start || locked(early) || locked(late) {
                    continue;
                }
                if named == (true, false) && early.end() < late.end() {
                    trim_start(late, early.end());
                    late.fade_in = Fade::default();
                } else {
                    early.trim_end_to(late.start);
                    early.fade_out = Fade::default();
                }
                n += 1;
            }
        }
        sort(s, track);
    }
    n
}

/// Lengthens each of the regions `ids` up to the next one on its track.
pub fn close_gaps(s: &mut Session, ids: &[ClipId]) -> usize {
    let mut n = 0;
    for id in ids {
        let Some((track, c)) = s.find_clip(*id) else { continue };
        let end = c.end();
        let next = s.track(track).and_then(|t| t.clips().iter().filter(|o| o.id != *id && o.start > end).map(|o| o.start).min());
        if let Some((_, c, cut)) = next.and_then(|next| resized(s, *id, false, next)).filter(|r| r.1.end() > end) {
            put_back(s, c, cut);
            n += 1;
        }
    }
    n
}

/// Fades one end of the regions `ids` over `len`, or takes the fade away with 0. Returns how many it changed.
pub fn fade(s: &mut Session, ids: &[ClipId], fade_in: bool, len: Samples, curvature: Option<f32>) -> usize {
    let mut n = 0;
    for id in ids {
        let Some(c) = s.find_clip_mut(*id).filter(|c| c.is_audio() && !c.edit_locked) else { continue };
        let length = c.length;
        let f = if fade_in { &mut c.fade_in } else { &mut c.fade_out };
        f.len = len.clamp(0, length);
        f.curvature = if f.len == 0 { 0.0 } else { curvature.unwrap_or(f.curvature).clamp(-1.0, 1.0) };
        c.clamp_fades();
        n += 1;
    }
    n
}

/// What [`select`] picks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    /// The region after (or before) the selected one on its track.
    Next(bool),
    Following,
    FollowingOnTrack,
    InCycle,
    Muted,
    Overlapped,
    Empty,
    SameColour,
    Invert,
}

/// The cycle range, on or off.
pub fn cycle(s: &Session) -> Option<Range> {
    (!s.edit.link_timeline_edit && !s.edit.timeline_selection.is_empty()).then_some(s.edit.timeline_selection)
}

/// The regions `pick` finds among the tracks shown, `None` where there is nothing to go by.
pub fn select(s: &Session, pick: Pick) -> Option<Vec<ClipId>> {
    let chosen = &s.edit.selected_clips;
    let is_chosen = |c: &Clip| chosen.contains(&c.id);
    let shown: Vec<&Track> = s.tracks.iter().filter(|t| ops::shown(s, t)).collect();
    let all = |keep: &dyn Fn(&Track, &Clip) -> bool| -> Vec<ClipId> {
        shown.iter().flat_map(|t| t.clips().iter().filter(|c| keep(t, c)).map(|c| c.id)).collect()
    };
    let from = || chosen.iter().filter_map(|id| s.find_clip(*id)).map(|(_, c)| c.start).min();
    Some(match pick {
        Pick::Next(forward) => {
            let last = chosen.last().and_then(|id| s.find_clip(*id));
            let track = last.map(|(t, _)| t).or(s.edit.selected_tracks.first().copied())?;
            let clips = s.track(track)?.clips();
            let next = match (last, forward) {
                (Some((_, c)), true) => clips.iter().filter(|o| (o.start, o.id.0) > (c.start, c.id.0)).min_by_key(|o| (o.start, o.id.0)),
                (Some((_, c)), false) => clips.iter().filter(|o| (o.start, o.id.0) < (c.start, c.id.0)).max_by_key(|o| (o.start, o.id.0)),
                (None, true) => clips.iter().min_by_key(|o| (o.start, o.id.0)),
                (None, false) => clips.iter().max_by_key(|o| (o.start, o.id.0)),
            };
            vec![next?.id]
        }
        Pick::Following => {
            let from = from()?;
            all(&|_, c| c.start >= from)
        }
        Pick::FollowingOnTrack => {
            let first = |t: &Track| t.clips().iter().filter(|c| is_chosen(c)).map(|c| c.start).min();
            from()?;
            all(&|t, c| first(t).is_some_and(|from| c.start >= from))
        }
        Pick::InCycle => {
            let r = cycle(s)?;
            all(&|_, c| c.range().overlaps(&r))
        }
        Pick::Muted => all(&|_, c| c.muted),
        Pick::Overlapped => all(&|t, c| t.clips().iter().any(|o| o.id != c.id && o.range().overlaps(&c.range()))),
        Pick::Empty => all(&|_, c| matches!(&c.content, soundcraft_model::ClipContent::Midi { sequence } if sequence.notes.is_empty())),
        Pick::SameColour => {
            let of = |t: &Track, c: &Clip| c.color.unwrap_or(t.color);
            let wanted: HashSet<[u8; 3]> = shown.iter().flat_map(|t| t.clips().iter().filter(|c| is_chosen(c)).map(|c| of(t, c))).collect();
            if wanted.is_empty() {
                return None;
            }
            all(&|t, c| wanted.contains(&of(t, c)))
        }
        Pick::Invert => all(&|_, c| !is_chosen(c)),
    })
}

/// Puts `points` in the place of the automation of `param` from `start` to `end`, both included.
pub fn shape_automation(t: &mut Track, param: &AutoParam, start: Samples, end: Samples, points: &[AutomationPoint]) {
    let lane = t.lane_mut(param);
    lane.clear_range(start, end.saturating_add(1));
    for p in points {
        lane.set_point(p.at.max(0), p.value);
    }
}

/// The flag that keeps an extra automation lane of `track` open under it.
pub fn lane_flag(track: TrackId, param: &str) -> String {
    format!("arrange.lane:{}:{param}", track.0)
}

/// The parameters of the automation lanes open under `track`, in order.
pub fn open_lanes(s: &Session, track: TrackId) -> Vec<String> {
    let prefix = lane_flag(track, "");
    let flags = s.edit.flags.range(prefix.clone()..);
    flags.take_while(|f| f.starts_with(&prefix)).filter_map(|f| f.get(prefix.len()..)).map(str::to_owned).collect()
}

/// The id of an automation lane, as [`soundcraft_model::parse_auto_param`] reads it.
pub fn param_id(p: &AutoParam) -> String {
    match p {
        AutoParam::Volume => "volume".into(),
        AutoParam::Pan(0) => "pan".into(),
        AutoParam::Pan(_) => "pan2".into(),
        AutoParam::Mute => "mute".into(),
        AutoParam::SendLevel(i) => format!("send_{}_level", slot_id(*i)),
        AutoParam::SendPan(i) => format!("send_{}_pan", slot_id(*i)),
        AutoParam::SendMute(i) => format!("send_{}_mute", slot_id(*i)),
        AutoParam::Plugin { slot, param } => format!("plugin:{}:{param}", slot_id(*slot)),
    }
}

/// A slot as `soundcraft_model::parse_auto_param` reads it: a letter for 0..=25, the number beyond that.
fn slot_id(i: u8) -> String {
    if i == soundcraft_model::INSTRUMENT_AUTO_SLOT {
        return "instrument".into();
    }
    if i < 26 { char::from(b'a' + i).to_string() } else { i.to_string() }
}

/// Where musical time counts: the grid step of a nudge or a fine drag at `at`.
pub fn step_at(s: &Session, grid: soundcraft_time::GridValue, at: Samples) -> Samples {
    let TimeCtx { tempo, sr } = TimeCtx::of(s);
    grid.step_samples(at, sr, tempo, s.frame_rate).max(1)
}
