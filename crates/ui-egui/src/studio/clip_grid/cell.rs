//! A place in the grid, with a cell or empty: how it is drawn, played, chosen and dragged.

use super::face::{self, Look};
use super::{blink, icons, line, menu, run};
use crate::SoundApp;
use crate::studio::icons::Icon;
use crate::theme::{RegionColours, Tokens};
use crate::widgets::focus_ring;
use egui::{Id, Key, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use serde_json::json;
use soundcraft_engine::grid::{Scene, cell_in};
use soundcraft_mix::{Cell, PlayMode, TrackState, has_cells};
use soundcraft_model::{Clip, ClipId, Session, Track, TrackId};

/// The least room for a disc, under the name.
const DISC_MIN: f32 = 34.0;
const DISC_MAX: f32 = 84.0;
const NAME_H: f32 = 15.0;

/// A place in the grid as this frame finds it.
pub(super) struct Here<'a> {
    pub s: &'a Session,
    pub track: &'a Track,
    pub scene: u64,
    /// What the scene is called.
    pub title: &'a str,
    pub r: Rect,
    pub state: TrackState,
}

/// What a cell does now.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Doing {
    Rests,
    /// Until Play.
    Queued,
    Waits,
    Plays,
    Ends,
}

pub(super) fn focused_key() -> Id {
    Id::unique("clip_grid_focused_cell")
}

/// Keeps the cursor on a place there is.
pub(super) fn keep_cursor(app: &mut SoundApp, s: &Session, rows: &[(TrackId, Rect)], scenes: &[Scene]) {
    let there = |t: TrackId| rows.iter().any(|(id, _)| *id == t) && s.track(t).is_some_and(|t| has_cells(t.kind));
    let cursor = &mut app.ui.studio.grid.cursor;
    if cursor.is_some_and(|(t, scene)| there(t) && scenes.iter().any(|x| x.id == scene)) {
        return;
    }
    let first = rows.iter().map(|(id, _)| *id).find(|t| there(*t));
    *cursor = first.zip(scenes.first()).map(|(t, scene)| (t, scene.id));
}

/// Moves the cursor by `columns` and `rows`, and brings it into view.
fn step(app: &mut SoundApp, s: &Session, columns: i64, rows: i64) {
    let scenes = soundcraft_engine::grid::scenes(s);
    let tracks: Vec<TrackId> =
        app.edit_layout.rows.iter().map(|(id, _)| TrackId(*id)).filter(|id| s.track(*id).is_some_and(|t| has_cells(t.kind))).collect();
    let Some((track, scene)) = app.ui.studio.grid.cursor else { return };
    let along = |at: Option<usize>, by: i64, n: usize| {
        let to = i64::try_from(at?).ok()?.saturating_add(by).clamp(0, i64::try_from(n).ok()?.saturating_sub(1));
        usize::try_from(to).ok()
    };
    let column = along(scenes.iter().position(|x| x.id == scene), columns, scenes.len());
    let row = along(tracks.iter().position(|t| *t == track), rows, tracks.len());
    let (Some(column), Some(row)) = (column, row) else { return };
    let (Some(scene), Some(track)) = (scenes.get(column), tracks.get(row)) else { return };
    let grid = &mut app.ui.studio.grid;
    (grid.cursor, grid.take_focus) = (Some((*track, scene.id)), true);
    if let Some(r) = grid.cells {
        let left = column as f32 * super::CELL_W;
        grid.scroll = grid.scroll.clamp((left + super::CELL_W - r.width()).max(0.0), left.max(0.0));
    }
    // Bringing a track into view puts it at the top, so one that shows whole stays where it is.
    let row = app.edit_layout.rows.iter().find(|(id, _)| *id == track.0).map(|(_, r)| (r[1], r[3]));
    let shows = app.ui.studio.grid.cells.zip(row).is_some_and(|(all, (top, bottom))| top >= all.min.y && bottom <= all.max.y);
    if !shows {
        app.edit_scroll_into_view = Some(*track);
    }
}

pub(super) fn show(app: &mut SoundApp, ui: &mut Ui, here: &Here<'_>) {
    let place = (here.track.id, here.scene);
    let found = cell_in(here.track, here.scene);
    let id = Id::unique(("clip_grid_cell", here.track.id.0, here.scene));
    let at_cursor = app.ui.studio.grid.cursor == Some(place);
    // One stop for Tab; the arrow keys go on from there.
    let sense = if at_cursor { Sense::click_and_drag() } else { Sense::CLICK | Sense::DRAG };
    let resp = ui.interact(here.r, id, sense);
    if at_cursor && std::mem::take(&mut app.ui.studio.grid.take_focus) {
        resp.request_focus();
    }
    let runs = app.engine.transport.playing;
    let doing = found.as_ref().map(|(c, _)| doing(here.state, c.id, runs));
    let said = said(here, found.as_ref(), doing);
    let selected = found.as_ref().is_some_and(|(c, _)| here.s.edit.selected_clips.contains(&c.id));
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, &said));

    match (found.as_ref(), doing) {
        (Some((clip, cell)), Some(doing)) => full(app, ui, here, &Shown { clip, cell, doing, selected }, &resp),
        _ => empty(app, ui, here, &resp),
    }
    if resp.has_focus() {
        app.ui.studio.grid.keyboard = Some(id);
        ui.ctx().data_mut(|d| d.insert_temp(focused_key(), id));
        focus_ring(ui.painter(), here.r);
        keys(app, ui, here, found.as_ref(), id);
    }
    if resp.clicked() || resp.secondary_clicked() || resp.drag_started() {
        app.ui.studio.grid.cursor = Some(place);
        if resp.clicked() && ui.input(|i| i.pointer.any_released()) {
            resp.request_focus();
        }
        let several = ui.input(|i| i.modifiers.command || i.modifiers.shift) && resp.clicked();
        if let Some((clip, _)) = found.as_ref().filter(|_| several) {
            toggle(app, clip.id);
        } else if let Some((clip, _)) = found.as_ref().filter(|_| !selected || resp.clicked()) {
            if here.s.edit.selected_clips != [clip.id] {
                run(app, "edit.select", json!({"clips": [clip.id.0]}));
            }
        } else if found.is_none() && !resp.secondary_clicked() {
            // Its menu can copy the region that is selected.
            let at = here.s.edit.selection.start;
            run(app, "edit.select", json!({"tracks": [here.track.id.0], "clips": [], "start": at, "end": at}));
            // Nothing is what the track plays next.
            let on = here.state.queued.is_some() || here.state.held.is_some() || here.state.playing.is_some() && !here.state.stopping;
            if on && resp.clicked() {
                run(app, "grid.stop", json!({"track": here.track.id.0}));
            }
        }
    }
    if resp.double_clicked() {
        match &found {
            Some((clip, _)) => menu::open_editor(app, clip),
            None => menu::new_in_editor(app, here.track, here.scene, ui.input(|i| i.modifiers.alt)),
        }
    }
    if resp.drag_started_by(egui::PointerButton::Primary)
        && let Some((clip, _)) = &found
    {
        app.ui.studio.grid.dragged = Some(clip.id);
    }
    resp.context_menu(|ui| menu::show(app, ui, here, found.as_ref()));
}

fn doing(state: TrackState, id: ClipId, runs: bool) -> Doing {
    if state.queued == Some(id) && runs {
        Doing::Waits
    } else if state.playing != Some(id) && (state.held == Some(id) || state.queued == Some(id) && state.held.is_none()) {
        Doing::Queued
    } else if state.playing != Some(id) {
        Doing::Rests
    } else if state.stopping || state.queued.is_some() {
        Doing::Ends
    } else {
        Doing::Plays
    }
}

fn said(here: &Here<'_>, found: Option<&(&Clip, Cell)>, doing: Option<Doing>) -> String {
    let text = crate::localization::text;
    let Some((clip, _)) = found else {
        return crate::localized_format!("Empty cell, {track}, scene {scene}", track = here.track.name, scene = here.title);
    };
    let how = match doing {
        Some(Doing::Waits) => text("starts next"),
        Some(Doing::Queued) => text("starts with Play"),
        Some(Doing::Plays) => text("playing"),
        Some(Doing::Ends) => text("stops next"),
        _ => text("stopped"),
    };
    crate::localized_format!("{clip}, {how}, {track}, scene {scene}", clip = clip.name, how = how, track = here.track.name, scene = here.title)
}

/// A place without a cell. On a record-enabled track it has a button that records into it.
fn empty(app: &mut SoundApp, ui: &mut Ui, here: &Here<'_>, resp: &egui::Response) {
    let t = Tokens::current();
    let edge = if resp.hovered() || app.ui.studio.grid.cursor == Some((here.track.id, here.scene)) { t.border_light } else { t.border };
    ui.painter().rect(here.r, 5.0, t.playlist_lane, Stroke::new(1.0, edge), StrokeKind::Inside);
    let take = app.engine.cell_take().filter(|x| x.tracks.contains(&here.track.id) && x.scene == here.scene);
    let taking = take.is_some();
    if !taking && !here.track.mixer.record_arm {
        return;
    }
    let now = here.s.tempo.samples_to_ticks(app.engine.transport.position, here.s.sample_rate);
    let past = take.and_then(|x| x.from).map(|from| now.saturating_sub(from)).filter(|past| *past >= 0);
    let long = take.and_then(|x| Some(x.to?.saturating_sub(x.from?).max(1)));
    let c = here.r.center();
    let r = (here.r.size().min_elem() * 0.5 - 4.0).clamp(8.0, 26.0);
    let zone = Rect::from_center_size(c, egui::Vec2::splat((r * 2.0).max(24.0)));
    let rec = ui.interact(zone, Id::unique(("clip_grid_record", here.track.id.0, here.scene)), Sense::CLICK);
    let name = if taking {
        crate::localized_format!("Stop recording into {track}, scene {scene}", track = here.track.name, scene = here.title)
    } else {
        crate::localized_format!("Record into {track}, scene {scene}", track = here.track.name, scene = here.title)
    };
    rec.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, taking, &name));
    let lit = if past.is_some() { true } else { taking && blink(ui) };
    let ink = if lit { t.studio.record_on } else { t.text_dim };
    ui.painter().circle_stroke(c, r, Stroke::new(1.5, if rec.hovered() { t.text } else { ink }));
    if let Some(past) = past {
        let long = long.unwrap_or_else(|| here.s.tempo.meter_at_tick(now).ticks_per_bar().max(1));
        face::arc(ui.painter(), c, r, (0.0, (past as f32 / long as f32).fract()), Stroke::new(4.0, t.studio.record_on));
    }
    if taking {
        ui.painter().rect_filled(Rect::from_center_size(c, egui::Vec2::splat(r * 0.7)), 1.0, ink);
    } else {
        ui.painter().circle_filled(c, r * 0.42, t.studio.record_on);
    }
    if rec.clicked() {
        run(app, "grid.record_cell", json!({"track": here.track.id.0, "scene": here.scene}));
    }
    rec.on_hover_text(name);
}

/// A cell and how it stands.
struct Shown<'a> {
    clip: &'a Clip,
    cell: &'a Cell,
    doing: Doing,
    selected: bool,
}

fn full(app: &mut SoundApp, ui: &mut Ui, here: &Here<'_>, shown: &Shown<'_>, resp: &egui::Response) {
    let t = Tokens::current();
    let Shown { clip, cell, doing, selected } = *shown;
    let r = here.r;
    let colours = RegionColours::of(clip.color.unwrap_or(here.track.color), selected && !clip.muted);
    let p = ui.painter().clone();
    let edge = if selected { t.studio.region_edge_on } else { colours.name };
    let fill = if resp.hovered() { crate::widgets::shade(colours.body, 0.08) } else { colours.body };
    p.rect(r, 5.0, fill, Stroke::new(1.0, edge), StrokeKind::Inside);
    let look = face::look(app, ui.ctx(), here.s, clip, cell);
    let played = (doing == Doing::Plays || doing == Doing::Ends).then(|| (here.state.into as f32 / cell.length.max(1) as f32).clamp(0.0, 1.0));
    // The name on a strip across the top; a low cell is only its name.
    let low = r.height() < 34.0;
    let (bar, under) = r.shrink(1.0).split_top_bottom_at_y(if low { r.max.y - 1.0 } else { r.min.y + 1.0 + NAME_H });
    let corner = egui::CornerRadius { nw: 4, ne: 4, sw: if low { 4 } else { 0 }, se: if low { 4 } else { 0 } };
    let named = if clip.muted { t.button } else { colours.name };
    p.rect_filled(bar, corner, named);
    let ink = if clip.muted { t.text } else { colours.ink };
    let round = !low && !app.ui.studio.grid.waveforms && under.height() >= DISC_MIN;
    let mut title = bar.shrink2(vec2(5.0, 0.0));
    if low {
        title.min.x += 24.0;
    }
    if cell.looped && title.width() > 40.0 {
        icons::draw(&p, Rect::from_center_size(pos2(title.max.x - 5.0, bar.center().y), vec2(12.0, 12.0)), Icon::Loops, ink);
        title.max.x -= 14.0;
    }
    let name = if clip.muted { crate::localized_format!("{name} (muted)", name = clip.name) } else { clip.name.clone() };
    line(ui, title, &name, crate::theme::bold(10.5), ink);
    let zone = if round {
        let radius = (under.height().min(under.width()).min(DISC_MAX)) * 0.5 - 2.0;
        face::disc(&p, under.center(), radius, &look, &colours, played);
        Rect::from_center_size(under.center(), egui::Vec2::splat(radius * 2.0))
    } else if low {
        bar.with_max_x(bar.min.x + 26.0)
    } else {
        let (button, wave) = under.split_left_right_at_x(under.min.x + 26.0);
        face::strip(&p, wave.shrink2(vec2(2.0, 2.0)), &look, &colours, played);
        button
    };
    if matches!(*look, Look::Missing) && !low {
        let text = crate::localization::text("media offline");
        line(ui, under.shrink2(vec2(5.0, 0.0)).with_min_y(under.max.y - 14.0), text, crate::theme::regular(10.0), t.text);
    }
    trigger_button(app, ui, shown, zone, if round { zone.width() * 0.2 } else { (r.height() * 0.5 - 4.0).clamp(5.0, 9.0) });
}

/// The part of a cell that starts and stops it, with its state in the middle.
fn trigger_button(app: &mut SoundApp, ui: &mut Ui, shown: &Shown<'_>, zone: Rect, radius: f32) {
    let t = Tokens::current();
    let Shown { clip, cell, doing, .. } = *shown;
    // The cell itself has the keyboard; dragging starts from its edges.
    let resp = ui.interact(zone, Id::unique(("clip_grid_trigger", clip.id.0)), Sense::CLICK | Sense::DRAG);
    let stops = matches!(doing, Doing::Plays | Doing::Ends) && cell.mode == PlayMode::StartStop;
    let name =
        if stops { crate::localized_format!("Stop {clip}", clip = clip.name) } else { crate::localized_format!("Start {clip}", clip = clip.name) };
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, doing != Doing::Rests, &name));
    let lit = match doing {
        Doing::Rests | Doing::Queued => false,
        Doing::Plays => true,
        Doing::Waits | Doing::Ends => blink(ui),
    };
    let fill = if lit {
        t.studio.play_on
    } else if resp.hovered() {
        t.button_hi
    } else {
        t.button
    };
    ui.painter().circle(zone.center(), radius, fill, Stroke::new(1.0, t.button_border));
    if matches!(doing, Doing::Waits | Doing::Ends) {
        // Between blinks, and for those who don't see them, a ring says that something is about to happen.
        ui.painter().circle_stroke(zone.center(), radius + 1.5, Stroke::new(1.5, t.studio.region_edge_on));
    }
    if doing == Doing::Queued {
        // Still, with a dot at each quarter of the turn: it waits, and not for a beat.
        ui.painter().circle_stroke(zone.center(), radius + 1.5, Stroke::new(1.5, t.studio.play_on));
        for k in 0..4 {
            let to = egui::Vec2::angled(k as f32 * std::f32::consts::FRAC_PI_2) * (radius + 1.5);
            ui.painter().circle_filled(zone.center() + to, 2.5, t.studio.play_on);
        }
    }
    let icon = if stops { Icon::Stop } else { Icon::Play };
    let ink = if lit { t.ink_on(t.studio.play_on) } else { t.text };
    icons::draw(ui.painter(), Rect::from_center_size(zone.center(), egui::Vec2::splat(radius * if stops { 0.9 } else { 1.2 })), icon, ink);
    if resp.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_pressed()) {
        let m = ui.input(|i| i.modifiers);
        if m.command || m.shift {
            toggle(app, clip.id);
        } else if m.alt {
            run(app, "grid.queue", json!({"cell": clip.id.0}));
        } else {
            press(app, &[clip.id]);
        }
    } else if resp.clicked() && !ui.input(|i| i.pointer.any_released()) {
        // Pressed by a screen reader, which can't hold it.
        let down = cell.mode != PlayMode::Momentary || doing == Doing::Rests;
        run(app, "grid.trigger", json!({"cell": clip.id.0, "down": down}));
    }
    resp.on_hover_text(name);
}

/// The selected cells if `id` is one of them, else that one.
pub(super) fn chosen(app: &SoundApp, id: ClipId) -> Vec<ClipId> {
    let s = app.engine.session();
    let all = &s.edit.selected_clips;
    if !all.contains(&id) {
        return vec![id];
    }
    all.iter().copied().filter(|c| soundcraft_engine::grid::cell(s, *c).is_some()).collect()
}

/// Selects a cell along with those that are, or no longer.
fn toggle(app: &mut SoundApp, id: ClipId) {
    let s = app.engine.session();
    let cell = |c: &ClipId| soundcraft_engine::grid::cell(s, *c).is_some();
    let mut all: Vec<ClipId> = s.edit.selected_clips.iter().copied().filter(cell).collect();
    match all.iter().position(|c| *c == id) {
        Some(at) => drop(all.remove(at)),
        None => all.push(id),
    }
    run(app, "edit.select", json!({"clips": all}));
}

fn press(app: &mut SoundApp, cells: &[ClipId]) {
    let s = app.engine.session();
    let held = cells.iter().any(|c| soundcraft_engine::grid::cell(s, *c).is_some_and(|(_, _, cell)| cell.mode == PlayMode::Momentary));
    if run(app, "grid.trigger", json!({"cells": cells})).is_some() && held {
        app.ui.studio.grid.held = cells.to_vec();
    }
}

/// Lets go of the cells that were pressed.
pub(super) fn release(app: &mut SoundApp, ui: &Ui) {
    if !app.ui.studio.grid.held.is_empty() && !ui.input(|i| i.focused && (i.pointer.primary_down() || i.key_down(Key::Enter))) {
        let cells = std::mem::take(&mut app.ui.studio.grid.held);
        run(app, "grid.trigger", json!({"cells": cells, "down": false}));
    }
}

/// The keys of the place that has the keyboard: the arrows go to the next, with Shift
/// they select it, too, Enter starts and stops the selected cells, with Option when Play does, Delete takes them away.
fn keys(app: &mut SoundApp, ui: &mut Ui, here: &Here<'_>, found: Option<&(&Clip, Cell)>, id: Id) {
    let filter = egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() };
    ui.memory_mut(|m| m.set_focus_lock_filter(id, filter));
    // Taken, as the place the cursor goes to is drawn next and has the keyboard then.
    let pressed = |key: Key| {
        ui.input_mut(|i| {
            let first = |e: &egui::Event| matches!(e, egui::Event::Key { key: k, pressed: true, repeat: false, .. } if *k == key);
            let new = i.events.iter().any(first);
            i.consume_key(egui::Modifiers::NONE, key) && (new || key != Key::Enter)
        })
    };
    for (key, x, y) in [(Key::ArrowLeft, -1, 0), (Key::ArrowRight, 1, 0), (Key::ArrowUp, 0, -1), (Key::ArrowDown, 0, 1)] {
        let along = ui.input(|i| i.modifiers.shift);
        if pressed(key) {
            step(app, here.s, x, y);
            if along {
                let to = app.ui.studio.grid.cursor.and_then(|(t, scene)| cell_in(here.s.track(t)?, scene)).map(|(c, _)| c.id);
                let mut all = found.map(|(c, _)| chosen(app, c.id)).unwrap_or_default();
                all.extend(to.filter(|to| !all.contains(to)));
                run(app, "edit.select", json!({"clips": all}));
            }
        }
    }
    let Some((clip, _)) = found else {
        if pressed(Key::Enter) {
            let id = json!({"track": here.track.id.0, "scene": here.scene});
            match here.track.mixer.record_arm || app.engine.cell_take().is_some() {
                true => drop(run(app, "grid.record_cell", id)),
                false => menu::new_in_editor(app, here.track, here.scene, false),
            }
        }
        return;
    };
    let queue = ui.input(|i| i.modifiers.alt);
    if pressed(Key::Enter) {
        match queue {
            true => drop(run(app, "grid.queue", json!({"cells": chosen(app, clip.id)}))),
            false => press(app, &chosen(app, clip.id)),
        }
    }
    if pressed(Key::Delete) || pressed(Key::Backspace) {
        run(app, "grid.cell_clear", json!({"cells": chosen(app, clip.id)}));
    }
}
