//! Cells that wait for the transport: they start together with the next Play.

use super::grid::{ask, cells_param, when};
use super::{CommandSpec, always, bad};
use crate::grid::cell;
use crate::{Engine, Result, cmd};
use serde_json::{Value, json};
use soundcraft_mix::GridAsk;
use soundcraft_model::{ClipId, TrackId};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            live "grid.queue",
            "Queue Cell",
            [],
            None,
            "{cell | cells | track, scene, on?: the other way} → {queued: whether they are now} — starts with the next Play, on the first line of the grid's quantize; one for each track",
            always,
            queue
        ),
        cmd!(
            live "grid.queue_start",
            "Start Queued Cells",
            [],
            None,
            "{quantize?: the grid's} → {cells} — without stopping what plays; starts playback when stopped",
            always,
            start
        ),
    ]
}

/// The cell that waits for Play on a track: one that was queued, or that played when the transport stopped.
fn waits(e: &Engine, t: TrackId) -> Option<ClipId> {
    let state = e.grid_feed().track(t)?;
    state.held.or(state.queued.filter(|_| !e.transport.playing))
}

fn queue(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "grid.queue";
    let ids = cells_param(e, CMD, p)?;
    let found: Vec<(TrackId, ClipId)> = ids.iter().filter_map(|id| cell(e.session(), *id).map(|(t, ..)| (t, *id))).collect();
    let on = match p.get("on") {
        None | Some(Value::Null) => found.iter().any(|(t, id)| waits(e, *t) != Some(*id)),
        Some(v) => v.as_bool().ok_or_else(|| bad(CMD, "`on` must be true or false"))?,
    };
    let own = |(track, id): (TrackId, ClipId)| match on {
        true => Some(GridAsk::Queue { track, cell: Some(id) }),
        // Another one of the track stays.
        false => (waits(e, track) == Some(id)).then_some(GridAsk::Queue { track, cell: None }),
    };
    let asks: Vec<GridAsk> = found.into_iter().filter_map(own).collect();
    ask(e, CMD, &asks)?;
    Ok(json!({"queued": on}))
}

fn start(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "grid.queue_start";
    let quantize = when(e, CMD, p)?;
    let s = e.session();
    let quantize = if quantize == soundcraft_mix::Quantize::Global { soundcraft_mix::global_quantize(s) } else { quantize };
    let found: Vec<(TrackId, ClipId)> = s.tracks.iter().filter_map(|t| waits(e, t.id).map(|id| (t.id, id))).collect();
    if found.is_empty() && e.grid_feed().attached() {
        return Err(bad(CMD, "no cell is queued"));
    }
    let asks: Vec<GridAsk> = found.iter().map(|(track, cell)| GridAsk::Launch { track: *track, cell: *cell, quantize }).collect();
    ask(e, CMD, &asks)?;
    Ok(json!({"cells": found.iter().map(|(_, id)| *id).collect::<Vec<_>>()}))
}
