//! Looped regions. A clip that loops repeats up to the next clip on its playlist, or the end of the session.
//!
//! The repeats are clips of their own, so that everything that draws, plays, bounces and exports clips works on them. They
//! belong to the clip they repeat, though: [`follow`] makes them anew after every edit, in the same undo step, so they
//! take on what happens to that clip and to its neighbours. Editing a repeat itself makes it and those after it
//! ordinary clips, and the loop ends before it.

use crate::ClipEffects;
use serde_json::{Value, json};
use soundcraft_model::{Clip, ClipContent, ClipId, Playlist, Session, TrackId};
use soundcraft_time::Samples;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// On a clip that loops: `{length?}`, how far it repeats at most, in samples from its start.
pub(crate) const LOOP_KEY: &str = "region.loop";
/// On a repeat: the id of the clip it repeats.
pub(crate) const REPEAT_KEY: &str = "region.loop_of";

/// The most repeats of one clip.
pub(crate) const MAX_REPEATS: usize = 1000;

/// Repeats land on whole samples, and tempo arithmetic may be off by one at either end.
const ROUNDING: Samples = 2;

/// The clip that `c` repeats.
pub(crate) fn repeats(c: &Clip) -> Option<ClipId> {
    c.extensions.get(REPEAT_KEY)?.as_u64().map(ClipId)
}

pub(crate) fn loops(c: &Clip) -> bool {
    c.length > 0 && c.extensions.contains_key(LOOP_KEY) && repeats(c).is_none()
}

/// The loop that `c`, one of `clips`, belongs to: the clip that loops, then its repeats.
pub(crate) fn chain(clips: &[Clip], c: &Clip) -> Option<Vec<ClipId>> {
    let source = clips.iter().find(|x| x.id == repeats(c).unwrap_or(c.id) && loops(x))?.id;
    Some(std::iter::once(source).chain(clips.iter().filter(|x| repeats(x) == Some(source)).map(|x| x.id)).collect())
}

fn limit(c: &Clip) -> Option<Samples> {
    c.extensions.get(LOOP_KEY)?.get("length")?.as_i64()
}

/// Makes `c` loop, at most `length` samples from its start.
pub(crate) fn turn_on(c: &mut Clip, length: Option<Samples>) {
    let value = length.map_or(json!({}), |l| json!({"length": l}));
    c.extensions.insert(LOOP_KEY.into(), value);
}

/// Makes `c` an ordinary clip that neither loops nor repeats another.
pub(crate) fn make_ordinary(c: &mut Clip) {
    c.extensions.remove(LOOP_KEY);
    c.extensions.remove(REPEAT_KEY);
}

/// Stops the loop of `id` and takes its repeats away.
pub(crate) fn end(s: &mut Session, id: ClipId) {
    if !s.find_clip(id).is_some_and(|(_, c)| loops(c)) {
        return;
    }
    for pl in s.tracks.iter_mut().flat_map(|t| &mut t.playlists) {
        pl.clips.retain(|c| repeats(c) != Some(id));
        pl.clips.iter_mut().filter(|c| c.id == id).for_each(make_ordinary);
    }
}

/// How the loop of a clip turned out.
pub(crate) struct Status {
    pub(crate) repeats: usize,
    pub(crate) end: Samples,
    pub(crate) stopped_by: &'static str,
}

pub(crate) fn status(s: &Session, track: TrackId, c: &Clip) -> Status {
    let clips = s.track(track).map_or(&[][..], |t| t.clips());
    let own = clips.iter().filter(|x| repeats(x) == Some(c.id));
    let (repeats, end) = own.fold((0, c.end()), |(n, end), x| (n + 1, end.max(x.end())));
    let (_, stopped_by) = bound(c, clips.iter().filter(|x| repeats_nothing(x)), session_end(s));
    let stopped_by = if repeats >= MAX_REPEATS { "most_repeats" } else { stopped_by };
    Status { repeats, end, stopped_by }
}

fn repeats_nothing(c: &Clip) -> bool {
    repeats(c).is_none()
}

/// The end of the song: of the last clip that is not a repeat, or of the last arrangement section.
fn session_end(s: &Session) -> Samples {
    let clips = s.tracks.iter().flat_map(|t| t.clips()).filter(|c| repeats_nothing(c)).map(Clip::end);
    clips.chain(crate::cmd::arrangement::parts(s).iter().map(|p| p.end)).max().unwrap_or(0)
}

/// How far `c` repeats among the clips `others`, and what stops it there.
fn bound<'a>(c: &Clip, others: impl Iterator<Item = &'a Clip>, session_end: Samples) -> (Samples, &'static str) {
    let last = match limit(c) {
        Some(length) => (c.start.saturating_add(length), "length"),
        None => (session_end, "session_end"),
    };
    let next = others.filter(|x| x.id != c.id && x.end() > c.end()).map(|x| x.start.max(c.end())).min();
    match next {
        Some(at) if at <= last.0 => (at, "next_region"),
        _ => last,
    }
}

/// Where the repeats of a clip fall: MIDI by the ticks, so they stay with the beat through tempo changes.
struct Layout<'a> {
    s: &'a Session,
    c: &'a Clip,
    /// Tick of the start, and length in ticks.
    ticks: Option<(i64, i64)>,
}

impl<'a> Layout<'a> {
    fn new(s: &'a Session, c: &'a Clip) -> Layout<'a> {
        let ticks = matches!(c.content, ClipContent::Midi { .. }).then(|| {
            let start = s.tempo.samples_to_ticks(c.start, s.sample_rate);
            (start, s.tempo.samples_to_ticks(c.end(), s.sample_rate).saturating_sub(start).max(1))
        });
        Layout { s, c, ticks }
    }

    /// The start of repeat `k`; 0 is the clip itself.
    fn start(&self, k: i64) -> Samples {
        match self.ticks {
            Some((start, len)) if k != 1 => self.s.tempo.tick_to_samples(start.saturating_add(len.saturating_mul(k)), self.s.sample_rate),
            _ => self.c.start.saturating_add(self.c.length.saturating_mul(k)),
        }
    }

    /// The repeat that starts next to `at`.
    fn nearest(&self, at: Samples) -> i64 {
        let (into, len) = match self.ticks {
            Some((start, len)) => (self.s.tempo.samples_to_ticks(at, self.s.sample_rate).saturating_sub(start), len),
            None => (at.saturating_sub(self.c.start), self.c.length.max(1)),
        };
        into.saturating_add(len / 2).div_euclid(len)
    }

    fn repeat(&self, k: i64) -> Clip {
        let mut c = self.c.clone();
        c.extensions.remove(LOOP_KEY);
        c.extensions.insert(REPEAT_KEY.into(), Value::from(self.c.id.0));
        c.group = None;
        c.start = 0;
        let start = self.start(k);
        let length = self.start(k.saturating_add(1)).saturating_sub(start);
        if length < c.length {
            c.trim_end_to(length);
        } else {
            c.length = length;
        }
        c.start = start;
        c
    }

    /// Whether `c` is one of the repeats. `short` allows for the last one, which the end of the loop cut.
    fn has(&self, c: &Clip, short: bool) -> bool {
        let k = self.nearest(c.start);
        if k < 1 {
            return false;
        }
        let mut want = self.repeat(k);
        let near = |a: Samples, b: Samples| a.saturating_sub(b).abs() <= ROUNDING;
        if !near(want.start, c.start) || !(near(want.length, c.length) || short && c.length < want.length) {
            return false;
        }
        want.start = 0;
        if c.length < want.length {
            want.trim_end_to(c.length);
        }
        let ends_as_one = want.fade_out == c.fade_out || near(want.fade_out.len, c.fade_out.len);
        (want.start, want.length, want.fade_out) = (c.start, c.length, c.fade_out);
        (want.id, want.group, want.loop_id) = (c.id, c.group, c.loop_id);
        want.extensions.insert(REPEAT_KEY.into(), c.extensions.get(REPEAT_KEY).cloned().unwrap_or_default());
        ends_as_one && want == *c && ClipEffects::of(self.s, self.c.id) == ClipEffects::of(self.s, c.id)
    }
}

/// Brings the repeats of every looped clip up to date after an edit that found the session as `before`.
pub(crate) fn follow(before: &Session, doc: &mut Arc<Session>) {
    // A repeat that became an ordinary clip can move the end of the session, which loops elsewhere follow.
    if follow_once(before, doc) {
        let now = Arc::clone(doc);
        follow_once(&now, doc);
    }
}

fn follow_once(before: &Session, doc: &mut Arc<Session>) -> bool {
    let concerned = |pl: &Playlist| pl.clips.iter().any(|c| c.extensions.contains_key(LOOP_KEY) || c.extensions.contains_key(REPEAT_KEY));
    if !doc.tracks.iter().flat_map(|t| &t.playlists).any(concerned) {
        return false;
    }
    let was: HashMap<ClipId, &Clip> = before.tracks.iter().flat_map(|t| &t.playlists).flat_map(|p| &p.clips).map(|c| (c.id, c)).collect();
    let edit = Edit { before, was, now: doc, ids: doc.all_clips().map(|c| c.id).collect(), end: session_end(doc) };
    let mut changes = Vec::new();
    for (t, track) in doc.tracks.iter().enumerate() {
        for (p, pl) in track.playlists.iter().enumerate().filter(|(_, pl)| concerned(pl)) {
            let clips = edit.clips(pl);
            if clips != pl.clips || clips.iter().any(|c| edit.stale_effects(c).is_some()) {
                changes.push((t, p, clips));
            }
        }
    }
    drop(edit);
    if changes.is_empty() {
        return false;
    }
    let s = Arc::make_mut(doc);
    for (t, p, mut clips) in changes {
        let mut effects = Vec::new();
        for c in &mut clips {
            if c.id == NEW {
                c.id = s.new_clip_id();
            }
            if let Some(source) = repeats(c) {
                effects.push((source, c.id));
            }
        }
        for (source, repeat) in effects {
            let own = ClipEffects::of(s, source);
            if ClipEffects::of(s, repeat) != own {
                own.put(s, repeat);
            }
        }
        if let Some(pl) = s.tracks.get_mut(t).and_then(|t| t.playlists.get_mut(p)) {
            let kept: HashSet<ClipId> = clips.iter().map(|c| c.id).collect();
            let gone: Vec<ClipId> = pl.clips.iter().map(|c| c.id).filter(|id| !kept.contains(id)).collect();
            pl.clips = clips;
            pl.sort();
            s.edit.selected_clips.retain(|id| !gone.contains(id));
        }
    }
    true
}

/// Stands for an id still to be made.
const NEW: ClipId = ClipId(0);

struct Edit<'a> {
    before: &'a Session,
    /// The clips of `before`.
    was: HashMap<ClipId, &'a Clip>,
    now: &'a Session,
    /// The ids of all its clips.
    ids: HashSet<ClipId>,
    /// [`session_end`] of `now`.
    end: Samples,
}

impl Edit<'_> {
    /// The source of `c` when its Clip Effects differ from that source's.
    fn stale_effects(&self, c: &Clip) -> Option<ClipId> {
        repeats(c).filter(|source| ClipEffects::of(self.now, *source) != ClipEffects::of(self.now, c.id))
    }

    fn untouched(&self, c: &Clip) -> bool {
        self.was.get(&c.id).is_some_and(|was| *was == c) && ClipEffects::of(self.before, c.id) == ClipEffects::of(self.now, c.id)
    }

    /// The repeats of `source` before the edit.
    fn repeats_before(&self, source: ClipId) -> impl Iterator<Item = &Clip> {
        self.was.values().copied().filter(move |c| repeats(c) == Some(source))
    }

    /// The clips `pl` should have.
    fn clips(&self, pl: &Playlist) -> Vec<Clip> {
        // Positions as a whole mean something else: whatever moved was not moved by hand.
        let retimed = self.before.tempo != self.now.tempo || self.before.sample_rate != self.now.sample_rate;
        let mut clips = pl.clips.clone();
        let sources: Vec<&Clip> = pl.clips.iter().filter(|c| loops(c)).collect();
        // The repeat of the time before that `c` is, or is a piece of.
        let piece_of = |c: &Clip| {
            let within = |o: &&Clip| o.start <= c.start && o.end() >= c.end();
            let source = repeats(c).filter(|id| sources.iter().any(|s| s.id == *id));
            self.was.get(&c.id).copied().or_else(|| self.repeats_before(source?).find(within))
        };
        // Sources whose loop itself was set to another length: the repeats that this changed or took away were not edited.
        let set = |id: ClipId| {
            let now = sources.iter().find(|s| s.id == id);
            now.is_some_and(|s| self.was.get(&id).is_some_and(|was| was.extensions.get(LOOP_KEY) != s.extensions.get(LOOP_KEY)))
        };
        let is_repeat = |c: &Clip| {
            if repeats(c).is_some_and(set) {
                return true;
            }
            let was = piece_of(c);
            let short = was.is_none_or(|w| w.id == c.id && w.length == c.length);
            self.untouched(c) || retimed && was.is_some_and(|w| w.id == c.id) || sources.iter().any(|s| Layout::new(self.now, s).has(c, short))
        };

        // Clips the edit put in or changed. What they cover of a loop is theirs, and a loop makes way for them.
        let mut put: Vec<&Clip> = pl.clips.iter().filter(|c| repeats_nothing(c) && self.was.get(&c.id) != Some(c)).collect();
        // A copied repeat pasted elsewhere is an ordinary clip.
        let pasted: Vec<&Clip> = pl.clips.iter().filter(|c| !repeats_nothing(c) && piece_of(c).is_none() && !is_repeat(c)).collect();
        put.extend(&pasted);
        let covered = |o: &Clip| put.iter().any(|x| x.start < o.end() && x.end() > o.start);

        // Where each loop has to end, because the repeat there was edited or taken away.
        let mut cuts: HashMap<ClipId, Samples> = HashMap::new();
        let mut cut = |source: ClipId, at: Samples| {
            cuts.entry(source).and_modify(|c| *c = at.min(*c)).or_insert(at);
        };
        let mut drop: HashSet<ClipId> = HashSet::new();
        for c in pl.clips.iter().filter(|c| !repeats_nothing(c)) {
            let Some(source) = repeats(c) else { continue };
            if is_repeat(c) {
                drop.insert(c.id);
            } else if let Some(was) = piece_of(c) {
                if covered(was) {
                    drop.insert(c.id);
                } else {
                    cut(source, was.start);
                }
            }
        }
        for source in sources.iter().filter(|s| !set(s.id)) {
            for was in self.repeats_before(source.id) {
                if !self.ids.contains(&was.id) && !covered(was) {
                    cut(source.id, was.start);
                }
            }
        }

        // From the cut on, what is left of the loop stays as ordinary clips.
        for c in &mut clips {
            if let Some(at) = repeats(c).and_then(|source| cuts.get(&source))
                && self.was.get(&c.id).is_none_or(|was| was.start >= *at)
                && !self.was.get(&c.id).is_some_and(|was| covered(was))
            {
                drop.remove(&c.id);
            }
            if !repeats_nothing(c) && !drop.contains(&c.id) {
                make_ordinary(c);
            }
        }
        for c in clips.iter_mut().filter(|c| loops(c)) {
            let Some(at) = cuts.get(&c.id) else { continue };
            let from = self.was.get(&c.id).map_or(c.start, |was| was.start);
            let length = at.saturating_sub(from);
            if length <= c.length.saturating_add(ROUNDING) {
                make_ordinary(c);
            } else if limit(c).is_none_or(|l| length < l) {
                turn_on(c, Some(length));
            }
        }

        // The repeats anew, with the ids they had.
        let mut ids: HashMap<ClipId, Vec<(Samples, ClipId)>> = HashMap::new();
        for c in clips.iter().filter(|c| drop.contains(&c.id)) {
            if let Some(source) = repeats(c) {
                ids.entry(source).or_default().push((c.start, c.id));
            }
        }
        let mut made: Vec<Clip> = Vec::new();
        for source in clips.iter().filter(|c| loops(c)) {
            let (end, _) = bound(source, clips.iter().filter(|c| !drop.contains(&c.id)), self.end);
            let mut ids = ids.remove(&source.id).unwrap_or_default();
            ids.sort_unstable();
            let mut ids = ids.into_iter().map(|(_, id)| id);
            let layout = Layout::new(self.now, source);
            for k in 1..=MAX_REPEATS as i64 {
                if layout.start(k) >= end {
                    break;
                }
                let mut c = layout.repeat(k);
                if c.end() > end {
                    c.trim_end_to(end);
                }
                c.id = ids.next().unwrap_or(NEW);
                made.push(c);
            }
        }
        // In place where possible: a playlist with nothing new compares equal.
        let mut by_id: HashMap<ClipId, usize> = made.iter().enumerate().filter(|(_, c)| c.id != NEW).map(|(i, c)| (c.id, i)).collect();
        clips.retain_mut(|c| {
            if !drop.contains(&c.id) {
                return true;
            }
            match by_id.remove(&c.id).and_then(|i| made.get(i)) {
                Some(new) => {
                    *c = new.clone();
                    true
                }
                None => false,
            }
        });
        clips.extend(made.into_iter().filter(|c| c.id == NEW));
        clips
    }
}
