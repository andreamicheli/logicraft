//! Starting the grid from the pads of a MIDI controller: what is played on them, and assigning them.

use super::run;
use crate::SoundApp;
use crate::localization::text;
use egui::Ui;
use serde_json::{Value, json};
use soundcraft_engine::grid::{Pad, pads};
use soundcraft_midi::note_name;
use soundcraft_model::TrackId;

/// What a pad stands for: a cell's place, a scene, a track to stop, or, with neither, all of them.
type Target = (Option<TrackId>, Option<u64>);

fn place(note: u8, (track, scene): Target) -> Value {
    let mut p = json!({"note": note});
    if let Some(t) = track {
        p["track"] = json!(t);
    }
    if let Some(s) = scene {
        p["scene"] = json!(s);
    }
    p
}

/// Plays or assigns the pads hit since the last frame.
pub(crate) fn poll(app: &mut SoundApp, ctx: &egui::Context) {
    let Some(feed) = app.midi_inputs.as_ref().map(|m| std::sync::Arc::clone(m.feed())) else { return };
    let wake = ctx.clone();
    feed.on_pad(move || wake.request_repaint());
    if app.ui.studio.grid.learning.is_some() && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        app.ui.studio.grid.learning = None;
        app.ui.say(text("No pad was assigned").to_owned());
    }
    while let Some(hit) = feed.next_pad() {
        if let Some(target) = app.ui.studio.grid.learning.filter(|_| hit.down) {
            app.ui.studio.grid.learning = None;
            if run(app, "grid.pad_set", place(hit.note, target)).is_some() {
                app.ui.say(crate::localized_format!("Pad {note} assigned", note = note_name(hit.note)));
            }
        } else {
            run(app, "grid.pad", json!({"note": hit.note, "channel": hit.channel, "down": hit.down}));
        }
    }
    let notes: Vec<_> = pads(app.engine.session()).iter().map(|p| (p.channel, p.note)).collect();
    feed.want_pads(&notes, app.ui.studio.grid.learning.is_some());
}

fn learn(app: &mut SoundApp, target: Target) {
    let connected = app.midi_connected();
    app.ui.studio.grid.learning = connected.then_some(target);
    app.ui.say(if connected {
        text("Hit the pad to assign, or press Escape").to_owned()
    } else {
        text("No MIDI input is connected: switch one on in Playback Engine").to_owned()
    });
}

/// The menu items that give a place a pad.
pub(super) fn items(app: &mut SoundApp, ui: &mut Ui, target: Target) {
    let now: Option<Pad> = pads(app.engine.session()).into_iter().find(|p| (p.track, p.scene) == target);
    if ui.button(text("Assign MIDI Pad...")).clicked() {
        learn(app, target);
        ui.close();
    }
    if let Some(pad) = now {
        if ui.button(crate::localized_format!("Forget MIDI Pad ({note})", note = note_name(pad.note))).clicked() {
            run(app, "grid.pad_clear", json!({"note": pad.note}));
            ui.close();
        }
    }
}

/// The menu for the pads of the whole grid.
pub(super) fn whole(app: &mut SoundApp, ui: &mut Ui) {
    for (label, params) in [
        ("4 × 4 Pads from C1", json!({"first": 36, "columns": 4, "rows": 4})),
        ("8 × 8 Pads from C1", json!({"first": 36, "columns": 8, "rows": 8})),
        ("8 × 8 Pads, Rows 10 Notes Apart, from the Top", json!({"first": 11, "columns": 8, "rows": 8, "step": 10, "top_first": true})),
        ("8 × 8 Pads, Rows 16 Notes Apart", json!({"first": 0, "columns": 8, "rows": 8, "step": 16})),
    ] {
        if ui.button(text(label)).clicked() {
            if let Some(made) = run(app, "grid.pads_fill", params) {
                app.ui.say(crate::localized_format!("Pads assigned: {n}", n = made["pads"]));
            }
            ui.close();
        }
    }
    ui.separator();
    ui.menu_button(text("Pad for Stop All"), |ui| items(app, ui, (None, None)));
    let some = !pads(app.engine.session()).is_empty();
    if ui.add_enabled(some, egui::Button::new(text("Forget All Pads"))).clicked() {
        run(app, "grid.pad_clear", json!({}));
        ui.close();
    }
}
