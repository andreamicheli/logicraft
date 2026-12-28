//! Option-clicks on insert and send slots in the Studio layout: Option bypasses (a send mutes), Command-Option removes.

use crate::SoundApp;
use egui::{Modifiers, Response, Ui};
use serde_json::json;
use soundcraft_model::TrackId;

/// The held keys, when `resp` was clicked with Option in the Studio layout.
fn option(app: &SoundApp, ui: &Ui, resp: &Response) -> Option<Modifiers> {
    let m = ui.input(|i| i.modifiers);
    (super::on(app) && resp.clicked() && m.alt && !m.shift).then_some(m)
}

fn run(app: &mut SoundApp, id: &str, params: serde_json::Value) {
    if let Err(e) = app.run(id, params) {
        app.ui.say(e);
    }
}

/// An Option-click on the used insert slot `slot`. Returns whether the click was one.
pub(crate) fn insert(app: &mut SoundApp, ui: &Ui, resp: &Response, track: TrackId, slot: usize) -> bool {
    let Some(m) = option(app, ui, resp) else { return false };
    if m.command {
        run(app, "mix.insert_remove", json!({"track": track.0, "slot": slot}));
    } else {
        let bypassed = app.engine.session().track(track).and_then(|t| t.mixer.inserts.get(slot)?.as_ref()).is_some_and(|i| i.bypass);
        run(app, "mix.insert_bypass", json!({"track": track.0, "slot": slot, "bypass": !bypassed}));
    }
    true
}

/// An Option-click on the used send slot `slot`. Returns whether the click was one.
pub(crate) fn send(app: &mut SoundApp, ui: &Ui, resp: &Response, track: TrackId, slot: usize) -> bool {
    let Some(m) = option(app, ui, resp) else { return false };
    if m.command {
        run(app, "mix.send_remove", json!({"track": track.0, "slot": slot}));
    } else {
        run(app, "track.mute_send", json!({"track": track.0, "slot": slot}));
    }
    true
}
