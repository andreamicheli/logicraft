//! The tracks area: a row of local menus, the ruler with the cycle strip, and the track headers and lanes. The lanes,
//! their drawing, hit-testing and scrolling are the Edit window's (`edit_window::timeline`).

use super::controls::{flat_icon, menu_button};
use super::cycle;
use super::icons::Icon;
use super::state::{Edge, Pane};
use super::tools::{self, ArrangeTool};
use crate::SoundApp;
use crate::edit_window::{TimelineArea, playhead_colour, sample_at, x_of};
use crate::theme::Tokens;
use egui::{Align2, Rect, Sense, Shape, Stroke, StrokeKind, Ui, pos2, vec2};
use serde_json::{Value, json};
use soundcraft_engine::arrange::DragMode;
use soundcraft_model::{EditMode, Session};
use soundcraft_time::{BarBeat, Range, Samples};

const MENU_ROW_H: f32 = 26.0;
const CYCLE_H: f32 = 14.0;
const BARS_H: f32 = 20.0;
/// The rulers `G` opens above the tracks.
const GLOBAL: [&str; 4] = ["markers", "tempo", "meter", "key"];

pub(super) fn show(app: &mut SoundApp, ui: &mut Ui) {
    let t = Tokens::current();
    let full = ui.max_rect();
    let (menu, body) = full.split_top_bottom_at_y(full.min.y + MENU_ROW_H);
    menu_row(app, ui, menu);
    let global: Vec<String> = if app.ui.studio.global_tracks { GLOBAL.map(String::from).to_vec() } else { Vec::new() };
    let global_h = if global.is_empty() {
        0.0
    } else {
        global.iter().map(|r| crate::edit_window::ruler_height(r)).sum::<f32>() + super::chord_track::HEIGHT + 6.0
    };
    let ruler_h = CYCLE_H + BARS_H + global_h;
    let header_w = app.ui.studio.size(Edge::Headers).min((body.width() - 160.0).max(190.0));
    let grid = super::clip_grid::Place::of(app, body, header_w, ruler_h);
    let (whole, body) = (body, grid.over_foot(body));
    let tl = grid.lanes(body);
    let top = body.with_max_y(tl.min.y);
    // Zoom Toggle works out the track area from the Edit window's body: give it the one that has these lanes.
    let probe = Rect::from_min_size(egui::Pos2::ZERO, vec2(4000.0, 4000.0));
    let inner = crate::edit_window::track_area(app.engine.session(), probe);
    let zoom_body = Rect::from_min_max(tl.min - inner.min.to_vec2(), tl.max + (probe.max - inner.max));
    let area = TimelineArea { full: body, body: zoom_body, top, tl, cols: &grid.column() };
    crate::edit_window::timeline(app, ui, &area, |app, ui| {
        ui.painter().rect_filled(top, 0.0, t.ruler_bg);
        let bars = Rect::from_min_max(pos2(tl.min.x, top.min.y), pos2(tl.max.x, top.min.y + CYCLE_H + BARS_H));
        if grid.tracks {
            ruler(app, ui, tl, bars);
            if !global.is_empty() {
                let chords = Rect::from_min_max(pos2(tl.min.x, top.max.y - super::chord_track::HEIGHT), pos2(tl.max.x, top.max.y));
                crate::edit_window::draw_rulers(app, ui, top.with_min_y(bars.max.y).with_max_y(chords.min.y), tl, &global);
            }
        }
        header_corner(app, ui, Rect::from_min_max(top.min, pos2(top.min.x + header_w, bars.max.y)));
        ui.painter().hline(top.x_range(), top.max.y - 0.5, Stroke::new(1.0, t.border));
        ui.painter().vline(tl.min.x - 0.5, top.y_range(), Stroke::new(1.0, t.border));
    });
    super::clip_grid::show(app, ui, &grid, tl);
    if grid.tracks {
        // After the timeline, whose overlay over the rulers would otherwise take the lane's clicks.
        if !global.is_empty() {
            let chords = Rect::from_min_max(pos2(tl.min.x, top.max.y - super::chord_track::HEIGHT), pos2(tl.max.x, top.max.y));
            super::chord_track::lane(app, ui, top.with_min_y(chords.min.y), tl, chords);
        }
        playhead(app, ui, tl, top);
        super::gestures::overlay(app, ui, tl);
        super::automation::entry(app, ui);
    }
    super::splitter(app, ui, Edge::Headers, Rect::from_min_max(body.min, pos2(body.min.x + header_w, tl.max.y)), whole);
}

/// The playhead: its line down the lanes while stopped (playing, the Edit window's overlay draws it) and its handle.
fn playhead(app: &SoundApp, ui: &Ui, tl: Rect, top: Rect) {
    let s = app.engine.session();
    let x = x_of(s, tl, app.position());
    if x < tl.min.x - 1.0 || x > tl.max.x {
        return;
    }
    let color = if app.engine.transport.recording { playhead_colour(&Tokens::current(), true) } else { Tokens::current().studio.playhead };
    let p = ui.painter().with_clip_rect(Rect::from_min_max(pos2(tl.min.x - 6.0, top.min.y), tl.max));
    let y = top.min.y + CYCLE_H;
    if !app.is_playing() {
        p.vline(x, y..=tl.max.y, Stroke::new(1.0, color));
    }
    let handle = vec![pos2(x - 5.0, y + 1.0), pos2(x + 5.0, y + 1.0), pos2(x + 5.0, y + 8.0), pos2(x, y + 14.0), pos2(x - 5.0, y + 8.0)];
    p.add(Shape::convex_polygon(handle, color, Stroke::new(1.0, Tokens::current().border)));
}

/// Over the track headers: the button for a new track, and the global tracks' toggle.
fn header_corner(app: &mut SoundApp, ui: &mut Ui, r: Rect) {
    let t = Tokens::current();
    ui.painter().rect_filled(r, 0.0, t.studio.menu_row);
    let at = |x: f32| Rect::from_center_size(pos2(x, r.center().y), vec2(24.0, 22.0));
    if flat_icon(ui, at(r.min.x + 20.0), Icon::Plus, crate::localization::text("New Tracks...")).clicked() {
        let _ = crate::dialogs::open_or_refuse(app, "track.new");
    }
    if flat_icon(ui, at(r.min.x + 48.0), Icon::Global, crate::localization::text(Pane::GlobalTracks.label())).clicked() {
        let _ = app.run("studio.toggle_pane", json!({"pane": Pane::GlobalTracks.id()}));
    }
    let any = app.engine.session().tracks.iter().any(|t| t.mixer.solo);
    let said = crate::localization::text("Solos: clear or restore");
    if super::controls::letter(ui, at(r.min.x + 76.0).shrink(2.0), "S", any, false, t.solo, said).on_hover_text(said).clicked()
        && let Err(e) = app.run("studio.solos", json!({}))
    {
        app.ui.say(e);
    }
}

/// `at` as Snap leaves it: Control for the finer grid, Control-Shift (or Command on a Mac) free.
pub(super) fn snapped(app: &SoundApp, ui: &Ui, at: Samples) -> Samples {
    snap_at(app, ui.input(|i| i.modifiers), at)
}

/// [`snapped`] with the keys that were held.
pub(super) fn snap_at(app: &SoundApp, m: egui::Modifiers, at: Samples) -> Samples {
    let at = at.max(0);
    if m.ctrl && m.shift || m.command && !m.ctrl {
        return at;
    }
    crate::edit_window::snap_to(app.engine.session(), at, m.ctrl).max(0)
}

/// The bars, and over them the strip the cycle range lies in.
fn ruler(app: &mut SoundApp, ui: &mut Ui, tl: Rect, r: Rect) {
    let t = Tokens::current();
    let (strip, bars) = r.split_top_bottom_at_y(r.min.y + CYCLE_H);
    ui.painter().rect_filled(strip, 0.0, t.studio.cycle_strip);
    let s = app.engine.session_arc();
    draw_bars(ui, &s, tl, bars);
    cycle_strip(app, ui, &s, tl, strip);
    // A press or a drag in the bars moves the playhead, and leaves what is selected.
    let resp = ui.interact(bars, ui.scope_id().with("studio_ruler"), Sense::DRAG | Sense::CLICK);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ScrollBar, true, crate::localization::text("Bar ruler: click to move the playhead")));
    if ui.input(|i| i.pointer.primary_down())
        && (resp.is_pointer_button_down_on() || resp.dragged())
        && let Some(p) = resp.interact_pointer_pos()
    {
        let at = snapped(app, ui, sample_at(&s, tl, p.x.clamp(tl.min.x, tl.max.x)));
        // Shift moves the nearer end of the cycle there; without a cycle it is a plain press.
        match cycle::range(app.engine.session()).filter(|_| ui.input(|i| i.modifiers.shift && !i.modifiers.ctrl)) {
            Some(range) => {
                let edge = if (at - range.start).abs() <= (at - range.end).abs() { "start" } else { "end" };
                let held = if edge == "start" { range.start } else { range.end };
                if at != held
                    && let Err(e) = app.run("studio.cycle", json!({edge: at, "on": cycle::active(app.engine.session()).is_some()}))
                {
                    app.ui.say(e);
                }
            }
            None if at != app.position() => {
                let _ = app.run("studio.locate", json!({"at": at}));
            }
            None => {}
        }
    }
    if resp.double_clicked() {
        let _ = app.run("transport.toggle", json!({}));
    }
    let place = resp.id.with("menu_at");
    if resp.secondary_clicked()
        && let Some(p) = resp.interact_pointer_pos()
    {
        let at = snapped(app, ui, sample_at(&s, tl, p.x));
        ui.data_mut(|d| d.insert_temp(place, at));
    }
    resp.context_menu(|ui| {
        let at = ui.data(|d| d.get_temp(place)).unwrap_or_default();
        ruler_menu(app, ui, at);
    });
}

/// Bar numbers with beat ticks between them, further apart the more is in view.
fn draw_bars(ui: &Ui, s: &Session, tl: Rect, r: Rect) {
    let t = Tokens::current();
    let p = ui.painter().with_clip_rect(r);
    let start_of = |bar| s.tempo.samples_at_bar_beat(BarBeat { bar, beat: 1, tick: 0 }, s.sample_rate);
    let first = s.tempo.bar_beat_at(sample_at(s, tl, tl.min.x).max(0), s.sample_rate).bar;
    let bar_px = (x_of(s, tl, start_of(first.saturating_add(1))) - x_of(s, tl, start_of(first))).max(0.01);
    let every = [1_i64, 2, 4, 8, 16, 32, 64, 128, 256].into_iter().find(|n| bar_px * *n as f32 >= 46.0).unwrap_or(512);
    // Unnumbered bars get a tick of their own while there is room for them.
    let minor = [1_i64, 2, 4, 8, 16, 32, 64, 128].into_iter().find(|n| *n >= every / 4 && bar_px * *n as f32 >= 9.0).unwrap_or(every);
    let mut bar = first - (first - 1).rem_euclid(every);
    for _ in 0..2000 {
        let x = x_of(s, tl, start_of(bar));
        if x > tl.max.x {
            break;
        }
        let numbered = (bar - 1).rem_euclid(every) == 0;
        let top = if numbered { r.min.y + 3.0 } else { r.max.y - 6.0 };
        p.vline(x, top..=r.max.y, Stroke::new(1.0, t.ruler_tick));
        if numbered {
            p.text(pos2(x + 4.0, r.min.y + 9.0), Align2::LEFT_CENTER, bar.to_string(), crate::theme::regular(11.0), t.ruler_text);
        }
        if every == 1 {
            let beats = s.tempo.meter_at_tick(s.tempo.samples_to_ticks(start_of(bar), s.sample_rate)).numerator;
            for beat in 2..=beats {
                let x = x_of(s, tl, s.tempo.samples_at_bar_beat(BarBeat { bar, beat: beat.into(), tick: 0 }, s.sample_rate));
                p.vline(x, r.max.y - 5.0..=r.max.y, Stroke::new(1.0, t.ruler_tick.gamma_multiply(0.7)));
            }
        }
        let Some(next) = bar.checked_add(minor) else { break };
        bar = next;
    }
}

/// Which part of the cycle range a drag moves.
#[derive(Clone, Copy, PartialEq)]
enum Grab {
    New(Samples),
    Move { from: Samples, range: Range },
    Start(Samples),
    End(Samples),
}

/// The cycle range as a bar in its strip: drag in the strip to make one, drag the bar to move it and its ends to resize
/// it; a click switches it on or off.
fn cycle_strip(app: &mut SoundApp, ui: &mut Ui, s: &Session, tl: Rect, strip: Rect) {
    let t = Tokens::current();
    let id = ui.scope_id().with("studio_cycle");
    let resp = ui.interact(strip, id, Sense::click_and_drag());
    let (range, on) = (cycle::range(s), cycle::active(s).is_some());
    let hit = |x: f32| {
        let at = sample_at(s, tl, x);
        let Some(r) = range else { return Grab::New(at) };
        let (a, b) = (x_of(s, tl, r.start), x_of(s, tl, r.end));
        let edge = ((b - a) * 0.25).clamp(2.0, 7.0);
        match x {
            x if x < a - 4.0 || x > b + 4.0 => Grab::New(at),
            x if x <= a + edge => Grab::Start(r.end),
            x if x >= b - edge => Grab::End(r.start),
            _ => Grab::Move { from: at, range: r },
        }
    };
    if let Some(r) = range {
        let bar = Rect::from_x_y_ranges(x_of(s, tl, r.start)..=x_of(s, tl, r.end), strip.y_range().shrink(1.0));
        let p = ui.painter().with_clip_rect(strip);
        let fill = if on { t.studio.cycle_on } else { t.studio.cycle_off };
        let fill = if resp.hovered() { crate::widgets::shade(fill, 0.08) } else { fill };
        p.rect_filled(bar, 3.0, fill);
        for x in [bar.min.x + 3.5, bar.max.x - 3.5] {
            if bar.width() > 24.0 {
                p.vline(x, bar.y_range().shrink(3.0), Stroke::new(1.0, t.ink_on(fill).gamma_multiply(0.6)));
            }
        }
    }
    let state = match (range, on) {
        (None, _) => crate::localization::text("Cycle: no range").to_owned(),
        (Some(r), on) => {
            let bar = |at| s.tempo.bar_beat_at(at, s.sample_rate).bar;
            if on {
                crate::localized_format!("Cycle: on, bar {a} to {b}", a = bar(r.start), b = bar(r.end))
            } else {
                crate::localized_format!("Cycle: off, bar {a} to {b}", a = bar(r.start), b = bar(r.end))
            }
        }
    };
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, &state));
    if resp.has_focus() {
        ui.painter().rect_stroke(strip, 2.0, Stroke::new(1.5, t.accent), StrokeKind::Inside);
    }
    if let Some(p) = resp.hover_pos().filter(|_| !resp.dragged()) {
        ui.ctx().set_cursor_icon(match hit(p.x) {
            Grab::Start(_) | Grab::End(_) => egui::CursorIcon::ResizeHorizontal,
            Grab::Move { .. } => egui::CursorIcon::Grab,
            Grab::New(_) => egui::CursorIcon::Default,
        });
    }
    if resp.drag_started_by(egui::PointerButton::Primary)
        && let Some(origin) = ui.input(|i| i.pointer.press_origin())
    {
        ui.data_mut(|d| d.insert_temp(id, hit(origin.x)));
    }
    if resp.dragged_by(egui::PointerButton::Primary)
        && let Some(p) = resp.interact_pointer_pos()
        && let Some(grab) = ui.data(|d| d.get_temp::<Grab>(id))
    {
        let at = sample_at(s, tl, p.x);
        let (a, b) = match grab {
            Grab::New(from) => (snapped(app, ui, from), snapped(app, ui, at)),
            Grab::Start(fixed) | Grab::End(fixed) => (snapped(app, ui, at), fixed),
            Grab::Move { from, range } => {
                let start = snapped(app, ui, range.start.saturating_add(at.saturating_sub(from)));
                (start, start.saturating_add(range.len()))
            }
        };
        if a != b && range != Some(Range::new(a.min(b), a.max(b))) {
            // Dragging out a new range is asking for it: it comes on. Moving one leaves it on or off.
            let on = on || matches!(grab, Grab::New(_));
            if let Err(e) = app.run("studio.cycle", json!({"start": a.min(b), "end": a.max(b), "on": on})) {
                app.ui.say(e);
            }
        }
    }
    if resp.clicked() {
        let _ = app.run("studio.cycle", json!({}));
    }
    if resp.hovered() {
        resp.on_hover_text(state);
    }
}

/// One of the engine's commands in a local menu, greyed while it can't run; one that asks something opens its dialog.
fn command_item(app: &mut SoundApp, ui: &mut Ui, label: &str, id: &str, params: Value) {
    let enabled = soundcraft_engine::find_command(id).is_none_or(|c| (c.enabled)(&app.engine).is_ok());
    let button = egui::Button::new(crate::localization::text(label)).shortcut_text(super::keys::chord_of(id, &params).unwrap_or_default());
    if ui.add_enabled(enabled, button).clicked() {
        if let Err(e) = crate::dialogs::run_or_ask(app, id, params) {
            app.ui.say(e);
        }
        ui.close();
    }
}

/// The local menus' items: label, command and parameters as JSON. An empty label is a separator.
type Items = &'static [(&'static str, &'static str, &'static str)];

const EDIT: Items = &[
    ("Undo", "edit.undo", "{}"),
    ("Redo", "edit.redo", "{}"),
    ("", "", ""),
    ("Cut", "edit.cut", "{}"),
    ("Copy", "edit.copy", "{}"),
    ("Paste", "edit.paste", "{}"),
    ("Delete", "edit.clear", "{}"),
    ("", "", ""),
    ("Split at Playhead", "studio.split", "{}"),
    ("Join", "arrange.join", "{}"),
    ("Repeat Once", "studio.repeat", "{}"),
    ("Repeat...", "edit.repeat", "{}"),
    ("Repeat Multiple...", "studio.repeat_dialog", "{}"),
    ("Set Start to Playhead", "region.set_edge", r#"{"edge": "start"}"#),
    ("Set End to Playhead", "region.set_edge", r#"{"edge": "end"}"#),
];

/// Edit › Select.
const SELECT: Items = &[
    ("All", "edit.select_all", "{}"),
    ("None", "arrange.select", r#"{"what": "none"}"#),
    ("Invert", "studio.select_invert", "{}"),
    ("", "", ""),
    ("All Following", "studio.select_following", "{}"),
    ("Following on the Same Track", "studio.select_following_on_track", "{}"),
    ("In the Cycle", "studio.select_in_cycle", "{}"),
    ("", "", ""),
    ("Muted", "studio.select_muted", "{}"),
    ("Overlapped", "studio.select_overlapped", "{}"),
    ("Empty", "studio.select_empty", "{}"),
    ("Same Color", "studio.select_same_colour", "{}"),
];

/// Edit › Move.
const MOVE: Items = &[
    ("Left by a Grid Step", "studio.nudge_left", "{}"),
    ("Right by a Grid Step", "studio.nudge_right", "{}"),
    ("Left by a Beat", "studio.nudge_beat_left", "{}"),
    ("Right by a Beat", "studio.nudge_beat_right", "{}"),
    ("Left by a Bar", "studio.nudge_bar_left", "{}"),
    ("Right by a Bar", "studio.nudge_bar_right", "{}"),
];

const FUNCTIONS: Items = &[
    ("Loop", "studio.loop_regions", "{}"),
    ("Convert Loops to Regions", "region.loop_to_copies", "{}"),
    ("Mute/Unmute", "edit.mute_clips", "{}"),
    ("Quantize", "region.quantize", "{}"),
    ("Solo Region", "transport.solo_region", "{}"),
    ("Rename...", "clip.rename", "{}"),
    ("Color Palette", "window.color_palette", "{}"),
    ("", "", ""),
    ("Shorten by a Grid Step", "studio.shorten", "{}"),
    ("Lengthen by a Grid Step", "studio.lengthen", "{}"),
    ("Remove Overlaps", "arrange.remove_overlaps", "{}"),
    ("Close Gaps", "arrange.close_gaps", "{}"),
    ("Consolidate", "edit.consolidate", "{}"),
    ("Quantize to Grid", "clip.quantize_to_grid", "{}"),
    ("", "", ""),
    ("Transpose Up a Semitone", "studio.transpose_up", "{}"),
    ("Transpose Down a Semitone", "studio.transpose_down", "{}"),
    ("", "", ""),
    ("Group", "clip.group", "{}"),
    ("Ungroup", "clip.ungroup", "{}"),
    ("Slice at Transients", "warp.slice", "{}"),
    ("", "", ""),
    ("Set Cycle to Selection", "studio.cycle_selection", "{}"),
];

/// The context menu of a region, for the selected regions.
const REGION: Items = &[
    ("Set Start to Playhead", "region.set_edge", r#"{"edge": "start"}"#),
    ("Set End to Playhead", "region.set_edge", r#"{"edge": "end"}"#),
    ("Repeat Multiple...", "studio.repeat_dialog", "{}"),
    ("Cut", "edit.cut", "{}"),
    ("Copy", "edit.copy", "{}"),
    ("Paste", "edit.paste", "{}"),
    ("Delete", "edit.clear", "{}"),
    ("", "", ""),
    ("Quantize", "region.quantize", "{}"),
    ("Solo Region", "transport.solo_region", "{}"),
    ("Rename...", "clip.rename", "{}"),
    ("Color Palette", "window.color_palette", "{}"),
    ("Mute/Unmute", "edit.mute_clips", "{}"),
    ("Loop", "studio.loop_regions", "{}"),
    ("", "", ""),
    ("Split at Playhead", "studio.split", "{}"),
    ("Join", "arrange.join", "{}"),
    ("Repeat Once", "studio.repeat", "{}"),
    ("Remove Overlaps", "arrange.remove_overlaps", "{}"),
    ("Close Gaps", "arrange.close_gaps", "{}"),
    ("Set Cycle to Selection", "studio.cycle_selection", "{}"),
];

/// Edit › Section: the cycle range, or else the selection, of every track or the selected ones.
const SECTION: Items = &[
    ("Cut Section", "section.cut", "{}"),
    ("Copy Section", "section.copy", "{}"),
    ("Insert Section at Playhead", "section.insert", "{}"),
    ("Repeat Section...", "section.repeat", "{}"),
    ("Insert Silent Section", "section.insert_silence", "{}"),
    ("", "", ""),
    ("Cut Section of Selected Tracks", "section.cut", r#"{"selected": true}"#),
    ("Copy Section of Selected Tracks", "section.copy", r#"{"selected": true}"#),
    ("Repeat Section on Selected Tracks...", "section.repeat_selected", "{}"),
    ("Insert Silence on Selected Tracks", "section.insert_silence", r#"{"selected": true}"#),
];

/// Edit, with the automation switch as an item that is on or off.
fn edit_items(app: &mut SoundApp, ui: &mut Ui) {
    items(app, ui, EDIT);
    ui.menu_button(crate::localization::text("Select"), |ui| items(app, ui, SELECT));
    ui.menu_button(crate::localization::text("Move"), |ui| items(app, ui, MOVE));
    ui.menu_button(crate::localization::text("Section"), |ui| items(app, ui, SECTION));
    ui.separator();
    let follows = app.engine.session().edit.automation_follows_edit;
    if ui.selectable_label(follows, crate::localization::text("Move Automation with Regions")).clicked() {
        let _ = app.run("options.automation_follows_edit", json!({}));
        ui.close();
    }
}

/// The items for the regions selected; the caller has the clicked one among them.
pub(crate) fn region_menu(app: &mut SoundApp, ui: &mut Ui) {
    items(app, ui, REGION);
    if let Some(scene) = super::clip_grid::free_scene(app) {
        command_item(app, ui, "Copy to the Clip Grid", "grid.cell_from_region", json!({"scene": scene}));
    }
    ui.menu_button(crate::localization::text("Select"), |ui| items(app, ui, SELECT));
    super::takes::region_items(app, ui);
    ui.separator();
}

/// The bar ruler's own menu, for the place `at` that was clicked.
fn ruler_menu(app: &mut SoundApp, ui: &mut Ui, at: Samples) {
    command_item(app, ui, "Create Marker Here", "markers.add", json!({"at": at}));
    command_item(app, ui, "Previous Marker", "markers.previous", json!({}));
    command_item(app, ui, "Next Marker", "markers.next", json!({}));
    ui.separator();
    if ui.selectable_label(cycle::active(app.engine.session()).is_some(), crate::localization::text("Cycle")).clicked() {
        if let Err(e) = app.run("studio.cycle", json!({})) {
            app.ui.say(e);
        }
        ui.close();
    }
    command_item(app, ui, "Set Cycle to Selection", "studio.cycle_selection", json!({}));
    ui.separator();
    command_item(app, ui, "Zoom to Fit", "studio.zoom_fit", json!({}));
}

fn items(app: &mut SoundApp, ui: &mut Ui, list: Items) {
    for (label, id, params) in list {
        if label.is_empty() {
            ui.separator();
        } else {
            command_item(app, ui, label, id, serde_json::from_str(params).unwrap_or_default());
        }
    }
}

/// A tool menu: its button shows the tool in force. The plain-press one also opens at the pointer for `T`.
fn tool_menu(app: &mut SoundApp, ui: &mut Ui, r: Rect, alternate: bool) {
    let t = Tokens::current();
    let now = if alternate { app.ui.studio.command_tool } else { app.ui.studio.tool };
    let what = if alternate { "Command-click tool" } else { "Left-click tool" };
    let name = crate::localized_format!("{what}: {tool}", what = crate::localization::text(what), tool = crate::localization::text(now.label()));
    let resp = ui.interact(r, ui.scope_id().with(("studio_tool", alternate)), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
    ui.painter().rect(r, 4.0, if resp.hovered() { t.button_hi } else { t.button }, Stroke::new(1.0, t.button_border), StrokeKind::Outside);
    tools::draw(ui.painter(), Rect::from_center_size(pos2(r.min.x + 13.0, r.center().y), vec2(16.0, 16.0)), now, t.text);
    crate::edit_window::arrow(ui.painter(), pos2(r.max.x - 8.0, r.center().y), true, t.text_dim);
    crate::widgets::show_focus(ui.painter(), r, &resp);
    let mut popup = egui::Popup::menu(&resp);
    // T opens it under the pointer.
    let opened = !alternate && std::mem::take(&mut app.ui.studio.tool_menu);
    if opened {
        // Read first: the same lock guards both.
        let at = ui.input(|i| i.pointer.hover_pos());
        ui.data_mut(|d| d.insert_temp(resp.id.with("at"), at));
        egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(&resp));
    }
    if resp.clicked() {
        ui.data_mut(|d| d.insert_temp(resp.id.with("at"), None::<egui::Pos2>));
    }
    if let Some(at) = ui.data(|d| d.get_temp::<Option<egui::Pos2>>(resp.id.with("at"))).flatten() {
        popup = popup.at_position(at);
    }
    let open = popup.show(|ui| {
        // T again goes back to the Pointer; the letter beside a tool chooses it.
        let pressed = |k: egui::Key| ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, k));
        let typed = ArrangeTool::ALL.into_iter().filter(|_| !opened).find(|t| pressed(t.key()));
        if let Some(tool) = typed {
            let _ = app.run("studio.tool", json!({"tool": tool.id(), "alternate": alternate}));
            ui.close();
        }
        for tool in ArrangeTool::ALL {
            ui.horizontal(|ui| {
                let (at, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                tools::draw(ui.painter(), at, tool, t.text);
                let item = egui::Button::selectable(tool == now, crate::localization::text(tool.label())).shortcut_text(tool.key().name());
                if ui.add(item).clicked() {
                    let _ = app.run("studio.tool", json!({"tool": tool.id(), "alternate": alternate}));
                    ui.close();
                }
            });
        }
    });
    // While it is open, a letter chooses a tool and runs nothing else.
    let holds = open.is_some() && egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
    if alternate {
        app.ui.studio.tool_letters |= holds;
    } else {
        app.ui.studio.tool_letters = holds;
    }
    resp.on_hover_text(name);
}

fn menu_row(app: &mut SoundApp, ui: &mut Ui, r: Rect) {
    let t = Tokens::current();
    ui.painter().rect_filled(r, 0.0, t.studio.menu_row);
    ui.painter().hline(r.x_range(), r.max.y - 0.5, Stroke::new(1.0, t.border));
    let mut left = ui.new_child(
        egui::UiBuilder::new().id_salt("left").max_rect(r.shrink2(vec2(6.0, 3.0))).layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    left.set_clip_rect(r);
    left.spacing_mut().item_spacing.x = 2.0;
    let text = crate::localization::text;
    menu_button(&mut left, text("Edit"), text("Edit menu of the tracks area"), |ui| edit_items(app, ui));
    menu_button(&mut left, text("Functions"), text("Functions menu"), |ui| items(app, ui, FUNCTIONS));
    menu_button(&mut left, text("View"), text("View menu of the tracks area"), |ui| view_items(app, ui));
    left.add_space(6.0);
    super::clip_grid::view_buttons(app, &mut left);
    let shown = super::commands::shows_automation(app);
    let (at, _) = left.allocate_exact_size(vec2(26.0, 19.0), Sense::hover());
    let resp = left.interact(at, left.scope_id().with("automation"), Sense::click());
    let name = text("Show Automation");
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, shown, name));
    if shown || resp.hovered() {
        left.painter().rect_filled(at, 4.0, if shown { t.accent } else { t.button });
    }
    super::icons::draw(left.painter(), at.shrink(1.0), Icon::Automation, if shown { t.ink_on(t.accent) } else { t.text });
    crate::widgets::show_focus(left.painter(), at, &resp);
    if resp.on_hover_text(format!("{name} (A)")).clicked() {
        let _ = app.run("studio.automation_view", json!({}));
    }
    super::warp::view_button(app, &mut left);
    left.add_space(8.0);
    for alternate in [false, true] {
        let (at, _) = left.allocate_exact_size(vec2(38.0, 19.0), Sense::hover());
        tool_menu(app, &mut left, at, alternate);
        left.add_space(3.0);
    }
    let taken = left.min_rect().max.x;
    let mut right = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("right")
            .max_rect(r.shrink2(vec2(10.0, 3.0)).with_min_x(taken + 6.0))
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    right.set_clip_rect(r.with_min_x(taken + 6.0));
    right.spacing_mut().item_spacing.x = 4.0;
    zoom_sliders(app, &mut right);
    super::lane_menu::waveform_zoom(app, &mut right);
    right.add_space(8.0);
    snap_menus(app, &mut right);
}

fn view_items(app: &mut SoundApp, ui: &mut Ui) {
    let toggle = |app: &mut SoundApp, ui: &mut Ui, on: bool, label: &str, id: &str, params: Value| {
        if ui.selectable_label(on, crate::localization::text(label)).clicked() {
            let _ = app.run(id, params);
            ui.close();
        }
    };
    let (global, lines, scrolling) = {
        let e = &app.engine.session().edit;
        (app.ui.studio.global_tracks, e.grid_lines, e.scrolling != "none")
    };
    toggle(app, ui, global, Pane::GlobalTracks.label(), "studio.toggle_pane", json!({"pane": Pane::GlobalTracks.id()}));
    toggle(app, ui, lines, "Grid Lines", "view.grid_lines", json!({}));
    toggle(app, ui, scrolling, "Follow the Playhead", "options.scrolling", json!({"mode": if scrolling { "none" } else { "page" }}));
    ui.separator();
    command_item(app, ui, "Zoom to Fit", "view.zoom_fit", json!({}));
    command_item(app, ui, "Zoom Toggle", "view.zoom_toggle", json!({}));
    command_item(app, ui, "Zoom Focused Track", "studio.zoom_focused_track", json!({}));
}

fn snap_menus(app: &mut SoundApp, ui: &mut Ui) {
    let text = crate::localization::text;
    let (mode, relative, snap, grid, smart) = {
        let s = app.engine.session();
        let smart = s.edit.flag(soundcraft_model::SNAP_SMART);
        let grid = s.grid_value(s.edit.zoom.scroll).label();
        (DragMode::of(s), s.edit.edit_mode == EditMode::GridRelative, super::actions::snaps(s), grid, smart)
    };
    let name = crate::localized_format!("Drag mode: {mode}", mode = text(mode.label()));
    menu_button(ui, &crate::localized_format!("Drag: {mode}", mode = text(mode.label())), &name, |ui| {
        for m in DragMode::ALL {
            if ui.selectable_label(m == mode, text(m.label())).clicked() {
                if let Err(e) = app.run("arrange.drag_mode", json!({"mode": m.id()})) {
                    app.ui.say(e);
                }
                ui.close();
            }
        }
    });
    let value = match (snap, smart) {
        (false, _) => text("Off").to_owned(),
        (true, false) => grid.to_string(),
        (true, true) => crate::localized_format!("Smart ({grid})", grid = grid),
    };
    let label = crate::localized_format!("Snap: {value}", value = value);
    menu_button(ui, &label, &label, |ui| {
        if ui.selectable_label(snap, text("Snap to Grid")).clicked() {
            let _ = app.run("studio.snap", json!({"value": !snap}));
            ui.close();
        }
        if ui.add_enabled(snap, egui::Button::selectable(relative, text("Keep the Offset from the Grid"))).clicked() {
            let mode = if relative { "grid" } else { "relative_grid" };
            let _ = app.run("edit.mode", json!({"mode": mode}));
            ui.close();
        }
        ui.separator();
        if ui.selectable_label(smart, text("Smart (follows zoom)")).clicked() {
            if let Err(e) = app.run("view.grid", json!({"value": "smart"})) {
                app.ui.say(e);
            } else if !snap {
                let _ = app.run("studio.snap", json!({"value": true}));
            }
            ui.close();
        }
        for v in ["bar", "1/2", "1/4", "1/8", "1/16", "1/32", "1/64"] {
            let shown = if v == "bar" { text("Bar") } else { v };
            if ui.selectable_label(!smart && grid.eq_ignore_ascii_case(v), shown).clicked() {
                if let Err(e) = app.run("view.grid", json!({"value": v})) {
                    app.ui.say(e);
                } else if !snap {
                    let _ = app.run("studio.snap", json!({"value": true}));
                }
                ui.close();
            }
        }
    });
}

/// Zoom sliders: across, over the whole range the view zooms in; and down, the height of every track.
fn zoom_sliders(app: &mut SoundApp, ui: &mut Ui) {
    ui.spacing_mut().slider_width = 74.0;
    let (spp, height) = {
        let s = app.engine.session();
        let shown = s.tracks.iter().find(|x| crate::edit_window::in_edit_window(s, x));
        (s.edit.zoom.samples_per_px, shown.map_or(88.0, |x| app.engine.shown_height(x).points()))
    };
    let slider = |ui: &mut Ui, v: &mut f32, range: std::ops::RangeInclusive<f32>, name: &'static str, icon: &str| {
        let name = crate::localization::text(name);
        let resp = crate::widgets::add_slider(ui, egui::Slider::new(v, range).show_value(false)).accessible_name(name).on_hover_text(name);
        let (r, _) = ui.allocate_exact_size(vec2(12.0, 14.0), Sense::hover());
        ui.painter().text(r.center(), Align2::CENTER_CENTER, icon, crate::theme::regular(12.0), Tokens::current().text_dim);
        resp.changed()
    };
    // Finer to the right: from ten minutes a screen down to single samples.
    let mut zoom = -(spp.max(1.0).log2() as f32);
    if slider(ui, &mut zoom, -16.0..=0.0, "Horizontal zoom", "↔") {
        let was = spp;
        let to = f64::from(-zoom).exp2();
        let tl = app.edit_layout.timeline;
        // The playhead stays where it is, when it is in view.
        let x = x_of(app.engine.session(), crate::edit_window::rect(tl), app.position());
        let x = if x >= tl[0] && x <= tl[2] { x - tl[0] } else { (tl[2] - tl[0]) * 0.5 };
        let _ = app.run("view.zoom_by", json!({"factor": was / to, "x": x}));
    }
    let mut h = height;
    if slider(ui, &mut h, 24.0..=260.0, "Vertical zoom", "↕") {
        let _ = app.run("studio.track_zoom", json!({"height": h}));
    }
}
