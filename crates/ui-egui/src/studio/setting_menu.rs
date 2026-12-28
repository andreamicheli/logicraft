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
        read_states(app, track);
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

/// Reads the hosted plug-ins' own states from their instances, so a copy carries them; says when one gives none.
fn read_states(app: &mut SoundApp, track: TrackId) {
    let hosted: Vec<(TrackId, usize)> = app.engine.session().track(track).map_or_else(Vec::new, |t| {
        let inserts = t.mixer.inserts.iter().enumerate().filter_map(|(i, x)| Some((i, x.as_ref()?)));
        let all = inserts.chain(t.instrument.as_ref().map(|x| (soundcraft_mix::INSTRUMENT_SLOT, x)));
        all.filter(|(_, x)| soundcraft_mix::is_third_party(&x.plugin)).map(|(i, _)| (track, i)).collect()
    });
    if !app.capture_plugin_states_of(&hosted, false).is_empty() {
        app.ui.say(crate::localization::text("A plug-in's own state could not be read: only its parameters are copied").to_owned());
    }
}
