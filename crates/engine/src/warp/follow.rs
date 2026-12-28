//! Keeps warped regions in step with every edit.

use super::render::Job;
use super::stock::{Made, Missing, Stock, Task};
use super::{Clock, KEY, Layout, Place, Rendered, SAME, TRACK_KEY, TRANSIENTS_KEY, WarpClip, algorithm_of, set_transients, transients};
use soundcraft_dsp::tune::Note;
use soundcraft_dsp::warp::{Algorithm, Pin, WarpMap};
use soundcraft_mix::RegionParams;
use soundcraft_model::{Clip, ClipContent, ClipId, FileFormat, GRID_CELL_KEY, Session, SourceAudio, SourceId, Track};
use soundcraft_time::Samples;
use std::collections::{BTreeSet, HashMap};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

/// Files longer than this are rendered around the region only.
const WHOLE_SECONDS: f64 = 600.0;
/// How much of the file before and after the region is rendered then, to trim into.
const HANDLE_SECONDS: f64 = 30.0;

/// Brings the warped regions of `doc` up to date after the edit that made it from `before`, in that same document.
/// Returns what the user should know: regions that could not be made. Where `stock` came to want anything, `doc` is not
/// up to date and this is to be done over when that is made.
pub(crate) fn follow(before: &Session, doc: &mut Arc<Session>, stock: &mut Stock) -> Vec<String> {
    let concerned = |s: &Session| {
        s.tracks.iter().any(|t| {
            t.extensions.contains_key(TRACK_KEY)
                || t.playlists.iter().flat_map(|p| &p.clips).any(|c| c.extensions.contains_key(KEY) || c.is_audio() && algorithm_of(t, c).is_some())
        })
    };
    if !concerned(doc) {
        return Vec::new();
    }
    let edit = Edit::new(before, doc);
    let todo: Vec<(usize, usize, usize)> = edit.stale(doc);
    let mut problems = Vec::new();
    if !todo.is_empty() {
        let s = Arc::make_mut(doc);
        let mut done: Vec<ClipId> = Vec::new();
        for (t, p, i) in todo {
            let Some((track, c)) = at(s, (t, p, i)).map(|(t, c)| (algorithm_of(t, c), c.clone())) else { continue };
            match edit.updated(s, &c, track, stock) {
                Ok(Some(new)) => {
                    if let Some(c) = clip_at(s, (t, p, i)) {
                        done.push(c.id);
                        *c = new;
                    }
                }
                Ok(None) => {}
                Err(Missing::Listed) => {}
                Err(Missing::Failed(why)) => problems.push(format!("“{}” plays without Warp's latest changes: {why}", c.name)),
            }
        }
        edit.settle(s, &done);
    }
    forget_unused(before, doc);
    problems
}

fn at(s: &Session, (t, p, i): (usize, usize, usize)) -> Option<(&Track, &Clip)> {
    let t = s.tracks.get(t)?;
    Some((t, t.playlists.get(p)?.clips.get(i)?))
}

fn clip_at(s: &mut Session, (t, p, i): (usize, usize, usize)) -> Option<&mut Clip> {
    s.tracks.get_mut(t)?.playlists.get_mut(p)?.clips.get_mut(i)
}

/// The clock of the timeline and that of the cells of the Clip Grid ([`Clock::of`]).
struct Clocks {
    line: Clock,
    cells: Clock,
}

impl Clocks {
    fn new(s: &Session) -> Clocks {
        let line = Clock::new(s);
        Clocks { cells: line.start(), line }
    }

    fn of(&self, c: &Clip) -> &Clock {
        if c.extensions.contains_key(GRID_CELL_KEY) { &self.cells } else { &self.line }
    }
}

struct Edit {
    /// The clips before the edit, and whether their track warps them, with what.
    was: HashMap<ClipId, (Clip, Option<Algorithm>)>,
    old: Clocks,
    now: Clocks,
    retimed: bool,
    transients_changed: bool,
}

impl Edit {
    fn new(before: &Session, doc: &Session) -> Edit {
        let was =
            before.tracks.iter().flat_map(|t| t.playlists.iter().flat_map(|p| &p.clips).map(|c| (c.id, (c.clone(), algorithm_of(t, c))))).collect();
        Edit {
            was,
            old: Clocks::new(before),
            now: Clocks::new(doc),
            retimed: before.tempo.tempos() != doc.tempo.tempos() || before.sample_rate != doc.sample_rate,
            transients_changed: before.extensions.get(TRANSIENTS_KEY) != doc.extensions.get(TRANSIENTS_KEY),
        }
    }

    /// The clips that the edit may have left out of step: track, playlist and place on it.
    fn stale(&self, s: &Session) -> Vec<(usize, usize, usize)> {
        let ids: BTreeSet<ClipId> = s.all_clips().map(|c| c.id).collect();
        let mut out = Vec::new();
        for (t, track) in s.tracks.iter().enumerate() {
            for (p, pl) in track.playlists.iter().enumerate() {
                for (i, c) in pl.clips.iter().enumerate() {
                    let now = algorithm_of(track, c);
                    if !c.is_audio() || now.is_none() && !c.extensions.contains_key(KEY) {
                        continue;
                    }
                    if super::in_folder(c) {
                        continue;
                    }
                    // The repeats of a loop are made anew from the region that loops.
                    if crate::live_loop::repeats(c).is_some_and(|id| ids.contains(&id)) {
                        continue;
                    }
                    let same = self.was.get(&c.id).is_some_and(|(was, alg)| was == c && *alg == now);
                    if !same || self.retimed || self.transients_changed {
                        out.push((t, p, i));
                    }
                }
            }
        }
        out
    }

    /// `c` as it should be, `None` when it is.
    fn updated(&self, s: &mut Session, c: &Clip, track: Option<Algorithm>, stock: &mut Stock) -> Result<Option<Clip>, Missing> {
        let mut new = c.clone();
        let (old, now) = (self.old.of(c), self.now.of(c));
        let carried = self.retimed && track.is_some() && self.was.get(&c.id).is_some_and(|(was, _)| was.start == c.start);
        if carried {
            new.start = now.sample_at(old.tick_at(c.start as f64)).round() as Samples;
        }
        let kept = WarpClip::of(s, c);
        if kept.is_none() {
            // Another process replaced the audio: what the markers were on is gone.
            new.extensions.remove(KEY);
        }
        let Some(mut w) = kept.or_else(|| track.and_then(|_| WarpClip::new(s, &new, now))) else {
            return Ok((new != *c).then_some(new));
        };
        let source = SourceId(w.source);
        let wanted = track.filter(|_| !w.off);
        // A cell that plays its file as it is becomes one at once: they are looked for when it is stretched.
        let at_once = || {
            let (from, to) = w.shown(c);
            let layout = Layout::with(s, &new, &w, now.clone(), (from, to), None);
            c.extensions.contains_key(GRID_CELL_KEY)
                && RegionParams::of(&c.extensions).grid == 0
                && layout.plain(&layout.map(0.0, w.frames as f64, new.start as f64))
        };
        if wanted.is_some() && transients(s, w.source).is_none() && !at_once() {
            let audio = audio_of(s, source)?;
            if let Made::Transients(found) = stock.get(Task::Transients { audio, rate: s.sample_rate, sensitivity: 0.5 })? {
                set_transients(s, w.source, Some(found));
            }
        }
        let (from, to) = w.shown(c);
        let clock = if carried { old } else { now };
        let ticks = clock.tick_at(c.end() as f64) - clock.tick_at(c.start as f64);
        let end = w.plays_render(c).then(|| now.tick_at(new.start as f64) + ticks);
        let layout = Layout::with(s, &new, &w, now.clone(), (from, to), end);
        let plain = |w: &mut WarpClip| {
            w.render = None;
            let offset = from.round().max(0.0) as Samples;
            (source, offset, (to.round() as Samples - offset).max(1), None)
        };
        let (plays, offset, length, map) = match wanted {
            None => plain(&mut w),
            Some(algorithm) => {
                let frames = w.frames as f64;
                let sr = s.sample_rate.as_f64();
                let span = if frames <= WHOLE_SECONDS * sr {
                    (0.0, frames)
                } else {
                    ((from - HANDLE_SECONDS * sr).max(0.0).floor(), (to + HANDLE_SECONDS * sr).min(frames).ceil())
                };
                let map = layout.map(span.0, span.1, new.start as f64);
                let tuned = w.notes.iter().any(|n| !n.plain());
                if layout.plain(&map) && !tuned {
                    plain(&mut w)
                } else {
                    let algorithm = Known {
                        algorithm,
                        attacks: digest(&transients(s, w.source).unwrap_or_default()),
                        notes: if tuned { stamp(&w.notes) } else { 0 },
                    };
                    let rendered = rendered(s, &c.name, &mut w, (algorithm, &map), stock)?;
                    let map = rendered.map();
                    let offset = map.out_at(from).round().max(0.0) as Samples;
                    (SourceId(rendered.source), offset, (map.out_at(to).round() as Samples - offset).max(1), Some(map))
                }
            }
        };
        // What is set at a place in the region stays with the audio there.
        let was = WarpClip::of(s, c);
        let before = was.as_ref().and_then(|w| w.render.as_ref()).filter(|r| c.source() == Some(SourceId(r.source))).map(Rendered::map);
        let old_offset = c.source_offset();
        let place = |rel: Samples| {
            let x = old_offset.saturating_add(rel) as f64;
            let src = before.as_ref().map_or(x, |m| m.src_at(x));
            (map.as_ref().map_or(src, |m| m.out_at(src)) - offset as f64).round() as Samples
        };
        if before != map {
            new.gain_env.iter_mut().for_each(|p| p.0 = place(p.0));
            if c.sync_point != 0 {
                new.sync_point = place(c.sync_point);
            }
        }
        new.content = ClipContent::Audio { source: plays, offset };
        new.length = length;
        new.clamp_fades();
        w.place = Some(Place { offset, length, from, to });
        w.write(&mut new);
        // Where only the note of what is shown would differ, both halves of a split keep the same data: they can be
        // healed.
        let mut same = new.clone();
        same.extensions.clone_from(&c.extensions);
        if same == *c && was.is_some_and(|was| WarpClip { place: None, ..was } == WarpClip { place: None, ..w }) {
            return Ok(None);
        }
        Ok((new != *c).then_some(new))
    }

    /// Puts the clips in order again. One that became longer and would now cover its neighbour ends where that begins.
    fn settle(&self, s: &mut Session, changed: &[ClipId]) {
        for pl in s.tracks.iter_mut().flat_map(|t| &mut t.playlists) {
            if !pl.clips.iter().any(|c| changed.contains(&c.id)) {
                continue;
            }
            pl.sort();
            let starts: Vec<(ClipId, Samples)> = pl.clips.iter().map(|c| (c.id, c.start)).collect();
            for c in pl.clips.iter_mut().filter(|c| changed.contains(&c.id)) {
                let next = starts.iter().filter(|(id, at)| *id != c.id && *at > c.start && *at < c.end()).min_by_key(|(_, at)| *at);
                let Some((id, at)) = next else { continue };
                let apart = |(a, _): &(Clip, _), (b, _): &(Clip, _)| a.end() <= b.start;
                if self.was.get(&c.id).zip(self.was.get(id)).is_none_or(|(a, b)| apart(a, b)) {
                    c.trim_end_to(*at);
                }
            }
        }
    }
}

pub(super) fn audio_of(s: &Session, source: SourceId) -> Result<Arc<SourceAudio>, Missing> {
    s.pool.get(source).cloned().ok_or_else(|| Missing::Failed("its audio file is missing".into()))
}

/// The file that plays `map`: the one there is when it does, or a new one.
fn rendered(s: &mut Session, name: &str, w: &mut WarpClip, (now, map): (Known, &WarpMap), stock: &mut Stock) -> Result<Rendered, Missing> {
    if let Some(r) = &w.render
        && (r.algorithm, r.attacks, r.notes) == (now.algorithm, now.attacks, now.notes)
        && s.source(SourceId(r.source)).is_some()
        && alike(&r.map(), map)
    {
        return Ok(r.clone());
    }
    let shift = map.pins().first().map_or(0.0, |p| (-p.out).round());
    let map = WarpMap::new(map.pins().iter().map(|p| Pin { src: p.src, out: p.out + shift }));
    let end = map.pins().last().map_or(0.0, |p| p.out);
    let job = Job {
        audio: audio_of(s, SourceId(w.source))?,
        rate: s.sample_rate,
        attacks: transients(s, w.source).unwrap_or_default(),
        algorithm: now.algorithm,
        notes: if now.notes == 0 { Vec::new() } else { w.notes.clone() },
        len: end.round().max(1.0) as usize,
        map,
    };
    let pins = job.map.pins().iter().map(|p| (p.src, p.out)).collect();
    let Made::Audio(audio) = stock.get(Task::Render(job))? else { return Err(Missing::Failed("it could not be rendered".into())) };
    let source = crate::io::add_source(s, &format!("{name}-Warp"), audio, None, FileFormat::Wav);
    let r = Rendered { source: source.0, algorithm: now.algorithm, attacks: now.attacks, notes: now.notes, map: pins };
    w.render = Some(r.clone());
    Ok(r)
}

/// What a rendered file was made with, besides its map.
struct Known {
    algorithm: Algorithm,
    attacks: u64,
    notes: u64,
}

/// Stands for notes, never 0.
fn stamp(notes: &[Note]) -> u64 {
    let mut h = std::hash::DefaultHasher::new();
    format!("{notes:?}").hash(&mut h);
    (h.finish() >> 12).max(1)
}

fn digest(list: &[usize]) -> u64 {
    let mut h = std::hash::DefaultHasher::new();
    list.hash(&mut h);
    // JSON readers may hold numbers as doubles.
    h.finish() >> 12
}

/// Whether two maps play the same, one maybe shifted against the other.
fn alike(a: &WarpMap, b: &WarpMap) -> bool {
    let (Some(a0), Some(b0), Some(a1), Some(b1)) = (a.pins().first(), b.pins().first(), a.pins().last(), b.pins().last()) else { return false };
    let shift = b0.out - a0.out;
    (a0.src - b0.src).abs() < 0.5
        && (a1.src - b1.src).abs() < 0.5
        && a.pins().iter().all(|p| (b.out_at(p.src) - p.out - shift).abs() < SAME)
        && b.pins().iter().all(|p| (a.out_at(p.src) + shift - p.out).abs() < SAME)
}

/// Lets go of rendered files that no region plays any more, and of the transients of files that are gone. Undo has them.
fn forget_unused(before: &Session, doc: &mut Arc<Session>) {
    let made = |s: &Session| -> BTreeSet<SourceId> {
        s.all_clips().filter_map(|c| c.extensions.get(KEY)?.get("render")?.get("source")?.as_u64()).map(SourceId).collect()
    };
    let used: BTreeSet<SourceId> = doc.all_clips().filter_map(Clip::source).chain(made(doc)).collect();
    let gone: Vec<SourceId> = made(before).into_iter().filter(|id| !used.contains(id) && doc.source(*id).is_some()).collect();
    let stray = doc.extensions.get(TRANSIENTS_KEY).and_then(|v| v.as_object()).into_iter().flatten();
    let stray: Vec<u64> = stray.filter_map(|(k, _)| k.parse().ok()).filter(|id| doc.source(SourceId(*id)).is_none()).collect();
    // A take that isn't in the comp plays it, too.
    let takes = if gone.is_empty() { BTreeSet::new() } else { crate::takes::sources(doc) };
    let gone: Vec<SourceId> = gone.into_iter().filter(|id| !takes.contains(id)).collect();
    if gone.is_empty() && stray.is_empty() {
        return;
    }
    let s = Arc::make_mut(doc);
    for id in &gone {
        s.pool.discard(*id);
    }
    s.sources.retain(|src| !gone.contains(&src.id));
    s.edit.selected_sources.retain(|id| !gone.contains(id));
    for id in stray {
        set_transients(s, id, None);
    }
}
