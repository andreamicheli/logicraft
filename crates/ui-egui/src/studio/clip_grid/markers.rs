//! The start and the end of a cell over the ruler of the editor it is open in: two handles to drag, or to move with the
//! arrow keys, and the band between them, which moves both. What the cell leaves out is dimmed.

use super::run;
use crate::SoundApp;
use crate::theme::Tokens;
use crate::widgets::show_focus;
use egui::{Id, Key, Pos2, Rect, Sense, Stroke, Ui, pos2, vec2};
use serde_json::json;
use soundcraft_engine::grid::cell;
use soundcraft_mix::CELL_LENGTH;
use soundcraft_model::ClipId;
use soundcraft_time::TICKS_PER_QUARTER;

/// How high the band is, at the bottom of the ruler.
const BAND: f32 = 8.0;
/// Where drags and the arrow keys go to.
const STEP: i64 = TICKS_PER_QUARTER / 4;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum Part {
    Start,
    End,
    #[default]
    Both,
}

/// Where the editor puts the ticks of the cell's clip.
pub(in crate::studio) struct Axis<'a> {
    pub x: &'a dyn Fn(i64) -> f32,
    pub tick: &'a dyn Fn(f32) -> i64,
}

/// `(start, end)` with `part` moved by `by` ticks.
fn moved((start, end): (i64, i64), part: Part, by: i64) -> (i64, i64) {
    let least = *CELL_LENGTH.start();
    match part {
        Part::Start => (start.saturating_add(by).clamp(0, end.saturating_sub(least).max(0)), end),
        Part::End => (start, end.saturating_add(by).max(start.saturating_add(least))),
        Part::Both => {
            let by = by.max(-start);
            (start.saturating_add(by), end.saturating_add(by))
        }
    }
}

/// Draws and drives the markers of `id`, when it is a cell. `ruler` is over `body`, at the same x.
pub(in crate::studio) fn show(app: &mut SoundApp, ui: &Ui, id: ClipId, (ruler, body): (Rect, Rect), axis: &Axis<'_>) {
    let s = app.engine.session_arc();
    let Some((_, clip, of)) = cell(&s, id) else { return };
    let t = Tokens::current();
    let now = (of.start, of.start.saturating_add(of.length));
    let key = Id::unique(("cell_marker_drag", id.0));
    // The part held and the tick it was taken at.
    let held = ui.data(|d| d.get_temp::<(Part, i64)>(key));
    let (at, released, escape, fine) = ui.input(|i| {
        let up = !i.pointer.primary_down();
        (i.pointer.latest_pos(), up, i.key_pressed(Key::Escape), i.modifiers.ctrl && i.modifiers.shift)
    });
    let snap = |tick: i64| if fine { tick } else { tick.saturating_add(STEP / 2).div_euclid(STEP).saturating_mul(STEP) };
    let shown = match held.zip(at) {
        Some(((part, from), p)) if !escape => {
            let by = (axis.tick)(p.x).saturating_sub(from);
            let edge = if part == Part::End { now.1 } else { now.0 };
            moved(now, part, if by == 0 { 0 } else { snap(edge.saturating_add(by)).saturating_sub(edge) })
        }
        _ => now,
    };
    if held.is_some() && (released || escape) {
        ui.data_mut(|d| d.remove_temp::<(Part, i64)>(key));
        set(app, id, now, shown);
    }
    let r = ruler.with_min_y(ruler.max.y - BAND);
    let (x0, x1) = ((axis.x)(shown.0), (axis.x)(shown.1));
    let dim = t.playlist_bg.gamma_multiply(0.55);
    let over = ui.painter().with_clip_rect(body);
    over.rect_filled(body.with_max_x(x0.clamp(body.min.x, body.max.x)), 0.0, dim);
    over.rect_filled(body.with_min_x(x1.clamp(body.min.x, body.max.x)), 0.0, dim);
    for x in [x0, x1] {
        over.vline(x, body.y_range(), Stroke::new(1.0, t.accent));
    }
    let p = ui.painter().with_clip_rect(ruler);
    let band = Rect::from_min_max(pos2(x0, r.min.y), pos2(x1, r.max.y));
    p.rect_filled(band, 0.0, t.accent.gamma_multiply(if of.looped { 0.7 } else { 0.35 }));
    let bar = s.tempo.meter_at_tick(0).ticks_per_bar();
    let said = |tick: i64| super::inspector::long(bar, tick as f64);
    let handle = |x: f32, side: f32| Rect::from_min_max(pos2(x.min(x + side * 10.0), r.min.y - 2.0), pos2(x.max(x + side * 10.0), r.max.y));
    let parts = [
        (Part::Both, band.shrink2(vec2(10.0, 0.0)), crate::localized_format!("Move the loop of {clip}", clip = clip.name)),
        (Part::Start, handle(x0, 1.0), crate::localized_format!("Start of {clip}: {at}", clip = clip.name, at = said(shown.0))),
        (Part::End, handle(x1, -1.0), crate::localized_format!("End of {clip}: {at}", clip = clip.name, at = said(shown.1))),
    ];
    for (part, zone, name) in parts {
        let zone = zone.intersect(ruler);
        if !zone.is_positive() {
            continue;
        }
        // The band is for the pointer: the keys have the two ends.
        let sense = if part == Part::Both { Sense::CLICK | Sense::DRAG } else { Sense::click_and_drag() };
        let resp = ui.interact(zone, key.with(part as u8), sense);
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Slider, true, &name));
        if part != Part::Both {
            wedge(&p, zone, part, if resp.hovered() || resp.has_focus() { t.text } else { t.accent });
            show_focus(&p, zone, &resp);
        }
        if resp.hovered() || held.is_some_and(|(x, _)| x == part) {
            ui.set_cursor_icon(if part == Part::Both { egui::CursorIcon::Grab } else { egui::CursorIcon::ResizeHorizontal });
        }
        if resp.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_pressed()) {
            let from = at.map_or(now.0, |p| (axis.tick)(p.x));
            ui.data_mut(|d| d.insert_temp(key, (part, from)));
            resp.request_focus();
        }
        if resp.has_focus() {
            let filter = egui::EventFilter { horizontal_arrows: true, ..Default::default() };
            ui.memory_mut(|m| m.set_focus_lock_filter(resp.id, filter));
            let by = ui.input_mut(|i| {
                let mut count = |key| i.count_and_consume_key(egui::Modifiers::NONE, key) as i64;
                count(Key::ArrowRight) - count(Key::ArrowLeft)
            });
            if by != 0 {
                set(app, id, now, moved(now, part, by.saturating_mul(STEP)));
            }
        }
        resp.on_hover_text(name);
    }
    if held.is_some() {
        ui.ctx().request_repaint();
    }
}

fn set(app: &mut SoundApp, id: ClipId, was: (i64, i64), (start, end): (i64, i64)) {
    if was != (start, end) {
        run(app, "grid.cell_set", json!({"cell": id.0, "start": start, "length": end.saturating_sub(start).min(*CELL_LENGTH.end())}));
    }
}

/// A triangle against the marker's line, pointing into the cell.
fn wedge(p: &egui::Painter, r: Rect, part: Part, ink: egui::Color32) {
    let (edge, tip) = if part == Part::Start { (r.min.x, r.max.x) } else { (r.max.x, r.min.x) };
    let points: Vec<Pos2> = vec![pos2(edge, r.min.y), pos2(tip, r.center().y), pos2(edge, r.max.y)];
    p.add(egui::Shape::convex_polygon(points, ink, Stroke::NONE));
}
