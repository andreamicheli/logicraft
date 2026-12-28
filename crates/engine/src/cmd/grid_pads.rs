//! `grid.pad*`: starting the Clip Grid from the pads of a MIDI controller. A pad stands for a place in the grid, so it
//! starts whatever cell is there. Which note is which place is part of the session; the host hands over what is played.
//! Here, too: filling a scene with several loops at once, and keeping what plays as a scene.

use super::grid::{from_file, insert_scene, name_param, scene_param, whole};
use super::{CommandSpec, always, bad, flag_param, track_param};
use crate::grid::{self, Pad, cell, cell_in, pads, scenes};
use crate::loops::ItemKind;
use crate::{Engine, Result, cmd};
use serde_json::{Value, json};
use soundcraft_mix::{Cell, has_cells};
use soundcraft_model::{Clip, Track, TrackId, TrackKind};

/// The note of the first pad on most controllers.
const FIRST_NOTE: i64 = 36;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "grid.pad_set",
            "Assign Pad",
            [],
            None,
            "{note: 0..127, channel?: 1..16 (any), track?, scene?} — the note starts the cell of `track` in `scene`; with `scene` alone the scene, with `track` alone it stops the track, with neither every cell. Takes the place of what the note did, and of the place's other note",
            always,
            set
        ),
        cmd!(
            "grid.pads_fill",
            "Assign Pads",
            [],
            None,
            "{first?: lowest note (36), columns?: 1..16 (4), rows?: 1..16 (4), step?: notes from row to row (columns), top_first?: false (the first track is on the row of the lowest notes)} — a block of pads for the first tracks with cells and the first scenes, in place of all others → {pads}",
            always,
            fill
        ),
        cmd!("grid.pad_clear", "Forget Pad", [], None, "{note?: every one, channel?: 1..16} → {removed}", always, clear),
        cmd!(
            live "grid.pad",
            "Play Pad",
            [],
            None,
            "{note: 0..127, channel?: 1..16 (1), down?: true (false lets it go)} — does what the pad is assigned to; an empty cell of a record-enabled track is recorded into → {does: cell|scene|stop|record|nothing}",
            always,
            play
        ),
        cmd!(
            "grid.scene_fill",
            "Add Loops to Scene",
            [],
            None,
            "{paths: files, scene: id or name, track?: the first to fill, conform?: true, transpose?: false} — each goes to the next track of its kind that is empty there, or to a new one → {cells}",
            always,
            scene_fill
        ),
        cmd!(
            "grid.scene_capture",
            "Capture Playing Cells to a New Scene",
            [],
            None,
            "{name?, index?: from 0 (the end)} — copies of the cells that play now → {scene, cells}",
            always,
            capture
        ),
    ]
}

fn note_of(cmd: &str, p: &Value) -> Result<(Option<u8>, Option<u8>)> {
    let byte = |v: Option<i64>| v.and_then(|v| u8::try_from(v).ok());
    Ok((byte(whole(cmd, p, "note", 0..=127)?), byte(whole(cmd, p, "channel", 1..=16)?)))
}

fn set(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "grid.pad_set";
    let (note, channel) = note_of(CMD, p)?;
    let note = note.ok_or_else(|| bad(CMD, "`note` required"))?;
    let track = track_param(e, CMD, p, "track")?;
    if let Some(t) = track.and_then(|t| e.session().track(t)).filter(|t| !has_cells(t.kind)) {
        return Err(bad(CMD, format!("{} has no cells", t.name)));
    }
    let pad = Pad { note, channel, track, scene: scene_param(e.session(), CMD, p)? };
    let mut all = pads(e.session());
    all.retain(|x| !x.hears_as(&pad) && (x.track, x.scene) != (pad.track, pad.scene));
    all.push(pad);
    grid::set_pads(e.session_mut(), all)?;
    Ok(json!({}))
}

fn fill(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "grid.pads_fill";
    let first = whole(CMD, p, "first", 0..=127)?.unwrap_or(FIRST_NOTE);
    let columns = whole(CMD, p, "columns", 1..=16)?.unwrap_or(4);
    let rows = whole(CMD, p, "rows", 1..=16)?.unwrap_or(4);
    let step = whole(CMD, p, "step", 1..=127)?.unwrap_or(columns);
    let top_first = flag_param(p, CMD, "top_first")?;
    let s = e.session();
    let tracks: Vec<TrackId> = s.tracks.iter().filter(|t| has_cells(t.kind)).map(|t| t.id).collect();
    let mut all = Vec::new();
    for (track, row) in tracks.iter().zip(0..rows) {
        let row = if top_first { rows - 1 - row } else { row };
        for (scene, column) in scenes(s).iter().zip(0..columns) {
            if let Some(note) = u8::try_from(first + row * step + column).ok().filter(|n| *n < 128) {
                all.push(Pad { note, channel: None, track: Some(*track), scene: Some(scene.id) });
            }
        }
    }
    let n = all.len();
    grid::set_pads(e.session_mut(), all)?;
    Ok(json!({"pads": n}))
}

fn clear(e: &mut Engine, p: &Value) -> Result<Value> {
    let (note, channel) = note_of("grid.pad_clear", p)?;
    let mut all = pads(e.session());
    let before = all.len();
    all.retain(|x| note.is_some_and(|n| n != x.note) || channel.is_some_and(|c| x.channel.is_some_and(|own| own != c)));
    let removed = before - all.len();
    if removed > 0 {
        grid::set_pads(e.session_mut(), all)?;
    }
    Ok(json!({"removed": removed}))
}

fn play(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "grid.pad";
    let (note, channel) = note_of(CMD, p)?;
    let note = note.ok_or_else(|| bad(CMD, "`note` required"))?;
    let down = p.get("down").and_then(Value::as_bool).unwrap_or(true);
    let s = e.session();
    let pad = pads(s).into_iter().find(|x| x.hears(channel.unwrap_or(1), note));
    let (does, id, params) = match pad.map(|x| (x.track.and_then(|t| s.track(t)), x)) {
        // Of a track that is gone.
        Some((None, Pad { track: Some(_), .. })) | None => ("nothing", "", Value::Null),
        Some((Some(t), Pad { scene: Some(scene), .. })) => match cell_in(t, scene) {
            Some((c, _)) => ("cell", "grid.trigger", json!({"cell": c.id, "down": down})),
            None if down && t.mixer.record_arm => ("record", "grid.record_cell", json!({"track": t.id, "scene": scene})),
            None => ("nothing", "", Value::Null),
        },
        Some(_) if !down => ("nothing", "", Value::Null),
        Some((Some(t), _)) => ("stop", "grid.stop", json!({"track": t.id})),
        Some((None, Pad { scene: Some(scene), .. })) => ("scene", "grid.launch_scene", json!({"scene": scene})),
        Some((None, _)) => ("stop", "grid.stop_all", json!({})),
    };
    if !id.is_empty() {
        e.execute(id, &params)?;
    }
    Ok(json!({"does": does}))
}

fn scene_fill(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "grid.scene_fill";
    let paths: Option<Vec<String>> =
        p.get("paths").and_then(Value::as_array).map(|l| l.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect());
    let paths = paths.filter(|l| !l.is_empty()).ok_or_else(|| bad(CMD, "`paths` must be a list of files"))?;
    let scene = scene_param(e.session(), CMD, p)?.ok_or_else(|| bad(CMD, "`scene` required"))?;
    let first = track_param(e, CMD, p, "track")?;
    let from = first.and_then(|t| e.session().track_index(t)).unwrap_or(0);
    let mut made = Vec::new();
    for path in paths {
        let kind = ItemKind::of(std::path::Path::new(&path)).ok_or_else(|| bad(CMD, format!("{path} is not an audio or MIDI file")))?;
        // A track with fewer channels than the file wouldn't play all of it.
        let width = match kind {
            ItemKind::Audio => usize::from(crate::io::probe_file(std::path::Path::new(&path))?.channels),
            ItemKind::Midi => 0,
        };
        let fits = |t: &Track| match kind {
            ItemKind::Audio => t.kind == TrackKind::Audio && t.channels() >= width,
            ItemKind::Midi => matches!(t.kind, TrackKind::Instrument | TrackKind::Midi),
        };
        let free = e.session().tracks.iter().skip(from).find(|t| fits(t) && cell_in(t, scene).is_none()).map(|t| t.id);
        let mut one = json!({"path": path, "scene": scene});
        if let Some(t) = free {
            one["track"] = json!(t);
        }
        for key in ["conform", "transpose"] {
            if let Some(v) = p.get(key) {
                one[key] = v.clone();
            }
        }
        made.push(from_file(e, &one)?);
    }
    Ok(json!({"cells": made}))
}

fn capture(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "grid.scene_capture";
    let index = whole(CMD, p, "index", 0..=grid::MAX_SCENES as i64)?.and_then(|i| usize::try_from(i).ok());
    let playing = e.session().tracks.iter().filter_map(|t| e.grid_feed().track(t.id)?.playing);
    let found: Vec<(TrackId, Clip, Cell)> = playing.filter_map(|id| cell(e.session(), id)).map(|(t, c, of)| (t, c.clone(), of)).collect();
    if found.is_empty() {
        return Err(bad(CMD, "no cell plays"));
    }
    let scene = insert_scene(e, CMD, name_param(p), index)?;
    let s = e.session_mut();
    let mut made = Vec::new();
    for (t, mut clip, of) in found {
        grid::renew(s, &mut clip);
        made.push(grid::put(s, t, clip, Cell { scene, ..of }));
    }
    Ok(json!({"scene": scene, "cells": made}))
}
