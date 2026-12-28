//! The global tracks over the Studio tracks area: the arrangement, markers, tempo, signature and
//! key. Every change goes through a registered command.

use crate::SoundApp;
use crate::edit_window::{ruler_height, sample_at, x_of};
use crate::localization::text;
use crate::theme::{Tokens, bold, regular};
use egui::{Align2, CursorIcon, Id, Key, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use serde_json::{Value, json};
use soundcraft_engine::cmd::arrangement::{self, NAMES, Part};
use soundcraft_model::Session;
use soundcraft_time::{BarBeat, Samples};

/// The rows, from the top. The chord row, where there is one, is not one of these.
pub(crate) const ROWS: [(&str, &str); 5] =
    [("arrangement", "Arrangement"), ("markers", "Markers"), ("tempo", "Tempo"), ("meter", "Signature"), ("key", "Key")];
const MIN_H: f32 = 16.0;
const MAX_H: f32 = 140.0;
const TONICS: [&str; 12] = ["C", "C#", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B"];

fn shown(app: &SoundApp) -> impl Iterator<Item = (&'static str, &'static str)> {
    let hidden = app.ui.studio.global_hidden.clone();
    ROWS.into_iter().filter(move |(id, _)| !hidden.iter().any(|h| h == id))
}

fn row_height(app: &SoundApp, id: &str) -> f32 {
    let usual = match id {
        "arrangement" => 22.0,
        "tempo" => 40.0,
        _ => ruler_height(id),
    };
    app.ui.studio.global_heights.get(id).copied().filter(|h| h.is_finite()).unwrap_or(usual).clamp(MIN_H, MAX_H)
}

/// How much room the rows take.
pub(super) fn height(app: &SoundApp) -> f32 {
    if !app.ui.studio.global_tracks {
        return 0.0;
    }
    shown(app).map(|(id, _)| row_height(app, id)).sum::<f32>() + 6.0
}

/// `studio.global_row`.
pub(super) fn set_row(app: &mut SoundApp, p: &Value) -> Result<Value, String> {
    let row = p
        .get("row")
        .and_then(Value::as_str)
        .filter(|r| ROWS.iter().any(|(id, _)| id == r))
        .ok_or_else(|| format!("`row` must be one of {}", ROWS.map(|(id, _)| id).join(", ")))?;
    if let Some(visible) = p.get("visible").and_then(Value::as_bool) {
        if !visible && shown(app).all(|(id, _)| id == row) {
            return Err(text("One global track stays: hide them all with G").to_owned());
        }
        app.ui.studio.global_hidden.retain(|h| h != row);
        if !visible {
            app.ui.studio.global_hidden.push(row.to_owned());
        }
    }
    if let Some(h) = p.get("height").and_then(Value::as_f64).filter(|h| h.is_finite()) {
        app.ui.studio.global_heights.insert(row.to_owned(), (h as f32).clamp(MIN_H, MAX_H));
    }
    Ok(json!({"row": row, "visible": !app.ui.studio.global_hidden.iter().any(|h| h == row), "height": row_height(app, row)}))
}

fn run(app: &mut SoundApp, id: &str, params: Value) {
    if let Err(e) = app.run(id, params) {
        app.ui.say(e);
    }
}

fn bar_start(s: &Session, bar: i64) -> Samples {
    s.tempo.samples_at_bar_beat(BarBeat { bar, beat: 1, tick: 0 }, s.sample_rate)
}

fn bar_of(s: &Session, at: Samples) -> i64 {
    s.tempo.bar_beat_at(at.max(0).saturating_add(1), s.sample_rate).bar
}

/// The bar line nearest to `at`.
fn nearest_bar(s: &Session, at: Samples) -> Samples {
    let bar = bar_of(s, at);
    let (a, b) = (bar_start(s, bar), bar_start(s, bar.saturating_add(1)));
    if at.saturating_sub(a) <= b.saturating_sub(at) { a } else { b }.max(0)
}

/// What a double-click or a menu asks about, in a small window.
#[derive(Clone)]
enum Ask {
    Section { id: u64, name: String, bar: i64, bars: i64 },
    Meter { was: Option<Samples>, bar: i64, num: u32, den: u32 },
    Key { was: Option<Samples>, bar: i64, tonic: usize, minor: bool },
    TempoList,
}

fn ask_id() -> Id {
    Id::unique("studio_global_ask")
}

fn ask(ui: &Ui, what: Ask) {
    ui.ctx().data_mut(|d| d.insert_temp(ask_id(), (what, true)));
}

pub(super) fn show(app: &mut SoundApp, ui: &mut Ui, area: Rect, tl: Rect) {
    let t = Tokens::current();
    let s = app.engine.session_arc();
    ui.painter().rect_filled(area, 0.0, t.ruler_bg);
    let mut y = area.min.y + 3.0;
    let rows: Vec<_> = shown(app).collect();
    for (id, label) in rows {
        let h = row_height(app, id);
        let row = Rect::from_min_max(pos2(tl.min.x, y), pos2(tl.max.x, y + h));
        let head = Rect::from_min_max(pos2(area.min.x, y), pos2(tl.min.x, y + h));
        y += h;
        match id {
            "arrangement" => sections(app, ui, &s, tl, row),
            "markers" => markers(app, ui, &s, tl, row, head),
            "tempo" => tempo(app, ui, &s, tl, row),
            "meter" => meter(app, ui, &s, tl, row),
            _ => keys(app, ui, &s, tl, row),
        }
        header(app, ui, id, label, head);
        ui.painter().hline(area.x_range(), row.max.y - 0.5, Stroke::new(1.0, t.border));
    }
    dialog(app, ui, &s);
}

/// A row's name, its menu, its lower edge and, for the arrangement, the button for a new section.
fn header(app: &mut SoundApp, ui: &mut Ui, id: &'static str, label: &str, head: Rect) {
    let t = Tokens::current();
    // The marker ruler draws its own name.
    if id != "markers" {
        ui.painter().text(pos2(head.max.x - 12.0, head.center().y), Align2::RIGHT_CENTER, text(label), bold(11.0), t.ruler_text);
    }
    let resp = ui.interact(head.with_max_y(head.max.y - 3.0), ui.scope_id().with(("global_head", id)), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, crate::localized_format!("{name} track", name = text(label))));
    let resp = resp.on_hover_text(text("Right-click to show or hide global tracks"));
    let menu = |ui: &mut Ui, app: &mut SoundApp| {
        for (row, name) in ROWS {
            let mut on = !app.ui.studio.global_hidden.iter().any(|h| h == row);
            if ui.checkbox(&mut on, text(name)).clicked() {
                run(app, "studio.global_row", json!({"row": row, "visible": on}));
            }
        }
    };
    resp.context_menu(|ui| menu(ui, app));
    if resp.clicked() {
        egui::Popup::open_id(ui.ctx(), resp.id.with("rows"));
    }
    egui::Popup::from_response(&resp).id(resp.id.with("rows")).open_memory(None).show(|ui| menu(ui, app));
    if id == "arrangement" {
        let plus = Rect::from_min_size(pos2(head.min.x + 6.0, head.center().y - 9.0), vec2(18.0, 18.0));
        let b = ui.put(plus, egui::Button::new("+").small());
        b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, text("New Arrangement Section")));
        if b.on_hover_text(text("New Arrangement Section")).clicked() {
            run(app, "arrangement.add", json!({}));
        }
    }
    let edge = Rect::from_min_max(pos2(head.min.x, head.max.y - 3.0), pos2(head.max.x, head.max.y + 2.0));
    let e = ui.interact(edge, ui.scope_id().with(("global_edge", id)), Sense::drag());
    if e.hovered() || e.dragged() {
        ui.ctx().set_cursor_icon(CursorIcon::ResizeVertical);
    }
    if e.dragged()
        && let Some(p) = e.interact_pointer_pos()
    {
        run(app, "studio.global_row", json!({"row": id, "height": p.y - head.min.y}));
    }
}

/// An arrangement section held by the pointer: -1 its start, 0 its body, 1 its end.
#[derive(Clone, Copy)]
struct Hold {
    id: u64,
    zone: i8,
    from: Samples,
}

/// Where a section dragged by `by` would go: onto the boundary of one it lies over, else a bar line.
fn drop_at(s: &Session, all: &[Part], held: &Part, by: Samples, pointer: Samples) -> Samples {
    match all.iter().find(|p| p.id != held.id && p.start < pointer && pointer < p.end) {
        Some(over) if pointer - over.start < over.end - pointer => over.start,
        Some(over) => over.end,
        None => nearest_bar(s, held.start.saturating_add(by).max(0)),
    }
}

fn sections(app: &mut SoundApp, ui: &mut Ui, s: &Session, tl: Rect, row: Rect) {
    let t = Tokens::current();
    let all = arrangement::parts(s);
    let painter = ui.painter().with_clip_rect(row);
    let back = ui.interact(row, ui.scope_id().with("arrangement_row"), Sense::click());
    back.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Pane, true, text("Arrangement: double-click to add a section")));
    if back.double_clicked()
        && let Some(p) = back.interact_pointer_pos()
    {
        let at = bar_start(s, bar_of(s, sample_at(s, tl, p.x)));
        run(app, "arrangement.add", json!({"at": at}));
    }
    let hold_id = ui.scope_id().with("arrangement_hold");
    for part in &all {
        let r = Rect::from_min_max(pos2(x_of(s, tl, part.start), row.min.y + 2.0), pos2(x_of(s, tl, part.end), row.max.y - 2.0));
        let visible = r.intersect(row);
        if !visible.is_positive() {
            continue;
        }
        let resp = ui.interact(visible, ui.scope_id().with(("section", part.id)), Sense::click_and_drag());
        let (first, last) = (bar_of(s, part.start), bar_of(s, part.end));
        resp.widget_info(|| {
            let name = crate::localized_format!("{name}, bar {first} to {last}", name = part.name, first = first, last = last);
            egui::WidgetInfo::labeled(egui::Role::Button, true, name)
        });
        painter.rect_filled(r, 3.0, t.marker_ruler);
        painter.rect_stroke(
            r,
            3.0,
            Stroke::new(if resp.has_focus() { 2.0 } else { 1.0 }, if resp.has_focus() { t.accent } else { t.border }),
            StrokeKind::Inside,
        );
        painter.with_clip_rect(visible).text(pos2(visible.min.x + 5.0, r.center().y), Align2::LEFT_CENTER, &part.name, bold(11.0), t.marker_text);
        let zone_at = |x: f32| {
            if x < r.min.x + 5.0 {
                -1
            } else if x > r.max.x - 5.0 {
                1
            } else {
                0
            }
        };
        if let Some(p) = resp.hover_pos() {
            ui.ctx().set_cursor_icon(if zone_at(p.x) == 0 { CursorIcon::Grab } else { CursorIcon::ResizeHorizontal });
        }
        if resp.drag_started_by(egui::PointerButton::Primary)
            && let Some(origin) = ui.input(|i| i.pointer.press_origin())
        {
            let hold = Hold { id: part.id, zone: zone_at(origin.x), from: sample_at(s, tl, origin.x) };
            ui.data_mut(|d| d.insert_temp(hold_id, hold));
        }
        let edit = Ask::Section { id: part.id, name: part.name.clone(), bar: first, bars: (last - first).max(1) };
        if resp.double_clicked() || (resp.has_focus() && ui.input(|i| i.key_pressed(Key::Enter))) {
            ask(ui, edit.clone());
        }
        if resp.has_focus() && ui.input(|i| i.key_pressed(Key::Delete) || i.key_pressed(Key::Backspace)) {
            run(app, "arrangement.delete", json!({"id": part.id}));
        }
        resp.context_menu(|ui| {
            if ui.button(text("Rename or Resize...")).clicked() {
                ask(ui, edit.clone());
                ui.close();
            }
            if ui.button(text("Duplicate Section")).clicked() {
                run(app, "arrangement.move", json!({"id": part.id, "to": part.end, "copy": true}));
                ui.close();
            }
            if ui.button(text("Delete Section")).clicked() {
                run(app, "arrangement.delete", json!({"id": part.id}));
                ui.close();
            }
            if ui.button(text("Delete Section and Content")).clicked() {
                run(app, "arrangement.delete", json!({"id": part.id, "content": true}));
                ui.close();
            }
        });
    }
    let Some(hold) = ui.data(|d| d.get_temp::<Hold>(hold_id)) else { return };
    let Some(part) = all.iter().find(|p| p.id == hold.id) else { return };
    let (pointer, down, alt) = ui.input(|i| (i.pointer.latest_pos(), i.pointer.primary_down(), i.modifiers.alt));
    let Some(pointer) = pointer.map(|p| sample_at(s, tl, p.x).max(0)) else { return };
    let by = pointer - hold.from;
    let (start, end) = match hold.zone {
        -1 => (nearest_bar(s, part.start.saturating_add(by)), part.end),
        1 => (part.start, nearest_bar(s, part.end.saturating_add(by))),
        _ => {
            let at = drop_at(s, &all, part, by, pointer);
            (at, at.saturating_add(part.end - part.start))
        }
    };
    if down {
        let ghost = Rect::from_min_max(pos2(x_of(s, tl, start), row.min.y + 2.0), pos2(x_of(s, tl, end), row.max.y - 2.0));
        ui.painter().with_clip_rect(row).rect_stroke(ghost, 3.0, Stroke::new(2.0, t.accent), StrokeKind::Inside);
        return;
    }
    ui.data_mut(|d| d.remove::<Hold>(hold_id));
    let inside = start > part.start && start < part.end;
    match hold.zone {
        0 if start != part.start && !inside => run(app, "arrangement.move", json!({"id": part.id, "to": start, "copy": alt})),
        -1 if start != part.start => run(app, "arrangement.resize", json!({"id": part.id, "start": start})),
        1 if end != part.end => run(app, "arrangement.resize", json!({"id": part.id, "end": end})),
        _ => {}
    }
}

/// The marker ruler, with a handle at each marker's end to resize it.
fn markers(app: &mut SoundApp, ui: &mut Ui, s: &Session, tl: Rect, row: Rect, head: Rect) {
    let area = Rect::from_min_max(pos2(head.min.x, row.min.y - 3.0), row.max);
    let height = Id::unique(("ruler_height", "markers"));
    ui.data_mut(|d| d.insert_temp(height, row.height()));
    crate::edit_window::draw_rulers(app, ui, area, tl, &["markers".to_owned()]);
    ui.data_mut(|d| d.remove::<f32>(height));
    let mut all: Vec<_> = s.markers.iter().filter(|m| m.ruler == 1 && m.track.is_none()).collect();
    all.sort_by_key(|m| m.start);
    let hold_id = ui.scope_id().with("marker_length_hold");
    for (i, m) in all.iter().enumerate() {
        let next = all.iter().skip(i + 1).map(|n| n.start).find(|at| *at > m.start);
        let end = if m.end > m.start { m.end } else { next.unwrap_or_else(|| bar_start(s, bar_of(s, m.start) + 4)) };
        let x = x_of(s, tl, end);
        let grip = Rect::from_min_max(pos2(x - 7.0, row.min.y), pos2(x - 2.0, row.max.y)).intersect(row);
        if !grip.is_positive() {
            continue;
        }
        let resp = ui.interact(grip, ui.scope_id().with(("marker_length", m.id.0)), Sense::drag());
        resp.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::SpinButton, true, crate::localized_format!("Length of marker {name}", name = m.name))
        });
        if resp.hovered() || resp.dragged() {
            ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
            ui.painter().vline(x - 4.0, row.y_range(), Stroke::new(2.0, Tokens::current().accent));
        }
        if let Some(p) = resp.interact_pointer_pos() {
            let to = nearest_bar(s, sample_at(s, tl, p.x)).max(m.start + 1);
            if resp.dragged() {
                ui.data_mut(|d| d.insert_temp(hold_id, to));
            }
        }
        if resp.drag_stopped()
            && let Some(to) = ui.data_mut(|d| d.remove_temp::<Samples>(hold_id))
            && to > m.start
            && to != m.end
        {
            run(app, "markers.edit", json!({"id": m.id.0, "kind": "selection", "start": m.start, "end": to}));
        }
    }
}

/// A tempo point held by the pointer.
#[derive(Clone, Copy)]
struct Point {
    at: Samples,
    bpm: f64,
    origin: egui::Pos2,
}

fn tempo(app: &mut SoundApp, ui: &mut Ui, s: &Session, tl: Rect, row: Rect) {
    let t = Tokens::current();
    let painter = ui.painter().with_clip_rect(row);
    painter.rect_filled(row.shrink2(vec2(0.0, 1.0)), 0.0, t.tempo_ruler);
    let events = s.tempo.tempos();
    let (lo, hi) = events.iter().fold((f64::MAX, f64::MIN), |(a, b), e| (a.min(e.bpm), b.max(e.bpm)));
    let (lo, hi) = (lo - 20.0, hi + 20.0);
    let y_of = |bpm: f64| row.max.y - 5.0 - ((bpm - lo) / (hi - lo)).clamp(0.0, 1.0) as f32 * (row.height() - 10.0).max(1.0);
    let back = ui.interact(row, ui.scope_id().with("tempo_row"), Sense::click());
    back.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Pane, true, text("Tempo: double-click to add a point")));
    let pencil = app.ui.studio.tool == super::tools::ArrangeTool::Pencil;
    if (back.double_clicked() || (pencil && back.clicked()))
        && let Some(p) = back.interact_pointer_pos()
    {
        let at = super::arrange::snapped(app, ui, sample_at(s, tl, p.x));
        let bpm = s.tempo.tempo_at_tick(s.tempo.samples_to_ticks(at, s.sample_rate));
        run(app, "event.tempo", json!({"at": at, "bpm": bpm}));
    }
    back.context_menu(|ui| {
        if ui.button(text("Tempo List")).clicked() {
            ask(ui, Ask::TempoList);
            ui.close();
        }
    });
    let hold_id = ui.scope_id().with("tempo_hold");
    let mut line = Vec::new();
    for (k, e) in events.iter().enumerate() {
        let at = s.tempo.tick_to_samples(e.tick, s.sample_rate);
        let next = events.get(k + 1).map(|n| (s.tempo.tick_to_samples(n.tick, s.sample_rate), n.bpm));
        let (x, y) = (x_of(s, tl, at), y_of(e.bpm));
        line.push(pos2(x, y));
        line.push(pos2(next.map_or(tl.max.x, |n| x_of(s, tl, n.0)), y));
        painter.circle_filled(pos2(x, y), 3.5, t.marker_text);
        let shown = (e.bpm * 100.0).round() / 100.0;
        painter.text(pos2(x + 6.0, row.center().y), Align2::LEFT_CENTER, format!("{shown}"), regular(10.0), t.marker_text);
        let grip = Rect::from_center_size(pos2(x, y), vec2(11.0, 11.0)).intersect(row);
        if !grip.is_positive() {
            continue;
        }
        let resp = ui.interact(grip, ui.scope_id().with(("tempo_point", e.tick)), Sense::click_and_drag());
        resp.widget_info(|| {
            let name = crate::localized_format!("Tempo {bpm} at bar {bar}", bpm = shown, bar = bar_of(s, at));
            egui::WidgetInfo::labeled(egui::Role::Button, true, name)
        });
        if resp.drag_started()
            && let Some(origin) = ui.input(|i| i.pointer.press_origin())
        {
            ui.data_mut(|d| d.insert_temp(hold_id, Point { at, bpm: e.bpm, origin }));
        }
        if resp.double_clicked() || (resp.has_focus() && ui.input(|i| i.key_pressed(Key::Enter))) {
            app.dialogs.set(crate::dialogs::Dialog::TempoChange { at, bpm: e.bpm });
        }
        resp.context_menu(|ui| {
            if ui.button(text("Change Tempo...")).clicked() {
                app.dialogs.set(crate::dialogs::Dialog::TempoChange { at, bpm: e.bpm });
                ui.close();
            }
            if let Some((end, end_bpm)) = next {
                for (label, command) in [
                    ("Linear Curve to Next", "event.tempo_linear"),
                    ("S-Curve to Next", "event.tempo_s_curve"),
                    ("Parabolic Curve to Next", "event.tempo_parabolic"),
                ] {
                    if ui.button(text(label)).clicked() {
                        run(app, command, json!({"start": at, "end": end, "start_bpm": e.bpm, "end_bpm": end_bpm}));
                        ui.close();
                    }
                }
            }
            if ui.add_enabled(e.tick > 0, egui::Button::new(text("Remove Tempo Change"))).clicked() {
                run(app, "event.tempo_remove", json!({"at": at}));
                ui.close();
            }
        });
    }
    painter.add(egui::Shape::line(line, Stroke::new(1.5, t.marker_text)));
    let Some(hold) = ui.data(|d| d.get_temp::<Point>(hold_id)) else { return };
    let (pointer, down) = ui.input(|i| (i.pointer.latest_pos(), i.pointer.primary_down()));
    let Some(p) = pointer else { return };
    // Sideways for when, up and down for how fast. The first change stays at the start.
    let moved = p.x - hold.origin.x;
    let to =
        if hold.at == 0 || moved.abs() < 4.0 { hold.at } else { super::arrange::snapped(app, ui, sample_at(s, tl, x_of(s, tl, hold.at) + moved)) };
    let lift = f64::from(hold.origin.y - p.y);
    let bpm = if lift.abs() < 2.0 { hold.bpm } else { (hold.bpm + lift * 0.5).round().clamp(20.0, 400.0) };
    if down {
        painter.circle_stroke(pos2(x_of(s, tl, to), y_of(bpm)), 5.0, Stroke::new(2.0, t.accent));
        painter.text(pos2(x_of(s, tl, to) + 8.0, row.min.y + 8.0), Align2::LEFT_CENTER, format!("{bpm}"), bold(11.0), t.accent);
        return;
    }
    ui.data_mut(|d| d.remove::<Point>(hold_id));
    let mut change = |id: &str, params: Value| {
        if let Err(e) = app.engine.execute_merged(id, &params, "studio:tempo_point") {
            app.ui.say(e.to_string());
        }
    };
    if to != hold.at {
        change("event.tempo_move", json!({"from": hold.at, "to": to}));
    }
    if (bpm - hold.bpm).abs() > f64::EPSILON {
        change("event.tempo", json!({"at": to, "bpm": bpm}));
    }
}

/// What one flag says and does.
struct Flag<'a> {
    label: &'a str,
    spoken: &'a str,
    id: Id,
    edit: Ask,
    remove: Option<(&'static str, Samples)>,
}

/// A flag of the signature or key row: click and Enter edit it, its menu deletes it.
fn flag(app: &mut SoundApp, ui: &mut Ui, row: Rect, x: f32, flag: Flag<'_>) {
    let Flag { label, spoken, id, edit, remove } = flag;
    let t = Tokens::current();
    let painter = ui.painter().with_clip_rect(row);
    let galley = painter.layout_no_wrap(label.to_owned(), bold(11.0), t.marker_text);
    let r = Rect::from_min_size(pos2(x, row.min.y + 1.0), vec2(galley.size().x + 10.0, row.height() - 2.0)).intersect(row);
    painter.vline(x, row.y_range(), Stroke::new(2.0, t.marker_text));
    painter.galley(pos2(x + 5.0, row.center().y - galley.size().y * 0.5), galley, t.marker_text);
    if !r.is_positive() {
        return;
    }
    let resp = ui.interact(r, id, Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, spoken));
    if resp.has_focus() {
        painter.rect_stroke(r, 2.0, Stroke::new(2.0, t.accent), StrokeKind::Inside);
    }
    if resp.double_clicked() || (resp.has_focus() && ui.input(|i| i.key_pressed(Key::Enter))) {
        ask(ui, edit.clone());
    }
    resp.context_menu(|ui| {
        if ui.button(text("Edit...")).clicked() {
            ask(ui, edit.clone());
            ui.close();
        }
        if ui.add_enabled(remove.is_some(), egui::Button::new(text("Delete Change"))).clicked()
            && let Some((command, at)) = remove
        {
            run(app, command, json!({"at": at}));
            ui.close();
        }
    });
}

/// Where a double-click in a row's empty space asks for a new change.
fn row_add(ui: &mut Ui, s: &Session, tl: Rect, row: Rect, name: &str, new: impl Fn(i64) -> Ask) {
    let back = ui.interact(row, ui.scope_id().with(("global_add", name)), Sense::click());
    back.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, text(name)));
    let pressed = back.has_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    if back.double_clicked() || pressed {
        let at = back.interact_pointer_pos().filter(|_| !pressed).map_or(s.edit.playhead, |p| sample_at(s, tl, p.x));
        ask(ui, new(bar_of(s, at)));
    }
}

fn meter(app: &mut SoundApp, ui: &mut Ui, s: &Session, tl: Rect, row: Rect) {
    ui.painter().with_clip_rect(row).rect_filled(row.shrink2(vec2(0.0, 1.0)), 0.0, Tokens::current().meter_ruler);
    row_add(ui, s, tl, row, "Add a signature change", |bar| Ask::Meter { was: None, bar, num: 4, den: 4 });
    for m in s.tempo.meters() {
        let at = s.tempo.tick_to_samples(m.tick, s.sample_rate);
        let label = format!("{}/{}", m.numerator, m.denominator);
        let spoken = crate::localized_format!("Signature {value} at bar {bar}", value = label, bar = bar_of(s, at));
        let edit = Ask::Meter { was: Some(at), bar: bar_of(s, at), num: m.numerator, den: m.denominator };
        let remove = (m.tick > 0).then_some(("event.meter_remove", at));
        let id = ui.scope_id().with(("meter_flag", m.tick));
        flag(app, ui, row, x_of(s, tl, at), Flag { label: &label, spoken: &spoken, id, edit, remove });
    }
}

fn split_key(key: &str) -> (usize, bool) {
    let mut words = key.split_whitespace();
    let tonic = words.next().and_then(|w| TONICS.iter().position(|t| *t == w)).unwrap_or(0);
    (tonic, words.next() == Some("minor"))
}

fn keys(app: &mut SoundApp, ui: &mut Ui, s: &Session, tl: Rect, row: Rect) {
    ui.painter().with_clip_rect(row).rect_filled(row.shrink2(vec2(0.0, 1.0)), 0.0, Tokens::current().marker_ruler);
    row_add(ui, s, tl, row, "Add a key change", |bar| Ask::Key { was: None, bar, tonic: 0, minor: false });
    if s.key_signatures.is_empty() {
        let dim = Tokens::current().text_dim;
        ui.painter().with_clip_rect(row).text(pos2(row.min.x + 6.0, row.center().y), Align2::LEFT_CENTER, text("C major"), regular(11.0), dim);
    }
    for (at, key) in &s.key_signatures {
        let (tonic, minor) = split_key(key);
        let spoken = crate::localized_format!("Key {value} at bar {bar}", value = key, bar = bar_of(s, *at));
        let edit = Ask::Key { was: Some(*at), bar: bar_of(s, *at), tonic, minor };
        let id = ui.scope_id().with(("key_flag", *at));
        flag(app, ui, row, x_of(s, tl, *at), Flag { label: key, spoken: &spoken, id, edit, remove: Some(("event.key_remove", *at)) });
    }
}

fn number(ui: &mut Ui, label: &str, value: &mut i64, range: std::ops::RangeInclusive<i64>) -> egui::Response {
    ui.label(text(label));
    let r = ui.add(egui::DragValue::new(value).range(range));
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, text(label)));
    ui.end_row();
    r
}

/// The small window a row asks in. Enter applies, Escape leaves it.
fn dialog(app: &mut SoundApp, ui: &mut Ui, s: &Session) {
    let ctx = ui.ctx().clone();
    let Some((mut what, fresh)) = ctx.data(|d| d.get_temp::<(Ask, bool)>(ask_id())) else { return };
    let title = match what {
        Ask::Section { .. } => "Arrangement Section",
        Ask::Meter { .. } => "Signature Change",
        Ask::Key { .. } => "Key Change",
        Ask::TempoList => "Tempo List",
    };
    let (mut ok, mut cancel) = (false, false);
    egui::Window::new(text(title)).id(ask_id()).collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, egui::Vec2::ZERO).show(
        &ctx,
        |ui| {
            egui::Grid::new("global_ask").num_columns(3).show(ui, |ui| {
                let first = match &mut what {
                    Ask::Section { name, bar, bars, .. } => {
                        ui.label(text("Name"));
                        let field = ui.text_edit_singleline(name);
                        crate::widgets::named_text_field(field.clone(), text("Name"));
                        ui.end_row();
                        ui.label(text("Suggestions"));
                        ui.menu_button("…", |ui| {
                            for n in NAMES {
                                if ui.button(text(n)).clicked() {
                                    text(n).clone_into(name);
                                    ui.close();
                                }
                            }
                        });
                        ui.end_row();
                        number(ui, "First bar", bar, 1..=9999);
                        number(ui, "Bars", bars, 1..=999);
                        Some(field)
                    }
                    Ask::Meter { bar, num, den, .. } => {
                        let field = number(ui, "Bar", bar, 1..=9999);
                        let mut n = i64::from(*num);
                        number(ui, "Beats in a bar", &mut n, 1..=64);
                        *num = u32::try_from(n).unwrap_or(4);
                        ui.label(text("Beat value"));
                        ui.horizontal(|ui| {
                            for d in [2, 4, 8, 16] {
                                ui.radio_value(den, d, d.to_string());
                            }
                        });
                        ui.end_row();
                        Some(field)
                    }
                    Ask::Key { bar, tonic, minor, .. } => {
                        let field = number(ui, "Bar", bar, 1..=9999);
                        ui.label(text("Tonic"));
                        egui::ComboBox::from_id_salt("global_tonic").selected_text(TONICS.get(*tonic).copied().unwrap_or("C")).show_ui(ui, |ui| {
                            for (i, name) in TONICS.iter().enumerate() {
                                ui.selectable_value(tonic, i, *name);
                            }
                        });
                        ui.end_row();
                        ui.label(text("Mode"));
                        ui.horizontal(|ui| {
                            ui.radio_value(minor, false, text("Major"));
                            ui.radio_value(minor, true, text("Minor"));
                        });
                        ui.end_row();
                        Some(field)
                    }
                    Ask::TempoList => {
                        for e in s.tempo.tempos() {
                            let at = s.tempo.tick_to_samples(e.tick, s.sample_rate);
                            let place = s.tempo.bar_beat_at_tick(e.tick);
                            ui.label(format!("{}|{}", place.bar, place.beat));
                            let mut bpm = e.bpm;
                            let r = ui.add(egui::DragValue::new(&mut bpm).range(20.0..=400.0));
                            r.widget_info(|| {
                                egui::WidgetInfo::labeled(
                                    egui::Role::SpinButton,
                                    true,
                                    crate::localized_format!("Tempo at bar {bar}", bar = place.bar),
                                )
                            });
                            if r.changed() {
                                run(app, "event.tempo", json!({"at": at, "bpm": bpm}));
                            }
                            if ui.add_enabled(e.tick > 0, egui::Button::new(text("Remove"))).clicked() {
                                run(app, "event.tempo_remove", json!({"at": at}));
                            }
                            ui.end_row();
                        }
                        None
                    }
                };
                if fresh && let Some(field) = first {
                    field.request_focus();
                }
            });
            ui.horizontal(|ui| {
                if matches!(what, Ask::TempoList) {
                    cancel = ui.button(text("Close")).clicked();
                } else {
                    ok = ui.button(text("OK")).clicked();
                    cancel = ui.button(text("Cancel")).clicked();
                }
            });
        },
    );
    ok |= !matches!(what, Ask::TempoList) && ctx.input(|i| i.key_pressed(Key::Enter));
    cancel |= crate::framework::take_escape(&ctx);
    if ok && !cancel {
        apply(app, s, &what);
    }
    if ok || cancel {
        ctx.data_mut(|d| d.remove::<(Ask, bool)>(ask_id()));
    } else {
        ctx.data_mut(|d| d.insert_temp(ask_id(), (what, false)));
    }
}

fn apply(app: &mut SoundApp, s: &Session, what: &Ask) {
    match what {
        Ask::Section { id, name, bar, bars } => {
            let (start, end) = (bar_start(s, *bar), bar_start(s, bar.saturating_add(*bars)));
            run(app, "arrangement.rename", json!({"id": id, "name": name}));
            let part = arrangement::parts(s).into_iter().find(|p| p.id == *id);
            if part.is_some_and(|p| (p.start, p.end) != (start, end)) {
                run(app, "arrangement.resize", json!({"id": id, "start": start, "end": end}));
            }
        }
        Ask::Meter { was, bar, num, den } => {
            let at = bar_start(s, *bar);
            if let Some(was) = was.filter(|w| *w != at && *w > 0) {
                run(app, "event.meter_remove", json!({"at": was}));
            }
            run(app, "event.meter", json!({"at": at, "numerator": num, "denominator": den}));
        }
        Ask::Key { was, bar, tonic, minor } => {
            let at = bar_start(s, *bar);
            if let Some(was) = was.filter(|w| *w != at) {
                run(app, "event.key_remove", json!({"at": was}));
            }
            let key = format!("{} {}", TONICS.get(*tonic).copied().unwrap_or("C"), if *minor { "minor" } else { "major" });
            run(app, "event.add_key_change", json!({"at": at, "key": key}));
        }
        Ask::TempoList => {}
    }
}
