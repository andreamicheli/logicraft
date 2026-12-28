//! The regions the roll shows: the edited one, and the other selected MIDI regions, which are edited with it, dimmed or
//! left out ([`Others`]). `app.midi.selected` names the edited region's chosen notes, [`Run::also`] those of the others.

use super::view::View;
use super::{Edited, Run, edited, note_command, run_state};
use crate::SoundApp;
use crate::studio::editors::{Others, RollTool};
use egui::Ui;
use serde_json::{Value, json};
use soundcraft_midi::Note;
use soundcraft_model::{Clip, ClipContent, ClipId, Session};
use std::collections::BTreeMap;

/// The most regions shown beside the edited one.
const MOST: usize = 64;

/// The chosen notes of a region that is edited along.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::studio) struct Also {
    /// Its notes when they were chosen: once they are others, the numbers mean nothing.
    notes: Vec<Note>,
    pub(super) selected: Vec<usize>,
}

/// Another region the roll shows.
pub(super) struct Other {
    pub(super) id: ClipId,
    /// Its first tick and its length.
    pub(super) base: i64,
    pub(super) len: i64,
    pub(super) colour: [u8; 3],
    pub(super) notes: Vec<Note>,
    pub(super) selected: Vec<usize>,
}

pub(super) fn colour_of(s: &Session, id: ClipId) -> [u8; 3] {
    s.find_clip(id).and_then(|(t, c)| c.color.or_else(|| s.track(t).map(|t| t.color))).unwrap_or([128; 3])
}

/// The first tick of `c` and its length.
fn span(s: &Session, c: &Clip) -> (i64, i64) {
    let base = s.tempo.samples_to_ticks(c.start, s.sample_rate);
    (base, (s.tempo.samples_to_ticks(c.end(), s.sample_rate) - base).max(1))
}

/// Whether the other regions' notes are edited too.
pub(super) fn together(app: &SoundApp) -> bool {
    app.ui.studio.editor.others == Others::Edit
}

/// The other selected MIDI regions, unless they are hidden.
pub(super) fn others(app: &SoundApp, clip: &Edited) -> Vec<Other> {
    if app.ui.studio.editor.others == Others::Hide {
        return Vec::new();
    }
    let s = app.engine.session();
    let ids = s.edit.selected_clips.iter().filter(|id| **id != clip.id);
    ids.filter_map(|id| {
        let (_, c) = s.find_clip(*id)?;
        let ClipContent::Midi { sequence } = &c.content else { return None };
        let (base, len) = span(s, c);
        let selected = app.ui.studio.editor.run.also.get(&id.0).map(|a| a.selected.clone()).unwrap_or_default();
        Some(Other { id: *id, base, len, colour: colour_of(s, *id), notes: sequence.notes.clone(), selected })
    })
    .take(MOST)
    .collect()
}

/// Forget chosen notes of regions that are no longer edited along, or whose notes something else changed.
pub(super) fn prune(app: &mut SoundApp) {
    if app.ui.studio.editor.run.also.is_empty() {
        return;
    }
    let s = app.engine.session_arc();
    let (on, main) = (together(app), app.midi.clip);
    run_state(app).also.retain(|id, a| {
        let id = ClipId(*id);
        on && Some(id) != main
            && s.edit.selected_clips.contains(&id)
            && matches!(s.find_clip(id).map(|c| &c.1.content), Some(ClipContent::Midi { sequence }) if sequence.notes == a.notes)
    });
}

pub(super) fn any_selected(app: &SoundApp) -> bool {
    !app.midi.selected.is_empty() || app.ui.studio.editor.run.also.values().any(|a| !a.selected.is_empty())
}

pub(super) fn clear(app: &mut SoundApp) {
    select_only(app, Vec::new());
}

/// Choose these notes of the edited region and no others.
pub(super) fn select_only(app: &mut SoundApp, notes: Vec<usize>) {
    app.midi.selected = notes;
    let run = run_state(app);
    run.also.clear();
    run.range = None;
}

/// Choose the notes `keep` accepts, in every region that is edited; `add` keeps the ones chosen before.
/// `keep` gets the region's first tick and a note.
pub(super) fn select_where(app: &mut SoundApp, clip: &Edited, base: i64, add: bool, keep: impl Fn(i64, &Note) -> bool) {
    let old = if add { std::mem::take(&mut app.midi.selected) } else { Vec::new() };
    let pick = |base: i64, notes: &[Note], old: &[usize]| -> Vec<usize> {
        notes.iter().enumerate().filter(|(i, n)| old.contains(i) || keep(base, n)).map(|(i, _)| i).collect()
    };
    let mut also = BTreeMap::new();
    if together(app) {
        for o in others(app, clip) {
            let selected = pick(o.base, &o.notes, if add { &o.selected } else { &[] });
            if !selected.is_empty() {
                also.insert(o.id.0, Also { notes: o.notes, selected });
            }
        }
    }
    app.midi.selected = pick(base, &clip.notes, &old);
    let run = run_state(app);
    run.also = also;
    run.range = None;
}

/// A press on a note of another region makes that the edited one, keeping what is chosen in both.
pub(super) fn pick(app: &mut SoundApp, ui: &Ui, v: &View, resp: &egui::Response, clip: &Edited) -> bool {
    let (pressed, at, command) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.press_origin(), i.modifiers.command));
    let ed = &app.ui.studio.editor;
    let tool = if command { ed.command_tool } else { ed.tool };
    let Some(p) = at.filter(|_| pressed && together(app) && (resp.is_pointer_button_down_on() || resp.clicked())) else { return false };
    if matches!(tool, RollTool::Brush | RollTool::TimeRange) || v.hit(&clip.notes, p).is_some() {
        return false;
    }
    let Some(to) = others(app, clip).into_iter().find(|o| v.hit_from(o.base, &o.notes, p).is_some()) else { return false };
    make_main(app, clip, to.id)
}

/// Edit region `to`; the one edited so far stays selected with its chosen notes.
pub(super) fn make_main(app: &mut SoundApp, clip: &Edited, to: ClipId) -> bool {
    let rest = app.engine.session().edit.selected_clips.iter().filter(|x| **x != to).map(|x| x.0);
    let mut ids: Vec<u64> = std::iter::once(to.0).chain(rest).collect();
    if !ids.contains(&clip.id.0) {
        ids.push(clip.id.0);
    }
    if let Err(e) = app.run("edit.select", json!({"clips": ids})) {
        app.ui.say(e);
        return false;
    }
    let was = std::mem::take(&mut app.midi.selected);
    app.midi.switch_clip(to);
    let fit = (app.doc_epoch, to.0);
    let run = run_state(app);
    run.fitted = Some(fit);
    let chosen = run.also.remove(&to.0).map(|a| a.selected).unwrap_or_default();
    if !was.is_empty() {
        run.also.insert(clip.id.0, Also { notes: clip.notes.clone(), selected: was });
    }
    app.midi.selected = chosen;
    true
}

/// Run a note command on the chosen notes of every region, as one undo step. `own` adds a region's own parameters,
/// from its first tick.
pub(super) fn command_with(app: &mut SoundApp, id: &str, params: Value, own: impl Fn(i64) -> Value) -> Option<Value> {
    let clip = edited(app)?;
    let s = app.engine.session_arc();
    let base = |id: u64| s.find_clip(ClipId(id)).map_or(0, |(_, c)| span(&s, c).0);
    let mut chosen: BTreeMap<u64, Vec<usize>> = run_state(app).also.iter().map(|(id, a)| (*id, a.selected.clone())).collect();
    chosen.insert(clip.id.0, app.midi.selected.clone());
    chosen.retain(|_, notes| !notes.is_empty());
    let entries: Vec<Value> = chosen
        .into_iter()
        .map(|(id, notes)| {
            let mut entry = json!({"clip": id, "indices": notes});
            merge(&mut entry, own(base(id)));
            entry
        })
        .collect();
    run_on(app, id, params, entries)
}

/// [`command_with`] without parameters of a region's own.
pub(super) fn command(app: &mut SoundApp, id: &str, params: Value) -> Option<Value> {
    command_with(app, id, params, |_| Value::Null)
}

/// Run a note command on `marked` notes, by region, as one undo step.
pub(super) fn command_on(app: &mut SoundApp, id: &str, params: Value, marked: impl IntoIterator<Item = (u64, usize)>) -> Option<Value> {
    let mut chosen: BTreeMap<u64, Vec<usize>> = BTreeMap::new();
    for (clip, note) in marked {
        chosen.entry(clip).or_default().push(note);
    }
    run_on(app, id, params, chosen.into_iter().map(|(id, notes)| json!({"clip": id, "indices": notes})).collect())
}

fn merge(into: &mut Value, from: Value) {
    if let (Some(into), Value::Object(from)) = (into.as_object_mut(), from) {
        into.extend(from);
    }
}

fn run_on(app: &mut SoundApp, id: &str, mut params: Value, entries: Vec<Value>) -> Option<Value> {
    let main = edited(app)?.id.0;
    if let [only] = entries.as_slice()
        && only["clip"] == json!(main)
    {
        merge(&mut params, only.clone());
        return note_command(app, id, params);
    }
    if entries.is_empty() {
        return None;
    }
    let reply = match app.run_note_edit("midi.notes_each", json!({"command": id, "params": params, "clips": entries})) {
        Ok(reply) => reply,
        Err(e) => {
            app.ui.say(e);
            return None;
        }
    };
    let s = app.engine.session_arc();
    for r in reply["results"].as_array().into_iter().flatten() {
        let Some(id) = r["clip"].as_u64() else { continue };
        let Ok(selected) = serde_json::from_value::<Vec<usize>>(r["indices"].clone()) else { continue };
        if id == main {
            app.midi.selected = selected;
        } else if let Some(ClipContent::Midi { sequence }) = s.find_clip(ClipId(id)).map(|c| &c.1.content) {
            run_state(app).also.insert(id, Also { notes: sequence.notes.clone(), selected });
        }
    }
    Some(reply)
}

/// The part of [`Run`] an edit that keeps every note in place must not lose: what is chosen.
pub(super) fn keeping_selection(app: &mut SoundApp, edit: impl FnOnce(&mut SoundApp)) {
    let main = app.midi.selected.clone();
    let also: Vec<(u64, Vec<usize>)> = run_state(app).also.iter().map(|(id, a)| (*id, a.selected.clone())).collect();
    edit(app);
    app.midi.selected = main;
    let s = app.engine.session_arc();
    let Run { also: now, .. } = run_state(app);
    now.clear();
    for (id, selected) in also {
        if let Some(ClipContent::Midi { sequence }) = s.find_clip(ClipId(id)).map(|c| &c.1.content) {
            now.insert(id, Also { notes: sequence.notes.clone(), selected });
        }
    }
}
