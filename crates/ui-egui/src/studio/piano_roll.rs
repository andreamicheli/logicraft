//! The Studio layout's piano roll: a local menu row, the inspector, the keyboard, a ruler, the note grid and a
//! controller lane. Every change to the notes is one engine command, so one undo step; the selection is the MIDI
//! editor's (`app.midi`), so copying, cutting and the menus of both layouts act on the same notes.

mod chrome;
mod gestures;
mod grid;
mod lane;
mod note_menu;
mod regions;
pub(super) mod step_input;
mod view;

use super::editors::{RollTool, Snap};
use super::state::Bottom;
use crate::SoundApp;
use crate::keymap::keeps_default;
use crate::shortcuts::{NoteKey, Press, note_key};
use crate::theme::Tokens;
use egui::{Key, Modifiers, Rect, Ui};
use serde_json::{Value, json};
use soundcraft_midi::Note;
use soundcraft_model::{ClipContent, ClipId, TrackId};
use std::collections::{BTreeMap, BTreeSet};

/// The scales the inspector offers: the id `midi.notes_scale` takes and its name.
pub(super) const SCALE_NAMES: [(&str, &str); 11] = [
    ("major", "Major"),
    ("minor", "Minor"),
    ("harmonic_minor", "Harmonic Minor"),
    ("melodic_minor", "Melodic Minor"),
    ("dorian", "Dorian"),
    ("phrygian", "Phrygian"),
    ("lydian", "Lydian"),
    ("mixolydian", "Mixolydian"),
    ("major_pentatonic", "Major Pentatonic"),
    ("minor_pentatonic", "Minor Pentatonic"),
    ("blues", "Blues"),
];

const INSPECTOR_W: f32 = 176.0;
const MENU_H: f32 = 25.0;

/// What a press on the grid or the lane is doing until the button comes up.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Drag {
    /// The selected notes follow the pointer; `grabbed` is the one pressed.
    Move { grabbed: usize, ticks: i64, semitones: i64, copy: bool },
    /// Their ends follow the pointer.
    Resize { grabbed: usize, ticks: i64 },
    /// Their starts do, and their ends stay.
    ResizeStart { grabbed: usize, ticks: i64 },
    /// The velocity tool, or Control and Command with any other: all of them go up or down.
    Velocity { add: i64 },
    /// The pencil: a note being drawn out.
    Create { pitch: u8, start: i64, length: i64 },
    /// The eraser crossing notes, each by its region and number.
    Erase { marked: BTreeSet<(u64, usize)> },
    /// The mute tool crossing notes: all of them become what the first one was not.
    Mute { marked: BTreeSet<(u64, usize)>, muted: bool },
    /// The brush: notes of `by` ticks, by where they start in the region and their pitch. The last one is `pitch`.
    Brush { cells: BTreeSet<(i64, u8)>, by: i64, pitch: u8 },
    /// A stretch of time, in ticks from the session's start.
    Range { from: i64, to: i64 },
    /// A rubber band from `from`.
    Band { from: egui::Pos2, to: egui::Pos2, add: bool },
    /// A velocity stem, or the stems of the selection.
    Stems { add: i64, grabbed: usize },
    /// A controller drawn freehand: the points so far, by tick.
    Draw { points: std::collections::BTreeMap<i64, i32> },
}

/// The roll's working state: nothing here is saved.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Run {
    /// The clip whose notes the view was last fitted to, and in which document.
    pub(super) fitted: Option<(u64, u64)>,
    /// Ticks at the grid's left edge and points above its top.
    pub(super) left: f32,
    pub(super) top: f32,
    /// A drag in progress, the clip and notes it started on.
    pub(super) drag: Option<(ClipId, Vec<Note>, Drag)>,
    /// A key of the keyboard or a note sounding under the pointer.
    pub(super) sounding: Option<u8>,
    /// The tool menu, where it opened, and whether it sets the Command-click tool.
    pub(super) tool_menu: Option<(egui::Pos2, bool)>,
    /// What the pencil makes: the last length and velocity.
    pub(super) length: Option<i64>,
    pub(super) velocity: Option<u8>,
    /// Keys go to the roll: the last press was in it.
    pub(super) in_hand: bool,
    /// A key moved the selection: scroll to it.
    pub(super) reveal: bool,
    /// Where the editors were drawn last.
    pub(super) area: Option<Rect>,
    /// What the pointer is over: pitch and tick from the start of the session.
    pub(super) pointer: Option<(u8, i64)>,
    /// The chosen notes of the other regions that are edited along, by region.
    pub(super) also: BTreeMap<u64, regions::Also>,
    /// The time chosen with the Time Range tool, in ticks from the session's start.
    pub(super) range: Option<(i64, i64)>,
    pub(super) step: Option<step_input::StepInput>,
}

/// Whether what is played is written into the roll's region step by step.
pub(super) fn step_input_on(app: &SoundApp) -> bool {
    app.ui.studio.editor.run.step.is_some() && showing(app)
}

fn run_state(app: &mut SoundApp) -> &mut Run {
    &mut app.ui.studio.editor.run
}

/// Whether the piano roll is what the editors show.
fn showing(app: &SoundApp) -> bool {
    super::on(app)
        && app.ui.studio.bottom == Some(Bottom::Editors)
        && !app.ui.studio.editor.score
        && soundcraft_engine::cmd::MidiEditorView::current(app.engine.session()) != soundcraft_engine::cmd::MidiEditorView::StepGrid
        && crate::midi_editor::target_clip(app).is_some()
}

/// Whether the roll is in hand: it has the pointer, or the last press was in it.
/// The last press was in the roll, so the keys are its.
pub(super) fn pressed_last(app: &SoundApp) -> bool {
    showing(app) && app.ui.studio.editor.run.in_hand
}

fn in_hand(app: &SoundApp) -> bool {
    let run = &app.ui.studio.editor.run;
    let hovered = app.docking_context.as_ref().and_then(|c| c.pointer_hover_pos().zip(run.area)).is_some_and(|(p, r)| r.contains(p));
    hovered || run.in_hand
}

/// Note where the pointer presses, before the pane's widgets: a press in the roll gives it the keys, and one in the
/// tracks above takes them and the note selection away, so Delete goes to regions again.
pub(super) fn note_presses(app: &mut SoundApp, ui: &Ui, area: Rect, roll: bool) {
    let (pressed, at) = ui.input(|i| (i.pointer.any_pressed(), i.pointer.press_origin()));
    let run = run_state(app);
    run.area = roll.then_some(area);
    if !pressed {
        return;
    }
    let Some(at) = at else { return };
    // A menu floating over the pane belongs to it.
    if ui.ctx().layer_id_at(at).is_some_and(|l| l.order != egui::Order::Background) {
        return;
    }
    run.in_hand = roll && area.contains(at);
    // The title bar is part of the pane.
    if at.y < area.min.y - 27.0 && at.y > super::CONTROL_BAR_H {
        regions::clear(app);
    }
}

/// The edited clip with its track, as the roll reads it.
pub(super) struct Edited {
    pub(super) id: ClipId,
    pub(super) track: TrackId,
    pub(super) notes: Vec<Note>,
}

pub(super) fn edited(app: &SoundApp) -> Option<Edited> {
    let id = crate::midi_editor::target_clip(app)?;
    let (track, clip) = app.engine.session().find_clip(id)?;
    let ClipContent::Midi { sequence } = &clip.content else { return None };
    Some(Edited { id, track, notes: sequence.notes.clone() })
}

/// Run one note command on the edited clip, and select the notes it says it made or moved.
pub(super) fn note_command(app: &mut SoundApp, id: &str, params: Value) -> Option<Value> {
    match app.run_note_edit(id, params) {
        Ok(reply) => {
            if let Some(i) = reply["index"].as_u64() {
                app.midi.selected = vec![i as usize];
            } else if let Ok(indices) = serde_json::from_value::<Vec<usize>>(reply["indices"].clone()) {
                app.midi.selected = indices;
            }
            Some(reply)
        }
        Err(e) => {
            app.ui.say(e);
            None
        }
    }
}

/// Run a note command on the chosen notes, or on every note of the edited region when none is chosen.
pub(super) fn on_targets(app: &mut SoundApp, id: &str, params: Value) {
    let Some(clip) = edited(app).filter(|c| !c.notes.is_empty()) else { return };
    let all = !regions::any_selected(app);
    if all {
        app.midi.selected = (0..clip.notes.len()).collect();
    }
    regions::command(app, id, params);
    if all {
        app.midi.selected.clear();
    }
}

pub(super) fn quantize(app: &mut SoundApp) {
    let ed = &app.ui.studio.editor;
    let params = json!({"grid": ed.quantize_grid, "strength": ed.strength, "swing": ed.swing});
    on_targets(app, "midi.notes_quantize", params);
}

pub(super) fn scale_quantize(app: &mut SoundApp) {
    let ed = &app.ui.studio.editor;
    let params = json!({"root": ed.root, "scale": ed.scale});
    on_targets(app, "midi.notes_scale", params);
}

pub(super) fn transpose(app: &mut SoundApp, semitones: i64) {
    if regions::any_selected(app) && regions::command(app, "midi.notes_move", json!({"semitones": semitones})).is_some() {
        run_state(app).reveal = true;
        sound_selected(app);
    }
}

/// How many ticks one nudge is, at the insertion point.
fn nudge_ticks(app: &SoundApp) -> i64 {
    let s = app.engine.session();
    let at = s.edit.selection.start;
    let step = s.edit.nudge.step_samples(at, s.sample_rate, &s.tempo, s.frame_rate);
    (s.tempo.samples_to_ticks(at.saturating_add(step), s.sample_rate) - s.tempo.samples_to_ticks(at, s.sample_rate)).max(1)
}

fn nudge(app: &mut SoundApp, direction: i64) {
    if !regions::any_selected(app) {
        return;
    }
    let ticks = nudge_ticks(app) * direction;
    regions::command(app, "midi.notes_move", json!({"ticks": ticks}));
    run_state(app).reveal = true;
}

/// Delete the chosen time of every region that is edited, or the chosen notes.
pub(super) fn delete_selected(app: &mut SoundApp) {
    if !gestures::delete_range(app) && regions::any_selected(app) {
        regions::command(app, "midi.note_delete", json!({}));
    }
    regions::clear(app);
}

/// Mute the chosen notes, or unmute them when all are muted.
pub(super) fn mute_selected(app: &mut SoundApp) {
    let muted = regions::command(app, "midi.notes_mute", json!({})).is_some_and(|r| r["muted"] == true || r["results"][0]["muted"] == true);
    app.ui.say(crate::localization::text(if muted { "Notes muted" } else { "Notes unmuted" }).to_owned());
}

/// Split the chosen notes, or every note when none is chosen, where the playhead crosses them.
pub(super) fn split_at_playhead(app: &mut SoundApp) {
    let Some(clip) = edited(app) else { return };
    let all = !regions::any_selected(app);
    if all {
        app.midi.selected = (0..clip.notes.len()).collect();
    }
    let s = app.engine.session();
    let at = s.tempo.samples_to_ticks(app.position(), s.sample_rate);
    let crosses = |base: i64, n: &Note| (n.start + 1..n.start + n.length).contains(&(at - base));
    let any = gestures::chosen(app).iter().any(|(base, n)| crosses(*base, n));
    if !any {
        app.ui.say(crate::localization::text("The playhead crosses none of the notes").to_owned());
    } else {
        // A region that starts after the playhead has nothing to split; its notes stay as they are.
        regions::command_with(app, "midi.notes_split", json!({}), |base| json!({"at_ticks": (at - base).max(0)}));
    }
    if all {
        app.midi.selected.clear();
    }
}

/// Sound the first selected note for a moment.
pub(super) fn sound_selected(app: &mut SoundApp) {
    let Some(clip) = edited(app) else { return };
    if let Some(n) = app.midi.selected.first().and_then(|&i| clip.notes.get(i)) {
        crate::midi_editor::preview_tap(app, clip.track, n.pitch, n.velocity);
    }
}

/// Select the note before (`by` -1) or after (1) the selection, in the clip's order; `add` keeps the rest selected.
fn step_selection(app: &mut SoundApp, by: i64, add: bool) {
    let Some(clip) = edited(app).filter(|c| !c.notes.is_empty()) else { return };
    let last = clip.notes.len() - 1;
    let from = if by < 0 { app.midi.selected.iter().min() } else { app.midi.selected.iter().max() };
    let to = match from {
        Some(&i) => i.saturating_add_signed(by as isize).min(last),
        None if by < 0 => last,
        None => 0,
    };
    if add {
        run_state(app).range = None;
        app.midi.selected.push(to);
        app.midi.selected.sort_unstable();
        app.midi.selected.dedup();
    } else {
        regions::select_only(app, vec![to]);
    }
    run_state(app).reveal = true;
    if let Some(n) = clip.notes.get(to) {
        crate::midi_editor::preview_tap(app, clip.track, n.pitch, n.velocity);
    }
}

fn open_tool_menu(app: &mut SoundApp) {
    let at = app.docking_context.as_ref().and_then(|c| c.pointer_hover_pos());
    let run = run_state(app);
    let at = at.or_else(|| run.area.map(|r| r.center())).unwrap_or_default();
    run.tool_menu = Some((at, false));
}

/// The piano roll's keys. Returns whether this one was its own.
pub(crate) fn take_key(app: &mut SoundApp, key: Key, mods: Modifiers, mac: bool) -> bool {
    if !showing(app) || !in_hand(app) {
        return false;
    }
    let plain = mods.is_none();
    let option = mods.alt && !mods.command && !(mac && mods.ctrl);
    let command = mods.command && !mods.shift && !mods.alt;
    if run_state(app).drag.is_some() {
        if key == Key::Escape {
            run_state(app).drag = None;
            return true;
        }
        return false;
    }
    if let Some((_, alternate)) = run_state(app).tool_menu {
        let picked = RollTool::ALL.into_iter().find(|t| plain && t.letter() == key);
        let picked = picked.or_else(|| (plain && key == Key::Escape).then_some(RollTool::Pointer));
        if let Some(tool) = picked {
            run_state(app).tool_menu = None;
            let which = if alternate { "command_tool" } else { "tool" };
            let _ = app.run("studio.roll", json!({which: tool.id()}));
            return true;
        }
    }
    if step_input_on(app) && plain {
        match key {
            Key::ArrowRight => step_input::step(app, 1),
            Key::ArrowLeft => step_input::step(app, -1),
            Key::Backspace => step_input::back(app),
            Key::Escape => {
                let _ = app.run("studio.roll", json!({"step_input": false}));
            }
            _ => {}
        }
        if matches!(key, Key::ArrowRight | Key::ArrowLeft | Key::Backspace | Key::Escape) {
            return true;
        }
    }
    let any = regions::any_selected(app);
    match key {
        Key::Escape if plain && run_state(app).range.is_some() => regions::clear(app),
        Key::M if plain && any => mute_selected(app),
        Key::T if command => split_at_playhead(app),
        Key::Escape | Key::T if plain => open_tool_menu(app),
        Key::ArrowLeft | Key::ArrowRight if (plain || mods.shift_only()) && !app.midi.selected.is_empty() => {
            step_selection(app, if key == Key::ArrowLeft { -1 } else { 1 }, mods.shift);
        }
        // With nothing selected the arrows still belong to the roll: they pick its first or last note.
        Key::ArrowLeft | Key::ArrowRight if plain => step_selection(app, if key == Key::ArrowLeft { -1 } else { 1 }, false),
        Key::ArrowUp | Key::ArrowDown if option => {
            let by = if mods.shift { 12 } else { 1 };
            transpose(app, if key == Key::ArrowUp { by } else { -by });
        }
        Key::ArrowLeft | Key::ArrowRight if option && !mods.shift => nudge(app, if key == Key::ArrowLeft { -1 } else { 1 }),
        Key::Delete | Key::Backspace if plain && (any || run_state(app).range.is_some()) => delete_selected(app),
        Key::Q if plain => quantize(app),
        Key::A if command => {
            if let Some(clip) = edited(app) {
                regions::select_where(app, &clip, 0, false, |_, _| true);
            }
        }
        _ => return false,
    }
    true
}

/// The keys when the grid itself has the keyboard: the global shortcuts leave them to it.
pub(super) fn focused_keys(app: &mut SoundApp, ui: &Ui, id: egui::Id) {
    ui.memory_mut(|m| {
        m.set_focus_lock_filter(id, egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, escape: true, ..Default::default() });
    });
    run_state(app).in_hand = true;
    let mac = ui.ctx().os() == egui::os::OperatingSystem::Mac;
    let pressed: Vec<(Key, Modifiers)> = ui.input(|i| {
        i.events
            .iter()
            .filter_map(|e| match e {
                egui::Event::Key { key, pressed: true, modifiers, .. } => Some((*key, *modifiers)),
                _ => None,
            })
            .collect()
    });
    for (key, mods) in pressed {
        if take_key(app, key, mods, mac) {
            ui.input_mut(|i| i.consume_key(mods, key));
        }
    }
}

/// Cut, copy, paste, duplicate, split and join of notes. The shortcuts leave these keys to whichever editor shows the
/// notes; paste and split apply at the pointer (`over`).
fn clipboard_keys(app: &mut SoundApp, ui: &Ui, v: &view::View, clip: &Edited, grid: &egui::Response) {
    let held = crate::framework::widget_has_keyboard(ui.ctx()) && !grid.has_focus();
    if held || run_state(app).drag.is_some() || crate::shortcuts::shortcuts_held(app) || crate::framework::modal_open(ui.ctx()) {
        return;
    }
    let mac = ui.ctx().os() == egui::os::OperatingSystem::Mac;
    let windows = ui.ctx().os() == egui::os::OperatingSystem::Windows;
    // The browser reports Cut, Copy and Paste as their own events; the desktop as key presses.
    let pressed: Vec<NoteKey> = ui.input(|i| {
        let command = |e: &egui::Event| match e {
            egui::Event::Cut => keeps_default("edit.cut").then_some(NoteKey::Cut),
            egui::Event::Copy => keeps_default("edit.copy").then_some(NoteKey::Copy),
            egui::Event::Paste(_) => keeps_default("edit.paste").then_some(NoteKey::Paste),
            _ => Press::of(e).filter(|(_, repeat)| !repeat).and_then(|(press, _)| note_key(press, mac, windows)),
        };
        i.events.iter().filter_map(command).collect()
    });
    let Some(&key) = pressed.first() else { return };
    let over = ui.input(|i| i.pointer.hover_pos()).filter(|p| v.grid.contains(*p));
    let tempo = &app.engine.session().tempo;
    let at = over.map(|p| {
        let tick = v.tick(p.x);
        let by = snap_step(app.ui.studio.editor.snap, tempo, tick, v.px);
        (snap_to(tempo, tick, by, true) - v.base).max(0)
    });
    let indices = app.midi.selected.clone();
    let id = clip.id.0;
    if key == NoteKey::Paste {
        if let Some(at) = at.filter(|_| !app.engine.note_clipboard.is_empty()) {
            note_command(app, "midi.notes_paste", json!({"clip": id, "at_ticks": at}));
        }
        return;
    }
    if matches!(key, NoteKey::Cut | NoteKey::Copy) && gestures::copy_range(app, key == NoteKey::Cut) {
        return;
    }
    if indices.is_empty() {
        return;
    }
    let chosen = || indices.iter().filter_map(|&i| clip.notes.get(i));
    match key {
        NoteKey::Cut => {
            note_command(app, "midi.notes_cut", json!({"clip": id, "indices": indices}));
            regions::clear(app);
        }
        NoteKey::Copy => {
            if let Err(e) = app.run("midi.notes_copy", json!({"clip": id, "indices": indices})) {
                app.ui.say(e);
            }
        }
        NoteKey::Duplicate => {
            // Right after the selection, on the grid.
            let start = chosen().map(|n| n.start).min().unwrap_or(0);
            let end = chosen().map(|n| n.start.saturating_add(n.length)).max().unwrap_or(start);
            let by = snap_step(app.ui.studio.editor.snap, &app.engine.session().tempo, v.base + start, v.px);
            let ticks = (end - start + by - 1).div_euclid(by) * by;
            note_command(app, "midi.notes_duplicate", json!({"clip": id, "indices": indices, "ticks": ticks}));
        }
        NoteKey::Split => {
            if let Some(at) = at {
                note_command(app, "midi.notes_split", json!({"clip": id, "indices": indices, "at_ticks": at}));
            }
        }
        NoteKey::Join => {
            note_command(app, "midi.notes_join", json!({"clip": id, "indices": indices}));
        }
        NoteKey::Paste => {}
    }
}

/// How far a snap holds, in ticks, at `tick` and `px` points per tick.
pub(super) fn snap_step(snap: Snap, tempo: &soundcraft_time::TempoMap, tick: i64, px: f32) -> i64 {
    let meter = tempo.meter_at_tick(tick.max(0));
    match snap {
        Snap::Bar => meter.ticks_per_bar(),
        Snap::Beat => meter.ticks_per_beat(),
        Snap::Division => 240,
        Snap::Ticks | Snap::Off => 1,
        // The finest division whose lines are a comfortable distance apart.
        Snap::Smart => [60, 120, 240, 480, meter.ticks_per_beat()].into_iter().find(|s| *s as f32 * px >= 14.0).unwrap_or(meter.ticks_per_bar()),
    }
    .max(1)
}

/// The grid line at (`down`) or nearest `tick`, counted from the start of its bar.
pub(super) fn snap_to(tempo: &soundcraft_time::TempoMap, tick: i64, step: i64, down: bool) -> i64 {
    let start = tempo.bar_start_tick(tempo.bar_beat_at_tick(tick.max(0)).bar);
    let into = tick - start;
    let k = if down { into.div_euclid(step) } else { (into + step / 2).div_euclid(step) };
    start + k * step
}

pub(super) fn show(app: &mut SoundApp, ui: &mut Ui) {
    let t = Tokens::current();
    let area = ui.max_rect();
    ui.painter().rect_filled(area, 0.0, t.studio.roll_row);
    let Some(clip) = edited(app) else {
        let say = crate::localization::text("Select a MIDI region, or double-click one in the tracks, to edit its notes");
        ui.painter().text(area.center(), egui::Align2::CENTER_CENTER, say, crate::theme::regular(12.0), t.text_dim);
        chrome::menu_row(app, ui, area.with_max_y(area.min.y + MENU_H), None);
        return;
    };
    if app.midi.clip != Some(clip.id) {
        regions::clear(app);
    }
    app.midi.switch_clip(clip.id);
    regions::prune(app);
    step_input::frame(app);
    let Some(clip) = edited(app) else { return };
    // A selection left over from notes that are gone.
    app.midi.selected.retain(|&i| i < clip.notes.len());
    let (menu, mut body) = area.split_top_bottom_at_y(area.min.y + MENU_H);
    if app.ui.studio.editor.inspector && body.width() > INSPECTOR_W + 300.0 {
        let (side, rest) = body.split_left_right_at_x(body.min.x + INSPECTOR_W);
        chrome::inspector(app, ui, side);
        body = rest.with_min_x(rest.min.x + 1.0);
        ui.painter().vline(side.max.x + 0.5, side.y_range(), egui::Stroke::new(1.0, t.border));
    }
    // The menu row is drawn after the notes, so its readout is this frame's.
    grid::show(app, ui, body);
    chrome::menu_row(app, ui, menu, Some(&clip));
    chrome::tool_popup(app, ui);
}
