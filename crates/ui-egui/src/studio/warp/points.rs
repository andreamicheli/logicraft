//! Transients and Warp markers on a region's waveform, in the tracks and in the Audio Track editor: how they are drawn,
//! and the pointer and the keys on them. A drag shows what it will do and runs its command on release, because each
//! change renders the region anew.

use super::run;
use crate::SoundApp;
use crate::edit_window::{sample_at, x_of};
use crate::theme::{RegionColours, Tokens};
use egui::{CursorIcon, Key, Modifiers, Painter, Rect, Sense, Shape, Stroke, Ui, pos2, vec2};
use serde_json::{Value, json};
use soundcraft_engine::warp::{Layout, Warped};
use soundcraft_model::{Clip, ClipId, Session, Track};
use soundcraft_time::Samples;
use std::sync::Arc;

/// How near the pointer has to be to a line.
const REACH: f32 = 5.0;
/// Left to the region's edges, for trimming.
const EDGE: f32 = 7.0;
/// How far an arrow key with Shift moves a point.
const NUDGE_SECONDS: f64 = 0.005;

/// Where the region is drawn: a session with the zoom, the rectangle that maps samples to x, and the waveform's own.
#[derive(Clone, Copy)]
pub(crate) struct Place<'a> {
    pub(crate) view: &'a Session,
    pub(crate) tl: Rect,
    pub(crate) body: Rect,
    /// The lines can be edited; otherwise they are only drawn.
    pub(crate) edits: bool,
}

impl Place<'_> {
    fn x(&self, at: f64) -> f32 {
        x_of(self.view, self.tl, at.round() as Samples)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Marker,
    Transient,
    /// A transient that Quantize moved.
    Quantized,
}

/// A line on the waveform: a place in the source and where it plays.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Point {
    src: f64,
    at: f64,
    kind: Kind,
}

/// What Warp shows of a region, kept until the document changes.
struct Shown {
    revision: (u64, u64),
    warped: Warped,
    points: Vec<Point>,
}

impl Shown {
    fn get(app: &SoundApp, ctx: &egui::Context, track: &Track, clip: &Clip) -> Option<Arc<Shown>> {
        let revision = (app.doc_epoch, app.engine.revision);
        let key = egui::Id::unique(("studio_warp_shown", clip.id.0));
        if let Some(known) = ctx.data(|d| d.get_temp::<Arc<Shown>>(key)).filter(|k| k.revision == revision) {
            return Some(known);
        }
        let warped = Warped::of(app.engine.session(), track, clip)?;
        let points = points(&warped, &warped.layout);
        let shown = Arc::new(Shown { revision, warped, points });
        ctx.data_mut(|d| d.insert_temp(key, Arc::clone(&shown)));
        Some(shown)
    }
}

/// The markers, and the transients that have none, in order.
fn points(w: &Warped, l: &Layout) -> Vec<Point> {
    let inside = |src: &f64| *src > l.from && *src < l.to;
    let markers: Vec<f64> = w.data.markers.iter().map(|m| m.src).filter(inside).collect();
    let moved: Vec<f64> = l.quantized_markers().iter().map(|m| m.src).collect();
    let near = |list: &[f64], src: f64| list.iter().any(|m| (m - src).abs() < 1.0);
    let transients = w.transients.iter().map(|t| *t as f64).filter(inside).filter(|t| !near(&markers, *t));
    let transients = transients.map(|t| (t, if near(&moved, t) { Kind::Quantized } else { Kind::Transient }));
    let all = transients.chain(markers.iter().map(|m| (*m, Kind::Marker)));
    let mut all: Vec<Point> = all.map(|(src, kind)| Point { src, at: l.time(src), kind }).collect();
    all.sort_by(|a, b| a.at.total_cmp(&b.at));
    all
}

/// What a press took hold of.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Grab {
    /// A place in the source becomes or is a marker. With `neighbours`, the transients around it stay where they are.
    Marker { src: f64, neighbours: bool },
    /// The transient itself, not the audio.
    Transient(f64),
}

/// A drag, or the point the keys are on, of one region's view.
#[derive(Clone, Copy, Debug)]
struct Drag {
    revision: u64,
    grab: Grab,
    to: Samples,
    /// Let go of, and shown until its audio is rendered.
    over: bool,
}

/// Draws Warp on `clip`, which `track` has, and lets it be edited. `id` tells the places that show the region apart.
pub(crate) fn show(app: &mut SoundApp, ui: &mut Ui, track: &Track, clip: &Clip, place: Place<'_>, id: &str) {
    let Some(shown) = Shown::get(app, ui.ctx(), track, clip) else { return };
    let bounds = place.body.intersect(ui.clip_rect()).intersect(place.tl);
    if !bounds.is_positive() || place.body.width() < 3.0 * EDGE {
        return;
    }
    let painter = ui.painter().with_clip_rect(bounds);
    let zone = place.body.shrink2(vec2(EDGE, 0.0)).intersect(bounds);
    let id = ui.scope_id().with((id, clip.id.0));
    if !place.edits {
        let color = RegionColours::of(clip.color.unwrap_or(track.color), app.engine.session().edit.selected_clips.contains(&clip.id));
        shown.points.iter().for_each(|p| line(&painter, place, *p, color, false));
        return;
    }
    let resp = ui.interact(zone, id, Sense::click_and_drag());
    let picked: Option<f64> = ui.data(|d| d.get_temp(id.with("picked"))).flatten();
    let picked = picked.and_then(|p| shown.points.iter().copied().find(|q| (q.src - p).abs() < 1.0));
    let said = spoken(app, clip, &shown.points, picked);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Slider, true, &said));

    let drag = drag(app, ui, &resp, &shown, clip, place);
    let color = RegionColours::of(clip.color.unwrap_or(track.color), app.engine.session().edit.selected_clips.contains(&clip.id));
    match drag {
        Some(d) => preview(app, &painter, place, (track, clip), &shown, d, color),
        None => shown.points.iter().for_each(|p| line(&painter, place, *p, color, false)),
    }
    if drag.is_none() {
        hover(ui, &resp, &shown, place);
        clicks(app, ui, &resp, &shown, clip, place);
    }
    let hit = ui.data(|d| d.get_temp::<Option<Point>>(id.with("menu"))).flatten();
    if resp.secondary_clicked()
        && let Some(p) = resp.interact_pointer_pos()
    {
        let at = sample_at(place.view, place.tl, p.x);
        ui.data_mut(|d| d.insert_temp(id.with("menu"), Some(under(&shown, place, p.x).unwrap_or(there(&shown, at)))));
    }
    resp.context_menu(|ui| menu(app, ui, clip.id, &shown, hit));
    if resp.has_focus() {
        crate::widgets::focus_ring(&painter, zone.shrink(3.0));
        if let Some(p) = picked {
            line(&painter, place, p, color, true);
        }
        keys(app, ui, id, clip, &shown, picked);
    }
}

/// What a screen reader says of the region's Warp view.
fn spoken(app: &SoundApp, clip: &Clip, points: &[Point], picked: Option<Point>) -> String {
    let s = app.engine.session();
    match picked {
        Some(p) => {
            let kind = crate::localization::text(if p.kind == Kind::Marker { "Warp marker" } else { "Transient" });
            let at = s.format_position(p.at.round() as Samples, s.edit.main_counter);
            let n = points.iter().position(|q| *q == p).map_or(0, |i| i + 1);
            crate::localized_format!("{kind} {n} of {all} at {position}", kind = kind, n = n, all = points.len(), position = at)
        }
        None => {
            let markers = points.iter().filter(|p| p.kind == Kind::Marker).count();
            let transients = points.len() - markers;
            crate::localized_format!(
                "Warp of {region}: {markers} markers, {transients} transients",
                region = clip.name,
                markers = markers,
                transients = transients
            )
        }
    }
}

/// The line nearest to `x` within reach. Of two as near, a marker.
fn under(shown: &Shown, place: Place<'_>, x: f32) -> Option<Point> {
    let far = |p: &Point| (place.x(p.at) - x).abs() - if p.kind == Kind::Marker { 1.0 } else { 0.0 };
    shown.points.iter().filter(|p| (place.x(p.at) - x).abs() <= REACH).min_by(|a, b| far(a).total_cmp(&far(b))).copied()
}

/// A place between the lines.
fn there(shown: &Shown, at: Samples) -> Point {
    Point { src: shown.warped.layout.src(at as f64), at: at as f64, kind: Kind::Quantized }
}

/// What a press at `p` takes: on a transient's line the upper half moves it alone, the lower half with its neighbours
/// held. Between two lines the neighbours are always held.
fn grab(shown: &Shown, place: Place<'_>, p: egui::Pos2, alt: bool) -> Option<Grab> {
    let hit = under(shown, place, p.x);
    let upper = p.y < place.body.center().y;
    match hit {
        Some(q) if alt && q.kind != Kind::Marker => Some(Grab::Transient(q.src)),
        _ if alt => None,
        Some(q) => Some(Grab::Marker { src: q.src, neighbours: q.kind != Kind::Marker && !upper }),
        None => Some(Grab::Marker { src: there(shown, sample_at(place.view, place.tl, p.x)).src, neighbours: true }),
    }
}

/// Follows a drag, and runs its command when the button comes up.
fn drag(app: &mut SoundApp, ui: &Ui, resp: &egui::Response, shown: &Shown, clip: &Clip, place: Place<'_>) -> Option<Drag> {
    let key = resp.id.with("drag");
    let origin = ui.input(|i| i.pointer.press_origin());
    if resp.drag_started_by(egui::PointerButton::Primary)
        && let Some(o) = origin
        && let Some(grab) = grab(shown, place, o, ui.input(|i| i.modifiers.alt))
    {
        let to = sample_at(place.view, place.tl, o.x);
        ui.data_mut(|d| d.insert_temp(key, Some(Drag { revision: app.engine.revision, grab, to, over: false })));
    }
    let mut now = ui.data(|d| d.get_temp::<Option<Drag>>(key))??;
    if now.over && now.revision == app.engine.revision && app.engine.pending_render().is_some() {
        return Some(now);
    }
    let over = resp.drag_stopped();
    let lost = !over && !resp.dragged() || now.revision != app.engine.revision;
    if lost || crate::framework::take_escape(ui.ctx()) {
        ui.data_mut(|d| d.insert_temp(key, None::<Drag>));
        ui.ctx().stop_dragging();
        return None;
    }
    if let Some(p) = resp.interact_pointer_pos() {
        let at = sample_at(place.view, place.tl, p.x);
        now.to = super::super::arrange::snapped(app, ui, at).clamp(clip.start, clip.end());
        ui.data_mut(|d| d.insert_temp(key, Some(now)));
        ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
    }
    if !over {
        return Some(now);
    }
    ui.data_mut(|d| d.insert_temp(key, None::<Drag>));
    commit(app, clip.id, now.grab, now.to);
    if app.engine.pending_render().is_some() {
        now = Drag { over: true, revision: app.engine.revision, ..now };
        ui.data_mut(|d| d.insert_temp(key, Some(now)));
    }
    // The region is drawn as it is from the next frame on.
    ui.ctx().request_repaint();
    Some(now)
}

fn commit(app: &mut SoundApp, clip: ClipId, grab: Grab, to: Samples) {
    match grab {
        Grab::Marker { src, neighbours } => {
            run(app, "warp.marker_move", &json!({"clip": clip.0, "marker": src, "to": to, "neighbours": neighbours}));
        }
        Grab::Transient(src) => run(app, "warp.transient_move", &json!({"clip": clip.0, "transient": src, "to": to})),
    }
}

fn hover(ui: &Ui, resp: &egui::Response, shown: &Shown, place: Place<'_>) {
    let Some(p) = resp.hover_pos() else { return };
    let alt = ui.input(|i| i.modifiers.alt);
    let tip = match grab(shown, place, p, alt) {
        Some(Grab::Transient(_)) => "Drag to correct the transient; click to remove it",
        None => "Click to add a transient",
        Some(Grab::Marker { neighbours: false, .. }) => "Drag to move this moment",
        Some(Grab::Marker { .. }) => "Drag to move this moment; the transients next to it stay",
    };
    ui.ctx().set_cursor_icon(if alt && under(shown, place, p.x).is_none() { CursorIcon::Crosshair } else { CursorIcon::ResizeHorizontal });
    resp.clone().on_hover_text_at_pointer(crate::localization::text(tip));
}

/// A click selects the region. A double-click makes a marker or takes one away. With Alt a click does that to transients.
fn clicks(app: &mut SoundApp, ui: &Ui, resp: &egui::Response, shown: &Shown, clip: &Clip, place: Place<'_>) {
    let Some(p) = resp.interact_pointer_pos().filter(|_| resp.clicked()) else { return };
    let hit = under(shown, place, p.x);
    let at = sample_at(place.view, place.tl, p.x);
    let id = clip.id.0;
    resp.request_focus();
    ui.data_mut(|d| d.insert_temp(resp.id.with("picked"), hit.map(|q| q.src)));
    if ui.input(|i| i.modifiers.alt) {
        match hit.filter(|q| q.kind != Kind::Marker) {
            Some(q) => run(app, "warp.transient_remove", &json!({"clip": id, "transient": q.src})),
            None => run(app, "warp.transient_add", &json!({"clip": id, "at": at})),
        }
    } else if resp.double_clicked() {
        match hit {
            Some(q) if q.kind == Kind::Marker => run(app, "warp.marker_remove", &json!({"clip": id, "marker": q.src})),
            q => place_marker(app, clip.id, q.unwrap_or(there(shown, at))),
        }
    } else if !app.engine.session().edit.selected_clips.contains(&clip.id) {
        run(app, "edit.select", &json!({"clips": [id]}));
    }
}

/// A marker that holds what plays there where it is.
fn place_marker(app: &mut SoundApp, clip: ClipId, p: Point) {
    run(app, "warp.marker_move", &json!({"clip": clip.0, "marker": p.src, "to": p.at.round() as Samples}));
}

fn menu(app: &mut SoundApp, ui: &mut Ui, clip: ClipId, shown: &Shown, hit: Option<Point>) {
    let text = crate::localization::text;
    let id = clip.0;
    // One that a command took away since.
    let line = hit.and_then(|h| shown.points.iter().find(|p| **p == h)).copied();
    let mut item = |ui: &mut Ui, enabled: bool, label: &str, command: &str, params: Value| {
        if ui.add_enabled(enabled, egui::Button::new(text(label))).clicked() {
            run(app, command, &params);
            ui.close();
        }
    };
    match (line, hit) {
        (Some(p), _) if p.kind == Kind::Marker => {
            item(ui, true, "Remove Warp Marker", "warp.marker_remove", json!({"clip": id, "marker": p.src}));
        }
        (found, Some(p)) => {
            let at = p.at.round() as Samples;
            item(ui, true, "Add Warp Marker", "warp.marker_move", json!({"clip": id, "marker": p.src, "to": at}));
            if found.is_some() {
                item(ui, true, "Remove Transient", "warp.transient_remove", json!({"clip": id, "transient": p.src}));
            } else {
                item(ui, true, "Add Transient", "warp.transient_add", json!({"clip": id, "at": at}));
            }
        }
        _ => {}
    }
    ui.separator();
    item(ui, !shown.warped.data.markers.is_empty(), "Remove All Warp Markers", "warp.reset", json!({"clip": id}));
    item(ui, true, "Detect Transients Again", "warp.detect", json!({"clip": id}));
    item(ui, !shown.warped.transients.is_empty(), "Slice at Transients", "warp.slice", json!({"clip": id}));
}

/// Left and Right go from line to line, with Shift they move the one picked. Enter puts a marker there, Delete takes the
/// marker or the transient away.
fn keys(app: &mut SoundApp, ui: &Ui, id: egui::Id, clip: &Clip, shown: &Shown, picked: Option<Point>) {
    ui.memory_mut(|m| m.set_focus_lock_filter(id, egui::EventFilter { horizontal_arrows: true, ..Default::default() }));
    let pressed = |mods: Modifiers, key: Key| ui.input_mut(|i| i.consume_key(mods, key));
    let step = |mods: Modifiers| i32::from(pressed(mods, Key::ArrowRight)) - i32::from(pressed(mods, Key::ArrowLeft));
    let nudge = step(Modifiers::SHIFT);
    if nudge != 0
        && let Some(p) = picked
    {
        let by = f64::from(nudge) * NUDGE_SECONDS * app.engine.session().sample_rate.as_f64();
        let to = ((p.at + by).round() as Samples).clamp(clip.start, clip.end());
        let params = json!({"clip": clip.id.0, "marker": p.src, "to": to, "neighbours": p.kind != Kind::Marker});
        if let Err(e) = app.engine.execute_merged("warp.marker_move", &params, "studio:warp_nudge") {
            app.ui.say(crate::localization::error_text(&e.to_string()));
        }
        return;
    }
    let go = step(Modifiers::NONE);
    if go != 0 {
        let here = picked.and_then(|p| shown.points.iter().position(|q| *q == p));
        let last = shown.points.len().saturating_sub(1);
        let next = match here {
            Some(i) => i.saturating_add_signed(go as isize).min(last),
            None if go > 0 => 0,
            None => last,
        };
        if let Some(p) = shown.points.get(next) {
            ui.data_mut(|d| d.insert_temp(id.with("picked"), Some(p.src)));
            let said = spoken(app, clip, &shown.points, Some(*p));
            app.ui.say(said);
        }
    }
    let Some(p) = picked else { return };
    if pressed(Modifiers::NONE, Key::Enter) && p.kind != Kind::Marker {
        place_marker(app, clip.id, p);
    }
    if pressed(Modifiers::NONE, Key::Delete) || pressed(Modifiers::NONE, Key::Backspace) {
        let (command, what) = if p.kind == Kind::Marker { ("warp.marker_remove", "marker") } else { ("warp.transient_remove", "transient") };
        run(app, command, &json!({"clip": clip.id.0, what: p.src}));
    }
}

fn line(painter: &Painter, place: Place<'_>, p: Point, c: RegionColours, picked: bool) {
    let x = place.x(p.at);
    if !painter.clip_rect().expand(6.0).x_range().contains(x) {
        return;
    }
    let t = Tokens::current();
    let r = place.body;
    let (color, width) = match p.kind {
        Kind::Marker => (t.studio.cycle_on, 1.5),
        Kind::Quantized => (c.wave, 1.0),
        Kind::Transient => (c.wave.gamma_multiply(0.45), 1.0),
    };
    let (color, width) = if picked { (t.text, 2.0) } else { (color, width) };
    painter.vline(x, r.y_range(), Stroke::new(width, color));
    // Not by colour alone: a marker has a head, a transient that Quantize moved a foot.
    let tip = |y: f32, down: f32| {
        let pts = vec![pos2(x - 4.5, y), pos2(x + 4.5, y), pos2(x, y + 6.0 * down)];
        painter.add(Shape::convex_polygon(pts, color, Stroke::NONE));
    };
    match p.kind {
        Kind::Marker => tip(r.min.y, 1.0),
        Kind::Quantized => tip(r.max.y, -1.0),
        Kind::Transient => {}
    }
}

/// The region as the drag would leave it: its audio stretched on the screen only, and its lines.
fn preview(app: &SoundApp, painter: &Painter, place: Place<'_>, (track, clip): (&Track, &Clip), shown: &Shown, d: Drag, c: RegionColours) {
    let w = &shown.warped;
    let (src, neighbours) = match d.grab {
        Grab::Marker { src, neighbours } => (src, neighbours),
        Grab::Transient(src) => {
            shown.points.iter().filter(|p| p.src != src).for_each(|p| line(painter, place, *p, c, false));
            line(painter, place, Point { src, at: d.to as f64, kind: Kind::Transient }, c, true);
            return;
        }
    };
    let s = app.engine.session();
    let mut data = w.data.clone();
    let Ok(at) = data.place_marker(&w.layout, src, d.to as f64, neighbours.then_some(&w.transients)) else { return };
    let after = Layout::new(s, clip, &data);
    painter.rect_filled(place.body, 0.0, c.body);
    let source = soundcraft_model::SourceId(data.source);
    if let Some(audio) = s.pool.get(source) {
        for pair in after.turns().windows(2) {
            let [(from, start), (to, end)] = pair else { continue };
            let mut piece = Clip::audio(clip.id, "", source, from.round() as Samples, start.round() as Samples, (end - start).round() as Samples);
            piece.stretch = (end - start) / (to - from).max(1.0);
            piece.gain_db = clip.gain_db;
            let part = Rect::from_x_y_ranges(place.x(*start)..=place.x(*end), place.body.y_range());
            let canvas =
                crate::waveform::Canvas { painter: &painter.with_clip_rect(painter.clip_rect().intersect(part)), s: place.view, tl: place.tl };
            crate::waveform::draw(canvas, &piece, audio, track.channels(), place.body, c.wave);
        }
    }
    let kind = |src: f64| if data.markers.iter().any(|m| (m.src - src).abs() < 1.0) { Kind::Marker } else { Kind::Transient };
    for p in shown.points.iter().filter(|p| p.src != src) {
        line(painter, place, Point { at: after.time(p.src), kind: kind(p.src), ..*p }, c, false);
    }
    line(painter, place, Point { src, at, kind: Kind::Marker }, c, true);
}
