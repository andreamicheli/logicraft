//! What the Studio layout adds to a track header's menu.

use crate::SoundApp;
use crate::localization::text;
use egui::Ui;
use serde_json::{Value, json};
use soundcraft_engine::cmd::track_icon::TRACK_ICONS;
use soundcraft_model::TrackId;

fn run(app: &mut SoundApp, ui: &mut Ui, id: &str, params: Value) {
    if let Err(e) = crate::dialogs::run_or_ask(app, id, params) {
        app.ui.say(e);
    }
    ui.close();
}

fn item(app: &mut SoundApp, ui: &mut Ui, label: &str, id: &str, params: Value) {
    if ui.button(text(label)).clicked() {
        run(app, ui, id, params);
    }
}

pub(super) fn extras(app: &mut SoundApp, ui: &mut Ui, track: TrackId) {
    let selected = &app.engine.session().edit.selected_tracks;
    let tracks: Vec<u64> = if selected.contains(&track) { selected.iter().map(|t| t.0).collect() } else { vec![track.0] };
    ui.separator();
    ui.menu_button(text("Track Icon"), |ui| {
        for icon in TRACK_ICONS {
            item(app, ui, icon, "track.icon", json!({"tracks": tracks, "icon": icon}));
        }
        item(app, ui, "Default Icon", "track.icon", json!({"tracks": tracks, "icon": null}));
    });
    item(app, ui, "New Track with the Same Setup", "studio.duplicate_track", json!({}));
    item(app, ui, "Delete Unused Tracks", "studio.delete_unused_tracks", json!({}));
    if ui.button(text("Create Stack")).clicked() {
        // The stack dialog works on the selection.
        if let Err(e) = app.run("edit.select", json!({"tracks": tracks})) {
            app.ui.say(e);
        }
        run(app, ui, "studio.new_stack", json!({}));
    }
    item(app, ui, "Bounce in Place...", "studio.bounce_in_place", json!({"tracks": tracks}));
}
