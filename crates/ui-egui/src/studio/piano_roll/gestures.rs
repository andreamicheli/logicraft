//! The drags that can cross several regions: the eraser and the mute tool, the brush and the time range.

use super::view::View;
use super::{Drag, Edited, edited, note_command, regions, run_state, snap_to};
use crate::SoundApp;
use crate::studio::editors::grid_ticks;
use egui::Pos2;
use serde_json::{Value, json};
use soundcraft_midi::{Note, is_muted};
use soundcraft_time::TempoMap;
use std::collections::BTreeSet;

/// The note under `p` in the edited region, or in one that is edited along.
pub(super) fn under(app: &SoundApp, v: &View, clip: &Edited, p: Pos2) -> Option<((u64, usize), Note)> {
    let of = |id: u64, base: i64, notes: &[Note]| v.hit_from(base, notes, p).and_then(|(i, _)| notes.get(i).map(|n| ((id, i), *n)));
    of(clip.id.0, v.base, &clip.notes).or_else(|| {
        if !regions::together(app) {
            return None;
        }
        regions::others(app, clip).iter().find_map(|o| of(o.id.0, o.base, &o.notes))
    })
}

pub(super) fn start_mute(app: &SoundApp, v: &View, clip: &Edited, p: Pos2) -> Drag {
    let first = under(app, v, clip, p);
    Drag::Mute { muted: first.is_none_or(|(_, n)| !is_muted(&n)), marked: first.map(|f| f.0).into_iter().collect() }
}

/// Mark the notes between two points of the drag.
pub(super) fn mark(app: &SoundApp, v: &View, clip: &Edited, (from, to): (Pos2, Pos2), marked: &mut BTreeSet<(u64, usize)>) {
    let steps = (from.distance(to) / 3.0).ceil().max(1.0) as usize;
    for k in 0..=steps {
        marked.extend(under(app, v, clip, from.lerp(to, k as f32 / steps as f32)).map(|u| u.0));
    }
}

/// The brush's cell at `p`: where it starts in the region.
fn cell(tempo: &TempoMap, v: &View, by: i64, x: f32) -> Option<i64> {
    let start = snap_to(tempo, v.tick(x), by, true) - v.base;
    (0..v.len).contains(&start).then_some(start)
}

pub(super) fn start_brush(app: &SoundApp, v: &View, p: Pos2) -> Drag {
    let by = grid_ticks(&app.ui.studio.editor.quantize_grid);
    let pitch = v.pitch(p.y);
    let cells = cell(&app.engine.session().tempo, v, by, p.x).map(|c| (c, pitch)).into_iter().collect();
    Drag::Brush { cells, by, pitch }
}

/// Paint from one point to the next; `hold` keeps the pitch.
pub(super) fn brush(tempo: &TempoMap, v: &View, (from, to): (Pos2, Pos2), hold: bool, drag: &mut Drag) {
    let Drag::Brush { cells, by, pitch } = drag else { return };
    let steps = ((to.x - from.x).abs() / (*by as f32 * v.px * 0.5).max(1.0)).ceil().max(1.0) as usize;
    for k in 0..=steps {
        let p = from.lerp(to, k as f32 / steps as f32);
        if !hold {
            *pitch = v.pitch(p.y);
        }
        cells.extend(cell(tempo, v, *by, p.x).map(|c| (c, *pitch)));
    }
}

/// What the end of one of these drags does.
pub(super) fn commit(app: &mut SoundApp, v: &View, clip: &Edited, drag: Drag) {
    match drag {
        Drag::Erase { marked } => {
            if !marked.is_empty() {
                regions::command_on(app, "midi.note_delete", json!({}), marked);
                regions::clear(app);
            }
        }
        Drag::Mute { marked, muted } => {
            if !marked.is_empty() {
                regions::keeping_selection(app, |app| {
                    regions::command_on(app, "midi.notes_mute", json!({"muted": muted}), marked);
                });
            }
        }
        Drag::Brush { cells, by, .. } => {
            let velocity = app.ui.studio.editor.run.velocity.unwrap_or(90);
            let last = (v.len - 1).max(0);
            let notes: Vec<Value> = cells
                .iter()
                .filter(|(start, _)| *start <= last)
                .map(|(start, pitch)| json!({"pitch": pitch, "start_ticks": start, "length_ticks": by, "velocity": velocity}))
                .collect();
            if !notes.is_empty() {
                regions::clear(app);
                note_command(app, "midi.notes_add", json!({"clip": clip.id.0, "notes": notes, "skip_taken": true}));
            }
        }
        Drag::Range { from, to } => select_range(app, v.base, clip, from.min(to), from.max(to)),
        _ => {}
    }
}

/// Choose the time from `from` to `to` and every note that sounds in it.
fn select_range(app: &mut SoundApp, base: i64, clip: &Edited, from: i64, to: i64) {
    if from >= to {
        regions::clear(app);
        return;
    }
    regions::select_where(app, clip, base, false, |base, n| base + n.start < to && base + n.start + n.length > from);
    run_state(app).range = Some((from, to));
}

/// The chosen notes of every region, each with its region's first tick.
pub(super) fn chosen(app: &SoundApp) -> Vec<(i64, Note)> {
    let Some(clip) = edited(app) else { return Vec::new() };
    let base = main_base(app, &clip);
    let mut out: Vec<(i64, Note)> = app.midi.selected.iter().filter_map(|&i| clip.notes.get(i)).map(|n| (base, *n)).collect();
    for o in regions::others(app, &clip) {
        out.extend(o.selected.iter().filter_map(|&i| o.notes.get(i)).map(|n| (o.base, *n)));
    }
    out
}

fn main_base(app: &SoundApp, clip: &Edited) -> i64 {
    let s = app.engine.session();
    s.find_clip(clip.id).map_or(0, |(_, c)| s.tempo.samples_to_ticks(c.start, s.sample_rate))
}

/// The chosen time in ticks of a region starting at `base`.
fn within(range: (i64, i64), base: i64) -> Option<Value> {
    let (from, to) = ((range.0 - base).max(0), range.1 - base);
    (to > from).then(|| json!({"start_ticks": from, "end_ticks": to}))
}

/// Delete the chosen time of the regions that are edited, notes and controllers. False without one.
pub(super) fn delete_range(app: &mut SoundApp) -> bool {
    let Some((range, clip)) = app.ui.studio.editor.run.range.zip(edited(app)) else { return false };
    let mut entries: Vec<Value> = Vec::new();
    let mut add = |id: u64, base: i64| {
        if let Some(mut entry) = within(range, base) {
            entry["clip"] = json!(id);
            entries.push(entry);
        }
    };
    add(clip.id.0, main_base(app, &clip));
    if regions::together(app) {
        for o in regions::others(app, &clip) {
            add(o.id.0, o.base);
        }
    }
    if !entries.is_empty()
        && let Err(e) = app.run_note_edit("midi.notes_each", json!({"command": "midi.range_delete", "clips": entries}))
    {
        app.ui.say(e);
    }
    true
}

/// Copy or cut the chosen time of the edited region. False without one.
pub(super) fn copy_range(app: &mut SoundApp, cut: bool) -> bool {
    let Some((range, clip)) = app.ui.studio.editor.run.range.zip(edited(app)) else { return false };
    let Some(mut params) = within(range, main_base(app, &clip)) else { return true };
    params["clip"] = json!(clip.id);
    let result = if cut { app.run_note_edit("midi.range_cut", params) } else { app.run("midi.range_copy", params) };
    if let Err(e) = result {
        app.ui.say(e);
    }
    if cut {
        regions::clear(app);
    }
    true
}
