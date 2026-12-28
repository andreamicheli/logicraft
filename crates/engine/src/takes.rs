//! Take folders and comping.
//!
//! What a folder sounds like is ordinary clips on its track (the parts), so playback, bounce,
//! streaming, crossfades and every region edit work on them unchanged. The takes the parts are cut
//! from, and the saved comps, are kept in the session's extension data, keyed by folder id.
//!
//! A part says which folder and take it is cut from and where it sits in the folder's own time
//! (`rel`). The parts of one track that agree on folder, piece and origin (`start - rel`) are one
//! folder instance, so moving, trimming, copying and repeating them works like any region, and a
//! copy is a folder of its own. [`follow`] keeps `rel` right after edits that trim or split a part.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use soundcraft_model::{Clip, ClipContent, ClipId, Fade, FadeShape, Session, SourceId, TrackId};
use soundcraft_time::{Range, Samples};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use crate::edit::{TimeCtx, split_clip};

/// Session extension: `{"<id>": Folder}`.
pub const FOLDERS_KEY: &str = "take.folders";
/// Clip extension of a part: [`Tag`].
pub const PART_KEY: &str = "take.part";
/// The most takes one folder holds.
pub const MAX_TAKES: usize = 64;
/// The crossfade at the joins of a comp when the session sets none.
pub const DEFAULT_CROSSFADE_MS: f64 = 10.0;
/// The longest crossfade the preference takes.
pub const MAX_CROSSFADE_MS: f64 = 500.0;

/// Take colours, in order.
pub const COLOURS: [[u8; 3]; 8] =
    [[226, 122, 82], [231, 176, 66], [130, 184, 92], [76, 182, 168], [82, 150, 214], [140, 128, 214], [196, 112, 188], [214, 98, 120]];

/// Every audio source a take of any folder plays, comped in or not. These stay in the session.
pub fn sources(s: &Session) -> std::collections::BTreeSet<SourceId> {
    folders(s).values().flat_map(|f| &f.takes).flat_map(|t| &t.clips).flat_map(|c| crate::warp::sources(&c.clip)).collect()
}

/// Takes the files in `gone` out of every folder's takes.
pub fn remove_sources(s: &mut Session, gone: &std::collections::BTreeSet<SourceId>) {
    for (id, mut f) in folders(s) {
        let before = f.clone();
        for t in &mut f.takes {
            t.clips.retain(|c| c.clip.source().is_none_or(|x| !gone.contains(&x)));
        }
        if f != before {
            // Only smaller than before, so it still fits.
            let _ = store(s, id, &f);
        }
    }
}

/// Whether recording over audio makes a take folder: the session's choice, else the host's.
pub fn audio_folders(e: &crate::Engine) -> bool {
    match e.session().edit.values.get("take.audio_mode").map(|v| v.round() as i64) {
        Some(1) => true,
        Some(2) => false,
        _ => e.prefers_take_folders,
    }
}

/// What recording over MIDI does: the session's choice, else the host's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MidiMode {
    /// The clip recorded takes the place of what it covers.
    Replace,
    /// A take folder.
    Folder,
    /// The notes join the region they were played over.
    Merge,
    /// The take goes to a new track like the one recorded.
    NewTrack,
}

pub const MIDI_MODES: [(MidiMode, &str); 4] =
    [(MidiMode::Replace, "replace"), (MidiMode::Folder, "folder"), (MidiMode::Merge, "merge"), (MidiMode::NewTrack, "new_track")];

pub fn midi_mode(e: &crate::Engine) -> MidiMode {
    let chosen = e.session().edit.values.get("take.midi_mode").map(|v| v.round() as usize);
    // 0 is "not chosen"; the others count from 1 in the order of `MIDI_MODES`.
    match chosen.and_then(|i| MIDI_MODES.get(i.wrapping_sub(1))) {
        Some((mode, _)) => *mode,
        None if e.prefers_take_folders => MidiMode::Folder,
        None => MidiMode::Replace,
    }
}

/// A free name for a track that holds another take of `name`.
pub fn take_track_name(s: &Session, name: &str) -> String {
    let taken = |n: &str| s.tracks.iter().any(|t| t.name == n);
    let mut n = 2u32;
    loop {
        let candidate = format!("{name} Take {n}");
        if !taken(&candidate) || n == u32::MAX {
            return candidate;
        }
        n += 1;
    }
}

/// What a part is cut from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tag {
    pub folder: u64,
    pub take: u32,
    /// The part's start in folder time.
    pub rel: Samples,
    /// How much of its front and back is there only for a crossfade.
    #[serde(default)]
    pub lead: Samples,
    #[serde(default)]
    pub tail: Samples,
    /// Tells apart the two folders a split makes.
    #[serde(default)]
    pub piece: u32,
}

/// One clip of a take, at `rel` in folder time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TakeClip {
    pub rel: Samples,
    pub clip: Clip,
}

impl TakeClip {
    fn end(&self) -> Samples {
        self.rel.saturating_add(self.clip.length)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Take {
    /// Stays with the take; the number shown is this.
    pub id: u32,
    pub name: String,
    pub colour: [u8; 3],
    #[serde(default)]
    pub muted: bool,
    pub clips: Vec<TakeClip>,
}

impl Take {
    pub fn span(&self) -> Option<Range> {
        let start = self.clips.iter().map(|c| c.rel).min()?;
        let end = self.clips.iter().map(TakeClip::end).max()?;
        Some(Range::new(start, end))
    }
}

/// A stretch of a comp: folder time `from..to` comes from `take`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Segment {
    pub from: Samples,
    pub to: Samples,
    pub take: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedComp {
    pub name: String,
    pub segments: Vec<Segment>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Folder {
    pub name: String,
    pub takes: Vec<Take>,
    #[serde(default)]
    pub comps: Vec<SavedComp>,
    /// The saved comp last chosen or saved, empty for none.
    #[serde(default)]
    pub comp: String,
}

impl Folder {
    pub fn take(&self, id: u32) -> Option<&Take> {
        self.takes.iter().find(|t| t.id == id)
    }

    pub fn take_mut(&mut self, id: u32) -> Option<&mut Take> {
        self.takes.iter_mut().find(|t| t.id == id)
    }

    pub fn next_take(&self) -> u32 {
        self.takes.iter().map(|t| t.id).max().unwrap_or(0).saturating_add(1)
    }

    /// Adds a take made of `clips`, which stand on the timeline, with folder time 0 at `origin`.
    pub fn add_take(&mut self, clips: &[Clip], origin: Samples) -> u32 {
        let id = self.next_take();
        let colour = COLOURS.get((id as usize).saturating_sub(1) % COLOURS.len()).copied().unwrap_or([128, 128, 128]);
        let clips = clips
            .iter()
            .map(|c| {
                let mut clip = c.clone();
                clip.extensions.remove(PART_KEY);
                TakeClip { rel: c.start.saturating_sub(origin), clip }
            })
            .collect();
        self.takes.push(Take { id, name: format!("Take {id}"), colour, muted: false, clips });
        id
    }
}

pub fn folders(s: &Session) -> BTreeMap<u64, Folder> {
    let Some(map) = s.extensions.get(FOLDERS_KEY).and_then(Value::as_object) else { return BTreeMap::new() };
    map.iter().filter_map(|(k, v)| Some((k.parse().ok()?, Folder::deserialize(v).ok()?))).collect()
}

pub fn folder(s: &Session, id: u64) -> Option<Folder> {
    Folder::deserialize(s.extensions.get(FOLDERS_KEY)?.get(id.to_string())?).ok()
}

/// Stores folder `id`; refused when the session's extension data would grow past its limits.
pub fn store(s: &mut Session, id: u64, folder: &Folder) -> Result<(), String> {
    let mut map = s.extensions.get(FOLDERS_KEY).and_then(Value::as_object).cloned().unwrap_or_default();
    map.insert(id.to_string(), serde_json::to_value(folder).map_err(|e| e.to_string())?);
    let old = s.extensions.insert(FOLDERS_KEY.into(), Value::Object(map));
    if let Err(e) = s.check_extensions() {
        match old {
            Some(v) => s.extensions.insert(FOLDERS_KEY.into(), v),
            None => s.extensions.remove(FOLDERS_KEY),
        };
        return Err(format!("the takes do not fit in the session: {e}"));
    }
    Ok(())
}

pub fn new_folder_id(s: &Session) -> u64 {
    folders(s).keys().next_back().map_or(1, |k| k.saturating_add(1))
}

pub fn tag(c: &Clip) -> Option<Tag> {
    Tag::deserialize(c.extensions.get(PART_KEY)?).ok()
}

pub fn set_tag(c: &mut Clip, t: Tag) {
    c.extensions.insert(PART_KEY.into(), json!(t));
}

/// The session flag that says a folder's take lanes are open.
pub fn open_flag(folder: u64) -> String {
    format!("take.open.{folder}")
}

/// One folder on a track, as its parts make it up.
#[derive(Debug, Clone, PartialEq)]
pub struct Instance {
    pub track: TrackId,
    pub folder: u64,
    pub piece: u32,
    /// Where folder time 0 is on the timeline.
    pub origin: Samples,
    /// The parts in time order.
    pub parts: Vec<ClipId>,
    /// The time the folder covers.
    pub range: Range,
}

/// The folder instances on a track's active playlist, in time order.
pub fn instances(s: &Session, track: TrackId) -> Vec<Instance> {
    let Some(t) = s.track(track) else { return Vec::new() };
    let mut out: Vec<Instance> = Vec::new();
    for c in t.clips() {
        // A loop's repeats follow the region they repeat; they are not folders of their own.
        let Some(tag) = tag(c).filter(|_| crate::live_loop::repeats(c).is_none()) else { continue };
        let origin = c.start.saturating_sub(tag.rel);
        match out.iter_mut().find(|i| i.folder == tag.folder && i.piece == tag.piece && i.origin == origin) {
            Some(i) => {
                i.parts.push(c.id);
                i.range = Range::new(i.range.start.min(c.start), i.range.end.max(c.end()));
            }
            None => out.push(Instance { track, folder: tag.folder, piece: tag.piece, origin, parts: vec![c.id], range: c.range() }),
        }
    }
    out.sort_by_key(|i| i.range.start);
    out
}

/// The folder instance the clip `id` is a part of.
pub fn instance_of(s: &Session, id: ClipId) -> Option<Instance> {
    let (track, _) = s.find_clip(id)?;
    instances(s, track).into_iter().find(|i| i.parts.contains(&id))
}

/// `ids` with every other part of the folders among them, for edits that take a folder whole.
pub fn with_folders(s: &Session, ids: &[ClipId]) -> Vec<ClipId> {
    let mut out: Vec<ClipId> = Vec::new();
    for id in ids {
        match instance_of(s, *id) {
            Some(i) => out.extend(i.parts),
            None => out.push(*id),
        }
    }
    let mut seen = HashSet::new();
    out.retain(|id| seen.insert(*id));
    out
}

/// Repeats each of `folders`, comped from several parts, as whole copies up to `until` or the
/// next region on its track; the last is cut there. Returns the parts of the copies.
pub fn repeat_folders(s: &mut Session, folders: &[Instance], until: Samples) -> Vec<ClipId> {
    let mut made = Vec::new();
    for inst in folders {
        let len = inst.range.end.saturating_sub(inst.range.start);
        let Some(t) = s.track(inst.track) else { continue };
        let next = t.clips().iter().filter(|c| c.start >= inst.range.end).map(|c| c.start).min();
        let until = next.map_or(until, |n| n.min(until));
        let parts: Vec<Clip> = t.clips().iter().filter(|c| inst.parts.contains(&c.id)).cloned().collect();
        let mut copies = Vec::new();
        for k in 1..=crate::live_loop::MAX_REPEATS as i64 {
            let by = len.saturating_mul(k);
            if len <= 0 || inst.range.start.saturating_add(by) >= until {
                break;
            }
            for part in &parts {
                let mut c = part.clone();
                c.start = c.start.saturating_add(by);
                let Some(mut c) = slice(s, c, Range::new(0, until)) else { continue };
                c.id = s.new_clip_id();
                copies.push(c);
            }
        }
        made.extend(copies.iter().map(|c| c.id));
        if let Some(pl) = s.track_mut(inst.track).and_then(|t| t.playlist_mut()) {
            pl.clips.extend(copies);
            pl.sort();
        }
    }
    made
}

/// Makes two folders of each of `folders` (as they were before) that was cut at one of `points`.
pub fn split_folders(s: &mut Session, folders: &[Instance], points: &[Samples]) {
    let mut points = points.to_vec();
    points.sort_unstable();
    let mut piece = s.all_clips().filter_map(tag).map(|t| t.piece).max().unwrap_or(0);
    for inst in folders {
        let inside = points.iter().filter(|p| inst.range.start < **p && **p < inst.range.end);
        for at in inside {
            piece = piece.saturating_add(1);
            let Some(pl) = s.track_mut(inst.track).and_then(|t| t.playlist_mut()) else { continue };
            // Everything of the folder from the cut on, the new right halves included.
            for c in pl.clips.iter_mut().filter(|c| c.start >= *at && c.start < inst.range.end) {
                let Some(mut t) = tag(c).filter(|t| t.folder == inst.folder) else { continue };
                t.piece = piece;
                set_tag(c, t);
            }
        }
    }
}

/// The comp the parts of `inst` play now.
pub fn segments(s: &Session, inst: &Instance) -> Vec<Segment> {
    let Some(t) = s.track(inst.track) else { return Vec::new() };
    let mut out: Vec<Segment> = inst
        .parts
        .iter()
        .filter_map(|id| t.clips().iter().find(|c| c.id == *id))
        .filter_map(|c| {
            let tag = tag(c)?;
            let from = tag.rel.saturating_add(tag.lead);
            let to = tag.rel.saturating_add(c.length).saturating_sub(tag.tail);
            (to > from).then_some(Segment { from, to, take: tag.take })
        })
        .collect();
    out.sort_by_key(|g| g.from);
    join(out)
}

/// Sorted segments with neighbours of the same take made one.
fn join(segments: Vec<Segment>) -> Vec<Segment> {
    let mut out: Vec<Segment> = Vec::with_capacity(segments.len());
    for g in segments {
        match out.last_mut() {
            Some(last) if last.take == g.take && g.from <= last.to => last.to = last.to.max(g.to),
            _ => out.push(g),
        }
    }
    out
}

/// `comp` with `from..to` taken from `take` (or left silent with `None`).
pub fn paint(comp: &[Segment], from: Samples, to: Samples, take: Option<u32>) -> Vec<Segment> {
    if to <= from {
        return comp.to_vec();
    }
    let mut out = Vec::new();
    for g in comp {
        if g.from < from {
            out.push(Segment { to: g.to.min(from), ..*g });
        }
        if g.to > to {
            out.push(Segment { from: g.from.max(to), ..*g });
        }
    }
    if let Some(take) = take {
        out.push(Segment { from, to, take });
    }
    out.sort_by_key(|g| g.from);
    join(out)
}

pub fn crossfade_samples(s: &Session) -> Samples {
    let ms = s.edit.values.get("take.crossfade_ms").copied().unwrap_or(DEFAULT_CROSSFADE_MS);
    s.sample_rate.samples(ms.clamp(0.0, MAX_CROSSFADE_MS) / 1000.0)
}

/// `clip` cut to `range` of the timeline; `None` when nothing of it is inside.
pub(crate) fn slice(s: &Session, mut clip: Clip, range: Range) -> Option<Clip> {
    let t = TimeCtx::of(s);
    if range.start >= clip.end() || range.end <= clip.start || range.is_empty() {
        return None;
    }
    if range.start > clip.start {
        clip = split_clip(&clip, range.start, clip.id, t)?.1;
    }
    if range.end < clip.end() {
        clip = split_clip(&clip, range.end, clip.id, t)?.0;
    }
    Some(clip)
}

/// The parts `comp` makes of `folder`, for a folder whose time 0 is at `origin`. Ids are not yet
/// given. Where one take follows another with no gap, audio parts overlap by the crossfade.
pub fn render(s: &Session, folder: &Folder, id: u64, piece: u32, origin: Samples, comp: &[Segment]) -> Vec<Clip> {
    let xfade = crossfade_samples(s);
    // Each segment's overlap before and after its own range.
    let mut reach: Vec<(Samples, Samples)> = vec![(0, 0); comp.len()];
    let covered = |take: u32, from: Samples, to: Samples| {
        folder.take(take).is_some_and(|t| t.clips.iter().any(|c| c.clip.is_audio() && c.rel <= from && c.end() >= to))
    };
    for (i, pair) in comp.windows(2).enumerate() {
        let [a, b] = [pair[0], pair[1]];
        if a.to != b.from || a.take == b.take || xfade < 2 {
            continue;
        }
        // Half on each side, no more than half of either segment, and only where both have audio.
        let half = (xfade / 2).min((a.to - a.from) / 2).min((b.to - b.from) / 2);
        if half > 0 && covered(a.take, a.to - 1, a.to + half) && covered(b.take, b.from - half, b.from + 1) {
            if let Some(r) = reach.get_mut(i) {
                r.1 = half;
            }
            if let Some(r) = reach.get_mut(i + 1) {
                r.0 = half;
            }
        }
    }
    let mut out = Vec::new();
    for (g, (lead, tail)) in comp.iter().zip(reach) {
        // A muted take keeps its parts, silent, so that the comp stays as it is.
        let Some(take) = folder.take(g.take) else { continue };
        let want = Range::new(origin.saturating_add(g.from - lead), origin.saturating_add(g.to + tail));
        for tc in &take.clips {
            let mut clip = tc.clip.clone();
            clip.start = origin.saturating_add(tc.rel);
            let Some(mut part) = slice(s, clip, want) else { continue };
            let rel = part.start.saturating_sub(origin);
            let tag = Tag { folder: id, take: g.take, rel, lead: (g.from - rel).max(0), tail: (rel + part.length - g.to).max(0), piece };
            if tag.lead > 0 {
                part.fade_in = Fade { len: (tag.lead * 2).min(part.length), shape: FadeShape::EqualPower, curvature: 0.0 };
            }
            if tag.tail > 0 {
                part.fade_out = Fade { len: (tag.tail * 2).min(part.length), shape: FadeShape::EqualPower, curvature: 0.0 };
            }
            part.muted |= take.muted;
            set_tag(&mut part, tag);
            out.push(part);
        }
    }
    out
}

/// Replaces the parts of `inst` with those of `comp`, as `folder` (stored under the instance's id).
/// A folder other instances share is copied first, so changing one copy leaves the others.
pub fn apply(s: &mut Session, inst: &Instance, folder: &Folder, comp: &[Segment]) -> Result<Vec<ClipId>, String> {
    let shared = s
        .tracks
        .iter()
        .flat_map(|t| {
            let id = t.id;
            t.playlists.iter().flat_map(|p| &p.clips).map(move |c| (id, c))
        })
        .any(|(track, c)| tag(c).is_some_and(|x| x.folder == inst.folder && !(track == inst.track && inst.parts.contains(&c.id))));
    let id = if shared { new_folder_id(s) } else { inst.folder };
    let parts = render(s, folder, id, inst.piece, inst.origin, comp);
    if parts.is_empty() {
        return Err("no take has material there".into());
    }
    store(s, id, folder)?;
    Ok(put_parts(s, inst.track, &inst.parts, parts))
}

/// Takes `old` off the track's playlist and puts `parts` on it, with new ids.
fn put_parts(s: &mut Session, track: TrackId, old: &[ClipId], mut parts: Vec<Clip>) -> Vec<ClipId> {
    for p in &mut parts {
        p.id = s.new_clip_id();
    }
    let ids = parts.iter().map(|p| p.id).collect();
    // A looped region stays looped when its take changes and it is still one region.
    if let ([was], [now]) = (old, parts.as_mut_slice())
        && let Some(value) = s.find_clip(*was).and_then(|(_, c)| c.extensions.get(crate::live_loop::LOOP_KEY))
    {
        now.extensions.insert(crate::live_loop::LOOP_KEY.into(), value.clone());
    }
    if let Some(pl) = s.track_mut(track).and_then(|t| t.playlist_mut()) {
        pl.clips.retain(|c| !old.contains(&c.id));
        pl.clips.extend(parts);
        pl.sort();
    }
    ids
}

/// Adds recorded takes (each its clips, standing on the timeline) to `track` as a take folder, the
/// newest playing. What already lies under them becomes the first take, or, when it is a folder,
/// they join it. Returns the parts now on the track that are cut from the new takes, or `None` when
/// there is nothing to fold (one take over empty time), leaving the track as it was.
pub fn record_takes(s: &mut Session, track: TrackId, takes: &[Vec<Clip>]) -> Result<Option<Vec<ClipId>>, String> {
    let takes: Vec<&Vec<Clip>> = takes.iter().filter(|t| !t.is_empty()).collect();
    let span = |clips: &[Clip]| Some(Range::new(clips.iter().map(|c| c.start).min()?, clips.iter().map(Clip::end).max()?));
    let Some(all) = span(&takes.iter().flat_map(|t| t.iter().cloned()).collect::<Vec<_>>()) else { return Ok(None) };
    let under: Vec<ClipId> = s.track(track).map_or_else(Vec::new, |t| t.clips().iter().filter(|c| c.range().overlaps(&all)).map(|c| c.id).collect());
    let joined = instances(s, track).into_iter().find(|i| i.range.overlaps(&all));
    if under.is_empty() && takes.len() < 2 {
        return Ok(None);
    }
    let (id, mut folder, origin, piece, mut comp, old) = match &joined {
        Some(i) => {
            let folder = folder(s, i.folder).ok_or("the take folder's data is missing")?;
            (i.folder, folder, i.origin, i.piece, segments(s, i), i.parts.clone())
        }
        None => {
            let clips: Vec<Clip> =
                s.track(track).map_or_else(Vec::new, |t| t.clips().iter().filter(|c| under.contains(&c.id) && !c.is_video()).cloned().collect());
            let origin = clips.iter().map(|c| c.start).chain([all.start]).min().unwrap_or(all.start);
            let name = s.track(track).map_or_else(String::new, |t| t.name.clone());
            let mut folder = Folder { name, ..Folder::default() };
            let mut comp = Vec::new();
            if let Some(r) = span(&clips) {
                let first = folder.add_take(&clips, origin);
                comp = paint(&comp, r.start - origin, r.end - origin, Some(first));
            }
            (new_folder_id(s), folder, origin, 0, comp, clips.iter().map(|c| c.id).collect())
        }
    };
    let mut recorded = HashSet::new();
    for take in takes {
        if folder.takes.len() >= MAX_TAKES {
            return Err(format!("a folder holds at most {MAX_TAKES} takes"));
        }
        let new = folder.add_take(take, origin);
        recorded.insert(new);
        if let Some(r) = span(take) {
            comp = paint(&comp, r.start - origin, r.end - origin, Some(new));
        }
    }
    folder.comp.clear();
    let parts = render(s, &folder, id, piece, origin, &comp);
    if parts.is_empty() {
        return Ok(None);
    }
    store(s, id, &folder)?;
    let new: Vec<bool> = parts.iter().map(|p| tag(p).is_some_and(|t| recorded.contains(&t.take))).collect();
    let ids = put_parts(s, track, &old, parts);
    Ok(Some(ids.into_iter().zip(new).filter_map(|(id, new)| new.then_some(id)).collect()))
}

/// After an edit: keeps each part's place in folder time right when the edit trimmed its front or
/// split it, so it stays in its folder.
pub(crate) fn follow(before: &Session, doc: &mut Arc<Session>) {
    let tagged = |s: &Session| s.tracks.iter().flat_map(|t| &t.playlists).flat_map(|p| &p.clips).any(|c| c.extensions.contains_key(PART_KEY));
    if !tagged(doc) {
        return;
    }
    let was: HashMap<ClipId, &Clip> = before.tracks.iter().flat_map(|t| &t.playlists).flat_map(|p| &p.clips).map(|c| (c.id, c)).collect();
    let mut fixes: Vec<(ClipId, Tag)> = Vec::new();
    for c in doc.tracks.iter().flat_map(|t| &t.playlists).flat_map(|p| &p.clips) {
        let Some(now) = tag(c) else { continue };
        let moved = match was.get(&c.id) {
            // Its front was trimmed: the end stayed, the start did not.
            Some(old) if old.end() == c.end() && old.start != c.start && tag(old) == Some(now) => Some(c.start - old.start),
            Some(_) => None,
            // The back half of a split.
            None => was
                .values()
                .find(|o| {
                    tag(o).is_some_and(|t| Tag { piece: now.piece, ..t } == now) && o.start < c.start && o.end() == c.end() && same_material(o, c)
                })
                .map(|o| c.start - o.start),
        };
        if let Some(by) = moved.filter(|by| *by != 0) {
            let mut fixed = now;
            fixed.rel = now.rel.saturating_add(by);
            // The front that was there for a crossfade is gone.
            fixed.lead = (now.lead - by.max(0)).max(0);
            fixes.push((c.id, fixed));
        }
    }
    if fixes.is_empty() {
        return;
    }
    let s = Arc::make_mut(doc);
    for c in s.tracks.iter_mut().flat_map(|t| &mut t.playlists).flat_map(|p| &mut p.clips) {
        if let Some((_, t)) = fixes.iter().find(|(id, _)| *id == c.id) {
            set_tag(c, *t);
        }
    }
}

/// Whether `part` plays the same stretch of the same thing as the end of `whole`.
fn same_material(whole: &Clip, part: &Clip) -> bool {
    match (&whole.content, &part.content) {
        (ClipContent::Audio { source: a, offset: x }, ClipContent::Audio { source: b, offset: y }) => a == b && y - x == part.start - whole.start,
        (ClipContent::Midi { .. }, ClipContent::Midi { .. }) => true,
        _ => false,
    }
}
