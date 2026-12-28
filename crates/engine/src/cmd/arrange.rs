//! Commands of the tracks area: what its gestures and keys do to regions. See [`crate::arrange`].
use super::edit::{consolidate, heal, select_clip_ids};
use super::mix::{check_instrument_lane, parsed_lane, resolve_automation_lanes, validate_automation_lanes};
use super::{CommandSpec, always, bad, bool_or, clip_ids_param, flag_param, position_param, str_param, track_param, tracks_required};
use crate::arrange::{self as ops, DragMode, Move, Pick, Resize};
use crate::{Engine, Result, cmd};
use serde_json::{Value, json};
use soundcraft_model::{AutomationPoint, ClipId, FadeShape, TrackId};
use soundcraft_time::{GridValue, NoteValue, Range, Samples};
use std::collections::HashSet;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "arrange.move",
            "Move Regions",
            [],
            None,
            "{clips?: [id] (default: the selected ones), by: samples, from?: track, to?: track (the others keep their distance from it), clip?: id (the one that goes exactly `by`), copy?: bool, start?/end?: positions (only the part between them moves, cut out first), mode?: overlap|no_overlap|x_fade|shuffle_right|shuffle_left (default: the session's)} → {clips}. What stays on the track is shortened, crossfaded or moved over as the drag mode says",
            always,
            move_regions
        ),
        cmd!(
            "arrange.nudge",
            "Nudge Regions",
            [],
            None,
            "{clips?: [id], direction: 1|-1, step?: nudge (default)|tick|sample|division|beat|bar} — moves regions by one step, in the session's drag mode",
            always,
            nudge
        ),
        cmd!(
            "arrange.resize",
            "Resize Regions",
            [],
            None,
            "{clip: id, clips?: [id] (their edges go as far), edge: start|end, to: position, same_length?: bool (all get the length of `clip`), mode?: as arrange.move} → {start, end}",
            always,
            resize
        ),
        cmd!(
            "arrange.stretch",
            "Stretch Regions",
            [],
            None,
            "{clip: id, clips?: [id] (stretched as much), edge: start|end, to: position, mode?: as arrange.move} — makes regions longer or shorter with all that is in them: audio by the track's Warp algorithm, which it turns on, with the pitch kept (but for `speed`), notes by their place and length. Audio goes from a quarter to four times its recorded length — {start, end, ratio}",
            always,
            stretch
        ),
        cmd!(
            "arrange.junction",
            "Move Junction",
            [],
            None,
            "{left: id, right: id, to: position} — moves the edge two regions share: the left one ends and the right one starts there",
            always,
            junction
        ),
        cmd!(
            "arrange.split",
            "Split Regions",
            [],
            None,
            "{clips?: [id], at?: position (default: the edit cursor), end?: position (a second cut), repeat?: bool (goes on cutting pieces as long as the first one)} → {splits}",
            always,
            split
        ),
        cmd!(
            "arrange.delete",
            "Delete Regions",
            [],
            None,
            "{clips?: [id], mode?: as arrange.move} — deletes regions; in a shuffle mode the rest of the track closes the gap",
            always,
            delete
        ),
        cmd!(
            "arrange.join",
            "Join Regions",
            [],
            None,
            "{clips?: [id]} — makes one region of the regions of each track: pieces of one recording are put back together, others are rendered to a new file. Refused when another region lies between them",
            always,
            join
        ),
        cmd!(
            "arrange.fade",
            "Fade Regions",
            [],
            None,
            "{clips?: [id], side: in|out, length: samples (0 removes the fade), curvature?: -1..1} → {faded}; audio regions only",
            always,
            fade
        ),
        cmd!(
            "arrange.crossfade",
            "Crossfade Regions",
            [],
            None,
            "{left: id, right: id, start: position, end: position} — two audio regions beside each other overlap from start to end and crossfade there, as far as their files go",
            always,
            crossfade
        ),
        cmd!(
            "arrange.loop",
            "Loop Regions",
            [],
            None,
            "{clip?: id, clips?: [id], until?: position} — repeats regions up to `until`, or to the next region on the track; a position at or before a region's end takes its loops away. Without `until`, looped regions stop looping and others loop up to the next region or the end of the session",
            always,
            loop_regions
        ),
        cmd!(
            "arrange.remove_overlaps",
            "Remove Overlaps",
            [],
            None,
            "{clips?: [id]} → {changed} — the earlier of two overlapping regions ends where the later one starts",
            always,
            |e, p| {
                let ids = targets(e, p, "arrange.remove_overlaps")?;
                Ok(json!({"changed": ops::remove_overlaps(e.session_mut(), &ids)}))
            }
        ),
        cmd!(
            "arrange.close_gaps",
            "Extend Regions to the Next",
            [],
            None,
            "{clips?: [id]} → {changed} — lengthens each region up to the next one on its track, as far as its material goes",
            always,
            |e, p| {
                let ids = targets(e, p, "arrange.close_gaps")?;
                Ok(json!({"changed": ops::close_gaps(e.session_mut(), &ids)}))
            }
        ),
        cmd!(noundo
            "arrange.select",
            "Select Regions",
            [],
            None,
            "{what: next|previous|following|following_on_track|in_cycle|muted|overlapped|empty|same_colour|invert|none, add?: bool} → {clips}",
            always,
            select
        ),
        cmd!(noundo
            "arrange.drag_mode",
            "Drag Mode",
            [],
            None,
            "{mode?: overlap|no_overlap|x_fade|shuffle_right|shuffle_left} → {mode} — what happens where a moved or resized region meets others",
            always,
            drag_mode
        ),
        cmd!(
            "arrange.automation",
            "Shape Automation",
            [],
            None,
            "{track, param?: as automation.set_point (default volume), start: position, end: position, points: [[position, value]]} — puts the points in the place of those from start to end, both included",
            always,
            shape
        ),
        cmd!(noundo
            "arrange.automation_lane",
            "Automation Lane",
            [],
            None,
            "{track, param: as automation.set_point, open?: bool (default: the other way)} → {lanes} — shows one more automation lane under the track",
            always,
            automation_lane
        ),
    ]
}

fn targets(e: &Engine, p: &Value, cmd: &str) -> Result<Vec<ClipId>> {
    let ids: Vec<ClipId> = clip_ids_param(e, p).into_iter().filter(|id| e.session().find_clip(*id).is_some()).collect();
    if ids.is_empty() { Err(bad(cmd, "no regions: pass `clips` or select regions")) } else { Ok(ids) }
}

fn mode_param(e: &Engine, p: &Value, cmd: &str) -> Result<DragMode> {
    match p.get("mode") {
        None => Ok(DragMode::of(e.session())),
        Some(v) => v.as_str().and_then(DragMode::parse).ok_or_else(|| bad(cmd, format!("unknown drag mode {v}"))),
    }
}

fn required(e: &Engine, p: &Value, cmd: &str, key: &str) -> Result<Samples> {
    position_param(e, cmd, p, key)?.ok_or_else(|| bad(cmd, format!("`{key}` required")))
}

fn region(p: &Value, cmd: &str, key: &str) -> Result<ClipId> {
    p.get(key).and_then(Value::as_u64).map(ClipId).ok_or_else(|| bad(cmd, format!("`{key}`: a region's id is required")))
}

/// Selects `ids`, keeping the tracks that are selected where a region isn't.
fn choose(e: &mut Engine, ids: Vec<ClipId>) {
    let mut ed = e.session().edit.clone();
    select_clip_ids(e.session(), &mut ed, ids);
    if ed.link_timeline_edit {
        ed.timeline_selection = ed.selection;
    }
    if ed != e.session().edit {
        e.session_mut().edit = ed;
    }
}

fn move_regions(e: &mut Engine, p: &Value) -> Result<Value> {
    const ID: &str = "arrange.move";
    // A take folder moves as one region.
    let mut clips = crate::takes::with_folders(e.session(), &targets(e, p, ID)?);
    let by = required(e, p, ID, "by")?;
    let copy = flag_param(p, ID, "copy")?;
    let mode = mode_param(e, p, ID)?;
    let track = track_param(e, ID, p, "from")?.zip(track_param(e, ID, p, "to")?);
    let mut anchor = p.get("clip").and_then(Value::as_u64).map(ClipId);
    let part = position_param(e, ID, p, "start")?.zip(position_param(e, ID, p, "end")?);
    if by == 0 && track.is_none_or(|(a, b)| a == b) {
        return Ok(json!({"clips": clips}));
    }
    let s = e.session_mut();
    if let Some((a, b)) = part {
        clips = ops::cut_out(s, &clips, Range::new(a, b));
        anchor = None;
    }
    let landed = ops::move_regions(s, &Move { clips, by, track, anchor, copy, mode }).map_err(|why| bad(ID, why))?;
    choose(e, landed.clone());
    Ok(json!({"clips": landed}))
}

fn nudge(e: &mut Engine, p: &Value) -> Result<Value> {
    const ID: &str = "arrange.nudge";
    let clips = crate::takes::with_folders(e.session(), &targets(e, p, ID)?);
    let forward = super::i64_or(p, "direction", 1) >= 0;
    let s = e.session();
    let start = clips.iter().filter_map(|id| s.find_clip(*id)).map(|(_, c)| c.start).min().unwrap_or(0);
    let note = |value| GridValue::Note { value, dotted: false, triplet: false };
    let step = match str_param(p, "step").unwrap_or("nudge") {
        "nudge" => ops::step_at(s, s.edit.nudge, start),
        "division" => ops::step_at(s, s.grid_value(start), start),
        "beat" => ops::step_at(s, note(NoteValue::Quarter), start),
        "bar" => ops::step_at(s, note(NoteValue::Bar), start),
        "tick" => {
            let ticks = s.tempo.samples_to_ticks(start, s.sample_rate);
            (s.tempo.tick_to_samples(ticks.saturating_add(1), s.sample_rate).saturating_sub(start)).max(1)
        }
        "sample" => 1,
        other => return Err(bad(ID, format!("unknown step `{other}`"))),
    };
    let by = if forward { step } else { -step.min(start) };
    if by == 0 {
        return Ok(json!({"by": 0}));
    }
    let mode = match DragMode::of(s) {
        // One step can't take a region past its neighbour.
        DragMode::ShuffleLeft | DragMode::ShuffleRight => DragMode::NoOverlap,
        mode => mode,
    };
    let m = Move { clips: clips.clone(), by, track: None, anchor: None, copy: false, mode };
    ops::move_regions(e.session_mut(), &m).map_err(|why| bad(ID, why))?;
    choose(e, clips);
    Ok(json!({"by": by}))
}

fn resize(e: &mut Engine, p: &Value) -> Result<Value> {
    const ID: &str = "arrange.resize";
    let clip = region(p, ID, "clip")?;
    let clips = if p.get("clips").is_some() { targets(e, p, ID)? } else { vec![clip] };
    let start = start_edge(p, ID)?;
    let r = Resize { clips, clip, start, to: required(e, p, ID, "to")?, same_length: flag_param(p, ID, "same_length")?, mode: mode_param(e, p, ID)? };
    let range = ops::resize(e.session_mut(), &r).map_err(|why| bad(ID, why))?;
    Ok(json!({"start": range.start, "end": range.end}))
}

fn stretch(e: &mut Engine, p: &Value) -> Result<Value> {
    const ID: &str = "arrange.stretch";
    let clip = region(p, ID, "clip")?;
    let clips = if p.get("clips").is_some() { targets(e, p, ID)? } else { vec![clip] };
    let start = start_edge(p, ID)?;
    let r = ops::Stretch { clips, clip, start, to: required(e, p, ID, "to")?, mode: mode_param(e, p, ID)? };
    let (ratio, range) = ops::stretch(e.session_mut(), &r).map_err(|why| bad(ID, why))?;
    Ok(json!({"start": range.start, "end": range.end, "ratio": ratio}))
}

fn start_edge(p: &Value, cmd: &str) -> Result<bool> {
    match str_param(p, "edge") {
        Some("start") => Ok(true),
        Some("end") => Ok(false),
        _ => Err(bad(cmd, "`edge` must be start or end")),
    }
}

fn junction(e: &mut Engine, p: &Value) -> Result<Value> {
    const ID: &str = "arrange.junction";
    let (left, right, to) = (region(p, ID, "left")?, region(p, ID, "right")?, required(e, p, ID, "to")?);
    let at = ops::move_junction(e.session_mut(), left, right, to).map_err(|why| bad(ID, why))?;
    Ok(json!({"at": at}))
}

fn split(e: &mut Engine, p: &Value) -> Result<Value> {
    const ID: &str = "arrange.split";
    let ids = crate::takes::with_folders(e.session(), &targets(e, p, ID)?);
    let at = position_param(e, ID, p, "at")?.unwrap_or(e.session().edit.selection.start);
    let mut points = ops::split_points(e.session(), &ids, at, flag_param(p, ID, "repeat")?);
    points.extend(position_param(e, ID, p, "end")?);
    let folders: Vec<_> = e.session().tracks.iter().flat_map(|t| crate::takes::instances(e.session(), t.id)).collect();
    let n = ops::split(e.session_mut(), &ids, &points);
    if n == 0 {
        return Err(bad(ID, "no region to split there, or it is locked"));
    }
    crate::takes::split_folders(e.session_mut(), &folders, &points);
    Ok(json!({"splits": n}))
}

fn delete(e: &mut Engine, p: &Value) -> Result<Value> {
    const ID: &str = "arrange.delete";
    let ids = crate::takes::with_folders(e.session(), &targets(e, p, ID)?);
    let mode = mode_param(e, p, ID)?;
    Ok(json!({"removed": ops::delete(e.session_mut(), &ids, mode)}))
}

fn join(e: &mut Engine, p: &Value) -> Result<Value> {
    const ID: &str = "arrange.join";
    let ids: HashSet<ClipId> = targets(e, p, ID)?.into_iter().collect();
    let mut spans: Vec<(TrackId, Range)> = Vec::new();
    for t in &e.session().tracks {
        let mine: Vec<Range> = t.clips().iter().filter(|c| ids.contains(&c.id)).map(|c| c.range()).collect();
        let (Some(a), Some(b)) = (mine.iter().map(|r| r.start).min(), mine.iter().map(|r| r.end).max()) else { continue };
        if mine.len() < 2 {
            continue;
        }
        let r = Range::new(a, b);
        if t.clips().iter().any(|c| !ids.contains(&c.id) && c.range().overlaps(&r)) {
            return Err(bad(ID, "another region lies between them: select it too, or move it away"));
        }
        spans.push((t.id, r));
    }
    if spans.is_empty() {
        return Err(bad(ID, "select two or more regions on one track"));
    }
    let mut joined = Vec::new();
    for (t, r) in spans {
        let range = json!({"track": t.0, "start": r.start, "end": r.end});
        let count = |e: &Engine| e.session().track(t).map_or(0, |t| t.clips().iter().filter(|c| c.range().overlaps(&r)).count());
        heal(e, &range)?;
        if count(e) > 1 {
            consolidate(e, &range)?;
        }
        joined.extend(e.session().track(t).into_iter().flat_map(|t| t.clips()).filter(|c| c.range().overlaps(&r)).map(|c| c.id));
    }
    choose(e, joined.clone());
    Ok(json!({"clips": joined}))
}

fn fade(e: &mut Engine, p: &Value) -> Result<Value> {
    const ID: &str = "arrange.fade";
    let ids = targets(e, p, ID)?;
    let fade_in = match str_param(p, "side") {
        Some("in") => true,
        Some("out") => false,
        _ => return Err(bad(ID, "`side` must be in or out")),
    };
    let len = required(e, p, ID, "length")?;
    let curvature = p.get("curvature").and_then(Value::as_f64).filter(|c| c.is_finite()).map(|c| c as f32);
    let n = ops::fade(e.session_mut(), &ids, fade_in, len, curvature);
    if n == 0 {
        return Err(bad(ID, "only audio regions that aren't locked can fade"));
    }
    Ok(json!({"faded": n}))
}

fn crossfade(e: &mut Engine, p: &Value) -> Result<Value> {
    const ID: &str = "arrange.crossfade";
    let (left, right) = (region(p, ID, "left")?, region(p, ID, "right")?);
    let (start, end) = (required(e, p, ID, "start")?, required(e, p, ID, "end")?);
    let s = e.session();
    let audio = |id| s.find_clip(id).is_some_and(|(_, c)| c.is_audio());
    let beside = s.find_clip(left).zip(s.find_clip(right)).is_some_and(|((a, l), (b, r))| a == b && l.start < r.start);
    if !audio(left) || !audio(right) || !beside {
        return Err(bad(ID, "two audio regions on one track are required"));
    }
    let s = e.session_mut();
    // Each edge goes out alone; the mode then fades them over what they share.
    let edge = |clip, start, to, mode| Resize { clips: vec![clip], clip, start, to, same_length: false, mode };
    ops::resize(s, &edge(left, false, start.max(1), DragMode::NoOverlap)).map_err(|why| bad(ID, why))?;
    ops::resize(s, &edge(right, true, start, DragMode::NoOverlap)).map_err(|why| bad(ID, why))?;
    ops::resize(s, &edge(left, false, end, DragMode::CrossFade)).map_err(|why| bad(ID, why))?;
    let shared =
        |s: &soundcraft_model::Session| s.find_clip(left).zip(s.find_clip(right)).map_or(0, |((_, l), (_, r))| l.end().saturating_sub(r.start));
    let length = shared(s);
    if length <= 0 {
        return Err(bad(ID, "the files don't go on past the regions' edges, so there is nothing to crossfade"));
    }
    for (id, fade_in) in [(left, false), (right, true)] {
        if let Some(c) = s.find_clip_mut(id) {
            let f = if fade_in { &mut c.fade_in } else { &mut c.fade_out };
            (f.len, f.shape) = (length, FadeShape::EqualPower);
            c.clamp_fades();
        }
    }
    Ok(json!({"length": length}))
}

fn loop_regions(e: &mut Engine, p: &Value) -> Result<Value> {
    const ID: &str = "arrange.loop";
    let ids = targets(e, p, ID)?;
    // A comped take folder is several regions, which cannot loop as one: it repeats as copies.
    let mut comped: Vec<crate::takes::Instance> = Vec::new();
    for i in ids.iter().filter_map(|id| crate::takes::instance_of(e.session(), *id)) {
        if i.parts.len() > 1 && !comped.contains(&i) {
            comped.push(i);
        }
    }
    if !comped.is_empty() {
        let until = position_param(e, ID, p, "until")?
            .ok_or_else(|| bad(ID, "a comped take folder can't loop; drag its loop corner to repeat it as copies, or flatten and merge it first"))?;
        let copies = crate::takes::repeat_folders(e.session_mut(), &comped, until);
        if copies.is_empty() {
            return Err(bad(ID, "no room to repeat the take folder there"));
        }
        return Ok(json!({"copies": copies}));
    }
    let mut params = json!({"clips": ids});
    if let Some(until) = position_param(e, ID, p, "until")? {
        // A repeat stands for the region it repeats, whose own end is where the loops go away.
        let own = |id: &ClipId| {
            let s = e.session();
            let (_, c) = s.find_clip(*id)?;
            let source = crate::live_loop::repeats(c).and_then(|source| s.find_clip(source));
            Some(source.map_or(c, |(_, c)| c).end())
        };
        let on = ids.iter().filter_map(own).max().is_some_and(|end| until > end);
        params["on"] = json!(on);
        if on {
            params["until"] = json!(until);
        }
    } else if ids
        .iter()
        .filter_map(|id| e.session().find_clip(*id))
        .any(|(_, c)| crate::live_loop::loops(c) || crate::live_loop::repeats(c).is_some())
    {
        params["on"] = json!(false);
    }
    super::region::set_loop(e, &params)
}

fn select(e: &mut Engine, p: &Value) -> Result<Value> {
    const ID: &str = "arrange.select";
    let pick = match str_param(p, "what").unwrap_or("next") {
        "next" => Pick::Next(true),
        "previous" => Pick::Next(false),
        "following" => Pick::Following,
        "following_on_track" => Pick::FollowingOnTrack,
        "in_cycle" => Pick::InCycle,
        "muted" => Pick::Muted,
        "overlapped" => Pick::Overlapped,
        "empty" => Pick::Empty,
        "same_colour" => Pick::SameColour,
        "invert" => Pick::Invert,
        "none" => {
            if !e.session().edit.selected_clips.is_empty() {
                e.session_mut().edit.selected_clips.clear();
            }
            return Ok(json!({"clips": []}));
        }
        other => return Err(bad(ID, format!("unknown selection `{other}`"))),
    };
    let found = match ops::select(e.session(), pick) {
        Some(found) => found,
        // The arrow keys stop at the last region.
        None if matches!(pick, Pick::Next(_)) => return Ok(json!({"clips": e.session().edit.selected_clips})),
        None if pick == Pick::InCycle => return Err(bad(ID, "there is no cycle range")),
        None => return Err(bad(ID, "select a region first")),
    };
    let mut ids = if bool_or(p, "add", false) { e.session().edit.selected_clips.clone() } else { Vec::new() };
    ids.extend(found.into_iter().filter(|id| !ids.contains(id)).collect::<Vec<_>>());
    choose(e, ids.clone());
    Ok(json!({"clips": ids}))
}

fn drag_mode(e: &mut Engine, p: &Value) -> Result<Value> {
    let mode = mode_param(e, p, "arrange.drag_mode")?;
    if mode != DragMode::of(e.session()) {
        mode.set(e.session_mut());
    }
    Ok(json!({"mode": mode.id()}))
}

fn shape(e: &mut Engine, p: &Value) -> Result<Value> {
    const ID: &str = "arrange.automation";
    let tracks = tracks_required(e, ID, p)?;
    let param = parsed_lane(p, ID)?;
    let (start, end) = (required(e, p, ID, "start")?.max(0), required(e, p, ID, "end")?);
    let list = p.get("points").and_then(Value::as_array).ok_or_else(|| bad(ID, "`points` required: [[position, value]]"))?;
    let mut points = Vec::with_capacity(list.len());
    for v in list {
        let at = position_param(e, ID, &json!({"at": v.get(0)}), "at")?;
        let value = v.get(1).and_then(Value::as_f64).filter(|v| v.is_finite());
        let (Some(at), Some(value)) = (at, value) else { return Err(bad(ID, format!("not a point: {v}"))) };
        points.push(AutomationPoint { at: at.max(0), value: value as f32 });
    }
    check_instrument_lane(e, ID, &tracks, &param)?;
    let lanes = resolve_automation_lanes(e.session(), &tracks, &param, ID)?;
    validate_automation_lanes(e, ID, &lanes)?;
    let s = e.session_mut();
    for (t, param) in &lanes {
        if let Some(t) = s.track_mut(*t) {
            ops::shape_automation(t, param, start, end.max(start), &points);
        }
    }
    Ok(json!({"points": points.len()}))
}

fn automation_lane(e: &mut Engine, p: &Value) -> Result<Value> {
    const ID: &str = "arrange.automation_lane";
    let track = track_param(e, ID, p, "track")?.ok_or_else(|| bad(ID, "`track` required"))?;
    let param = parsed_lane(p, ID)?;
    let lanes = resolve_automation_lanes(e.session(), &[track], &param, ID)?;
    validate_automation_lanes(e, ID, &lanes)?;
    for (_, param) in lanes {
        let flag = ops::lane_flag(track, &ops::param_id(&param));
        let open = bool_or(p, "open", !e.session().edit.flag(&flag));
        if open != e.session().edit.flag(&flag) {
            e.session_mut().edit.set_flag(&flag, open);
        }
    }
    Ok(json!({"lanes": ops::open_lanes(e.session(), track)}))
}
