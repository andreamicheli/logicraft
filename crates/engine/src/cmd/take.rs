//! `take.*` and `comp.*`: take folders and comping. A folder is named by any of its regions
//! (`clip`). Positions are on the timeline.

use super::{CommandSpec, always, bad, position_param, str_param};
use crate::takes::{self, Folder, Instance, SavedComp, Segment, Take};
use crate::{Engine, Result, cmd};
use serde_json::{Value, json};
use soundcraft_model::{Clip, ClipContent, ClipId, Session, TrackId};
use soundcraft_time::{Range, Samples};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(query "take.get", "Get Take Folders", [], None, "{clip? / track?} → {folders: [{track, clip, folder, name, start, end, takes, comp, comps}]}", always, get),
        cmd!(
            "comp.set",
            "Comp a Take Range",
            [],
            None,
            "{clip, take, from?, to?}: that stretch plays the take (the whole folder without `from`/`to`)",
            always,
            set
        ),
        cmd!("comp.use", "Use Take", [], None, "{clip, take}: the whole of the take plays", always, use_take),
        cmd!("comp.move_edge", "Move Comp Edge", [], None, "{clip, at, to}: moves the join or end of the comp nearest `at`", always, move_edge),
        cmd!("comp.save", "Save Comp", [], None, "{clip, name?}: keeps the comp under a name", always, save),
        cmd!("comp.select", "Choose Comp", [], None, "{clip, name}", always, select),
        cmd!("comp.rename", "Rename Comp", [], None, "{clip, name, to}", always, rename_comp),
        cmd!("comp.duplicate", "Duplicate Comp", [], None, "{clip, name, to?}", always, duplicate_comp),
        cmd!("comp.delete", "Delete Comp", [], None, "{clip, name}", always, delete_comp),
        cmd!("take.rename", "Rename Take", [], None, "{clip, take, name}", always, rename_take),
        cmd!("take.color", "Color Take", [], None, "{clip, take, color: [r, g, b]}", always, color_take),
        cmd!("take.mute", "Mute Take", [], None, "{clip, take, value?: bool}", always, mute_take),
        cmd!("take.delete", "Delete Take", [], None, "{clip, take}", always, delete_take),
        cmd!("take.move", "Move Take", [], None, "{clip, take, by}: slides the take's material, leaving the comp's edges", always, move_take),
        cmd!("take.trim", "Trim Take", [], None, "{clip, take, start?, end?}", always, trim_take),
        cmd!("take.flatten", "Flatten Take Folder", [], None, "{clip}: the comp stays as ordinary regions", always, flatten),
        cmd!(
            "take.flatten_merge",
            "Flatten and Merge",
            [],
            None,
            "{clip}: the comp becomes one region (audio is rendered to a new file)",
            always,
            flatten_merge
        ),
        cmd!(
            "take.to_track",
            "Send to New Track",
            [],
            None,
            "{clip, take?}: a copy of that take, or without `take` of the comp as it plays, on a new track → {track}",
            always,
            to_track
        ),
        cmd!("take.unpack", "Unpack Takes to New Tracks", [], None, "{clip} → {tracks}", always, unpack),
        cmd!(
            "take.pack",
            "Pack Into Take Folder",
            [],
            None,
            "{clips?}: overlapping regions of one track become takes (default: the selection)",
            always,
            pack
        ),
        cmd!(
            "take.preferences",
            "Take Recording Preferences",
            [],
            None,
            "{audio?: auto|folder|playlists, midi?: auto|replace|folder|merge|new_track, crossfade_ms?: 0..500} → the settings",
            always,
            preferences
        ),
        cmd!(view "take.open", "Show Takes", [], None, "{clip, value?: bool}: opens or closes the take lanes", always, open),
    ]
}

/// The folder instance `clip` belongs to, with its data.
fn target(e: &Engine, cmd: &str, p: &Value) -> Result<(Instance, Folder)> {
    let id = p.get("clip").and_then(Value::as_u64).ok_or_else(|| bad(cmd, "`clip` required: any region of the take folder"))?;
    let inst = takes::instance_of(e.session(), ClipId(id)).ok_or_else(|| bad(cmd, format!("clip {id} is not in a take folder")))?;
    let folder = takes::folder(e.session(), inst.folder).ok_or_else(|| bad(cmd, "the take folder's data is missing"))?;
    Ok((inst, folder))
}

fn take_id(cmd: &str, p: &Value, folder: &Folder) -> Result<u32> {
    let id = p.get("take").and_then(Value::as_u64).and_then(|v| u32::try_from(v).ok()).ok_or_else(|| bad(cmd, "`take` required"))?;
    folder.take(id).map(|t| t.id).ok_or_else(|| bad(cmd, format!("the folder has no take {id}")))
}

fn name_param<'a>(cmd: &str, p: &'a Value, key: &str) -> Result<&'a str> {
    let name = str_param(p, key).map(str::trim).filter(|n| !n.is_empty()).ok_or_else(|| bad(cmd, format!("`{key}` required")))?;
    if name.chars().count() > 100 {
        return Err(bad(cmd, "a name has at most 100 characters"));
    }
    Ok(name)
}

/// The folder's own span in folder time, within which it is comped: after a split, say, a take
/// reaching past it does not spread the folder back over its neighbour.
fn window(inst: &Instance) -> Range {
    Range::new(inst.range.start.saturating_sub(inst.origin), inst.range.end.saturating_sub(inst.origin))
}

/// Re-makes the folder's parts for `comp`.
fn apply(e: &mut Engine, cmd: &str, inst: &Instance, folder: &Folder, comp: &[Segment]) -> Result<Value> {
    let parts = takes::apply(e.session_mut(), inst, folder, comp).map_err(|m| bad(cmd, m))?;
    let s = e.session_mut();
    // The selection follows the folder to its new regions.
    if s.edit.selected_clips.iter().any(|c| inst.parts.contains(c)) {
        s.edit.selected_clips.retain(|c| !inst.parts.contains(c));
        s.edit.selected_clips.extend(parts.iter().copied());
    }
    Ok(json!({"clips": parts}))
}

fn describe(e: &Engine, inst: &Instance) -> Option<Value> {
    let s = e.session();
    let f = takes::folder(s, inst.folder)?;
    let t = |rel: Samples| inst.origin.saturating_add(rel);
    let segments = |list: &[Segment]| list.iter().map(|g| json!({"from": t(g.from), "to": t(g.to), "take": g.take})).collect::<Vec<_>>();
    let takes: Vec<Value> = f
        .takes
        .iter()
        .map(|k| {
            let span = k.span().map(|r| [t(r.start), t(r.end)]);
            json!({"take": k.id, "name": k.name, "color": k.colour, "muted": k.muted, "span": span})
        })
        .collect();
    let comps: Vec<Value> = f.comps.iter().map(|c| json!({"name": c.name, "segments": segments(&c.segments)})).collect();
    Some(json!({
        "track": inst.track, "clip": inst.parts.first(), "clips": inst.parts, "folder": inst.folder, "name": f.name,
        "start": inst.range.start, "end": inst.range.end, "takes": takes,
        "comp": {"name": f.comp, "segments": segments(&takes::segments(s, inst))}, "comps": comps,
    }))
}

fn get(e: &mut Engine, p: &Value) -> Result<Value> {
    let list: Vec<Instance> = match (p.get("clip"), p.get("track")) {
        (Some(_), _) => vec![target(e, "take.get", p)?.0],
        (None, Some(_)) => super::tracks_required(e, "take.get", p)?.into_iter().flat_map(|t| takes::instances(e.session(), t)).collect(),
        (None, None) => e.session().tracks.iter().flat_map(|t| takes::instances(e.session(), t.id)).collect(),
    };
    Ok(json!({"folders": list.iter().filter_map(|i| describe(e, i)).collect::<Vec<_>>()}))
}

fn set(e: &mut Engine, p: &Value) -> Result<Value> {
    const C: &str = "comp.set";
    let (inst, mut folder) = target(e, C, p)?;
    let take = take_id(C, p, &folder)?;
    let span = folder.take(take).and_then(takes::Take::span).ok_or_else(|| bad(C, "the take is empty"))?;
    let rel = |at: Option<Samples>, or: Samples| at.map_or(or, |a| a.saturating_sub(inst.origin));
    let from = rel(position_param(e, C, p, "from")?, span.start);
    let to = rel(position_param(e, C, p, "to")?, span.end);
    let window = window(&inst);
    let (from, to) = (from.min(to).max(span.start).max(window.start), from.max(to).min(span.end).min(window.end));
    if to <= from {
        return Err(bad(C, "the take has nothing in that range"));
    }
    let comp = takes::paint(&takes::segments(e.session(), &inst), from, to, Some(take));
    folder.comp.clear();
    apply(e, C, &inst, &folder, &comp)
}

fn use_take(e: &mut Engine, p: &Value) -> Result<Value> {
    const C: &str = "comp.use";
    let (inst, mut folder) = target(e, C, p)?;
    let take = take_id(C, p, &folder)?;
    let span = folder.take(take).and_then(takes::Take::span).ok_or_else(|| bad(C, "the take is empty"))?;
    // What the folder covers outside the take stays as it was.
    let window = window(&inst);
    let comp = takes::paint(&takes::segments(e.session(), &inst), span.start.max(window.start), span.end.min(window.end), Some(take));
    folder.comp.clear();
    apply(e, C, &inst, &folder, &comp)
}

fn move_edge(e: &mut Engine, p: &Value) -> Result<Value> {
    const C: &str = "comp.move_edge";
    let (inst, mut folder) = target(e, C, p)?;
    let at = position_param(e, C, p, "at")?.ok_or_else(|| bad(C, "`at` required"))?.saturating_sub(inst.origin);
    let to = position_param(e, C, p, "to")?.ok_or_else(|| bad(C, "`to` required"))?.saturating_sub(inst.origin);
    let mut comp = takes::segments(e.session(), &inst);
    // The edges: each segment's two ends; one shared by two segments is a join.
    let edge = comp.iter().flat_map(|g| [g.from, g.to]).min_by_key(|x| x.abs_diff(at)).ok_or_else(|| bad(C, "the comp is empty"))?;
    let span = |take: u32| folder.take(take).and_then(takes::Take::span);
    let mut low = Samples::MIN;
    let mut high = Samples::MAX;
    for g in &comp {
        let Some(s) = span(g.take) else { continue };
        // A segment keeps at least one sample, and stays within its take's material.
        if g.to == edge {
            low = low.max(g.from + 1);
            high = high.min(s.end);
        }
        if g.from == edge {
            low = low.max(s.start);
            high = high.min(g.to - 1);
        }
        // Neighbours across a gap are not run over.
        if g.to < edge {
            low = low.max(g.to);
        }
        if g.from > edge {
            high = high.min(g.from);
        }
    }
    if low > high {
        return Err(bad(C, "that edge cannot move"));
    }
    let to = to.clamp(low, high);
    for g in &mut comp {
        if g.to == edge {
            g.to = to;
        } else if g.from == edge {
            g.from = to;
        }
    }
    folder.comp.clear();
    apply(e, C, &inst, &folder, &comp)
}

fn free_name(folder: &Folder, stem: &str) -> String {
    let taken = |n: &str| folder.comps.iter().any(|c| c.name == n);
    let lettered = (b'A'..=b'Z').map(|l| format!("{stem} {}", char::from(l)));
    let numbered = (27..10_000).map(|n| format!("{stem} {n}"));
    lettered.chain(numbered).find(|n| !taken(n)).unwrap_or_else(|| stem.to_string())
}

/// Stores a changed folder whose parts stay as they are.
fn keep(e: &mut Engine, cmd: &str, inst: &Instance, folder: &Folder) -> Result<()> {
    takes::store(e.session_mut(), inst.folder, folder).map_err(|m| bad(cmd, m))
}

fn comp_at(cmd: &str, folder: &Folder, name: &str) -> Result<usize> {
    folder.comps.iter().position(|c| c.name == name).ok_or_else(|| bad(cmd, format!("no comp named `{name}`")))
}

fn save(e: &mut Engine, p: &Value) -> Result<Value> {
    const C: &str = "comp.save";
    let (inst, mut folder) = target(e, C, p)?;
    let name = match str_param(p, "name") {
        Some(_) => name_param(C, p, "name")?.to_string(),
        None => free_name(&folder, "Comp"),
    };
    let segments = takes::segments(e.session(), &inst);
    let full = folder.comps.len() >= takes::MAX_TAKES;
    match folder.comps.iter_mut().find(|c| c.name == name) {
        Some(c) => c.segments = segments,
        None if full => return Err(bad(C, "the folder holds no more comps")),
        None => folder.comps.push(SavedComp { name: name.clone(), segments }),
    }
    folder.comp.clone_from(&name);
    keep(e, C, &inst, &folder)?;
    Ok(json!({"name": name}))
}

fn select(e: &mut Engine, p: &Value) -> Result<Value> {
    const C: &str = "comp.select";
    let (inst, mut folder) = target(e, C, p)?;
    let name = name_param(C, p, "name")?;
    let comp = folder.comps.get(comp_at(C, &folder, name)?).map(|c| c.segments.clone()).unwrap_or_default();
    folder.comp = name.to_string();
    apply(e, C, &inst, &folder, &comp)
}

fn rename_comp(e: &mut Engine, p: &Value) -> Result<Value> {
    const C: &str = "comp.rename";
    let (inst, mut folder) = target(e, C, p)?;
    let (name, to) = (name_param(C, p, "name")?, name_param(C, p, "to")?);
    let i = comp_at(C, &folder, name)?;
    if folder.comps.iter().any(|c| c.name == to) {
        return Err(bad(C, format!("a comp is already named `{to}`")));
    }
    if folder.comp == name {
        folder.comp = to.to_string();
    }
    if let Some(c) = folder.comps.get_mut(i) {
        c.name = to.to_string();
    }
    keep(e, C, &inst, &folder)?;
    Ok(json!({"name": to}))
}

fn duplicate_comp(e: &mut Engine, p: &Value) -> Result<Value> {
    const C: &str = "comp.duplicate";
    let (inst, mut folder) = target(e, C, p)?;
    let name = name_param(C, p, "name")?;
    let mut copy = folder.comps.get(comp_at(C, &folder, name)?).cloned().ok_or_else(|| bad(C, "no such comp"))?;
    copy.name = match str_param(p, "to") {
        Some(_) => name_param(C, p, "to")?.to_string(),
        None => free_name(&folder, "Comp"),
    };
    if folder.comps.iter().any(|c| c.name == copy.name) || folder.comps.len() >= takes::MAX_TAKES {
        return Err(bad(C, "pick another name, or delete a comp first"));
    }
    let new = copy.name.clone();
    folder.comps.push(copy);
    keep(e, C, &inst, &folder)?;
    Ok(json!({"name": new}))
}

fn delete_comp(e: &mut Engine, p: &Value) -> Result<Value> {
    const C: &str = "comp.delete";
    let (inst, mut folder) = target(e, C, p)?;
    let name = name_param(C, p, "name")?;
    let i = comp_at(C, &folder, name)?;
    folder.comps.remove(i);
    if folder.comp == name {
        folder.comp.clear();
    }
    keep(e, C, &inst, &folder)?;
    Ok(json!({"deleted": name}))
}

fn rename_take(e: &mut Engine, p: &Value) -> Result<Value> {
    const C: &str = "take.rename";
    let (inst, mut folder) = target(e, C, p)?;
    let take = take_id(C, p, &folder)?;
    let name = name_param(C, p, "name")?.to_string();
    if let Some(t) = folder.take_mut(take) {
        t.name = name;
    }
    keep(e, C, &inst, &folder)?;
    Ok(json!({"take": take}))
}

fn color_take(e: &mut Engine, p: &Value) -> Result<Value> {
    const C: &str = "take.color";
    let (inst, mut folder) = target(e, C, p)?;
    let take = take_id(C, p, &folder)?;
    let colour: [u8; 3] = p.get("color").and_then(|v| serde_json::from_value(v.clone()).ok()).ok_or_else(|| bad(C, "`color` must be [r, g, b]"))?;
    if let Some(t) = folder.take_mut(take) {
        t.colour = colour;
    }
    keep(e, C, &inst, &folder)?;
    Ok(json!({"take": take}))
}

fn mute_take(e: &mut Engine, p: &Value) -> Result<Value> {
    const C: &str = "take.mute";
    let (inst, mut folder) = target(e, C, p)?;
    let take = take_id(C, p, &folder)?;
    let comp = takes::segments(e.session(), &inst);
    let Some(t) = folder.take_mut(take) else { return Err(bad(C, "no such take")) };
    t.muted = p.get("value").and_then(Value::as_bool).unwrap_or(!t.muted);
    let muted = t.muted;
    apply(e, C, &inst, &folder, &comp)?;
    Ok(json!({"take": take, "muted": muted}))
}

fn delete_take(e: &mut Engine, p: &Value) -> Result<Value> {
    const C: &str = "take.delete";
    let (inst, mut folder) = target(e, C, p)?;
    let take = take_id(C, p, &folder)?;
    if folder.takes.len() < 2 {
        return Err(bad(C, "a folder keeps at least one take; flatten it instead"));
    }
    let comp = takes::segments(e.session(), &inst);
    folder.takes.retain(|t| t.id != take);
    for c in &mut folder.comps {
        c.segments.retain(|g| g.take != take);
    }
    folder.comps.retain(|c| !c.segments.is_empty());
    // Where the deleted take played, the latest take with material there takes over.
    let mut next: Vec<Segment> = comp.iter().filter(|g| g.take != take).copied().collect();
    for gap in comp.iter().filter(|g| g.take == take) {
        let mut filled = Vec::new();
        for t in &folder.takes {
            let Some(span) = t.span() else { continue };
            let (from, to) = (gap.from.max(span.start), gap.to.min(span.end));
            filled = takes::paint(&filled, from, to, Some(t.id));
        }
        for g in filled {
            next = takes::paint(&next, g.from, g.to, Some(g.take));
        }
    }
    if next.is_empty() {
        // Nothing else was recorded there: the latest take plays where it has material.
        next = folder.takes.iter().rev().find_map(|t| t.span().map(|r| vec![Segment { from: r.start, to: r.end, take: t.id }])).unwrap_or_default();
    }
    apply(e, C, &inst, &folder, &next)
}

fn move_take(e: &mut Engine, p: &Value) -> Result<Value> {
    const C: &str = "take.move";
    let (inst, mut folder) = target(e, C, p)?;
    let take = take_id(C, p, &folder)?;
    let by = p.get("by").and_then(Value::as_i64).filter(|v| *v != 0).ok_or_else(|| bad(C, "`by` required, in samples"))?;
    let by = by.clamp(-super::MAX_POSITION, super::MAX_POSITION);
    let comp = takes::segments(e.session(), &inst);
    if let Some(t) = folder.take_mut(take) {
        for c in &mut t.clips {
            c.rel = c.rel.saturating_add(by).max(-inst.origin.max(0));
        }
    }
    apply(e, C, &inst, &folder, &comp)
}

fn trim_take(e: &mut Engine, p: &Value) -> Result<Value> {
    const C: &str = "take.trim";
    let (inst, mut folder) = target(e, C, p)?;
    let take = take_id(C, p, &folder)?;
    let start = position_param(e, C, p, "start")?;
    let end = position_param(e, C, p, "end")?;
    if start.is_none() && end.is_none() {
        return Err(bad(C, "`start` or `end` required"));
    }
    let comp = takes::segments(e.session(), &inst);
    let range = Range::new(start.unwrap_or(0), end.unwrap_or(super::MAX_POSITION));
    let s = e.session();
    if let Some(t) = folder.take_mut(take) {
        t.clips = t
            .clips
            .iter()
            .filter_map(|c| {
                let mut clip = c.clip.clone();
                clip.start = inst.origin.saturating_add(c.rel);
                let cut = takes::slice(s, clip, range)?;
                Some(takes::TakeClip { rel: cut.start.saturating_sub(inst.origin), clip: cut })
            })
            .collect();
        if t.clips.is_empty() {
            return Err(bad(C, "the take would be empty; delete it instead"));
        }
    }
    apply(e, C, &inst, &folder, &comp)
}

/// Makes the parts of `inst` ordinary regions.
fn dissolve(e: &mut Engine, inst: &Instance) {
    let s = e.session_mut();
    if let Some(pl) = s.track_mut(inst.track).and_then(|t| t.playlist_mut()) {
        for c in pl.clips.iter_mut().filter(|c| inst.parts.contains(&c.id)) {
            c.extensions.remove(takes::PART_KEY);
        }
    }
}

fn flatten(e: &mut Engine, p: &Value) -> Result<Value> {
    let (inst, _) = target(e, "take.flatten", p)?;
    dissolve(e, &inst);
    Ok(json!({"clips": inst.parts}))
}

fn flatten_merge(e: &mut Engine, p: &Value) -> Result<Value> {
    const C: &str = "take.flatten_merge";
    let (inst, _) = target(e, C, p)?;
    dissolve(e, &inst);
    let midi = e.session().track(inst.track).is_some_and(|t| t.kind.is_midi());
    let merged = if midi {
        crate::edit::consolidate_midi(e.session_mut(), inst.track, inst.range)
    } else {
        crate::io::consolidate(e, C, inst.track, inst.range)?
    };
    if !merged {
        return Err(bad(C, "these regions cannot be merged"));
    }
    let clip = e.session().track(inst.track).and_then(|t| t.clips().iter().find(|c| c.range() == inst.range)).map(|c| c.id);
    Ok(json!({"clip": clip}))
}

fn unpack(e: &mut Engine, p: &Value) -> Result<Value> {
    const C: &str = "take.unpack";
    let (inst, folder) = target(e, C, p)?;
    let mut made = Vec::new();
    for (n, take) in folder.takes.iter().enumerate() {
        made.push(new_take_track(e.session_mut(), C, &inst, n, take_clips(&inst, take))?);
    }
    Ok(json!({"tracks": made}))
}

fn to_track(e: &mut Engine, p: &Value) -> Result<Value> {
    const C: &str = "take.to_track";
    let (inst, folder) = target(e, C, p)?;
    let clips = if p.get("take").is_some() {
        let id = take_id(C, p, &folder)?;
        folder.take(id).map(|t| take_clips(&inst, t)).unwrap_or_default()
    } else {
        // The track's own regions of the folder are the comp.
        let track = e.session().track(inst.track).ok_or_else(|| bad(C, "the track is gone"))?;
        let mut comp: Vec<Clip> = track.clips().iter().filter(|c| inst.parts.contains(&c.id)).cloned().collect();
        for c in &mut comp {
            c.extensions.remove(takes::PART_KEY);
        }
        comp
    };
    Ok(json!({"track": new_take_track(e.session_mut(), C, &inst, 0, clips)?}))
}

/// The regions of `take` where the folder stands.
fn take_clips(inst: &Instance, take: &Take) -> Vec<Clip> {
    take.clips
        .iter()
        .map(|c| {
            let mut clip = c.clip.clone();
            clip.start = inst.origin.saturating_add(c.rel).max(0);
            clip
        })
        .collect()
}

/// A track like the folder's, `below` places under it, that holds copies of `clips`.
fn new_take_track(s: &mut Session, cmd: &str, inst: &Instance, below: usize, mut clips: Vec<Clip>) -> Result<TrackId> {
    let at = s.tracks.iter().position(|t| t.id == inst.track).ok_or_else(|| bad(cmd, "the track is gone"))?;
    let mut track = s.tracks.get(at).cloned().ok_or_else(|| bad(cmd, "the track is gone"))?;
    for clip in &mut clips {
        clip.id = s.new_clip_id();
    }
    track.id = TrackId(s.alloc());
    track.name = takes::take_track_name(s, &track.name);
    track.playlists = vec![soundcraft_model::Playlist { name: track.name.clone(), clips }];
    track.active_playlist = 0;
    track.automation.clear();
    track.mixer.record_arm = false;
    let id = track.id;
    s.tracks.insert((at + 1 + below).min(s.tracks.len()), track);
    Ok(id)
}

fn pack(e: &mut Engine, p: &Value) -> Result<Value> {
    const C: &str = "take.pack";
    let ids: Vec<ClipId> = match p.get("clips") {
        Some(v) => v
            .as_array()
            .and_then(|a| a.iter().map(|x| x.as_u64().map(ClipId)).collect::<Option<_>>())
            .ok_or_else(|| bad(C, "`clips` must be a list of clip ids"))?,
        None => e.session().edit.selected_clips.clone(),
    };
    let s = e.session();
    let mut clips: Vec<(TrackId, Clip)> = Vec::new();
    for id in &ids {
        let (track, c) = s.find_clip(*id).ok_or_else(|| bad(C, format!("no clip with id {}", id.0)))?;
        if matches!(c.content, ClipContent::Video { .. }) || c.edit_locked || c.time_locked {
            return Err(bad(C, "video and locked regions cannot be packed"));
        }
        if takes::tag(c).is_some() {
            return Err(bad(C, "a region is already in a take folder"));
        }
        clips.push((track, c.clone()));
    }
    let track = clips.first().map(|c| c.0).ok_or_else(|| bad(C, "no regions: pass `clips` or select some"))?;
    if clips.len() < 2 || clips.iter().any(|c| c.0 != track) {
        return Err(bad(C, "pick two or more regions of one track"));
    }
    // Regions that don't overlap share a take; a later start goes to a later take.
    clips.sort_by_key(|c| (c.1.start, c.1.id.0));
    let mut layers: Vec<Vec<Clip>> = Vec::new();
    for (_, c) in clips {
        match layers.iter_mut().find(|l| l.last().is_some_and(|x| x.end() <= c.start)) {
            Some(layer) => layer.push(c),
            None => layers.push(vec![c]),
        }
    }
    if layers.len() > takes::MAX_TAKES {
        return Err(bad(C, format!("a folder holds at most {} takes", takes::MAX_TAKES)));
    }
    let s = e.session_mut();
    if let Some(pl) = s.track_mut(track).and_then(|t| t.playlist_mut()) {
        pl.clips.retain(|c| !ids.contains(&c.id));
    }
    let origin = layers.iter().flatten().map(|c| c.start).min().unwrap_or(0);
    let name = s.track(track).map_or_else(String::new, |t| t.name.clone());
    let mut folder = Folder { name, ..Folder::default() };
    let mut comp = Vec::new();
    for layer in &layers {
        let take = folder.add_take(layer, origin);
        for c in layer {
            comp = takes::paint(&comp, c.start - origin, c.end() - origin, Some(take));
        }
    }
    let id = takes::new_folder_id(s);
    let inst = Instance { track, folder: id, piece: 0, origin, parts: Vec::new(), range: Range::new(origin, origin) };
    let parts = takes::apply(s, &inst, &folder, &comp).map_err(|m| bad(C, m))?;
    s.edit.selected_clips.clone_from(&parts);
    Ok(json!({"folder": id, "clips": parts}))
}

fn preferences(e: &mut Engine, p: &Value) -> Result<Value> {
    const C: &str = "take.preferences";
    const AUDIO: [&str; 3] = ["auto", "folder", "playlists"];
    let index = |key: &str, all: &[&str]| -> Result<Option<usize>> {
        let Some(v) = p.get(key) else { return Ok(None) };
        let i = v.as_str().and_then(|v| all.iter().position(|a| *a == v));
        i.map(Some).ok_or_else(|| bad(C, format!("`{key}` must be one of {}", all.join(", "))))
    };
    let midi: Vec<&str> = std::iter::once("auto").chain(takes::MIDI_MODES.iter().map(|m| m.1)).collect();
    let (audio_mode, midi_mode) = (index("audio", &AUDIO)?, index("midi", &midi)?);
    let fade = match p.get("crossfade_ms") {
        Some(v) => Some(v.as_f64().filter(|v| (0.0..=takes::MAX_CROSSFADE_MS).contains(v)).ok_or_else(|| bad(C, "`crossfade_ms` must be 0 to 500"))?),
        None => None,
    };
    let values = &mut e.session_mut().edit.values;
    for (key, value) in
        [("take.audio_mode", audio_mode.map(|i| i as f64)), ("take.midi_mode", midi_mode.map(|i| i as f64)), ("take.crossfade_ms", fade)]
    {
        if let Some(v) = value {
            values.insert(key.to_string(), v);
        }
    }
    let read = |key: &str| values.get(key).map(|v| v.round().max(0.0) as usize).unwrap_or(0);
    Ok(json!({
        "audio": AUDIO.get(read("take.audio_mode")),
        "midi": midi.get(read("take.midi_mode")),
        "crossfade_ms": values.get("take.crossfade_ms").copied().unwrap_or(takes::DEFAULT_CROSSFADE_MS),
    }))
}

fn open(e: &mut Engine, p: &Value) -> Result<Value> {
    let (inst, _) = target(e, "take.open", p)?;
    let flag = takes::open_flag(inst.folder);
    let on = p.get("value").and_then(Value::as_bool).unwrap_or(!e.session().edit.flag(&flag));
    e.session_mut().edit.set_flag(&flag, on);
    Ok(json!({"open": on}))
}

#[cfg(test)]
mod tests;
