//! Several selected strips edited together: a move of the fader, or a click on Mute or Solo, on one of them does the
//! same to the others. Faders keep the distance between them.

use crate::SoundApp;
use serde_json::json;
use soundcraft_model::TrackId;

/// The other selected tracks, when `id` is one of several selected; those its group moves anyway are left out.
fn others(app: &SoundApp, id: TrackId) -> Vec<u64> {
    let s = app.engine.session();
    if !s.edit.selected_tracks.contains(&id) {
        return Vec::new();
    }
    let group = soundcraft_engine::cmd::group_members(s, id, None);
    s.edit.selected_tracks.iter().filter(|t| **t != id && !group.contains(t)).map(|t| t.0).collect()
}

/// The strip's fader dragged from `db` to `next`.
pub(super) fn fader(app: &mut SoundApp, id: TrackId, db: f32, next: f32) {
    crate::mix_window::move_track_fader(app, id, db, next);
    let tracks = others(app, id);
    if !tracks.is_empty() && next != db {
        let params = json!({"tracks": tracks, "delta_db": next - db});
        if let Err(e) = app.engine.execute_merged("mix.volume", &params, &format!("fader:{}", id.0)) {
            app.ui.say(e.to_string());
        }
    }
}

/// A click on the strip's Mute or Solo (`command`, which is on when `on`): with other strips selected and no key held,
/// all of them follow it. Returns whether it did.
pub(super) fn toggle(app: &mut SoundApp, id: TrackId, command: &str, on: bool, modifiers: egui::Modifiers) -> bool {
    let mut tracks = others(app, id);
    if tracks.is_empty() || modifiers.any() {
        return false;
    }
    tracks.push(id.0);
    if let Err(e) = app.run(command, json!({"tracks": tracks, "value": !on})) {
        app.ui.say(e);
    }
    true
}
