//! The controller lane under the notes: velocity stems, or one controller drawn freehand. A drag is one undo step.

use super::view::{View, velocity_colour};
use super::{Drag, Edited, note_command};
use crate::SoundApp;
use crate::studio::editors::Lane;
use crate::theme::Tokens;
use crate::widgets::show_focus;
use egui::{Align2, CursorIcon, Key, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use serde_json::json;
use soundcraft_midi::{CtrlEvent, CtrlKind, Note};
use soundcraft_model::{ClipContent, ClipId};
use std::collections::BTreeMap;

/// Ticks between the points a freehand drag writes.
const DRAW_STEP: i64 = 30;

pub(super) fn show(app: &mut SoundApp, ui: &mut Ui, v: &View, r: Rect, clip: &Edited) {
    let t = Tokens::current();
    let lane = app.ui.studio.editor.lane;
    let (head, body) = r.split_left_right_at_x(v.grid.min.x);
    ui.painter().rect_filled(head, 0.0, t.studio.menu_row);
    ui.painter().rect_filled(body, 0.0, t.studio.roll_row_black);
    ui.painter().hline(r.x_range(), r.min.y + 0.5, Stroke::new(1.0, t.border));
    header(app, ui, head, lane);
    let inner = body.shrink2(vec2(0.0, 5.0));
    let id = ui.scope_id().with("studio_lane");
    let resp = ui.interact(body, id, Sense::click_and_drag());
    let name = crate::localized_format!(
        "Controller lane: {lane}. Drag to edit; with the keyboard, Up and Down change the value",
        lane = crate::localization::text(lane.label())
    );
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Canvas, true, &name));
    let painter = ui.painter().with_clip_rect(body);
    match lane {
        Lane::Velocity => velocity(app, ui, v, &resp, &painter, inner, clip),
        _ => controller(app, ui, v, &resp, &painter, inner, clip, lane),
    }
    show_focus(ui.painter(), body, &resp);
}

/// Which lane shows, chosen from a menu in the keyboard's column.
fn header(app: &mut SoundApp, ui: &mut Ui, head: Rect, lane: Lane) {
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt("lane_head").max_rect(head.shrink(3.0)));
    child.set_clip_rect(head);
    let label = crate::localization::text(match lane {
        Lane::ChannelPressure => "Pressure",
        Lane::Modulation => "Mod",
        Lane::Expression => "Expr.",
        Lane::PitchBend => "Bend",
        other => other.label(),
    });
    let name = crate::localized_format!("Controller lane shows {lane}", lane = crate::localization::text(lane.label()));
    crate::studio::controls::menu_button(&mut child, label, &name, |ui| {
        for other in Lane::ALL {
            if ui.selectable_label(other == lane, crate::localization::text(other.label())).clicked() {
                let _ = app.run("studio.roll", json!({"lane": other.id()}));
                ui.close();
            }
        }
    });
}

fn velocity(app: &mut SoundApp, ui: &Ui, v: &View, resp: &egui::Response, p: &egui::Painter, r: Rect, clip: &Edited) {
    let t = Tokens::current();
    let x_of = |n: &Note| v.x(v.base + n.start);
    let y_of = |vel: u8| r.max.y - r.height() * f32::from(vel) / 127.0;
    // The stem nearest the pointer, within a few points; of those, a selected one.
    let stem = |app: &SoundApp, q: egui::Pos2| {
        clip.notes
            .iter()
            .enumerate()
            .filter(|(_, n)| (x_of(n) - q.x).abs() <= 6.0)
            .min_by(|(i, a), (j, b)| {
                let key = |i: &usize, n: &Note| {
                    (!app.midi.selected.contains(i), (x_of(n) - q.x).abs().round() as i64, (y_of(n.velocity) - q.y).abs().round() as i64)
                };
                key(i, a).cmp(&key(j, b))
            })
            .map(|(i, _)| i)
    };
    let (origin, at, shift) = ui.input(|i| (i.pointer.press_origin(), i.pointer.latest_pos(), i.modifiers.shift));
    if resp.drag_started_by(egui::PointerButton::Primary)
        && let Some(o) = origin
        && let Some(i) = stem(app, o)
    {
        if !app.midi.selected.contains(&i) {
            if shift {
                app.midi.selected.push(i);
                app.midi.selected.sort_unstable();
            } else {
                app.midi.selected = vec![i];
            }
        }
        app.ui.studio.editor.run.drag = Some((clip.id, clip.notes.clone(), Drag::Stems { add: 0, grabbed: i }));
    }
    if resp.dragged()
        && let (Some(o), Some(q)) = (origin, at)
        && let Some((_, _, Drag::Stems { add, grabbed })) = app.ui.studio.editor.run.drag.as_mut()
        && let Some(n) = clip.notes.get(*grabbed)
    {
        let to = ((r.max.y - q.y) / r.height() * 127.0).round() as i64;
        let from = ((r.max.y - o.y) / r.height() * 127.0).round() as i64;
        *add = (to - from).clamp(1 - i64::from(n.velocity), 127 - i64::from(n.velocity));
    }
    if resp.drag_stopped()
        && let Some((id, notes, Drag::Stems { add, .. })) = app.ui.studio.editor.run.drag.clone()
    {
        app.ui.studio.editor.run.drag = None;
        if add != 0 && id == clip.id && notes == clip.notes {
            note_command(app, "midi.notes_velocity", json!({"clip": clip.id.0, "indices": app.midi.selected, "add": add}));
        }
    }
    if resp.clicked()
        && let Some(q) = resp.interact_pointer_pos()
    {
        match stem(app, q) {
            Some(i) if shift => app.midi.selected.push(i),
            Some(i) => app.midi.selected = vec![i],
            None => app.midi.selected.clear(),
        }
        app.midi.selected.sort_unstable();
        app.midi.selected.dedup();
    }
    if resp.has_focus() && !app.midi.selected.is_empty() {
        let up = ui.input(|i| i.num_presses(Key::ArrowUp) as i64 - i.num_presses(Key::ArrowDown) as i64);
        if up != 0 {
            let step = if shift { 10 } else { 1 };
            note_command(app, "midi.notes_velocity", json!({"clip": clip.id.0, "indices": app.midi.selected, "add": up * step}));
        }
    }
    if resp.hover_pos().is_some_and(|q| stem(app, q).is_some()) {
        ui.ctx().set_cursor_icon(CursorIcon::ResizeVertical);
    }
    let add = match app.ui.studio.editor.run.drag {
        Some((_, _, Drag::Stems { add, .. })) => add,
        _ => 0,
    };
    for (i, n) in clip.notes.iter().enumerate() {
        let selected = app.midi.selected.contains(&i);
        let vel = if selected { (i64::from(n.velocity) + add).clamp(1, 127) as u8 } else { n.velocity };
        let (x, y) = (x_of(n).round() + 1.0, y_of(vel));
        let colour = velocity_colour(vel);
        let width = if selected { 2.5 } else { 1.5 };
        p.line_segment([pos2(x, r.max.y), pos2(x, y)], Stroke::new(width, colour));
        let head = Rect::from_center_size(pos2(x, y), vec2(7.0, 4.0));
        let edge = if selected { Stroke::new(1.0, t.studio.region_edge_on) } else { Stroke::NONE };
        p.rect(head, 1.5, colour, edge, StrokeKind::Outside);
    }
}

fn kind_of(lane: Lane) -> Option<(CtrlKind, std::ops::RangeInclusive<i32>)> {
    soundcraft_engine::cmd::ctrl_kind(lane.id())
}

/// The events of `lane`'s controller in the edited clip, by tick.
fn events(app: &SoundApp, clip: ClipId, kind: CtrlKind) -> Vec<CtrlEvent> {
    match app.engine.session().find_clip(clip).map(|(_, c)| &c.content) {
        Some(ClipContent::Midi { sequence }) => sequence.ctrls.iter().filter(|c| c.kind == kind).copied().collect(),
        _ => Vec::new(),
    }
}

#[allow(clippy::too_many_arguments)]
fn controller(app: &mut SoundApp, ui: &Ui, v: &View, resp: &egui::Response, p: &egui::Painter, r: Rect, clip: &Edited, lane: Lane) {
    let t = Tokens::current();
    let Some((kind, range)) = kind_of(lane) else { return };
    let (lo, hi) = (*range.start(), *range.end());
    let y_of = |value: i32| r.max.y - r.height() * (value - lo) as f32 / (hi - lo).max(1) as f32;
    let value_at = |y: f32| {
        let v = lo + (((r.max.y - y) / r.height()) * (hi - lo) as f32).round() as i32;
        let v = v.clamp(lo, hi);
        match lane {
            // The pedal is down or up.
            Lane::Sustain => {
                if v >= 64 {
                    127
                } else {
                    0
                }
            }
            // The wheel rests in the middle.
            Lane::PitchBend if v.abs() < 300 => 0,
            _ => v,
        }
    };
    let rel = |x: f32| (v.tick(x) - v.base).clamp(0, (v.len - 1).max(0)) / DRAW_STEP * DRAW_STEP;
    let (origin, at) = ui.input(|i| (i.pointer.press_origin(), i.pointer.latest_pos()));
    let write = |app: &mut SoundApp, points: &BTreeMap<i64, i32>| {
        let (Some(&from), Some(&to)) = (points.keys().next(), points.keys().next_back()) else { return };
        let list: Vec<[i64; 2]> = points.iter().map(|(t, v)| [*t, i64::from(*v)]).collect();
        // Thin out repeats: a value holds until the next event.
        let mut kept: Vec<[i64; 2]> = Vec::with_capacity(list.len());
        for (k, point) in list.iter().enumerate() {
            if kept.last().is_none_or(|last| last[1] != point[1]) || k + 1 == list.len() {
                kept.push(*point);
            }
        }
        let params = json!({"clip": clip.id.0, "kind": lane.id(), "from_ticks": from, "to_ticks": to, "points": kept});
        if let Err(e) = app.run("midi.ctrl_set", params) {
            app.ui.say(e);
        }
    };
    if resp.drag_started_by(egui::PointerButton::Primary)
        && let Some(o) = origin
    {
        let points = BTreeMap::from([(rel(o.x), value_at(o.y))]);
        app.ui.studio.editor.run.drag = Some((clip.id, clip.notes.clone(), Drag::Draw { points }));
    }
    if resp.dragged()
        && let Some(q) = at
        && let Some((_, _, Drag::Draw { points })) = app.ui.studio.editor.run.drag.as_mut()
    {
        let from = q - resp.drag_delta();
        let steps = ((q.x - from.x).abs() / (DRAW_STEP as f32 * v.px).max(1.0)).ceil().max(1.0) as usize;
        for k in 0..=steps {
            let s = from.lerp(q, k as f32 / steps as f32);
            points.insert(rel(s.x), value_at(s.y));
        }
    }
    if resp.drag_stopped()
        && let Some((id, _, Drag::Draw { points })) = app.ui.studio.editor.run.drag.clone()
    {
        app.ui.studio.editor.run.drag = None;
        if id == clip.id {
            write(app, &points);
        }
    }
    if resp.clicked()
        && let Some(q) = resp.interact_pointer_pos()
    {
        write(app, &BTreeMap::from([(rel(q.x), value_at(q.y))]));
    }
    // Keys: the value at the playhead goes up or down.
    let playhead = {
        let s = app.engine.session();
        (s.tempo.samples_to_ticks(app.position(), s.sample_rate) - v.base).clamp(0, (v.len - 1).max(0)) / DRAW_STEP * DRAW_STEP
    };
    if resp.has_focus() {
        let up = ui.input(|i| i.num_presses(Key::ArrowUp) as i32 - i.num_presses(Key::ArrowDown) as i32);
        if up != 0 {
            let rest = 0.clamp(lo, hi);
            let now = events(app, clip.id, kind).iter().rev().find(|c| c.tick <= playhead).map_or(rest, |c| c.value);
            let step = match lane {
                Lane::Sustain => 127,
                Lane::PitchBend => 512,
                _ => 8,
            };
            write(app, &BTreeMap::from([(playhead, value_at(y_of((now + up * step).clamp(lo, hi))))]));
        }
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
    }

    let zero = y_of(0.clamp(lo, hi));
    p.hline(r.x_range(), zero, Stroke::new(1.0, t.studio.roll_line));
    let mut shown: BTreeMap<i64, i32> = events(app, clip.id, kind).iter().map(|c| (c.tick, c.value)).collect();
    if let Some((_, _, Drag::Draw { points })) = &app.ui.studio.editor.run.drag
        && let (Some(&from), Some(&to)) = (points.keys().next(), points.keys().next_back())
    {
        shown.retain(|t, _| !(from..=to).contains(t));
        shown.extend(points.iter().map(|(t, v)| (*t, *v)));
    }
    let colour = t.accent;
    let mut held: Option<(f32, f32)> = None;
    let end = v.x(v.base + v.len).min(r.max.x);
    for (tick, value) in &shown {
        let (x, y) = (v.x(v.base + tick), y_of(*value));
        if let Some((from, level)) = held {
            step_fill(p, from, x, level, zero, colour);
            p.line_segment([pos2(x, level), pos2(x, y)], Stroke::new(1.5, colour));
        }
        p.circle_filled(pos2(x, y), 2.0, colour);
        held = Some((x, y));
    }
    if let Some((from, level)) = held {
        step_fill(p, from, end, level, zero, colour);
    } else {
        let say = crate::localized_format!("No {lane} yet: drag to draw it", lane = crate::localization::text(lane.label()).to_lowercase());
        p.text(pos2(r.min.x + 10.0, r.center().y), Align2::LEFT_CENTER, say, crate::theme::regular(11.0), t.text_dim);
    }
}

fn step_fill(p: &egui::Painter, from: f32, to: f32, level: f32, zero: f32, colour: egui::Color32) {
    if to > from {
        p.rect_filled(Rect::from_two_pos(pos2(from, level), pos2(to, zero)), 0.0, colour.gamma_multiply(0.22));
        p.line_segment([pos2(from, level), pos2(to, level)], Stroke::new(1.5, colour));
    }
}
