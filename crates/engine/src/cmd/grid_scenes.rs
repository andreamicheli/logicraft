//! Scenes of the Clip Grid and the tracks area: a scene made from a stretch of the song, and a scene inserted into the
//! song. Also the tracks a cell or a region gets when it is dropped where none is.

use super::grid::{insert_scene, name_param, perform, quantize_param, scene_required, whole};
use super::{CommandSpec, always, bad, position_param, str_param, tracks_param};
use crate::grid::{self, MAX_SCENES, cell_in, scenes};
use crate::{Engine, Result, cmd, edit, io};
use serde_json::{Value, json};
use soundcraft_mix::{CELL_LENGTH, Cell, Quantize, has_cells};
use soundcraft_model::{Clip, Playlist, Session, TrackId, TrackKind};
use soundcraft_time::Range;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "grid.scene_set",
            "Set Scene Properties",
            [],
            None,
            "{scene: id or name, quantize: as grid.set_quantize, or cells} — when its cells start and stop as the scene is started; `cells`: as each of them does on its own",
            always,
            set
        ),
        cmd!(
            "grid.scene_from_range",
            "New Scene from Range",
            [],
            None,
            "{from?: cycle|selection (selection), section?: arrangement section by id or name, start?, end?, tracks?: every one with regions there, name?, index?: from 0 (the end)} → {scene, cells} — a cell for each track with what it plays in the range",
            always,
            from_range
        ),
        cmd!(
            "grid.scene_to_tracks",
            "Insert Scene into Tracks",
            [],
            None,
            "{scene: id or name, at?: position (the playhead), from the start of its bar on, rounds?: 1..1000 (1), insert?: true (moves what follows to the right; false writes over it)} → {clips, start, end} — as long as its longest cell, the shorter ones repeat",
            always,
            to_tracks
        ),
    ]
}

fn set(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "grid.scene_set";
    let id = scene_required(e.session(), CMD, p)?;
    let quantize = match str_param(p, "quantize") {
        Some("cells") => None,
        _ => Some(quantize_param(CMD, p)?.ok_or_else(|| bad(CMD, "`quantize` required"))?),
    };
    let mut all = scenes(e.session());
    let kept = quantize.map(|q| q.id().to_string());
    all.iter_mut().filter(|x| x.id == id).for_each(|x| x.quantize.clone_from(&kept));
    grid::set_scenes(e.session_mut(), all)?;
    Ok(json!({}))
}

/// The range asked for, and what it is called.
fn asked(e: &Engine, cmd: &str, p: &Value) -> Result<(Range, String)> {
    let s = e.session();
    let own = name_param(p);
    let (r, name) = match (p.get("section").filter(|v| !v.is_null()), str_param(p, "from").unwrap_or("selection")) {
        (Some(v), _) => {
            let parts = super::arrangement::parts(s);
            let part = parts.iter().find(|x| v.as_u64() == Some(x.id) || v.as_str() == Some(x.name.as_str()));
            let part = part.ok_or_else(|| bad(cmd, format!("no arrangement section {v}")))?;
            (Range::new(part.start, part.end), part.name.clone())
        }
        (None, "cycle") => (s.edit.timeline_selection, String::new()),
        (None, "selection") => (super::range_param(e, cmd, p)?, String::new()),
        (None, _) => return Err(bad(cmd, "`from` must be cycle or selection")),
    };
    let r = Range::new(r.start.max(0), r.end);
    if r.is_empty() {
        return Err(bad(cmd, "no range: set a cycle range, select one, or pass `start` and `end`"));
    }
    Ok((r, if own.is_empty() { name } else { own }))
}

fn from_range(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "grid.scene_from_range";
    let (r, name) = asked(e, CMD, p)?;
    let index = whole(CMD, p, "index", 0..=MAX_SCENES as i64)?.and_then(|i| usize::try_from(i).ok());
    let only = p.get("tracks").filter(|v| !v.is_null()).map(|_| tracks_param(e, CMD, p)).transpose()?;
    let s = e.session();
    let ticks = {
        let tick = |at| s.tempo.samples_to_ticks(at, s.sample_rate);
        tick(r.end).saturating_sub(tick(r.start))
    };
    if !CELL_LENGTH.contains(&ticks) {
        return Err(bad(CMD, "the range must be from a thirty-second note to 1024 bars of 4/4 long"));
    }
    let plays = |t: &soundcraft_model::Track| t.clips().iter().any(|c| !c.muted && c.range().overlaps(&r));
    let wanted = |t: &&soundcraft_model::Track| only.as_ref().is_none_or(|l| l.contains(&t.id));
    let found = s.tracks.iter().filter(wanted).filter(|t| has_cells(t.kind) && t.freeze().is_none() && plays(t));
    let tracks: Vec<TrackId> = found.map(|t| t.id).collect();
    if tracks.is_empty() {
        return Err(bad(CMD, "no track plays a region there"));
    }
    let scene = insert_scene(e, CMD, name, index)?;
    let mut made = Vec::new();
    for t in tracks {
        let clip = joined(e, CMD, t, r)?;
        let s = e.session_mut();
        let cell = Cell { length: grid::cell_of_length(ticks, scene).length, looped: true, ..grid::cell_of(s, &clip, scene) };
        let cell = Cell { follow: clip.is_audio().then_some(true), ..cell };
        made.push(grid::put(s, t, clip, cell));
    }
    Ok(json!({"scene": scene, "cells": made}))
}

/// What `t` plays in `r` as one clip: the region itself where one covers all of it, else a new one.
fn joined(e: &mut Engine, cmd: &str, t: TrackId, r: Range) -> Result<Clip> {
    let s = e.session_mut();
    let inside: Vec<Clip> =
        s.track(t).map(|t| t.clips().iter().filter(|c| !c.muted && c.range().overlaps(&r)).cloned().collect()).unwrap_or_default();
    if let [one] = inside.as_slice()
        && one.start <= r.start
        && one.end() >= r.end
    {
        let mut clip = one.clone();
        for (at, first) in [(r.end, true), (r.start, false)] {
            if let Some((left, right)) = edit::split_clip(&clip, at, clip.id, edit::TimeCtx::of(s)) {
                clip = if first { left } else { right };
            }
        }
        grid::renew(s, &mut clip);
        return Ok(clip);
    }
    // On a copy of the track, which goes again.
    let name = s.track(t).map(|t| t.name.clone()).unwrap_or_default();
    let mut aside = s.track(t).cloned().ok_or_else(|| bad(cmd, "no such track"))?;
    aside.id = TrackId(s.alloc());
    let (id, midi) = (aside.id, aside.kind.is_midi());
    let mut pl = Playlist::new("aside");
    pl.clips = inside;
    for c in &mut pl.clips {
        grid::renew(s, c);
    }
    (aside.playlists, aside.active_playlist) = (vec![pl], 0);
    s.tracks.push(aside);
    let done = if midi { Ok(edit::consolidate_midi(s, id, r)) } else { io::consolidate(e, cmd, id, r) };
    let s = e.session_mut();
    let made = s.track(id).and_then(|t| t.clips().iter().find(|c| c.range() == r).cloned());
    s.tracks.retain(|x| x.id != id);
    done?;
    let mut clip = made.ok_or_else(|| bad(cmd, format!("what `{name}` plays there can't be joined")))?;
    clip.name = name;
    Ok(clip)
}

fn to_tracks(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "grid.scene_to_tracks";
    let scene = scene_required(e.session(), CMD, p)?;
    let at = position_param(e, CMD, p, "at")?.unwrap_or(e.transport.position).max(0);
    let rounds = whole(CMD, p, "rounds", 1..=1000)?.unwrap_or(1);
    let insert = p.get("insert").and_then(Value::as_bool).unwrap_or(true);
    let s = e.session();
    let long = s.tracks.iter().filter_map(|t| cell_in(t, scene)).map(|(_, cell)| cell.length).max();
    let long = long.ok_or_else(|| bad(CMD, "the scene has no cells"))?.saturating_mul(rounds);
    let r = bars(s, at, long);
    if insert {
        super::event::insert_time(e, &json!({"start": r.start, "end": r.end}))?;
    }
    let launch = json!({"scene": scene, "quantize": "off"});
    let made = perform(e, &json!({"start": r.start, "end": r.end, "launches": [launch]}))?;
    Ok(json!({"clips": made["clips"], "start": r.start, "end": r.end}))
}

/// From the start of the bar `at` is in, for `ticks` rounded up to whole bars, so that what follows stays on its beats.
fn bars(s: &Session, at: soundcraft_time::Samples, ticks: i64) -> Range {
    let tick = s.tempo.samples_to_ticks(at, s.sample_rate);
    let start = s.tempo.bar_start_tick(s.tempo.bar_beat_at_tick(tick).bar);
    let end = Quantize::Bars(1).next(s, start.saturating_add(ticks));
    let sample = |tick| s.tempo.tick_to_samples(tick, s.sample_rate);
    Range::new(sample(start), sample(end))
}

/// A new last track for `clip`, which was on `from`: a copy of that track, without its regions and cells.
pub(super) fn track_for(e: &mut Engine, cmd: &str, clip: &Clip, from: TrackId) -> Result<TrackId> {
    let made = super::track::duplicate(e, &json!({"tracks": [from], "playlists": false, "automation": false}))?;
    let id = made.get("tracks").and_then(|l| l.get(0)).and_then(Value::as_u64).map(TrackId).ok_or_else(|| bad(cmd, "no track was made"))?;
    let s = e.session_mut();
    let name = s.unique_track_name(&clip.name);
    let Some(at) = s.track_index(id) else { return Ok(id) };
    let mut track = s.tracks.remove(at);
    (track.playlists, track.active_playlist) = (vec![Playlist::new(&name)], 0);
    track.name = name;
    track.mixer.record_arm = false;
    // In a folder it stays there, as its sound may go through that.
    let at = if track.folder.is_some() { at } else { s.tracks.len() };
    s.tracks.insert(at.min(s.tracks.len()), track);
    if s.track(id).is_some_and(|t| t.kind == TrackKind::Audio) {
        crate::no_input::assign_first_input(s, id);
    }
    Ok(id)
}
