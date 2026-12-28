//! The Solo tool: a region is heard alone for as long as it is held.

use crate::SoundApp;
use serde_json::json;
use soundcraft_model::ClipId;
use soundcraft_time::Samples;

/// The button went down on `clip` at `at`.
pub(super) fn press(app: &mut SoundApp, clip: ClipId, at: Samples) {
    match app.run("transport.solo_region", json!({"clip": clip.0, "from": at})) {
        Ok(_) => app.ui.studio.holding_solo = true,
        Err(e) => app.ui.say(e),
    }
}

/// The button came up: the song is heard whole again.
pub(crate) fn frame(app: &mut SoundApp, ctx: &egui::Context) {
    if app.ui.studio.holding_solo && !ctx.input(|i| i.pointer.primary_down()) {
        app.ui.studio.holding_solo = false;
        if let Err(e) = app.run("transport.solo_region", json!({"on": false})) {
            app.ui.say(e);
        }
    }
}
