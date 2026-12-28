//! What can be done with a place in the grid: its context menu, the Edit commands and the editors.

use super::cell::Here;
use super::{quantize_text, run};
use crate::SoundApp;
use crate::localization::text;
use egui::Ui;
use serde_json::{Value, json};
use soundcraft_engine::grid::{cell_in, refusal, scenes};
use soundcraft_mix::{Cell, PlayFrom, PlayMode, Quantize, global_quantize};
use soundcraft_model::{Clip, ClipContent, ClipId, Track, TrackId};

pub(super) const fn mode_label(mode: PlayMode) -> &'static str {
    match mode {
        PlayMode::StartStop => "Start/Stop",
        PlayMode::Momentary => "While Held",
        PlayMode::Retrigger => "Start Again",
    }
}

pub(super) const fn from_label(from: PlayFrom) -> &'static str {
    match from {
        PlayFrom::Start => "Start",
        PlayFrom::StopPosition => "Stop Position",
        PlayFrom::PlayingPosition => "Playing Cell's Position",
        PlayFrom::PlayheadPosition => "Playhead Position",
    }
}

/// Opens the editor for what is in the cell: the Step Sequencer for a pattern, else the piano roll, or the view of an audio
/// region.
pub(super) fn open_editor(app: &mut SoundApp, clip: &Clip) {
    run(app, "edit.select", json!({"clips": [clip.id.0]}));
    let tab = if clip.extensions.contains_key(soundcraft_engine::pattern::KEY) { "step_sequencer" } else { "piano_roll" };
    if matches!(clip.content, ClipContent::Midi { .. }) {
        run(app, "studio.roll", json!({"tab": tab}));
    }
    run(app, "studio.toggle_pane", json!({"pane": "editors", "value": true}));
}

/// A new cell in its editor: a pattern on a track that has patterns already, else MIDI, and the other with `other`.
pub(super) fn new_in_editor(app: &mut SoundApp, track: &Track, scene: u64, other: bool) {
    let s = app.engine.session_arc();
    let patterns = scenes(&s).iter().any(|x| cell_in(track, x.id).is_some_and(|(c, _)| c.extensions.contains_key(soundcraft_engine::pattern::KEY)));
    new_cell(app, track, scene, if patterns != other { "pattern" } else { "midi" });
    let s = app.engine.session_arc();
    if let Some((clip, _)) = s.track(track.id).and_then(|t| cell_in(t, scene)) {
        open_editor(app, clip);
    }
}

/// An empty MIDI or pattern cell, chosen. An audio track has nothing to make one from.
pub(super) fn new_cell(app: &mut SoundApp, track: &Track, scene: u64, kind: &str) {
    if !track.kind.is_midi() {
        return app.ui.say(text("Drag a loop or an audio region here to fill the cell").to_owned());
    }
    if let Some(made) = run(app, "grid.cell_new", json!({"track": track.id.0, "scene": scene, "kind": kind})) {
        run(app, "edit.select", json!({"clips": [made["clip"]]}));
    }
}

/// Cut, Copy, Paste and Clear on a place.
pub(super) fn edit(app: &mut SoundApp, id: &str, track: TrackId, scene: u64, here: Option<ClipId>) {
    let place = json!({"track": track.0, "scene": scene});
    if id == "edit.paste" {
        run(app, "grid.paste", place);
        return;
    }
    let Some(cell) = here else { return };
    match id {
        "edit.copy" => {
            if run(app, "grid.copy", place).is_some() {
                app.ui.say(text("Cell copied").to_owned());
            }
        }
        "edit.cut" => {
            run(app, "grid.cut", place);
        }
        _ => {
            run(app, "grid.cell_clear", json!({"cells": super::cell::chosen(app, cell)}));
        }
    }
}

/// Copies the cell into the next scene that is empty on its track.
pub(super) fn duplicate(app: &mut SoundApp, track: TrackId, scene: u64, here: Option<ClipId>) {
    let s = app.engine.session_arc();
    let Some((cell, t)) = here.zip(s.track(track)) else { return };
    let next = scenes(&s).iter().map(|x| x.id).skip_while(|x| *x != scene).find(|x| cell_in(t, *x).is_none());
    match next {
        Some(to) => {
            run(app, "grid.cell_move", json!({"cell": cell.0, "scene": to, "copy": true}));
        }
        None => app.ui.say(text("No empty cell follows on this track: add a scene").to_owned()),
    }
}

fn item(app: &mut SoundApp, ui: &mut Ui, on: bool, label: &str, id: &str, params: Value) {
    if ui.add_enabled(on, egui::Button::new(text(label))).clicked() {
        run(app, id, params);
        ui.close();
    }
}

pub(super) fn show(app: &mut SoundApp, ui: &mut Ui, here: &Here<'_>, found: Option<&(&Clip, Cell)>) {
    match found {
        Some((clip, cell)) => full(app, ui, here, clip, cell),
        None => empty(app, ui, here),
    }
}

fn paste(app: &mut SoundApp, ui: &mut Ui, here: &Here<'_>) {
    let from = app.engine.clipboard.tracks.iter().flatten().next();
    let fits = from.is_some_and(|c| refusal(here.s, c, here.track.id).is_none());
    if ui.add_enabled(fits, egui::Button::new(text("Paste"))).clicked() {
        edit(app, "edit.paste", here.track.id, here.scene, None);
        ui.close();
    }
}

fn empty(app: &mut SoundApp, ui: &mut Ui, here: &Here<'_>) {
    let midi = here.track.kind.is_midi();
    let armed = here.track.mixer.record_arm;
    let place = |bars: Option<i64>| json!({"track": here.track.id.0, "scene": here.scene, "bars": bars});
    item(app, ui, armed, "Record until Pressed Again", "grid.record_cell", place(None));
    ui.add_enabled_ui(armed, |ui| {
        ui.menu_button(text("Record with a Set Length"), |ui| {
            for bars in [1, 2, 4, 8, 16] {
                let label = crate::localized_format!("{n} bar(s)", n = bars);
                if ui.button(label).clicked() {
                    run(app, "grid.record_cell", place(Some(bars)));
                    ui.close();
                }
            }
        });
    });
    ui.separator();
    if midi {
        for (label, kind) in [("New MIDI Cell", "midi"), ("New Pattern Cell", "pattern")] {
            if ui.button(text(label)).clicked() {
                new_cell(app, here.track, here.scene, kind);
                ui.close();
            }
        }
    }
    let region = here.s.edit.selected_clips.first().filter(|c| here.s.tracks.iter().any(|t| t.clips().iter().any(|x| x.id == **c)));
    let fits = region.and_then(|c| here.s.find_clip(*c)).is_some_and(|(_, c)| refusal(here.s, c, here.track.id).is_none());
    let params = json!({"clip": region.map(|c| c.0), "track": here.track.id.0, "scene": here.scene});
    item(app, ui, fits, "Copy the Selected Region Here", "grid.cell_from_region", params);
    let path = app.loop_browser.selected.clone();
    let params = json!({"path": path, "track": here.track.id.0, "scene": here.scene, "transpose": !app.ui.studio.loop_original_key});
    item(app, ui, path.is_some(), "Add the Loop Chosen in the Loop Browser", "grid.cell_from_file", params);
    add_loops(app, ui, here.scene, Some(here.track.id));
    add_file(app, ui);
    paste(app, ui, here);
    ui.separator();
    super::pads::items(app, ui, (Some(here.track.id), Some(here.scene)));
}

/// Asks for a file for the place the menu is of, which is the one the cursor is on.
fn add_file(app: &mut SoundApp, ui: &mut Ui) {
    let keys = crate::keymap::shown("file.import_audio", cfg!(target_os = "macos"));
    if ui.add_enabled(app.services.pick_open.is_some(), egui::Button::new(text("Add File...")).shortcut_text(keys)).clicked() {
        run(app, "studio.cell_file_dialog", json!({}));
        ui.close();
    }
}

/// Fills the scene with the loops chosen in the Loop Browser, from `track` down.
pub(super) fn add_loops(app: &mut SoundApp, ui: &mut Ui, scene: u64, track: Option<TrackId>) {
    let paths = app.loop_browser.chosen();
    if ui.add_enabled(paths.len() > 1, egui::Button::new(text("Add the Loops Chosen in the Loop Browser to the Scene"))).clicked() {
        fill(app, &paths, scene, track);
        ui.close();
    }
}

pub(super) fn fill(app: &mut SoundApp, paths: &[String], scene: u64, track: Option<TrackId>) {
    let mut params = json!({"paths": paths, "scene": scene, "transpose": !app.ui.studio.loop_original_key});
    if let Some(t) = track {
        params["track"] = json!(t);
    }
    run(app, "grid.scene_fill", params);
}

fn full(app: &mut SoundApp, ui: &mut Ui, here: &Here<'_>, clip: &Clip, cell: &Cell) {
    let id = clip.id.0;
    if ui.button(text("Edit")).clicked() {
        open_editor(app, clip);
        ui.close();
    }
    let pattern = clip.extensions.contains_key(soundcraft_engine::pattern::KEY);
    if pattern && ui.button(text("Turn Pattern into Notes")).clicked() {
        if run(app, "pattern.to_midi", json!({"clip": id})).is_some() {
            open_editor(app, &Clip { extensions: Default::default(), ..clip.clone() });
        }
        ui.close();
    }
    if ui.button(text("Rename...")).clicked() {
        app.dialogs.open_rename_clip(clip.id, &clip.name);
        ui.close();
    }
    item(app, ui, true, "Color Palette", "window.color_palette", json!({}));
    ui.separator();
    for (label, command) in [("Cut", "edit.cut"), ("Copy", "edit.copy")] {
        if ui.button(text(label)).clicked() {
            edit(app, command, here.track.id, here.scene, Some(clip.id));
            ui.close();
        }
    }
    paste(app, ui, here);
    add_file(app, ui);
    if ui.button(text("Duplicate")).clicked() {
        duplicate(app, here.track.id, here.scene, Some(clip.id));
        ui.close();
    }
    ui.menu_button(text("Move to Scene"), |ui| {
        let all = scenes(here.s);
        for x in all.iter().filter(|x| x.id != here.scene) {
            if ui.button(super::scenes::title(&all, x.id)).clicked() {
                run(app, "grid.cell_move", json!({"cell": id, "scene": x.id}));
                ui.close();
            }
        }
    });
    item(app, ui, true, "Delete", "grid.cell_clear", json!({"cell": id}));
    ui.separator();
    let waits = here.state.held == Some(clip.id) || here.state.queued == Some(clip.id) && !app.engine.transport.playing;
    let label = if waits { "Don't Start with Play" } else { "Start with Play" };
    item(app, ui, true, label, "grid.queue", json!({"cells": super::cell::chosen(app, clip.id), "on": !waits}));
    item(app, ui, here.state.held.is_some() && app.engine.transport.playing, "Start Queued Cells Now", "grid.queue_start", json!({}));
    item(app, ui, true, "Copy to the Tracks at the Playhead", "grid.cell_to_tracks", json!({"cell": id}));
    ui.separator();
    let mut choice = |ui: &mut Ui, on: bool, label: &str, params: Value| {
        if ui.selectable_label(on, label).clicked() {
            run(app, "grid.cell_set", params);
            ui.close();
        }
    };
    choice(ui, cell.looped, text("Loop"), json!({"cell": id, "loop": !cell.looped}));
    ui.menu_button(text("Quantize Start"), |ui| {
        let global = global_quantize(here.s);
        for q in std::iter::once(Quantize::Global).chain(Quantize::ALL.map(|(_, q)| q)) {
            choice(ui, cell.quantize == q, &quantize_text(q, global), json!({"cell": id, "quantize": q.id()}));
        }
    });
    ui.menu_button(text("Play Mode"), |ui| {
        for (key, mode) in PlayMode::ALL {
            choice(ui, cell.mode == mode, text(mode_label(mode)), json!({"cell": id, "mode": key}));
        }
    });
    ui.menu_button(text("Play From"), |ui| {
        for (key, from) in PlayFrom::ALL {
            choice(ui, cell.from == from, text(from_label(from)), json!({"cell": id, "from": key}));
        }
    });
    ui.separator();
    super::pads::items(app, ui, (Some(here.track.id), Some(here.scene)));
}
