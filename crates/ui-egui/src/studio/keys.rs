//! The Studio layout's keys. They come after the person's own shortcuts and before the defaults, and only there: while
//! the layout is up they are the defaults, so the Keyboard Shortcuts dialog lists them and can change each one. A key
//! typed into a text field never gets here: `shortcuts::handle` leaves it to the field.
//!
//! To add one, add a row: its chord as `shortcuts::parse` reads it, and a command that needs no parameters. For one
//! choice of a command that takes some, add an entry to [`super::actions::ACTIONS`]. A command's first row is the key
//! it is shown with. `docs/studio/key-commands.md` has the table, with what the keys are on an Italian keyboard.

use egui::{Key, Modifiers};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::LazyLock;

pub const KEYS: &[(&str, &str)] = &[
    // Transport.
    ("Space", "transport.toggle"),
    ("Shift+Space", "transport.play_selection"),
    ("Q", "region.quantize"),
    ("Cmd+Alt+Left", "studio.start_to_playhead"),
    ("Cmd+Alt+Right", "studio.end_to_playhead"),
    ("Cmd+Alt+R", "studio.repeat_dialog"),
    ("Ctrl+F", "studio.toggle_takes"),
    ("Alt+F", "studio.toggle_takes"),
    ("Ctrl+Z", "studio.zoom_focused_track"),
    ("Ctrl+B", "studio.bounce_in_place"),
    ("R", "transport.record"),
    ("Shift+R", "event.retrospective_record"),
    ("C", "studio.cycle"),
    ("Cmd+U", "studio.cycle_selection"),
    ("Cmd+Shift+,", "studio.cycle_back"),
    ("Cmd+Shift+.", "studio.cycle_forward"),
    ("K", "options.click"),
    ("Shift+K", "options.countoff"),
    ("Cmd+K", "studio.musical_typing"),
    ("Enter", "transport.rtz"),
    (",", "studio.bar_back"),
    (".", "studio.bar_forward"),
    ("Shift+,", "studio.bars_back"),
    ("Shift+.", "studio.bars_forward"),
    // Panes.
    ("Y", "studio.library"),
    ("I", "studio.inspector"),
    ("B", "studio.quick_controls"),
    ("X", "studio.mixer"),
    ("E", "studio.editors"),
    ("P", "studio.piano_roll"),
    ("O", "studio.loop_browser"),
    ("F", "studio.file_browser"),
    ("D", "studio.list_editors"),
    ("G", "studio.global_tracks"),
    ("Alt+'", "studio.new_marker"),
    ("Alt+,", "markers.previous"),
    ("Alt+.", "markers.next"),
    ("A", "studio.automation_view"),
    ("W", "studio.warp_view"),
    ("Alt+B", "studio.clip_grid"),
    ("Alt+N", "studio.tracks_area"),
    ("Alt+C", "window.color_palette"),
    ("Alt+K", "window.shortcuts"),
    ("Cmd+,", "setup.preferences"),
    // Zoom and tools.
    ("Cmd+Right", "view.zoom_in"),
    ("Cmd+Left", "view.zoom_out"),
    ("Cmd+Down", "studio.tracks_taller"),
    ("Cmd+Up", "studio.tracks_lower"),
    ("Z", "studio.zoom_fit"),
    ("Cmd+G", "studio.snap"),
    ("Cmd+Shift+G", "studio.new_stack"),
    ("Cmd+Shift+U", "track.unpack_stack"),
    ("T", "studio.tool_menu"),
    // Selecting.
    ("Left", "studio.previous_region"),
    ("Right", "studio.next_region"),
    ("Shift+Left", "studio.add_previous_region"),
    ("Shift+Right", "studio.add_next_region"),
    ("Up", "studio.track_above"),
    ("Down", "studio.track_below"),
    ("Cmd+A", "edit.select_all"),
    ("Alt+Shift+D", "edit.select_none"),
    ("Shift+I", "studio.select_invert"),
    ("Shift+F", "studio.select_following"),
    ("Alt+Shift+F", "studio.select_following_on_track"),
    ("Shift+L", "studio.select_in_cycle"),
    ("Shift+M", "studio.select_muted"),
    ("Shift+O", "studio.select_overlapped"),
    ("Shift+U", "studio.select_empty"),
    ("Shift+C", "studio.select_same_colour"),
    // Regions.
    ("Cmd+Z", "edit.undo"),
    ("Cmd+Shift+Z", "edit.redo"),
    ("Alt+Left", "studio.nudge_left"),
    ("Alt+Right", "studio.nudge_right"),
    ("Alt+Shift+Left", "studio.shorten"),
    ("Alt+Shift+Right", "studio.lengthen"),
    ("Alt+Up", "studio.transpose_up"),
    ("Alt+Down", "studio.transpose_down"),
    ("Alt+Shift+Up", "studio.transpose_octave_up"),
    ("Alt+Shift+Down", "studio.transpose_octave_down"),
    ("L", "studio.loop_regions"),
    ("Cmd+L", "clip.loop"),
    ("Cmd+R", "studio.repeat"),
    ("Cmd+T", "studio.split"),
    ("Cmd+J", "arrange.join"),
    ("Ctrl+M", "edit.mute_clips"),
    ("Cmd+Ctrl+P", "studio.add_plugin"),
    ("Shift+N", "clip.rename"),
    // Tracks.
    ("M", "mix.mute"),
    ("S", "mix.solo"),
    ("Ctrl+R", "mix.record_arm"),
    ("Ctrl+I", "mix.input_monitor"),
    ("Shift+Enter", "studio.rename_track"),
    ("Cmd+Alt+N", "studio.new_tracks_dialog"),
    ("Cmd+Alt+A", "studio.new_audio_track"),
    ("Cmd+Alt+S", "studio.new_instrument_track"),
    ("Cmd+Alt+X", "studio.new_midi_track"),
    ("Cmd+D", "studio.duplicate_track"),
    ("Cmd+Alt+Shift+D", "studio.duplicate_track_content"),
    ("Cmd+Alt+T", "track.scroll_to"),
    ("Cmd+Backspace", "track.delete"),
    ("Cmd+Shift+Backspace", "studio.delete_unused_tracks"),
];

type Chord = (Modifiers, Key);

static CHORDS: LazyLock<Vec<(Chord, &str)>> =
    LazyLock::new(|| KEYS.iter().filter_map(|(chord, id)| Some((crate::shortcuts::parse(chord)?, *id))).collect());

/// Each command's first key here.
static FIRST: LazyLock<HashMap<&str, &str>> = LazyLock::new(|| KEYS.iter().rev().map(|(chord, id)| (*id, *chord)).collect());

/// The defaults of the registry whose keys a command here has.
static TAKEN: LazyLock<std::collections::HashSet<&str>> = LazyLock::new(|| {
    let engine = soundcraft_engine::command_specs().iter().filter_map(|c| c.shortcut);
    let windows = crate::menus::UI_COMMANDS.iter().filter_map(|c| c.3);
    let taken = |chord: &&str| crate::shortcuts::parse(chord).is_some_and(|c| CHORDS.iter().any(|(k, _)| *k == c));
    engine.chain(windows).filter(taken).collect()
});

/// The default keys of command `id` in the Studio layout, where `default` is what it has elsewhere.
pub(crate) fn default_of(id: &str, default: Option<&'static str>) -> Option<&'static str> {
    FIRST.get(id).copied().or_else(|| default.filter(|d| !TAKEN.contains(d)))
}

/// The keys that run `command` with `params` now, for a tooltip or a menu item.
pub(crate) fn chord_of(command: &str, params: &Value) -> Option<String> {
    let action = super::actions::ACTIONS.iter().find(|a| a.1 == command && super::actions::action(a.0).is_some_and(|(_, p)| p == *params));
    let id = action.map(|a| a.0).or_else(|| params.as_object().is_none_or(serde_json::Map::is_empty).then_some(command))?;
    let mac = cfg!(target_os = "macos");
    Some(crate::keymap::shown(id, mac)).filter(|keys| !keys.is_empty())
}

/// The command a key press runs in the Studio layout, unless the person gave that command keys of their own.
pub(crate) fn command_for(pressed: Key, mods: Modifiers, mac: bool) -> Option<&'static str> {
    // Off a Mac, egui sets both `ctrl` and `command` for Ctrl.
    let ctrl = if mac { mods.ctrl } else { mods.ctrl && !mods.command };
    let same = |want: Modifiers| want.command == mods.command && want.shift == mods.shift && want.alt == mods.alt && want.ctrl == ctrl;
    CHORDS.iter().filter(|((want, key), _)| *key == pressed && same(*want)).map(|(_, id)| *id).find(|id| crate::keymap::keeps_default(id))
}

/// The comma or period key that Shift made another character of, as `;` and `:` on an Italian keyboard.
pub(crate) fn in_place_of(key: Key, physical: Option<Key>, mods: Modifiers) -> Option<Key> {
    physical.filter(|p| mods.shift && *p != key && matches!((p, key), (Key::Comma, Key::Semicolon) | (Key::Period, Key::Colon)))
}

/// Whether a key does something to notes in the piano roll.
pub(crate) fn notes_have(key: Key) -> bool {
    matches!(key, Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown)
}

/// Whether a key that is held down goes on running its command.
pub(crate) fn repeats(key: Key) -> bool {
    notes_have(key) || matches!(key, Key::Comma | Key::Period)
}
