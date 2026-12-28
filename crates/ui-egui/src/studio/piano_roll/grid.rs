//! The ruler, the keyboard, the note grid and what the pointer does on them.

use super::view::{View, is_black, velocity_colour};
use super::{Drag, Edited, edited, note_command, snap_step, snap_to};
use crate::SoundApp;
use crate::studio::editors::{RollTool, Snap, ZOOM_X, ZOOM_Y};
use crate::theme::Tokens;
use crate::widgets::show_focus;
use egui::{Align2, Color32, CursorIcon, Rect, Sense, Stroke, StrokeKind, Ui, pos2};
use serde_json::json;
use soundcraft_model::{ClipContent, ClipId, Session};
use soundcraft_time::TICKS_PER_QUARTER;

pub(super) const KEYS_W: f32 = 66.0;
const CYCLE_H: f32 = 9.0;
const BARS_H: f32 = 17.0;
const HEADERS_H: f32 = 14.0;
const RULER_H: f32 = CYCLE_H + BARS_H + HEADERS_H;
const LANE_H: f32 = 94.0;

/// What the grid was pressed on, kept until the button comes up.
#[derive(Clone, Copy)]
struct Press {
    note: Option<usize>,
    /// The note was selected before the press.
    was_selected: bool,
    tool: RollTool,
}

pub(super) fn show(app: &mut SoundApp, ui: &mut Ui, body: Rect) {
    let lane_h = if app.ui.studio.editor.lane_open { LANE_H.min(body.height() * 0.45) } else { 0.0 };
    let (ruler, rest) = body.split_top_bottom_at_y(body.min.y + RULER_H);
    let (rows, lane) = rest.split_top_bottom_at_y(rest.max.y - lane_h);
    let grid = rows.with_min_x(rows.min.x + KEYS_W);
    if grid.width() < 40.0 || grid.height() < 20.0 {
        return;
    }
    let Some(clip) = edited(app) else { return };
    let s = app.engine.session_arc();
    let Some(view) = view_of(app, &s, clip.id, grid) else { return };
    let t = Tokens::current();

    scroll_and_zoom(app, ui, rows.union(lane));
    let view = view_of(app, &s, clip.id, grid).unwrap_or(view);

    let painter = ui.painter().with_clip_rect(grid);
    background(&painter, &s, &view);
    if app.ui.studio.editor.chord_tones {
        chord_rows(&painter, &s, &view);
    }
    other_regions(&painter, &s, &view, &clip);

    // The grid's widget, under the notes it draws.
    let id = ui.scope_id().with("studio_note_grid");
    let resp = ui.interact(grid, id, Sense::click_and_drag() | Sense::focusable_noninteractive());
    let name = grid_name(app, &s, &clip);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Table, true, &name));
    if resp.has_focus() {
        super::focused_keys(app, ui, id);
    }
    // Paste and split apply at the pointer while it is over the roll (see the shortcuts).
    ui.data_mut(|d| d.insert_temp(egui::Id::unique("soundcraft-midi-roll"), grid));
    pointer(app, ui, &view, &resp, &clip);
    if let Some(clip) = edited(app) {
        super::clipboard_keys(app, ui, &view, &clip, &resp);
    }
    // A command from the pointer may have changed the notes: draw what is there now.
    let Some(clip) = edited(app) else { return };
    notes(app, &painter, &view, &clip);
    if resp.has_focus() {
        ui.painter().rect_stroke(grid.shrink(1.0), 0.0, Stroke::new(1.5, t.accent), StrokeKind::Inside);
    }

    ruler_row(app, ui, &s, &view, &clip, Rect::from_min_max(pos2(grid.min.x, ruler.min.y), pos2(grid.max.x, ruler.max.y)));
    ui.painter().rect_filled(ruler.with_max_x(grid.min.x), 0.0, t.studio.menu_row);
    keyboard(app, ui, &view, rows.with_max_x(grid.min.x), clip.track);
    if lane_h > 0.0 {
        super::lane::show(app, ui, &view, lane, &clip);
    }
    // The playhead over the ruler, the notes and the lane.
    let at = s.tempo.samples_to_ticks(app.position(), s.sample_rate);
    let x = view.x(at);
    if (grid.min.x..=grid.max.x).contains(&x) {
        let bottom = if lane_h > 0.0 { lane.max.y } else { grid.max.y };
        ui.painter().line_segment([pos2(x, ruler.min.y + CYCLE_H), pos2(x, bottom)], Stroke::new(1.0, t.studio.playhead));
    }
    ui.painter().hline(body.x_range(), ruler.max.y - 0.5, Stroke::new(1.0, t.border));
}

/// The geometry this frame, fitting the view to a clip the first time it is shown.
fn view_of(app: &mut SoundApp, s: &Session, id: ClipId, grid: Rect) -> Option<View> {
    let (_, clip) = s.find_clip(id)?;
    let ClipContent::Midi { sequence } = &clip.content else { return None };
    let base = s.tempo.samples_to_ticks(clip.start, s.sample_rate);
    let len = (s.tempo.samples_to_ticks(clip.end(), s.sample_rate) - base).max(1);
    let fit = (app.doc_epoch, id.0);
    let ed = &mut app.ui.studio.editor;
    if ed.run.fitted != Some(fit) {
        ed.run.fitted = Some(fit);
        // The whole region across, within a comfortable zoom.
        let across = grid.width() * 0.96 / (len as f32 / TICKS_PER_QUARTER as f32);
        ed.zoom_x = across.clamp(36.0, 160.0);
        ed.run.left = (base as f32 - 8.0 / (ed.zoom_x / TICKS_PER_QUARTER as f32)).max(0.0);
        let hi = sequence.notes.iter().map(|n| n.pitch).max().unwrap_or(72);
        let lo = sequence.notes.iter().map(|n| n.pitch).min().unwrap_or(48);
        let middle = 127.5 - (f32::from(hi) + f32::from(lo)) * 0.5;
        ed.run.top = middle * ed.zoom_y - grid.height() * 0.5;
    }
    let px = ed.zoom_x / TICKS_PER_QUARTER as f32;
    // A note picked or moved with the keys comes into view.
    if std::mem::take(&mut ed.run.reveal)
        && let Some(n) = app.midi.selected.first().and_then(|&i| sequence.notes.get(i))
    {
        let (from, to) = ((base + n.start) as f32, (base + n.start + n.length) as f32);
        if from < ed.run.left || to > ed.run.left + grid.width() / px {
            ed.run.left = from - grid.width() * 0.25 / px;
        }
        let y = (127 - i32::from(n.pitch)) as f32 * ed.zoom_y;
        if y < ed.run.top || y + ed.zoom_y > ed.run.top + grid.height() {
            ed.run.top = y - grid.height() * 0.5;
        }
    }
    ed.run.top = ed.run.top.clamp(0.0, (128.0 * ed.zoom_y - grid.height()).max(0.0));
    ed.run.left = ed.run.left.clamp(0.0, (base + len) as f32);
    Some(View { grid, px, row: ed.zoom_y, left: ed.run.left, top: ed.run.top, base, len })
}

/// The wheel scrolls; a pinch, or the wheel with Command, zooms across, and with Option too, down.
fn scroll_and_zoom(app: &mut SoundApp, ui: &mut Ui, area: Rect) {
    if !ui.rect_contains_pointer(area) {
        return;
    }
    let (scroll, zoom, alt) = ui.ctx().input_mut(|i| (std::mem::take(&mut i.smooth_scroll_delta), i.zoom_delta(), i.modifiers.alt));
    let ed = &mut app.ui.studio.editor;
    if (zoom - 1.0).abs() > 0.001 {
        if alt {
            ed.zoom_y = (ed.zoom_y * zoom).clamp(*ZOOM_Y.start(), *ZOOM_Y.end());
        } else {
            // What is under the pointer stays there.
            let at = ui.input(|i| i.pointer.latest_pos()).map_or(0.0, |p| p.x - area.min.x - KEYS_W);
            let before = ed.zoom_x / TICKS_PER_QUARTER as f32;
            ed.zoom_x = (ed.zoom_x * zoom).clamp(*ZOOM_X.start(), *ZOOM_X.end());
            let after = ed.zoom_x / TICKS_PER_QUARTER as f32;
            ed.run.left += at / before - at / after;
        }
    }
    let px = ed.zoom_x / TICKS_PER_QUARTER as f32;
    ed.run.left -= scroll.x / px;
    ed.run.top -= scroll.y;
}

fn grid_name(app: &SoundApp, s: &Session, clip: &Edited) -> String {
    let region = s.find_clip(clip.id).map_or("", |(_, c)| c.name.as_str());
    let name = crate::localized_format!(
        "Notes of {region}: {total} notes, {selected} selected",
        region = region,
        total = clip.notes.len(),
        selected = app.midi.selected.len()
    );
    match app.midi.selected.first().and_then(|&i| clip.notes.get(i)) {
        Some(n) => format!(
            "{name}, {}",
            describe(s, s.find_clip(clip.id).map_or(0, |c| s.tempo.samples_to_ticks(c.1.start, s.sample_rate)) + n.start, n.pitch)
        ),
        None => name,
    }
}

/// The chord track's tones as tinted rows, with each chord's name where it starts.
fn chord_rows(p: &egui::Painter, s: &Session, v: &View) {
    use soundcraft_model::chords::{Chord, events};
    let t = Tokens::current();
    let g = v.grid;
    for (_, at, len, symbol) in events(&s.extensions) {
        let span = Rect::from_min_max(pos2(v.x(at), g.min.y), pos2(v.x(at.saturating_add(len)), g.max.y)).intersect(g);
        let Some(chord) = Chord::parse(symbol).filter(|_| span.is_positive()) else { continue };
        for pitch in v.pitch(g.max.y)..=v.pitch(g.min.y) {
            if chord.pitches() & (1 << (pitch % 12)) != 0 {
                let y = v.y(i32::from(pitch));
                let strength = if pitch % 12 == chord.root.pc { 0.4 } else { 0.22 };
                p.rect_filled(Rect::from_min_max(pos2(span.min.x, y), pos2(span.max.x, y + v.row - 1.0)), 0.0, t.accent.gamma_multiply(strength));
            }
        }
        p.text(pos2(span.min.x + 3.0, g.min.y + 2.0), egui::Align2::LEFT_TOP, symbol, crate::theme::bold(10.5), t.text);
    }
}

/// A pitch and a position as the readout says them.
pub(super) fn describe(s: &Session, tick: i64, pitch: u8) -> String {
    let at = s.tempo.bar_beat_at_tick(tick.max(0));
    format!("{}  {} {} {} {}", soundcraft_midi::note_name(pitch), at.bar, at.beat, at.tick / 240 + 1, at.tick % 240 + 1)
}

fn background(p: &egui::Painter, s: &Session, v: &View) {
    let t = Tokens::current();
    let g = v.grid;
    for pitch in v.pitch(g.max.y)..=v.pitch(g.min.y) {
        let y = v.y(i32::from(pitch));
        let row = Rect::from_min_max(pos2(g.min.x, y), pos2(g.max.x, y + v.row));
        p.rect_filled(row, 0.0, if is_black(i32::from(pitch)) { t.studio.roll_row_black } else { t.studio.roll_row });
        let octave = pitch % 12 == 0;
        if octave || pitch % 12 == 5 {
            let colour = if octave { t.studio.roll_bar_line.gamma_multiply(0.7) } else { t.studio.roll_line };
            p.hline(g.x_range(), y + v.row - 0.5, Stroke::new(1.0, colour));
        }
    }
    // Bar lines, the beats between them and the sixteenths, while there is room.
    let first = v.left.max(0.0) as i64;
    let last = v.tick(g.max.x);
    for bar in (s.tempo.bar_beat_at_tick(first).bar..).take(2000) {
        let start = s.tempo.bar_start_tick(bar);
        if start > last {
            break;
        }
        let meter = s.tempo.meter_at_tick(start.max(0));
        let fine = if 240.0 * v.px >= 9.0 { 240 } else { meter.ticks_per_beat() };
        let mut tick = start;
        while tick < start + meter.ticks_per_bar() {
            let x = v.x(tick);
            let colour = if tick == start {
                t.studio.roll_bar_line
            } else if (tick - start) % meter.ticks_per_beat() == 0 {
                t.studio.roll_line
            } else {
                t.studio.roll_line.gamma_multiply(0.55)
            };
            if tick == start || meter.ticks_per_beat() as f32 * v.px >= 7.0 {
                p.vline(x, g.y_range(), Stroke::new(1.0, colour));
            }
            tick += fine.max(1);
        }
    }
    // What lies outside the region is not played.
    let shade = Color32::from_black_alpha(55);
    let (a, b) = (v.x(v.base), v.x(v.base + v.len));
    if a > g.min.x {
        p.rect_filled(g.with_max_x(a), 0.0, shade);
    }
    if b < g.max.x {
        p.rect_filled(g.with_min_x(b), 0.0, shade);
    }
    p.vline(b, g.y_range(), Stroke::new(1.0, t.studio.roll_bar_line));
}

/// The other selected regions of the track, dimmed: they are heard with this one but not edited here.
fn other_regions(p: &egui::Painter, s: &Session, v: &View, clip: &Edited) {
    for (start, c) in regions(s, clip).into_iter().filter(|(_, c)| c.id != clip.id) {
        let ClipContent::Midi { sequence } = &c.content else { continue };
        for n in &sequence.notes {
            let r = v.note(start, n.start, n.length, n.pitch);
            if r.intersects(v.grid) {
                p.rect_filled(r, 2.0, velocity_colour(n.velocity).gamma_multiply(0.35));
            }
        }
    }
}

/// The MIDI regions shown: those selected on the edited clip's track, with their first ticks.
fn regions<'a>(s: &'a Session, clip: &Edited) -> Vec<(i64, &'a soundcraft_model::Clip)> {
    let Some(track) = s.track(clip.track) else { return Vec::new() };
    track
        .clips()
        .iter()
        .filter(|c| c.id == clip.id || s.edit.selected_clips.contains(&c.id))
        .filter(|c| matches!(c.content, ClipContent::Midi { .. }))
        .map(|c| (s.tempo.samples_to_ticks(c.start, s.sample_rate), c))
        .collect()
}

/// The notes as the drag in progress would leave them, with the originals a copy keeps.
fn notes(app: &SoundApp, p: &egui::Painter, v: &View, clip: &Edited) {
    let t = Tokens::current();
    let drag = app.ui.studio.editor.run.drag.as_ref().map(|d| &d.2);
    let selected = |i: usize| app.midi.selected.binary_search(&i).is_ok() || app.midi.selected.contains(&i);
    let band = match drag {
        Some(Drag::Band { from, to, .. }) => Some(Rect::from_two_pos(*from, *to)),
        _ => None,
    };
    for (i, n) in clip.notes.iter().enumerate() {
        let (mut start, mut length, mut pitch, mut velocity) = (n.start, n.length, n.pitch, n.velocity);
        let mut sel = selected(i);
        sel |= band.is_some_and(|b| v.note(v.base, n.start, n.length, n.pitch).intersects(b));
        match drag {
            Some(Drag::Move { ticks, semitones, copy, .. }) if sel => {
                if *copy {
                    draw_note(p, v, v.note(v.base, start, length, pitch), velocity, false, pitch);
                }
                start = (start + ticks).max(0);
                pitch = (i64::from(pitch) + semitones).clamp(0, 127) as u8;
            }
            Some(Drag::Resize { ticks, .. }) if sel => length = (length + ticks).max(1),
            Some(Drag::Velocity { add }) | Some(Drag::Stems { add, .. }) if sel => {
                velocity = (i64::from(velocity) + add).clamp(1, 127) as u8;
            }
            _ => {}
        }
        let r = v.note(v.base, start, length, pitch);
        if !r.intersects(v.grid) {
            continue;
        }
        draw_note(p, v, r, velocity, sel, pitch);
        if matches!(drag, Some(Drag::Erase { marked }) if marked.contains(&i)) {
            p.rect_stroke(r, 2.0, Stroke::new(2.0, t.rec), StrokeKind::Outside);
        }
    }
    match drag {
        Some(Drag::Create { pitch, start, length }) => {
            let r = v.note(v.base, *start, *length, *pitch);
            draw_note(p, v, r, app.ui.studio.editor.run.velocity.unwrap_or(90), true, *pitch);
        }
        Some(Drag::Band { from, to, .. }) => {
            p.rect(Rect::from_two_pos(*from, *to), 0.0, t.accent.gamma_multiply(0.15), Stroke::new(1.0, t.accent), StrokeKind::Inside);
        }
        _ => {}
    }
}

fn draw_note(p: &egui::Painter, v: &View, r: Rect, velocity: u8, selected: bool, pitch: u8) {
    let t = Tokens::current();
    let fill = velocity_colour(velocity);
    let fill = if selected { crate::widgets::shade(fill, 0.25) } else { fill };
    let edge = if selected { Stroke::new(1.5, t.studio.region_edge_on) } else { Stroke::new(1.0, Color32::from_black_alpha(150)) };
    p.rect(r, 2.0, fill, edge, StrokeKind::Inside);
    let ink = t.ink_on(fill);
    // The velocity, as a line along the middle.
    if r.width() > 9.0 && r.height() >= 6.0 {
        let room = r.width() - 6.0;
        let y = r.center().y + if v.row >= 16.0 { 3.0 } else { 0.0 };
        let to = r.min.x + 3.0 + room * f32::from(velocity) / 127.0;
        p.line_segment([pos2(r.min.x + 3.0, y), pos2(to, y)], Stroke::new(1.5, ink.gamma_multiply(0.75)));
    }
    if v.row >= 16.0 && r.width() > 30.0 {
        p.with_clip_rect(p.clip_rect().intersect(r)).text(
            pos2(r.min.x + 3.0, r.min.y + 1.0),
            Align2::LEFT_TOP,
            soundcraft_midi::note_name(pitch),
            crate::theme::regular(9.0),
            ink,
        );
    }
}

/// Everything a press, a click and a drag do on the grid.
fn pointer(app: &mut SoundApp, ui: &Ui, v: &View, resp: &egui::Response, clip: &Edited) {
    let s = app.engine.session_arc();
    let (mods, at, origin, pressed) = ui.input(|i| (i.modifiers, i.pointer.latest_pos(), i.pointer.press_origin(), i.pointer.primary_pressed()));
    let mac = ui.ctx().os() == egui::os::OperatingSystem::Mac;
    let fine = mac && mods.ctrl;
    // The readout under the pointer.
    app.ui.studio.editor.run.pointer = resp.hover_pos().or(resp.interact_pointer_pos()).map(|p| (v.pitch(p.y), v.tick(p.x).max(0)));
    let tool = if mods.command { app.ui.studio.editor.command_tool } else { app.ui.studio.editor.tool };
    let press_id = resp.id.with("press");
    // A tap quicker than a frame is pressed and clicked in the same one.
    if pressed
        && (resp.is_pointer_button_down_on() || resp.clicked())
        && let Some(p) = origin
    {
        let note = v.hit(&clip.notes, p).map(|h| h.0);
        let was_selected = note.is_some_and(|i| app.midi.selected.contains(&i));
        ui.data_mut(|d| d.insert_temp(press_id, Press { note, was_selected, tool }));
        app.midi.pressed = None;
        if let (Some(i), RollTool::Pointer | RollTool::Pencil | RollTool::Velocity) = (note, tool) {
            if mods.shift {
                select_add(app, i);
            } else if !was_selected {
                app.midi.selected = vec![i];
            }
            if let Some(n) = clip.notes.get(i) {
                app.ui.studio.editor.run.sounding = Some(n.pitch);
                crate::midi_editor::preview_press(app, clip.track, n.pitch, n.velocity);
            }
        }
    }
    // The note stays heard while the button is down.
    if resp.is_pointer_button_down_on() {
        if let Some(pitch) = app.ui.studio.editor.run.sounding {
            crate::midi_editor::preview_keep(app, clip.track, pitch);
        }
    } else if resp.drag_stopped() || resp.clicked() {
        app.ui.studio.editor.run.sounding = None;
    }
    let press = ui.data(|d| d.get_temp::<Press>(press_id));
    let tool = press.map_or(tool, |p| p.tool);
    let snapping = Snapping { s: &s, view: *v, fine };
    if resp.drag_started_by(egui::PointerButton::Primary)
        && let (Some(o), Some(press)) = (origin, press)
    {
        let edge = v.hit(&clip.notes, o).map(|h| h.1);
        let drag = match (press.note, tool) {
            (Some(i), RollTool::Pointer | RollTool::Pencil) => Some(if edge == Some(true) {
                Drag::Resize { grabbed: i, ticks: 0 }
            } else {
                Drag::Move { grabbed: i, ticks: 0, semitones: 0, copy: mods.alt }
            }),
            (Some(_), RollTool::Velocity) => Some(Drag::Velocity { add: 0 }),
            (note, RollTool::Eraser) => Some(Drag::Erase { marked: note.into_iter().collect() }),
            (None, RollTool::Pointer | RollTool::Velocity) => Some(Drag::Band { from: o, to: o, add: mods.shift }),
            (None, RollTool::Pencil) => {
                let start = snapping.start_at(app, v.tick(o.x));
                Some(Drag::Create { pitch: v.pitch(o.y), start, length: snapping.step(app, v.tick(o.x)).0 })
            }
            _ => None,
        };
        if let Some(drag) = drag {
            app.midi.pressed = None;
            app.ui.studio.editor.run.drag = Some((clip.id, clip.notes.clone(), drag));
        }
    }
    // Something else changed the notes under the drag: it no longer means anything.
    if app.ui.studio.editor.run.drag.as_ref().is_some_and(|d| d.0 != clip.id || d.1 != clip.notes) {
        app.ui.studio.editor.run.drag = None;
    }
    if resp.dragged_by(egui::PointerButton::Primary)
        && let (Some(p), Some(o)) = (at, origin)
        && let Some((_, _, mut drag)) = app.ui.studio.editor.run.drag.clone()
    {
        let raw = ((p.x - o.x) / v.px) as i64;
        let (by, free) = snapping.step(app, v.tick(p.x));
        let snapped = |d: i64| if free { d } else { (d + by / 2).div_euclid(by) * by };
        match &mut drag {
            Drag::Move { ticks, semitones, copy, .. } => {
                *copy = mods.alt;
                let mut t = snapped(raw);
                let mut semi = i64::from(v.pitch(p.y)) - i64::from(v.pitch(o.y));
                if mods.shift {
                    if (p.x - o.x).abs() >= (p.y - o.y).abs() {
                        semi = 0;
                    } else {
                        t = 0;
                    }
                }
                let chosen = || app.midi.selected.iter().filter_map(|&i| clip.notes.get(i));
                t = t.max(-chosen().map(|n| n.start).min().unwrap_or(0));
                let low = chosen().map(|n| i64::from(n.pitch)).min().unwrap_or(0);
                let high = chosen().map(|n| i64::from(n.pitch)).max().unwrap_or(127);
                semi = semi.clamp(-low, 127 - high);
                if semi != *semitones
                    && let Some(n) = press.and_then(|p| p.note).and_then(|i| clip.notes.get(i))
                {
                    let pitch = (i64::from(n.pitch) + semi).clamp(0, 127) as u8;
                    app.ui.studio.editor.run.sounding = Some(pitch);
                    crate::midi_editor::preview_press(app, clip.track, pitch, n.velocity);
                }
                *ticks = t;
                *semitones = semi;
            }
            Drag::Resize { grabbed, ticks } => {
                if let Some(n) = clip.notes.get(*grabbed) {
                    let end = n.start + n.length + raw;
                    let end = if free { end } else { snap_to(&s.tempo, v.base + end, by, false) - v.base };
                    let shortest = app.midi.selected.iter().filter_map(|&i| clip.notes.get(i)).map(|n| n.length).min().unwrap_or(n.length);
                    let least = if free { 1 } else { by.min(shortest) };
                    *ticks = (end - n.start - n.length).max(least - shortest);
                }
            }
            Drag::Velocity { add } => *add = (o.y - p.y).round() as i64,
            Drag::Create { start, length, .. } => {
                let end = v.tick(p.x) - v.base;
                let end = if free { end } else { snap_to(&s.tempo, v.base + end + by - 1, by, true) - v.base };
                *length = (end - *start).max(if free { 1 } else { by });
            }
            Drag::Erase { marked } => {
                let from = p - resp.drag_delta();
                let steps = (from.distance(p) / 3.0).ceil().max(1.0) as usize;
                for k in 0..=steps {
                    if let Some((i, _)) = v.hit(&clip.notes, from.lerp(p, k as f32 / steps as f32)) {
                        marked.insert(i);
                    }
                }
            }
            Drag::Band { to, .. } => *to = p.clamp(v.grid.min, v.grid.max),
            Drag::Stems { .. } | Drag::Draw { .. } => {}
        }
        if let Some(d) = app.ui.studio.editor.run.drag.as_mut() {
            d.2 = drag;
        }
    }
    if resp.drag_stopped()
        && let Some((_, _, drag)) = app.ui.studio.editor.run.drag.take()
    {
        commit(app, v, clip, drag);
    }
    if resp.clicked()
        && let Some(press) = press
    {
        // A click focuses nothing: the keys reach the roll through the pane.
        resp.surrender_focus();
        click(app, ui, resp, clip, press, &snapping);
    }
    cursor(app, ui, v, resp, clip, tool);
}

/// How the pointer's ticks become a note's, this frame.
struct Snapping<'a> {
    s: &'a Session,
    view: View,
    /// Control is held: no grid at all.
    fine: bool,
}

impl Snapping<'_> {
    /// The grid's spacing at `tick`, and whether positions are free of it.
    fn step(&self, app: &SoundApp, tick: i64) -> (i64, bool) {
        let snap = if self.fine { Snap::Off } else { app.ui.studio.editor.snap };
        (snap_step(snap, &self.s.tempo, tick, self.view.px), matches!(snap, Snap::Off | Snap::Ticks))
    }

    /// Where a note starts for a press at `tick`, counted from the clip.
    fn start_at(&self, app: &SoundApp, tick: i64) -> i64 {
        let (by, free) = self.step(app, tick);
        let at = if free { tick } else { snap_to(&self.s.tempo, tick, by, true) };
        (at - self.view.base).clamp(0, (self.view.len - 1).max(0))
    }
}

fn click(app: &mut SoundApp, ui: &Ui, resp: &egui::Response, clip: &Edited, press: Press, snapping: &Snapping) {
    let v = &snapping.view;
    let mods = ui.input(|i| i.modifiers);
    let Some(p) = resp.interact_pointer_pos() else { return };
    let double = resp.double_clicked();
    let tick = v.tick(p.x);
    let create = |app: &mut SoundApp| {
        let run = &app.ui.studio.editor.run;
        let length = run.length.unwrap_or(TICKS_PER_QUARTER / 4).max(1);
        let velocity = run.velocity.unwrap_or(90);
        let pitch = v.pitch(p.y);
        let params =
            json!({"clip": clip.id.0, "pitch": pitch, "start_ticks": snapping.start_at(app, tick), "length_ticks": length, "velocity": velocity});
        if note_command(app, "midi.note_add", params).is_some() {
            crate::midi_editor::preview_tap(app, clip.track, pitch, velocity);
        }
    };
    match press.tool {
        RollTool::Pointer => match press.note {
            Some(i) if double => super::delete(app, &[i]),
            Some(i) if mods.shift && press.was_selected => app.midi.selected.retain(|&x| x != i),
            Some(i) if !mods.shift => app.midi.selected = vec![i],
            Some(_) => {}
            None if double => create(app),
            None if !mods.shift => app.midi.selected.clear(),
            None => {}
        },
        RollTool::Pencil => {
            if press.note.is_none() {
                create(app);
            }
        }
        RollTool::Eraser => {
            if let Some(i) = press.note {
                let chosen = if app.midi.selected.contains(&i) { app.midi.selected.clone() } else { vec![i] };
                super::delete(app, &chosen);
            }
        }
        RollTool::Scissors => {
            let Some((i, n)) = press.note.and_then(|i| clip.notes.get(i).map(|n| (i, *n))) else { return };
            let (by, free) = snapping.step(app, tick);
            let mut cut = if free { tick } else { snap_to(&app.engine.session().tempo, tick, by, false) } - v.base;
            // A grid line outside the note is not where the person pointed.
            if cut <= n.start || cut >= n.start + n.length {
                cut = tick - v.base;
            }
            let chosen = if app.midi.selected.contains(&i) { app.midi.selected.clone() } else { vec![i] };
            if mods.alt {
                let every = (cut - n.start).max(1);
                note_command(app, "midi.notes_split_every", json!({"clip": clip.id.0, "indices": chosen, "every_ticks": every}));
            } else {
                note_command(app, "midi.notes_split", json!({"clip": clip.id.0, "indices": chosen, "at_ticks": cut}));
            }
        }
        RollTool::Glue => {
            let Some((i, n)) = press.note.and_then(|i| clip.notes.get(i).map(|n| (i, *n))) else { return };
            let chosen = if app.midi.selected.len() > 1 && app.midi.selected.contains(&i) {
                app.midi.selected.clone()
            } else {
                // With the next note of the pitch.
                let next = clip
                    .notes
                    .iter()
                    .enumerate()
                    .filter(|(j, m)| *j != i && (m.pitch, m.channel) == (n.pitch, n.channel) && m.start >= n.start)
                    .min_by_key(|(_, m)| m.start);
                let Some((j, _)) = next else {
                    app.ui.say(crate::localization::text("No later note of this pitch to glue to").to_owned());
                    return;
                };
                vec![i, j]
            };
            note_command(app, "midi.notes_glue", json!({"clip": clip.id.0, "indices": chosen}));
        }
        RollTool::Velocity | RollTool::Mute => {
            if press.note.is_none() {
                app.midi.selected.clear();
            }
        }
    }
}

fn select_add(app: &mut SoundApp, i: usize) {
    if let Err(at) = app.midi.selected.binary_search(&i) {
        app.midi.selected.insert(at, i);
    }
}

/// What the end of a drag does.
fn commit(app: &mut SoundApp, v: &View, clip: &Edited, drag: Drag) {
    let id = clip.id.0;
    let selected = app.midi.selected.clone();
    match drag {
        Drag::Move { ticks, semitones, copy, .. } => {
            if ticks != 0 || semitones != 0 {
                let params = json!({"clip": id, "indices": selected, "ticks": ticks, "semitones": semitones, "copy": copy});
                note_command(app, "midi.notes_move", params);
            }
        }
        Drag::Resize { ticks, grabbed } => {
            if ticks != 0 {
                note_command(app, "midi.notes_set", json!({"clip": id, "indices": selected, "length_add": ticks}));
                let grew = app.midi.selected.contains(&grabbed);
                if let Some(n) = clip.notes.get(grabbed).filter(|_| grew) {
                    app.ui.studio.editor.run.length = Some((n.length + ticks).max(1));
                }
            }
        }
        Drag::Velocity { add } | Drag::Stems { add, .. } => {
            if add != 0 {
                note_command(app, "midi.notes_velocity", json!({"clip": id, "indices": selected, "add": add}));
                let last = selected.first().and_then(|&i| clip.notes.get(i));
                if let Some(n) = last {
                    app.ui.studio.editor.run.velocity = Some((i64::from(n.velocity) + add).clamp(1, 127) as u8);
                }
            }
        }
        Drag::Create { pitch, start, length } => {
            let velocity = app.ui.studio.editor.run.velocity.unwrap_or(90);
            app.ui.studio.editor.run.length = Some(length);
            let params = json!({"clip": id, "pitch": pitch, "start_ticks": start, "length_ticks": length, "velocity": velocity});
            if note_command(app, "midi.note_add", params).is_some() {
                crate::midi_editor::preview_tap(app, clip.track, pitch, velocity);
            }
        }
        Drag::Erase { marked } => {
            let marked: Vec<usize> = marked.into_iter().collect();
            super::delete(app, &marked);
        }
        Drag::Band { from, to, add } => {
            let band = Rect::from_two_pos(from, to);
            if !add {
                app.midi.selected.clear();
            }
            for (i, n) in clip.notes.iter().enumerate() {
                if v.note(v.base, n.start, n.length, n.pitch).intersects(band) {
                    select_add(app, i);
                }
            }
        }
        Drag::Draw { .. } => {}
    }
}

fn cursor(app: &SoundApp, ui: &Ui, v: &View, resp: &egui::Response, clip: &Edited, tool: RollTool) {
    let resizing = matches!(app.ui.studio.editor.run.drag, Some((_, _, Drag::Resize { .. })));
    let Some(p) = resp.hover_pos() else {
        if resizing {
            ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
        }
        return;
    };
    let hit = v.hit(&clip.notes, p);
    ui.ctx().set_cursor_icon(match (tool, hit) {
        (RollTool::Pointer | RollTool::Pencil, Some((_, true))) => CursorIcon::ResizeHorizontal,
        _ if resizing => CursorIcon::ResizeHorizontal,
        (RollTool::Pointer, Some(_)) => CursorIcon::Grab,
        (RollTool::Pencil | RollTool::Scissors | RollTool::Glue, _) => CursorIcon::Crosshair,
        (RollTool::Eraser, _) => CursorIcon::NotAllowed,
        (RollTool::Velocity, Some(_)) => CursorIcon::ResizeVertical,
        _ => CursorIcon::Default,
    });
}

/// The keyboard beside the grid: a press sounds the key on the track's instrument.
fn keyboard(app: &mut SoundApp, ui: &mut Ui, v: &View, r: Rect, track: soundcraft_model::TrackId) {
    let t = Tokens::current();
    let p = ui.painter().with_clip_rect(r);
    p.rect_filled(r, 0.0, t.studio.white_key);
    let id = ui.scope_id().with("studio_keyboard");
    let resp = ui.interact(r, id, Sense::click_and_drag());
    let cursor = app.midi.key.unwrap_or(60);
    let name =
        crate::localized_format!("Keyboard, {key}: press a key, or use Up, Down and Enter, to hear it", key = soundcraft_midi::note_name(cursor));
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
    if resp.has_focus() {
        ui.memory_mut(|m| m.set_focus_lock_filter(id, egui::EventFilter { vertical_arrows: true, ..Default::default() }));
        let steps = ui.input(|i| i.num_presses(egui::Key::ArrowUp) as i32 - i.num_presses(egui::Key::ArrowDown) as i32);
        if steps != 0 {
            app.midi.key = Some((i32::from(cursor) + steps).clamp(0, 127) as u8);
        }
        if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            crate::midi_editor::preview_tap(app, track, cursor, 100);
        }
    }
    let under = resp.interact_pointer_pos().filter(|_| resp.is_pointer_button_down_on()).map(|q| v.pitch(q.y));
    let was = app.ui.studio.editor.run.sounding;
    match under {
        Some(pitch) if was == Some(pitch) => crate::midi_editor::preview_keep(app, track, pitch),
        Some(pitch) => {
            app.ui.studio.editor.run.sounding = Some(pitch);
            app.midi.key = Some(pitch);
            crate::midi_editor::preview_press(app, track, pitch, 100);
        }
        None => {
            if resp.drag_stopped() || resp.clicked() {
                app.ui.studio.editor.run.sounding = None;
            }
        }
    }
    let lit = app.midi.audition.sounding(track);
    for pitch in v.pitch(r.max.y)..=v.pitch(r.min.y) {
        let y = v.y(i32::from(pitch));
        let row = Rect::from_min_max(pos2(r.min.x, y), pos2(r.max.x - 1.0, y + v.row));
        if is_black(i32::from(pitch)) {
            let key = row.with_max_x(r.min.x + r.width() * 0.62);
            p.hline(r.x_range(), y + v.row * 0.5, Stroke::new(1.0, t.border));
            p.rect_filled(key, 2.0, if lit == Some(pitch) { t.accent } else { t.studio.black_key });
        } else {
            if lit == Some(pitch) {
                p.rect_filled(row, 0.0, t.accent);
            }
            // The white keys meet where two rows of them touch.
            if matches!(pitch % 12, 4 | 11) {
                p.hline(r.x_range(), y, Stroke::new(1.0, t.border));
            }
            if pitch % 12 == 0 && v.row >= 8.0 {
                let ink = if lit == Some(pitch) { t.ink_on(t.accent) } else { t.ink_on(t.studio.white_key) };
                let at = pos2(r.max.x - 4.0, y + v.row * 0.5);
                p.text(at, Align2::RIGHT_CENTER, soundcraft_midi::note_name(pitch), crate::theme::regular((v.row - 1.0).min(10.0)), ink);
            }
        }
    }
    ui.painter().vline(r.max.x - 0.5, r.y_range(), Stroke::new(1.0, t.border));
    show_focus(ui.painter(), r, &resp);
}

/// Bar numbers, the cycle strip over them and the region headers under them.
fn ruler_row(app: &mut SoundApp, ui: &mut Ui, s: &Session, v: &View, clip: &Edited, r: Rect) {
    let t = Tokens::current();
    let p = ui.painter().with_clip_rect(r);
    let (strip, rest) = r.split_top_bottom_at_y(r.min.y + CYCLE_H);
    let (bars, headers) = rest.split_top_bottom_at_y(rest.min.y + BARS_H);
    p.rect_filled(r, 0.0, t.ruler_bg);
    p.rect_filled(strip, 0.0, t.studio.cycle_strip);
    let sample = |tick: i64| s.tempo.tick_to_samples(tick.max(0), s.sample_rate);
    let ticks = |at: i64| s.tempo.samples_to_ticks(at, s.sample_rate);

    if let Some(range) = crate::studio::cycle::range(s) {
        let on = crate::studio::cycle::active(s).is_some();
        let lit = Rect::from_min_max(pos2(v.x(ticks(range.start)), strip.min.y), pos2(v.x(ticks(range.end)), strip.max.y));
        p.rect_filled(lit, 2.0, if on { t.studio.cycle_on } else { t.studio.cycle_off });
    }
    let resp = ui.interact(strip, ui.scope_id().with("studio_roll_cycle"), Sense::click_and_drag());
    let on = crate::studio::cycle::active(s).is_some();
    let name = crate::localization::text("Cycle: click to turn on or off, drag to set the range");
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, name));
    show_focus(ui.painter(), strip, &resp);
    let grid_tick = |app: &SoundApp, x: f32| {
        let tick = v.tick(x);
        let by = snap_step(app.ui.studio.editor.snap, &s.tempo, tick, v.px);
        snap_to(&s.tempo, tick, by, false).max(0)
    };
    if resp.drag_stopped()
        && let (Some(from), Some(to)) = (ui.input(|i| i.pointer.press_origin()), resp.interact_pointer_pos())
    {
        let (a, b) = (grid_tick(app, from.x), grid_tick(app, to.x));
        if a != b {
            let _ = app.run("studio.cycle", json!({"start": sample(a.min(b)), "end": sample(a.max(b)), "on": true}));
        }
    } else if resp.clicked() {
        let _ = app.run("studio.cycle", json!({}));
    }

    // Bar numbers.
    let resp = ui.interact(bars, ui.scope_id().with("studio_roll_ruler"), Sense::click_and_drag());
    let name = crate::localization::text("Piano roll ruler: click to move the playhead");
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    if (resp.is_pointer_button_down_on() || resp.dragged())
        && let Some(q) = resp.interact_pointer_pos()
    {
        let at = sample(grid_tick(app, q.x));
        if at != app.position() {
            let _ = app.run("studio.locate", json!({"at": at}));
        }
    }
    let first = s.tempo.bar_beat_at_tick(v.left.max(0.0) as i64).bar;
    let last = v.tick(r.max.x);
    let bar_px = s.tempo.meter_at_tick(0).ticks_per_bar() as f32 * v.px;
    let every = [1_i64, 2, 4, 8, 16, 32].into_iter().find(|n| bar_px * *n as f32 >= 40.0).unwrap_or(64);
    let mut bar = first - (first - 1).rem_euclid(every);
    for _ in 0..1000 {
        let start = s.tempo.bar_start_tick(bar);
        if start > last {
            break;
        }
        let x = v.x(start);
        p.vline(x, bars.y_range(), Stroke::new(1.0, t.ruler_tick));
        p.text(pos2(x + 4.0, bars.center().y), Align2::LEFT_CENTER, bar.to_string(), crate::theme::regular(10.5), t.ruler_text);
        let beat = s.tempo.meter_at_tick(start.max(0)).ticks_per_beat();
        if beat as f32 * v.px >= 14.0 && every == 1 {
            for k in 1..s.tempo.meter_at_tick(start.max(0)).ticks_per_bar() / beat {
                p.vline(v.x(start + k * beat), bars.max.y - 5.0..=bars.max.y, Stroke::new(1.0, t.ruler_tick));
            }
        }
        bar += every;
    }

    // The regions whose notes are shown.
    let shown = regions(s, clip);
    let others = s.edit.selected_clips.clone();
    for (start, c) in shown {
        let end = ticks(c.end());
        let block = Rect::from_min_max(pos2(v.x(start), headers.min.y + 1.0), pos2(v.x(end), headers.max.y - 1.0));
        if !block.intersects(headers) {
            continue;
        }
        let here = c.id == clip.id;
        let color = c.color.or_else(|| s.track(clip.track).map(|t| t.color)).unwrap_or([128; 3]);
        let (_, name_fill, _) = crate::studio::regions::colours(color, here);
        p.rect_filled(block, 3.0, name_fill);
        if here {
            p.rect_stroke(block, 3.0, Stroke::new(1.0, t.studio.region_edge_on), StrokeKind::Inside);
        }
        p.with_clip_rect(block.intersect(headers)).text(
            pos2(block.min.x.max(headers.min.x) + 5.0, block.center().y),
            Align2::LEFT_CENTER,
            &c.name,
            crate::theme::bold(9.5),
            t.ink_on(name_fill),
        );
        let hit = block.intersect(headers);
        let resp = ui.interact(hit, ui.scope_id().with(("studio_roll_region", c.id.0)), Sense::click());
        let name = crate::localized_format!("Edit the notes of region {name}", name = c.name);
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, here, &name));
        show_focus(ui.painter(), hit, &resp);
        if resp.clicked() && !here {
            let ids: Vec<u64> = std::iter::once(c.id).chain(others.iter().copied().filter(|x| *x != c.id)).map(|x| x.0).collect();
            let _ = app.run("edit.select", json!({"clips": ids}));
        }
    }
}
