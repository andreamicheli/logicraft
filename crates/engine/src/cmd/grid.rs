//! `grid.*`: the Clip Grid ([`crate::grid`]). What a cell is belongs to the document and is undone; what plays is
//! transport state and is not.

use super::grid_scenes::track_for;
use super::{CommandSpec, always, bad, clip_ids_param, flag_param, position_param, range_param, str_param, track_param};
use crate::grid::{self, MAX_SCENES, Scene, cell, cell_in, scenes};
use crate::grid_take::CellTake;
use crate::warp::WarpClip;
use crate::{Engine, Result, TransportRequest, cmd, io};
use craft_audio::AudioBuffer;
use serde_json::{Value, json};
use soundcraft_midi::Sequence;
use soundcraft_mix::{CELL_LENGTH, Cell, GridAsk, GridEventKind, PlayFrom, PlayMode, Quantize, RangeRender, Then, cells, global_quantize, has_cells};
use soundcraft_model::{ChannelFormat, Clip, ClipContent, ClipId, MAX_NAME_CHARS, Session, TrackId, TrackKind, truncate_chars};
use soundcraft_time::Samples;

/// The longest offline render of the grid.
const MAX_RENDER_SECONDS: f64 = 3600.0;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            query "grid.get",
            "Get Clip Grid",
            [],
            None,
            "{} → {quantize, recording, scenes: [{id, name, quantize?}], pads: [{note, channel?, track?, scene?}], tracks: [{track, name, plays: cells|regions, playing?, into?: ticks, queued?, waits_for_play?: a cell that starts with the transport, stopping, switching, cells: [{clip, scene, name, kind, loop, length: ticks, start: ticks, quantize, mode, from, follow_tempo?, then?, after?: bars}]}]}",
            always,
            get
        ),
        cmd!(
            "grid.set_quantize",
            "Set Grid Quantize Start",
            [],
            None,
            "{quantize: off|1/16|1/8|1/4|1/2|1 bar|2 bars|4 bars|8 bars|cell_end (when the round that plays on the track is over)} — for the cells set to `global`",
            always,
            set_quantize
        ),
        cmd!("grid.scene_add", "Add Scene", [], None, "{name?, index?: from 0 (the end)} → {scene}", always, scene_add),
        cmd!("grid.scene_remove", "Delete Scene", [], None, "{scene: id or name} — with its cells", always, scene_remove),
        cmd!("grid.scene_rename", "Rename Scene", [], None, "{scene: id or name, name} — an empty name shows the number", always, scene_rename),
        cmd!("grid.scene_move", "Move Scene", [], None, "{scene: id or name, to: index from 0}", always, scene_move),
        cmd!("grid.scene_duplicate", "Duplicate Scene", [], None, "{scene: id or name} → {scene}", always, scene_duplicate),
        cmd!(
            "grid.cell_new",
            "New Cell",
            [],
            None,
            "{track: MIDI or instrument track, scene: id or name, kind?: midi|pattern (midi), bars?: 1..256 (1)} → {clip}",
            always,
            cell_new
        ),
        cmd!(
            "grid.cell_from_region",
            "Copy Region to Cell",
            [],
            None,
            "{clip?/clips?: regions of the tracks area, the selected ones by default, scene: id or name of the first, track?: for one region, new_track?: false (a new last track for one region, made like its own), move?: false (takes the regions off the tracks area)} → {cells}; regions of one track go into scenes one after another",
            always,
            from_region
        ),
        cmd!(
            "grid.cell_from_file",
            "Add Loop to Cell",
            [],
            None,
            "{path, scene: id or name, track?: a new one by default, conform?: true (stretch audio to the session tempo), transpose?: false (move to the session key)} → {clip, track}",
            always,
            from_file
        ),
        cmd!(
            "grid.cell_set",
            "Set Cell Properties",
            [],
            None,
            "{cell? | cells? | track?, scene?, loop?, length?: ticks, bars?: length in bars, start?: ticks, quantize?: as grid.set_quantize or global, mode?: start_stop|momentary|retrigger, from?: start|stop_position|playing_position|playhead_position (as if it had played since bar 1), follow_tempo?: bool (audio: fitted to the tempo again when it changes), then?: nothing|next|previous|first|random|again|stop (what the track plays after `after` bars of it), after?: 1..256 (4)}",
            always,
            cell_set
        ),
        cmd!(
            "grid.cell_move",
            "Move Cell",
            [],
            None,
            "{cell, scene: id or name, track?: its own, new_track?: false (a new last one, made like its own), copy?: false} → {clip} — in place of what is there",
            always,
            cell_move
        ),
        cmd!("grid.cell_clear", "Delete Cell", [], None, "{cell? | cells? | track?, scene?}", always, cell_clear),
        cmd!(
            "grid.cell_to_tracks",
            "Copy Cell to Tracks",
            [],
            None,
            "{cell, at?: position (the playhead), track?: its own, new_track?: false (a new last one, made like its own), rounds?: 1..1000 (1)} → {clips}",
            always,
            to_tracks
        ),
        cmd!(live "grid.launch", "Start Cell", [], None, "{cell | track and scene, quantize?: the cell's own} — starts playback when stopped", always, launch),
        cmd!(live "grid.trigger", "Trigger Cell", [], None, "{cell | cells | track, scene, down?: true (false lets them go), quantize?: the cell's own} — as the play mode of each says → {cell: the first, starts, stops: whether any does}", always, trigger),
        cmd!(
            live "grid.launch_scene",
            "Start Scene",
            [],
            None,
            "{scene: id or name, quantize?: the scene's own, stop_others?: true (tracks without a cell there stop theirs)} → {started, frozen: names of the tracks whose cell stayed off, as they are frozen}",
            always,
            launch_scene
        ),
        cmd!(live "grid.stop", "Stop Cell", [], None, "{track, quantize?} — the track stays silent until its next cell or its regions are on", always, stop),
        cmd!(live "grid.stop_all", "Stop All Cells", [], None, "{quantize?}", always, stop_all),
        cmd!(
            live "grid.activate",
            "Switch Between Cells and Regions",
            [],
            None,
            "{track?: every track with cells, plays?: cells|regions (the other one), quantize?}",
            always,
            activate
        ),
        cmd!(
            live "grid.record_cell",
            "Record into Cell",
            [],
            None,
            "{scene: id or name, track?: every record-enabled one, bars?: until pressed again, quantize?: the grid's} — records each record-enabled track into its empty cell of the scene, which then plays; again ends it → {recording}",
            always,
            record_cell
        ),
        cmd!(
            "grid.record",
            "Record Grid Performance",
            [],
            None,
            "{on?: the other way} — off writes what was played as regions into the tracks area → {recording, clips?}",
            always,
            record
        ),
        cmd!(
            query "grid.render",
            "Render Clip Grid",
            [],
            None,
            "{path: WAV file, start?, end, launches: [{at?: position (start), cell | scene, track?, action?: launch|stop|cells|regions, quantize?}], replace?: false (write over a file that is there)} — plays the grid offline over the tracks area → {frames, peak, events: [{at, track, event, cell?}]}",
            always,
            render
        ),
        cmd!(
            "grid.perform",
            "Write Grid Performance",
            [],
            None,
            "{start?, end, launches: as grid.render} — writes what they play as regions into the tracks area → {clips}",
            always,
            perform
        ),
    ]
}

// ---- params --------------------------------------------------------------------------------

pub(super) fn scene_param(s: &Session, cmd: &str, p: &Value) -> Result<Option<u64>> {
    let Some(v) = p.get("scene").filter(|v| !v.is_null()) else { return Ok(None) };
    let all = scenes(s);
    let found = match (v.as_u64(), v.as_str()) {
        (Some(id), _) => all.iter().find(|x| x.id == id),
        (_, Some(name)) => all.iter().find(|x| x.name == name),
        _ => None,
    };
    found.map(|x| Some(x.id)).ok_or_else(|| bad(cmd, format!("no scene {v}")))
}

pub(super) fn scene_required(s: &Session, cmd: &str, p: &Value) -> Result<u64> {
    scene_param(s, cmd, p)?.ok_or_else(|| bad(cmd, "`scene` required"))
}

fn id_param(p: &Value) -> Option<ClipId> {
    p.get("cell").and_then(Value::as_u64).map(ClipId)
}

/// The cell `p` names by its id, or by its track and scene.
pub(super) fn cell_param(e: &Engine, cmd: &str, p: &Value) -> Result<ClipId> {
    let s = e.session();
    if let Some(id) = id_param(p) {
        return cell(s, id).map(|(_, c, _)| c.id).ok_or_else(|| bad(cmd, format!("no cell {}", id.0)));
    }
    let (Some(track), Some(scene)) = (track_param(e, cmd, p, "track")?, scene_param(s, cmd, p)?) else {
        return Err(bad(cmd, "`cell`, or `track` and `scene`, required"));
    };
    let found = s.track(track).and_then(|t| cell_in(t, scene)).map(|(c, _)| c.id);
    found.ok_or_else(|| bad(cmd, "no cell there"))
}

pub(super) fn cells_param(e: &Engine, cmd: &str, p: &Value) -> Result<Vec<ClipId>> {
    let Some(list) = p.get("cells").and_then(Value::as_array) else { return cell_param(e, cmd, p).map(|id| vec![id]) };
    let known = |v: &Value| v.as_u64().map(ClipId).filter(|id| cell(e.session(), *id).is_some());
    list.iter().map(|v| known(v).ok_or_else(|| bad(cmd, format!("no cell {v}")))).collect()
}

pub(super) fn quantize_param(cmd: &str, p: &Value) -> Result<Option<Quantize>> {
    word(cmd, p, "quantize", Quantize::from_id)
}

fn word<T>(cmd: &str, p: &Value, key: &str, of: fn(&str) -> Option<T>) -> Result<Option<T>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_str().and_then(of).map(Some).ok_or_else(|| bad(cmd, format!("`{key}` can't be {v}"))),
    }
}

pub(super) fn whole(cmd: &str, p: &Value, key: &str, range: std::ops::RangeInclusive<i64>) -> Result<Option<i64>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            let n = v.as_i64().filter(|n| range.contains(n));
            n.map(Some).ok_or_else(|| bad(cmd, format!("`{key}` must be {}..{}", range.start(), range.end())))
        }
    }
}

// ---- the document --------------------------------------------------------------------------

fn kind(c: &Clip) -> &'static str {
    match c.content {
        ClipContent::Audio { .. } => "audio",
        ClipContent::Midi { .. } if c.extensions.contains_key(crate::pattern::KEY) => "pattern",
        ClipContent::Midi { .. } => "midi",
        ClipContent::Video { .. } => "video",
    }
}

fn get(e: &mut Engine, _: &Value) -> Result<Value> {
    let s = e.session();
    let tracks: Vec<Value> = s
        .tracks
        .iter()
        .filter(|t| has_cells(t.kind))
        .map(|t| {
            let state = e.grid_feed().track(t.id).unwrap_or_default();
            let cells: Vec<Value> = cells(t)
                .map(|(c, cell)| {
                    let mut v = cell.to_value();
                    v["clip"] = json!(c.id);
                    v["name"] = json!(c.name);
                    v["kind"] = json!(kind(c));
                    v
                })
                .collect();
            json!({
                "track": t.id,
                "name": t.name,
                "plays": if state.cells { "cells" } else { "regions" },
                "playing": state.playing,
                "into": state.playing.map(|_| state.into),
                "queued": state.queued,
                "waits_for_play": state.held,
                "stopping": state.stopping,
                "switching": state.switching,
                "cells": cells,
            })
        })
        .collect();
    Ok(json!({"quantize": global_quantize(s).id(), "recording": e.grid_recording(), "scenes": scenes(s), "pads": grid::pads(s), "tracks": tracks}))
}

fn set_quantize(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "grid.set_quantize";
    let q = quantize_param(CMD, p)?.filter(|q| *q != Quantize::Global).ok_or_else(|| bad(CMD, "`quantize` required"))?;
    if q != global_quantize(e.session()) {
        grid::set_quantize(e.session_mut(), q)?;
    }
    Ok(json!({"quantize": q.id()}))
}

pub(super) fn name_param(p: &Value) -> String {
    let mut name = str_param(p, "name").unwrap_or_default().trim().to_string();
    truncate_chars(&mut name, MAX_NAME_CHARS);
    name
}

pub(super) fn insert_scene(e: &mut Engine, cmd: &str, name: String, index: Option<usize>) -> Result<u64> {
    let mut all = scenes(e.session());
    if all.len() >= MAX_SCENES {
        return Err(bad(cmd, format!("there are {MAX_SCENES} scenes already")));
    }
    let id = all.iter().map(|x| x.id).max().unwrap_or(0).saturating_add(1);
    all.insert(index.unwrap_or(all.len()).min(all.len()), Scene { id, name, quantize: None });
    grid::set_scenes(e.session_mut(), all)?;
    Ok(id)
}

fn scene_add(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "grid.scene_add";
    let index = whole(CMD, p, "index", 0..=MAX_SCENES as i64)?.and_then(|i| usize::try_from(i).ok());
    insert_scene(e, CMD, name_param(p), index).map(|id| json!({"scene": id}))
}

fn scene_remove(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "grid.scene_remove";
    let id = scene_required(e.session(), CMD, p)?;
    let mut all = scenes(e.session());
    if all.len() < 2 {
        return Err(bad(CMD, "the grid keeps one scene"));
    }
    all.retain(|x| x.id != id);
    let s = e.session_mut();
    grid::set_scenes(s, all)?;
    Ok(json!({"cells": grid::clear(s, |_, cell| cell.scene == id)}))
}

fn scene_rename(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "grid.scene_rename";
    let id = scene_required(e.session(), CMD, p)?;
    if str_param(p, "name").is_none() {
        return Err(bad(CMD, "`name` required"));
    }
    let mut all = scenes(e.session());
    all.iter_mut().filter(|x| x.id == id).for_each(|x| x.name = name_param(p));
    grid::set_scenes(e.session_mut(), all)?;
    Ok(json!({}))
}

fn scene_move(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "grid.scene_move";
    let id = scene_required(e.session(), CMD, p)?;
    let to = whole(CMD, p, "to", 0..=MAX_SCENES as i64)?.and_then(|i| usize::try_from(i).ok()).ok_or_else(|| bad(CMD, "`to` required"))?;
    let (moved, mut all): (Vec<Scene>, Vec<Scene>) = scenes(e.session()).into_iter().partition(|x| x.id == id);
    let to = to.min(all.len());
    all.splice(to..to, moved);
    grid::set_scenes(e.session_mut(), all)?;
    Ok(json!({}))
}

fn scene_duplicate(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "grid.scene_duplicate";
    let from = scene_required(e.session(), CMD, p)?;
    let all = scenes(e.session());
    let at = all.iter().position(|x| x.id == from).map(|i| i + 1);
    let name = at.and_then(|i| all.get(i - 1)).map(|x| x.name.clone()).unwrap_or_default();
    let id = insert_scene(e, CMD, name, at)?;
    let s = e.session_mut();
    let copies: Vec<(TrackId, Clip, Cell)> =
        s.tracks.iter().filter_map(|t| cell_in(t, from).map(|(c, cell)| (t.id, c.clone(), Cell { scene: id, ..cell }))).collect();
    for (t, mut clip, cell) in copies {
        grid::renew(s, &mut clip);
        grid::put(s, t, clip, cell);
    }
    Ok(json!({"scene": id}))
}

fn cell_new(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "grid.cell_new";
    let track = track_param(e, CMD, p, "track")?.ok_or_else(|| bad(CMD, "`track` required"))?;
    let scene = scene_required(e.session(), CMD, p)?;
    let bars = whole(CMD, p, "bars", 1..=256)?.unwrap_or(1);
    let name = e.session().track(track).map(|t| t.name.clone()).unwrap_or_default();
    if !e.session().track(track).is_some_and(|t| matches!(t.kind, TrackKind::Instrument | TrackKind::Midi)) {
        return Err(bad(CMD, format!("{name} plays no MIDI: drop audio there, or record it")));
    }
    let clip = match str_param(p, "kind") {
        None | Some("midi") => {
            let s = e.session_mut();
            let ticks = s.tempo.meter_at_tick(0).ticks_per_bar().max(1).saturating_mul(bars);
            let length = s.tempo.tick_to_samples(ticks, s.sample_rate);
            Clip::midi(s.new_clip_id(), name, 0, length, Sequence::default())
        }
        // Made on a track of its own, as it would clear the regions of the one it is for.
        Some("pattern") => {
            aside(e, |e, t| super::pattern::create(e, &json!({"track": t, "at": 0, "bars": bars})), Some(TrackKind::Instrument), &name)?
        }
        Some(_) => return Err(bad(CMD, "`kind` must be midi or pattern")),
    };
    let s = e.session_mut();
    let cell = grid::cell_of(s, &clip, scene);
    Ok(json!({"clip": grid::put(s, track, clip, cell)}))
}

/// The region that `make` puts on a track of its own, which goes again. Without `kind`, `make` adds that track.
pub(super) fn aside(
    e: &mut Engine,
    make: impl FnOnce(&mut Engine, Option<TrackId>) -> Result<Value>,
    kind: Option<TrackKind>,
    name: &str,
) -> Result<Clip> {
    let edit = e.session().edit.clone();
    let track = kind.map(|kind| e.session_mut().add_track(kind, ChannelFormat::Stereo, None));
    let made = make(e, track)?;
    let id = made.get("clip").and_then(Value::as_u64).map(ClipId);
    let s = e.session_mut();
    let found = id.and_then(|id| s.find_clip(id)).map(|(t, c)| (t, c.clone()));
    let (t, mut clip) = found.ok_or_else(|| bad("grid", "nothing to put into the cell"))?;
    s.tracks.retain(|x| x.id != t);
    s.edit = edit;
    if !name.is_empty() {
        clip.name = name.to_string();
    }
    Ok(clip)
}

/// Whether a new track is asked for, in place of `to`.
fn new_track(cmd: &str, p: &Value, to: Option<TrackId>) -> Result<bool> {
    let new = flag_param(p, cmd, "new_track")?;
    if new && to.is_some() { Err(bad(cmd, "`track` and `new_track` can't both be used")) } else { Ok(new) }
}

fn from_region(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "grid.cell_from_region";
    let ids = clip_ids_param(e, p);
    let first = scene_required(e.session(), CMD, p)?;
    let to = track_param(e, CMD, p, "track")?;
    let moved = flag_param(p, CMD, "move")?;
    let s = e.session();
    let mut regions: Vec<(TrackId, Clip)> = Vec::new();
    for id in &ids {
        let (t, c) = s.find_clip(*id).filter(|_| cell(s, *id).is_none()).ok_or_else(|| bad(CMD, format!("no region {}", id.0)))?;
        regions.push((t, c.clone()));
    }
    if regions.is_empty() {
        return Err(bad(CMD, "no regions: pass `clip`/`clips` or select some"));
    }
    if to.is_some() && regions.len() > 1 {
        return Err(bad(CMD, "`track` goes with one region"));
    }
    let new_track = new_track(CMD, p, to)?;
    if new_track && regions.len() > 1 {
        return Err(bad(CMD, "`new_track` goes with one region"));
    }
    regions.sort_by_key(|(t, c)| (s.track_index(*t), c.start));
    let to = match regions.first() {
        Some((from, clip)) if new_track => Some(track_for(e, CMD, clip, *from)?),
        _ => to,
    };
    let s = e.session();
    let mut all = scenes(s);
    let mut next: std::collections::HashMap<TrackId, usize> = std::collections::HashMap::new();
    let start = all.iter().position(|x| x.id == first).unwrap_or(0);
    let mut put = Vec::new();
    for (t, mut clip) in regions {
        let t = to.unwrap_or(t);
        if let Some(why) = grid::refusal(e.session(), &clip, t) {
            return Err(bad(CMD, why));
        }
        let at = next.entry(t).or_insert(start);
        if *at >= all.len() {
            insert_scene(e, CMD, String::new(), None)?;
            all = scenes(e.session());
        }
        let scene = all.get(*at).map_or(first, |x| x.id);
        *at += 1;
        let s = e.session_mut();
        let cell = grid::cell_of(s, &clip, scene);
        grid::renew(s, &mut clip);
        put.push(grid::put(s, t, clip, cell));
    }
    if moved {
        crate::edit::remove_clips(e.session_mut(), &ids, false);
    }
    Ok(json!({"cells": put}))
}

pub(super) fn from_file(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "grid.cell_from_file";
    let scene = scene_required(e.session(), CMD, p)?;
    let track = track_param(e, CMD, p, "track")?;
    // As it is: Warp fits it to the tempo after the command, now and whenever that changes.
    let own = super::loops::own_ticks(e, CMD, p)?;
    let mut insert = json!({"path": p.get("path"), "new_track": true, "at": 0, "conform": false});
    if let Some(v) = p.get("transpose") {
        insert["transpose"] = v.clone();
    }
    let fitted = |s: &Session, clip: &mut Clip| match own.ticks.and_then(|ticks| Some((ticks, WarpClip::even(s, clip, ticks)?))) {
        Some((ticks, w)) => {
            w.write(clip);
            Cell { follow: Some(true), ..grid::cell_of_length(ticks.round() as i64, scene) }
        }
        None => grid::cell_of(s, clip, scene),
    };
    let warn = |made: Option<&Value>| own.warning.map_or_else(|| made.cloned().unwrap_or_default(), Value::from);
    let Some(track) = track else {
        // The new track stays, with its region in the cell.
        let made = super::loops::insert(e, &insert)?;
        let id = made.get("clip").and_then(Value::as_u64).map(ClipId);
        let s = e.session_mut();
        let (t, mut clip) = id.and_then(|id| s.find_clip(id)).map(|(t, c)| (t, c.clone())).ok_or_else(|| bad(CMD, "nothing to put into the cell"))?;
        if let Some(pl) = s.track_mut(t).and_then(|t| t.playlist_mut()) {
            pl.clips.retain(|c| c.id != clip.id);
        }
        let cell = fitted(s, &mut clip);
        return Ok(json!({"clip": grid::put(s, t, clip, cell), "track": t, "warning": warn(made.get("warning"))}));
    };
    let mut warning = None;
    let mut clip = aside(
        e,
        |e, _| {
            let made = super::loops::insert(e, &insert)?;
            warning = made.get("warning").cloned();
            Ok(made)
        },
        None,
        "",
    )?;
    if let Some(why) = grid::refusal(e.session(), &clip, track) {
        return Err(bad(CMD, why));
    }
    let s = e.session_mut();
    let cell = fitted(s, &mut clip);
    Ok(json!({"clip": grid::put(s, track, clip, cell), "track": track, "warning": warn(warning.as_ref())}))
}

fn cell_set(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "grid.cell_set";
    let ids = cells_param(e, CMD, p)?;
    let looped = match p.get("loop") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_bool().ok_or_else(|| bad(CMD, "`loop` must be true or false"))?),
    };
    let follow = match p.get("follow_tempo") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_bool().ok_or_else(|| bad(CMD, "`follow_tempo` must be true or false"))?),
    };
    let bar = e.session().tempo.meter_at_tick(0).ticks_per_bar().max(1);
    let bars = whole(CMD, p, "bars", 1..=1024)?.map(|n| n.saturating_mul(bar).min(*CELL_LENGTH.end()));
    let length = whole(CMD, p, "length", CELL_LENGTH)?.or(bars);
    let start = whole(CMD, p, "start", 0..=*CELL_LENGTH.end())?;
    let quantize = quantize_param(CMD, p)?;
    let mode = word(CMD, p, "mode", PlayMode::from_id)?;
    let from = word(CMD, p, "from", PlayFrom::from_id)?;
    let then = word(CMD, p, "then", Then::from_id)?;
    let after = whole(CMD, p, "after", soundcraft_mix::AFTER_BARS)?;
    for id in ids {
        let Some((_, _, was)) = cell(e.session(), id) else { continue };
        let now = Cell {
            scene: was.scene,
            looped: looped.unwrap_or(was.looped),
            length: length.unwrap_or(was.length),
            start: start.unwrap_or(was.start),
            quantize: quantize.unwrap_or(was.quantize),
            mode: mode.unwrap_or(was.mode),
            from: from.unwrap_or(was.from),
            follow: follow.or(was.follow),
            then: then.unwrap_or(was.then),
            after: after.unwrap_or(was.after),
        };
        if now != was
            && let Some(c) = e.session_mut().find_clip_mut(id)
        {
            c.extensions.insert(soundcraft_mix::CELL_KEY.into(), now.to_value());
        }
    }
    Ok(json!({}))
}

fn cell_move(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "grid.cell_move";
    let id = id_param(p).ok_or_else(|| bad(CMD, "`cell` required"))?;
    let scene = scene_required(e.session(), CMD, p)?;
    let to = track_param(e, CMD, p, "track")?;
    let copy = flag_param(p, CMD, "copy")?;
    let s = e.session();
    let (from, clip, _) = cell(s, id).ok_or_else(|| bad(CMD, format!("no cell {}", id.0)))?;
    let to = match new_track(CMD, p, to)? {
        true => {
            let clip = clip.clone();
            track_for(e, CMD, &clip, from)?
        }
        false => to.unwrap_or(from),
    };
    let s = e.session();
    let (_, clip, was) = cell(s, id).ok_or_else(|| bad(CMD, format!("no cell {}", id.0)))?;
    if (to, scene) == (from, was.scene) {
        return Ok(json!({"clip": id}));
    }
    if let Some(why) = grid::refusal(s, clip, to) {
        return Err(bad(CMD, why));
    }
    let mut clip = clip.clone();
    let s = e.session_mut();
    if copy {
        grid::renew(s, &mut clip);
    } else {
        grid::clear(s, |c, _| c.id == id);
    }
    Ok(json!({"clip": grid::put(s, to, clip, Cell { scene, ..was })}))
}

fn cell_clear(e: &mut Engine, p: &Value) -> Result<Value> {
    let ids = cells_param(e, "grid.cell_clear", p)?;
    Ok(json!({"cleared": grid::clear(e.session_mut(), |c, _| ids.contains(&c.id))}))
}

fn to_tracks(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "grid.cell_to_tracks";
    let id = id_param(p).ok_or_else(|| bad(CMD, "`cell` required"))?;
    let at = position_param(e, CMD, p, "at")?.unwrap_or(e.transport.position).max(0);
    let to = track_param(e, CMD, p, "track")?;
    let rounds = whole(CMD, p, "rounds", 1..=1000)?.unwrap_or(1);
    let (from, clip, was) = cell(e.session(), id).ok_or_else(|| bad(CMD, format!("no cell {}", id.0)))?;
    let clip = clip.clone();
    let to = if new_track(CMD, p, to)? { track_for(e, CMD, &clip, from)? } else { to.unwrap_or(from) };
    if let Some(why) = grid::refusal(e.session(), &clip, to) {
        return Err(bad(CMD, why));
    }
    let rounds = if was.looped { rounds } else { 1 };
    let s = e.session_mut();
    let made = grid::region(s, id, at, was.length.saturating_mul(rounds));
    let ids: Vec<ClipId> = made.iter().map(|c| c.id).collect();
    for mut clip in made {
        if let Some(track) = s.track(to) {
            crate::warp::settle_on(track, &mut clip);
        }
        crate::edit::place_clip(s, to, clip);
    }
    Ok(json!({"clips": ids}))
}

// ---- playing -------------------------------------------------------------------------------

/// A frozen track plays its render whatever the grid says, so its cells stay as they are. It can go back to its regions.
fn off_frozen(s: &Session, ask: &GridAsk) -> Option<String> {
    let (GridAsk::Launch { track, .. } | GridAsk::Stop { track, .. } | GridAsk::Cells { track, .. } | GridAsk::Queue { track, .. }) = ask else {
        return None;
    };
    s.track(*track).filter(|t| t.freeze().is_some()).map(|t| t.name.clone())
}

fn refuse_frozen(s: &Session, cmd: &str, asks: &[GridAsk]) -> Result<()> {
    let name = asks.iter().find_map(|a| off_frozen(s, a));
    name.map_or(Ok(()), |name| Err(bad(cmd, format!("`{name}` is frozen, so its cells can't play. Unfreeze it first."))))
}

/// Asks the player, which must be there.
pub(super) fn ask(e: &mut Engine, cmd: &str, asks: &[GridAsk]) -> Result<()> {
    if !e.grid_feed().attached() {
        return Err(bad(cmd, "nothing plays the grid here: it needs the app's audio engine, or grid.render"));
    }
    refuse_frozen(e.session(), cmd, asks)?;
    for ask in asks {
        if let GridAsk::Launch { cell: id, .. } | GridAsk::Queue { cell: Some(id), .. } = ask
            && let Some((_, clip, _)) = cell(e.session(), *id)
        {
            soundcraft_mix::prime_clip(e.session(), clip);
        }
        if !e.grid_feed().ask(*ask) {
            return Err(bad(cmd, "the audio engine doesn't answer"));
        }
    }
    let starts = asks.iter().any(|a| matches!(a, GridAsk::Launch { .. }));
    if starts && !e.transport.playing && !e.transport.recording {
        // From the bar the playhead is in, where the first cells start at once.
        let s = e.session();
        let tick = s.tempo.samples_to_ticks(e.transport.position.max(0), s.sample_rate);
        let at = s.tempo.tick_to_samples(s.tempo.bar_start_tick(s.tempo.bar_beat_at_tick(tick).bar), s.sample_rate);
        e.transport_requests.push(TransportRequest::PlayFrom(at.max(0)));
    }
    Ok(())
}

/// When to start: at once when the transport is stopped, as playback begins on a bar.
pub(super) fn when(e: &Engine, cmd: &str, p: &Value) -> Result<Quantize> {
    let asked = quantize_param(cmd, p)?;
    Ok(asked.unwrap_or(if e.transport.playing { Quantize::Global } else { Quantize::Off }))
}

fn launch(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "grid.launch";
    let id = cell_param(e, CMD, p)?;
    let quantize = when(e, CMD, p)?;
    let track = cell(e.session(), id).map(|(t, _, _)| t).ok_or_else(|| bad(CMD, "no cell there"))?;
    ask(e, CMD, &[GridAsk::Launch { track, cell: id, quantize }])?;
    Ok(json!({"cell": id}))
}

fn trigger(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "grid.trigger";
    let ids = cells_param(e, CMD, p)?;
    let down = p.get("down").and_then(Value::as_bool).unwrap_or(true);
    let (mut asks, mut starts) = (Vec::new(), 0);
    for id in &ids {
        let found = triggered(e, CMD, p, *id, down)?;
        starts += usize::from(matches!(found, Some(GridAsk::Launch { .. })));
        asks.extend(found);
    }
    ask(e, CMD, &asks)?;
    Ok(json!({"cell": ids.first(), "starts": starts > 0, "stops": asks.len() > starts}))
}

/// What pressing a cell, or letting it go, asks for.
fn triggered(e: &Engine, cmd: &str, p: &Value, id: ClipId, down: bool) -> Result<Option<GridAsk>> {
    let (track, _, settings) = cell(e.session(), id).ok_or_else(|| bad(cmd, "no cell there"))?;
    let state = e.grid_feed().track(track).unwrap_or_default();
    // A cell that waits for Play starts it.
    let waits = state.queued == Some(id) && e.transport.playing;
    let plays = state.playing == Some(id) && state.queued.is_none() && !state.stopping;
    let quantize = when(e, cmd, p)?;
    let start = GridAsk::Launch { track, cell: id, quantize };
    let end = if waits && state.playing.is_none() { GridAsk::Cancel { track } } else { GridAsk::Stop { track, quantize } };
    Ok(match (settings.mode, down) {
        (PlayMode::StartStop, true) if waits || plays => Some(end),
        (PlayMode::Momentary, false) if waits || state.playing == Some(id) => Some(end),
        (_, true) => Some(start),
        (_, false) => None,
    })
}

/// The quantize of a scene, where nothing else is asked for.
fn scene_quantize(s: &Session, scene: u64) -> Option<Quantize> {
    scenes(s).into_iter().find(|x| x.id == scene)?.quantize.as_deref().and_then(Quantize::from_id)
}

fn launch_scene(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "grid.launch_scene";
    let scene = scene_required(e.session(), CMD, p)?;
    let quantize = match when(e, CMD, p)? {
        Quantize::Global => scene_quantize(e.session(), scene).unwrap_or_default(),
        asked => asked,
    };
    let stop_others = p.get("stop_others").and_then(Value::as_bool).unwrap_or(true);
    let (frozen, asks): (Vec<GridAsk>, Vec<GridAsk>) =
        scene_asks(e, scene, quantize, stop_others).into_iter().partition(|a| off_frozen(e.session(), a).is_some());
    ask(e, CMD, &asks)?;
    let starts = |a: &&GridAsk| matches!(a, GridAsk::Launch { .. });
    let left: Vec<String> = frozen.iter().filter(starts).filter_map(|a| off_frozen(e.session(), a)).collect();
    if !left.is_empty() {
        e.message(format!("Frozen, so their cells didn't start: {}", left.join(", ")));
    }
    Ok(json!({"started": asks.iter().filter(starts).count(), "frozen": left}))
}

fn scene_asks(e: &Engine, scene: u64, quantize: Quantize, stop_others: bool) -> Vec<GridAsk> {
    let of = |t: &soundcraft_model::Track| match cell_in(t, scene) {
        Some((c, _)) => Some(GridAsk::Launch { track: t.id, cell: c.id, quantize }),
        None if stop_others && cells(t).next().is_some() => Some(GridAsk::Stop { track: t.id, quantize }),
        None => None,
    };
    e.session().tracks.iter().filter_map(of).collect()
}

fn stop(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "grid.stop";
    let track = track_param(e, CMD, p, "track")?.ok_or_else(|| bad(CMD, "`track` required"))?;
    let quantize = quantize_param(CMD, p)?.unwrap_or_default();
    ask(e, CMD, &[GridAsk::Stop { track, quantize }])?;
    Ok(json!({}))
}

fn stop_all(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "grid.stop_all";
    let quantize = quantize_param(CMD, p)?.unwrap_or_default();
    let asks: Vec<GridAsk> =
        e.session().tracks.iter().filter(|t| has_cells(t.kind) && t.freeze().is_none()).map(|t| GridAsk::Stop { track: t.id, quantize }).collect();
    ask(e, CMD, &asks)?;
    Ok(json!({}))
}

fn plays_param(cmd: &str, p: &Value) -> Result<Option<bool>> {
    match str_param(p, "plays") {
        None => Ok(None),
        Some("cells") => Ok(Some(true)),
        Some("regions") => Ok(Some(false)),
        Some(_) => Err(bad(cmd, "`plays` must be cells or regions")),
    }
}

fn activate(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "grid.activate";
    let quantize = quantize_param(CMD, p)?.unwrap_or_default();
    let on = |e: &Engine, t: TrackId| e.grid_feed().track(t).is_some_and(|x| x.cells);
    let tracks: Vec<TrackId> = match track_param(e, CMD, p, "track")? {
        Some(t) => vec![t],
        None => e.session().tracks.iter().filter(|t| on(e, t.id) || cells(t).next().is_some() && t.freeze().is_none()).map(|t| t.id).collect(),
    };
    let plays = plays_param(CMD, p)?.unwrap_or(!tracks.iter().any(|t| on(e, *t)));
    let to = |track| if plays { GridAsk::Cells { track, quantize } } else { GridAsk::Regions { track, quantize } };
    let asks: Vec<GridAsk> = tracks.into_iter().map(to).collect();
    ask(e, CMD, &asks)?;
    Ok(json!({"plays": if plays { "cells" } else { "regions" }}))
}

fn record(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "grid.record";
    let was = e.grid_recording();
    let on = match p.get("on") {
        None | Some(Value::Null) => !was,
        Some(v) => v.as_bool().ok_or_else(|| bad(CMD, "`on` must be true or false"))?,
    };
    if on == was {
        return Ok(json!({"recording": on}));
    }
    if on {
        if !e.grid_feed().attached() {
            return Err(bad(CMD, "nothing plays the grid here: grid.perform writes a performance without the app"));
        }
        e.grid_begin_take();
        return Ok(json!({"recording": true}));
    }
    let end = e.transport.position;
    let Some((events, lost)) = e.grid_end_take() else { return Ok(json!({"recording": false})) };
    let clips = if events.is_empty() { Vec::new() } else { grid::write_performance(e.session_mut(), &events, end) };
    if lost {
        e.message("Some of the grid performance is missing: too much happened at once");
    }
    Ok(json!({"recording": false, "clips": clips, "missing": lost}))
}

/// Asks the host to record. It says itself what its inputs can't do.
fn record_cell(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "grid.record_cell";
    if e.end_cell_take() {
        return Ok(json!({"recording": false}));
    }
    let scene = scene_required(e.session(), CMD, p)?;
    let asked = track_param(e, CMD, p, "track")?;
    let armed = e.session().tracks.iter().filter(|t| t.mixer.record_arm && !t.inactive || Some(t.id) == asked);
    let tracks: Vec<TrackId> = armed.map(|t| t.id).collect();
    let bars = whole(CMD, p, "bars", 1..=64)?;
    let quantize = quantize_param(CMD, p)?.unwrap_or(Quantize::Global);
    e.begin_cell_take(CellTake::new(tracks, scene, bars, quantize)).map_err(|why| bad(CMD, why))?;
    Ok(json!({"recording": true}))
}

// ---- offline -------------------------------------------------------------------------------

/// What `p` asks for, in order of time.
pub(super) fn script(e: &Engine, cmd: &str, p: &Value, start: Samples) -> Result<Vec<(Samples, GridAsk)>> {
    let list = p.get("launches").and_then(Value::as_array).ok_or_else(|| bad(cmd, "`launches` required"))?;
    let s = e.session();
    let mut out = Vec::new();
    for l in list {
        let at = position_param(e, cmd, l, "at")?.unwrap_or(start);
        let quantize = quantize_param(cmd, l)?.unwrap_or_default();
        let track = track_param(e, cmd, l, "track")?;
        let one = |make: fn(TrackId, Quantize) -> GridAsk| -> Vec<GridAsk> {
            let all = s.tracks.iter().filter(|t| has_cells(t.kind)).map(|t| t.id);
            track.map_or_else(|| all.collect(), |t| vec![t]).into_iter().map(|t| make(t, quantize)).collect()
        };
        let asks = match str_param(l, "action").unwrap_or("launch") {
            "launch" => match (id_param(l), track, scene_param(s, cmd, l)?) {
                (None, None, Some(scene)) => {
                    let own = if quantize == Quantize::Global { scene_quantize(s, scene) } else { None };
                    scene_asks(e, scene, own.unwrap_or(quantize), true)
                }
                _ => {
                    let id = cell_param(e, cmd, l)?;
                    let track = cell(s, id).map(|(t, _, _)| t).ok_or_else(|| bad(cmd, "no cell there"))?;
                    vec![GridAsk::Launch { track, cell: id, quantize }]
                }
            },
            "stop" => one(|track, quantize| GridAsk::Stop { track, quantize }),
            "cells" => one(|track, quantize| GridAsk::Cells { track, quantize }),
            "regions" => one(|track, quantize| GridAsk::Regions { track, quantize }),
            other => return Err(bad(cmd, format!("no action `{other}`"))),
        };
        // One that isn't asked to play anything goes on.
        let asks: Vec<GridAsk> = asks.into_iter().filter(|a| !matches!(a, GridAsk::Stop { .. }) || off_frozen(s, a).is_none()).collect();
        refuse_frozen(s, cmd, &asks)?;
        out.extend(asks.into_iter().map(|a| (at, a)));
    }
    out.sort_by_key(|(at, _)| *at);
    Ok(out)
}

/// Plays the script offline.
fn play(
    e: &Engine,
    cmd: &str,
    p: &Value,
    mut each: impl FnMut(&[Vec<f32>], usize),
) -> Result<(soundcraft_time::Range, Vec<soundcraft_mix::GridEvent>)> {
    if p.get("end").is_none() && p.get("length").is_none() {
        return Err(bad(cmd, "`end` required"));
    }
    let r = range_param(e, cmd, p)?;
    let s = e.session();
    if r.is_empty() || r.len() > s.sample_rate.samples(MAX_RENDER_SECONDS) {
        return Err(bad(cmd, "the range must be longer than nothing and at most an hour"));
    }
    let asks = script(e, cmd, p, r.start)?;
    let mut render = RangeRender::new(s, None, r, 1024);
    let feed = render.play_grid(asks);
    let mut events = Vec::new();
    while let Some((chunk, n)) = render.next_block(s) {
        each(chunk, n);
        while let Some(event) = feed.event() {
            events.push(event);
        }
    }
    Ok((r, events))
}

fn render(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "grid.render";
    let path = str_param(p, "path").filter(|s| !s.is_empty()).ok_or_else(|| bad(CMD, "`path` required"))?;
    io::check_export_target(path)?;
    super::file::refuse_replacing(e, CMD, std::path::Path::new(path), p)?;
    let mut channels: Vec<Vec<f32>> = Vec::new();
    let (_, events) = play(e, CMD, p, |chunk, n| {
        channels.resize_with(chunk.len(), Vec::new);
        channels.iter_mut().zip(chunk).for_each(|(o, c)| o.extend(c.iter().take(n)));
    })?;
    let peak = channels.iter().flatten().fold(0.0f32, |p, x| p.max(x.abs()));
    let buf = AudioBuffer { sample_rate: e.session().sample_rate.hz(), channels };
    let options = craft_audio::EncodeOptions::new(craft_audio::EncodeFormat::Wav).with_bit_depth(craft_audio::BitDepth::Float32);
    let bytes = craft_audio::encode(&buf, &options).map_err(|err| crate::EngineError::Io(err.to_string()))?;
    io::write_file(path, &bytes)?;
    let events: Vec<Value> = events
        .iter()
        .map(|x| match x.kind {
            GridEventKind::Start { cell, into } => json!({"at": x.at, "track": x.track, "event": "start", "cell": cell, "into": into}),
            GridEventKind::Stop => json!({"at": x.at, "track": x.track, "event": "stop"}),
            GridEventKind::Regions => json!({"at": x.at, "track": x.track, "event": "regions"}),
        })
        .collect();
    Ok(json!({"path": path, "frames": buf.frames(), "peak": peak, "events": events}))
}

pub(super) fn perform(e: &mut Engine, p: &Value) -> Result<Value> {
    let (r, events) = play(e, "grid.perform", p, |_, _| {})?;
    let clips = if events.is_empty() { Vec::new() } else { grid::write_performance(e.session_mut(), &events, r.end) };
    Ok(json!({"clips": clips}))
}
