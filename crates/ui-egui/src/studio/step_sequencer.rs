//! The step sequencer: the editor of a pattern region, in the Studio layout's editors.
//!
//! It draws the pattern kept on the clip and changes it only through the `pattern.*` commands. What it remembers about
//! the view (edit mode, scroll, open rows, keyboard cursor) lives in egui's memory. The rows and their cells are in
//! [`grid`].

mod glyphs;
mod grid;
pub(super) mod live;
mod toolbar;

use crate::SoundApp;
use crate::localization::text;
use crate::theme::Tokens;
use egui::{Id, Rect, Ui, vec2};
use serde_json::{Value, json};
use soundcraft_engine::pattern::{Param, PatternClip};
use soundcraft_model::{ClipContent, ClipId, TrackId};
use std::collections::BTreeSet;

/// A command the view asks for. Those with a `gesture` collapse into one undo step with the rest of the gesture.
pub(super) struct Action {
    id: &'static str,
    params: Value,
    gesture: Option<u64>,
}

impl Action {
    fn new(id: &'static str, params: Value) -> Self {
        Self { id, params, gesture: None }
    }
}

/// Where the keyboard is in the grid: a step of a row, or of one of its sub-rows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Cursor {
    row: u32,
    step: u16,
    lane: Option<Param>,
}

/// A press on the grid that is still held.
#[derive(Clone, Copy, Debug)]
pub(super) struct Drag {
    gesture: u64,
    at: Cursor,
    param: Param,
    origin: egui::Pos2,
    last: egui::Pos2,
    /// The value painted, or for a value drag the one it began from.
    value: i32,
    moved: bool,
}

/// What the view remembers between frames.
#[derive(Clone)]
pub(super) struct View {
    mode: Param,
    cursor: Cursor,
    open: BTreeSet<u32>,
    /// The first step shown, when the pattern is longer than the view.
    first: u16,
    drag: Option<Drag>,
    gestures: u64,
    follow: bool,
    values: bool,
    compact: bool,
    want_focus: bool,
    save_name: String,
    live: live::Live,
}

impl Default for View {
    fn default() -> Self {
        Self {
            mode: Param::On,
            cursor: Cursor::default(),
            open: BTreeSet::new(),
            first: 0,
            drag: None,
            gestures: 0,
            follow: false,
            values: true,
            compact: false,
            want_focus: false,
            save_name: String::new(),
            live: live::Live::default(),
        }
    }
}

fn view_id() -> Id {
    Id::unique("studio_step_sequencer")
}

fn focused_key() -> Id {
    Id::unique("studio_step_sequencer_cell")
}

/// The pattern region the editors show: the clip the MIDI Editor would edit, when it keeps a pattern.
pub(crate) fn open_pattern(app: &SoundApp) -> Option<ClipId> {
    let id = crate::midi_editor::target_clip(app)?;
    let (_, clip) = app.engine.session().find_clip(id)?;
    clip.extensions.contains_key(soundcraft_engine::pattern::KEY).then_some(id)
}

/// Whether a cell of the grid has the keyboard, so that Space still plays and Enter toggles the step.
pub(crate) fn has_keyboard(ctx: &egui::Context) -> bool {
    let cell = ctx.data(|d| d.get_temp::<Option<Id>>(focused_key())).flatten();
    cell.is_some() && ctx.memory(|m| m.focused()) == cell
}

/// Draw the sequencer for the open pattern region.
pub(super) fn show(app: &mut SoundApp, ui: &mut Ui) {
    let Some(clip) = open_pattern(app) else { return without_pattern(app, ui) };
    let data = app.engine.session().find_clip(clip).and_then(|(_, c)| PatternClip::read(c));
    let area = ui.available_rect_before_wrap();
    let t = Tokens::current();
    ui.painter().rect_filled(area, 0.0, t.playlist_bg);
    let Some(data) = data else {
        ui.label(text("This region's pattern can't be read."));
        return;
    };
    let mut view = ui.ctx().data_mut(|d| d.get_temp::<View>(view_id())).unwrap_or_default();
    let mut actions = Vec::new();
    let in_cell = soundcraft_engine::cmd::pattern::in_cell(&app.engine, clip);
    live::frame(app, &Editor { clip: clip.0, data: &data, in_cell, t }, &mut view, &mut actions);
    let mut body = ui.new_child(egui::UiBuilder::new().id_salt("step_sequencer").max_rect(area));
    body.set_clip_rect(area);
    body.spacing_mut().item_spacing = vec2(4.0, 0.0);
    let ctx = Editor { clip: clip.0, data: &data, in_cell, t };
    toolbar::show(app, &mut body, &ctx, &mut view, &mut actions);
    if data.detached {
        toolbar::detached(&mut body, &ctx, &mut actions);
    }
    grid::show(app, &mut body, &ctx, &mut view, &mut actions);
    ui.ctx().data_mut(|d| d.insert_temp(view_id(), view));
    run(app, actions);
}

/// A region without a pattern: the ways to get one, over the plain step grid of its notes.
fn without_pattern(app: &mut SoundApp, ui: &mut Ui) {
    offer(app, ui);
    let area = ui.available_rect_before_wrap();
    let Some(clip) = crate::midi_editor::target_clip(app) else {
        let t = Tokens::current();
        let say = text("Select a MIDI region to edit its steps");
        ui.painter().text(area.center(), egui::Align2::CENTER_CENTER, say, crate::theme::regular(12.0), t.text_dim);
        return;
    };
    app.midi.switch_clip(clip);
    let body = Rect::from_min_max(area.min + vec2(6.0, 4.0), area.max - vec2(4.0, 2.0));
    let focus = std::mem::take(&mut app.ui.focus_step_grid);
    crate::panels::step_grid_show(app, &mut ui.new_child(egui::UiBuilder::new().id_salt("studio_step_grid").max_rect(body)), focus);
}

/// What every part of the view reads.
pub(super) struct Editor<'a> {
    clip: u64,
    data: &'a PatternClip,
    /// It is a cell of the Clip Grid.
    in_cell: bool,
    t: Tokens,
}

fn next_gesture(view: &mut View) -> u64 {
    view.gestures += 1;
    // Apart from the gestures of an earlier visit, whose count was forgotten.
    view.gestures + (u64::from(std::process::id()) << 32)
}

fn run(app: &mut SoundApp, actions: Vec<Action>) {
    for a in actions {
        let result = match a.gesture {
            Some(g) => app.engine.execute_merged(a.id, &a.params, &format!("pattern:{g}")).map_err(|e| e.to_string()),
            None => app.run(a.id, a.params),
        };
        if let Err(e) = result {
            app.ui.say(e);
        }
    }
}

/// The MIDI or instrument track a new pattern would go on.
fn selected_midi_track(app: &SoundApp) -> Option<TrackId> {
    let s = app.engine.session();
    s.tracks.iter().find(|t| s.edit.selected_tracks.contains(&t.id) && t.kind.is_midi()).map(|t| t.id)
}

/// Above the piano roll: the ways to get a pattern, for what is selected.
fn offer(app: &mut SoundApp, ui: &mut Ui) {
    let region = crate::midi_editor::target_clip(app)
        .filter(|id| app.engine.session().find_clip(*id).is_some_and(|(_, c)| matches!(c.content, ClipContent::Midi { .. })));
    let track = selected_midi_track(app);
    if region.is_none() && track.is_none() {
        return;
    }
    let t = Tokens::current();
    let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), egui::Sense::hover());
    ui.painter().rect_filled(bar, 0.0, t.studio.menu_row);
    let mut row = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(Rect::from_min_max(bar.min + vec2(8.0, 2.0), bar.max))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    if let Some(track) = track
        && row.button(text("New Pattern Region")).clicked()
    {
        create(app, track);
    }
    if let Some(clip) = region
        && row.button(text("Make Pattern from Region")).clicked()
    {
        run(app, vec![Action::new("pattern.from_midi", json!({"clip": clip.0}))]);
    }
}

/// A new pattern region at the playhead's bar, selected so that it opens here.
fn create(app: &mut SoundApp, track: TrackId) {
    let s = app.engine.session();
    let bar = soundcraft_time::GridValue::Note { value: soundcraft_time::NoteValue::Bar, dotted: false, triplet: false };
    let at = bar.line_at_or_before(app.position(), s.sample_rate, &s.tempo, s.frame_rate);
    let made = app.run("pattern.create", json!({"track": track.0, "at": at}));
    let selected = made.and_then(|v| app.run("edit.select", json!({"clips": [v["clip"]]})));
    if let Err(e) = selected {
        app.ui.say(e);
    }
}
