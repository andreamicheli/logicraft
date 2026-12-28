//! Cut, Copy and Paste of the Clip Grid, over the clipboard of the tracks area: a cell pastes there as a region that plays
//! one round of it, and what was copied there pastes into cells.

use super::edit::clipboard_for_paste;
use super::grid::{cell_param, insert_scene, scene_required};
use super::{CommandSpec, always, bad, has_clipboard, track_param};
use crate::grid::{self, cell, scenes};
use crate::{Clipboard, Engine, Result, cmd};
use serde_json::{Value, json};
use soundcraft_mix::{Cell, has_cells};
use soundcraft_model::{Clip, ClipId, TrackId};
use soundcraft_time::{Range, Samples};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            noundo "grid.copy",
            "Copy Cell",
            [],
            None,
            "{cell | track and scene} → {cell} — grid.paste makes a cell of it again, edit.paste a region that plays one round",
            always,
            |e, p| copy(e, p, "grid.copy").map(|id| json!({"cell": id}))
        ),
        cmd!(
            "grid.cut",
            "Cut Cell",
            [],
            None,
            "{cell | track and scene} → {cell} — as grid.copy, and takes it out of the grid",
            always,
            |e, p| {
                let id = copy(e, p, "grid.cut")?;
                grid::clear(e.session_mut(), |c, _| c.id == id);
                Ok(json!({"cell": id}))
            }
        ),
        cmd!(
            "grid.paste",
            "Paste into Cell",
            [],
            None,
            "{track, scene: id or name} → {cells} — the cell or the regions copied last, in place of what is there; regions of one track go into scenes one after another, those of further tracks onto the next ones",
            has_clipboard,
            paste
        ),
    ]
}

fn copy(e: &mut Engine, p: &Value, cmd: &str) -> Result<ClipId> {
    let id = cell_param(e, cmd, p)?;
    // One round of it as a region, made beside the session.
    let mut s = e.session().clone();
    let (track, raw, settings) = cell(&s, id).map(|(t, clip, of)| (t, clip.clone(), of)).ok_or_else(|| bad(cmd, "no cell there"))?;
    let mut round = grid::region(&mut s, id, 0, settings.length);
    if let Some(t) = s.track(track) {
        round.iter_mut().for_each(|clip| crate::warp::settle_on(t, clip));
    }
    let end = s.tempo.tick_to_samples(settings.length, s.sample_rate).max(1);
    let mut cb = Clipboard::of_range(&s, Range::new(0, end));
    cb.push_clips(&s, 0, round);
    cb.automation.push(Vec::new());
    cb.keep_auto_names(&s);
    cb.keep_sources(&s);
    cb.cell = Some((raw, settings));
    e.clipboard = cb;
    Ok(id)
}

fn paste(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "grid.paste";
    let first = scene_required(e.session(), CMD, p)?;
    let track = track_param(e, CMD, p, "track")?.ok_or_else(|| bad(CMD, "`track` required"))?;
    let wanted = e.clipboard.tracks.len();
    let s = e.session();
    let from = s.track_index(track).unwrap_or(0);
    let tracks: Vec<TrackId> = s.tracks.iter().skip(from).filter(|t| t.id == track || has_cells(t.kind)).map(|t| t.id).take(wanted).collect();
    if e.clipboard.tracks.iter().all(Vec::is_empty) {
        return Err(bad(CMD, "no regions or cells were copied"));
    }
    if tracks.len() < wanted {
        return Err(bad(CMD, format!("regions of {wanted} tracks were copied, and fewer are there from this one on")));
    }
    let cb = clipboard_for_paste(e, CMD, wanted, Samples::MAX)?;
    let mut made = Vec::new();
    // The cell as it was, where this session has what it plays. Elsewhere its round is what came along.
    let whole = cb.cell.clone().filter(|_| cb.held_sources(e.session()).len() == cb.sources.len());
    for (t, clips) in tracks.into_iter().zip(&cb.tracks) {
        let clips: &[Clip] = if whole.is_some() { clips.get(..1).unwrap_or_default() } else { clips };
        let mut all = scenes(e.session());
        let start = all.iter().position(|x| x.id == first).unwrap_or(0);
        for (i, copied) in clips.iter().enumerate() {
            let at = start.saturating_add(i);
            if at >= all.len() {
                insert_scene(e, CMD, String::new(), None)?;
                all = scenes(e.session());
            }
            let scene = all.get(at).map_or(first, |x| x.id);
            let mut clip = whole.as_ref().map_or(copied, |(raw, _)| raw).clone();
            if let Some(why) = grid::refusal(e.session(), &clip, t) {
                return Err(bad(CMD, why));
            }
            let s = e.session_mut();
            clip.auto_name = clip.auto_name.filter(|k| s.auto_names.contains_key(k));
            if let Some(place) = cb.midi_places.get(&copied.id).filter(|_| whole.is_none()) {
                place.fit(s, t, &mut clip, 0);
            }
            let mut cell = whole.as_ref().map_or_else(|| grid::cell_of(s, &clip, scene), |(_, was)| Cell { scene, ..*was });
            if let Some((_, was)) = cb.cell.as_ref().filter(|_| whole.is_none()) {
                cell = Cell { scene, start: 0, ..*was };
            }
            grid::renew(s, &mut clip);
            let id = grid::put(s, t, clip, cell);
            cb.give_effects(s, std::slice::from_ref(copied), &[id]);
            made.push(id);
        }
    }
    e.clipboard = cb;
    Ok(json!({"cells": made}))
}
