//! The Studio layout's keys. They come after the person's own shortcuts and before the defaults, and only there. A key
//! typed into a text field never gets here: `shortcuts::handle` leaves it to the field.
//!
//! To add one, add a row: its chord as `shortcuts::parse` reads it, a command and its parameters as JSON.

use crate::SoundApp;
use egui::{Key, Modifiers};
use serde_json::Value;

/// A key, the command it runs and that command's parameters.
pub struct StudioKey {
    pub chord: &'static str,
    pub command: &'static str,
    pub params: &'static str,
}

const fn key(chord: &'static str, command: &'static str, params: &'static str) -> StudioKey {
    StudioKey { chord, command, params }
}

pub const KEYS: &[StudioKey] = &[
    // Transport.
    key("Space", "transport.toggle", "{}"),
    key("R", "transport.record", "{}"),
    key("C", "studio.cycle", "{}"),
    key("K", "options.click", "{}"),
    key("Enter", "transport.rtz", "{}"),
    key(",", "studio.step", r#"{"bars": -1}"#),
    key(".", "studio.step", r#"{"bars": 1}"#),
    // Panes.
    key("Y", "studio.toggle_pane", r#"{"pane": "library"}"#),
    key("I", "studio.toggle_pane", r#"{"pane": "inspector"}"#),
    key("B", "studio.toggle_pane", r#"{"pane": "quick_controls"}"#),
    key("X", "studio.toggle_pane", r#"{"pane": "mixer"}"#),
    key("E", "studio.toggle_pane", r#"{"pane": "editors"}"#),
    key("P", "studio.editor", r#"{"view": "piano_roll"}"#),
    key("O", "studio.toggle_pane", r#"{"pane": "loop_browser"}"#),
    key("F", "studio.toggle_pane", r#"{"pane": "file_browser"}"#),
    key("D", "studio.toggle_pane", r#"{"pane": "list_editors"}"#),
    key("G", "studio.toggle_pane", r#"{"pane": "global_tracks"}"#),
    key("A", "studio.automation_view", "{}"),
    key("W", "studio.warp_view", "{}"),
    // Tools, tracks and regions.
    key("T", "studio.tool_menu", "{}"),
    key("M", "mix.mute", "{}"),
    key("S", "mix.solo", "{}"),
    key("L", "studio.loop_regions", "{}"),
    key("Cmd+T", "studio.split", "{}"),
    key("Cmd+J", "edit.heal", "{}"),
    key("Cmd+R", "edit.repeat", r#"{"count": 1}"#),
    key("Cmd+U", "studio.cycle_selection", "{}"),
    key("Cmd+Z", "edit.undo", "{}"),
    key("Cmd+Shift+Z", "edit.redo", "{}"),
];

/// The chord's text, when a command has a Studio key, for its tooltip.
pub(crate) fn chord_of(command: &str, params: &Value) -> Option<&'static str> {
    KEYS.iter().find(|k| k.command == command && params_of(k) == *params).map(|k| k.chord)
}

fn params_of(k: &StudioKey) -> Value {
    serde_json::from_str(k.params).unwrap_or_default()
}

/// Run the command `pressed` has in the Studio layout, unless the person gave that command keys of their own. A failure shows in the status line.
pub(crate) fn run(app: &mut SoundApp, pressed: Key, mods: Modifiers, mac: bool) -> bool {
    // The piano roll's own keys, while it is the pane in hand.
    if super::piano_roll::take_key(app, pressed, mods, mac) {
        return true;
    }
    let Some(k) = KEYS.iter().filter(|k| crate::keymap::keeps_default(k.command)).find(|k| {
        crate::shortcuts::parse(k.chord).is_some_and(|(want, key)| {
            // Off a Mac, egui sets both `ctrl` and `command` for Ctrl.
            let ctrl = if mac { mods.ctrl } else { mods.ctrl && !mods.command };
            key == pressed && want.command == mods.command && want.shift == mods.shift && want.alt == mods.alt && want.ctrl == ctrl
        })
    }) else {
        return false;
    };
    if let Err(e) = app.run(k.command, params_of(k)) {
        app.ui.say(e);
    }
    true
}
