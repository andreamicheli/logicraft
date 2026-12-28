//! The items of a strip's Setting menu that act on the whole strip.

use crate::SoundApp;
use egui::Ui;
use serde_json::{Value, json};
use soundcraft_model::TrackId;

/// Where Copy keeps the setting until Paste.
fn clipboard() -> egui::Id {
    egui::Id::unique("studio_strip_setting")
}

fn run(app: &mut SoundApp, id: &str, params: Value) -> Option<Value> {
    app.run(id, params).map_err(|e| app.ui.say(e)).ok()
}

pub(super) fn items(app: &mut SoundApp, ui: &mut Ui, track: TrackId) {
    let text = crate::localization::text;
    let tracks = json!([track.0]);
    if ui.button(text("Bypass All Effects")).clicked() {
        run(app, "track.bypass_inserts", json!({"tracks": tracks}));
        ui.close();
    }
    ui.separator();
    if ui.button(text("Copy Setting")).clicked() {
        if let Some(copied) = run(app, "strip.copy", json!({"tracks": tracks})) {
            ui.data_mut(|d| d.insert_temp(clipboard(), copied["setting"].clone()));
        }
        ui.close();
    }
    let held = ui.data(|d| d.get_temp::<Value>(clipboard()));
    if ui.add_enabled(held.is_some(), egui::Button::new(text("Paste Setting"))).clicked() {
        run(app, "strip.paste", json!({"tracks": tracks, "setting": held}));
        ui.close();
    }
    ui.separator();
    for (label, what) in [("Remove All Plug-ins", "inserts"), ("Remove All Sends", "sends"), ("Reset Channel Strip", "all")] {
        if ui.button(text(label)).clicked() {
            run(app, "strip.clear", json!({"tracks": tracks, "what": what}));
            ui.close();
        }
    }
}
