//! Automation in the tracks area: what the pointer grabs on a track's line and what a drag makes of it. A drag ends in
//! one `arrange.automation`; a click on the line adds a point, a double-click on a point removes it.

use super::tools::ArrangeTool;
use crate::SoundApp;
use crate::edit_window::{auto_value, auto_y, automation_id, lane_range, sample_at, snap_to, value_at, x_of};
use crate::theme::Tokens;
use egui::{Modifiers, Pos2, Rect, Stroke, StrokeKind, Ui, pos2, vec2};
use serde_json::{Value, json};
use soundcraft_model::{AutoParam, AutomationPoint, Session, Track, TrackId};
use soundcraft_time::{MAX_POSITION, Range, Samples};
use std::collections::BTreeSet;

/// How near the pointer has to be to a point or the line, in points.
const REACH: f32 = 6.0;
/// The points a bent line is made of between its ends: the engine's lines are straight.
const BENDS: i64 = 12;

/// What a press grabs.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Grab {
    Point(Samples),
    /// The line between two points, or on one side of the first or last.
    Line,
    /// The line inside the selected range.
    Selected(Range),
    /// Beside the line.
    Area,
}

/// Where one parameter's line is drawn.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Line {
    pub track: TrackId,
    pub param: AutoParam,
}

/// What is under `p` in `area`, where the line of `param` runs.
pub(super) fn hit(s: &Session, track: &Track, param: &AutoParam, tl: Rect, area: Rect, p: Pos2) -> Grab {
    let range = lane_range(track, param);
    let points = track.lane(param).map_or(&[][..], |l| &l.points);
    let near = points
        .iter()
        .map(|q| (q.at, pos2(x_of(s, tl, q.at), auto_y(area, range, q.value)).distance(p)))
        .filter(|(_, d)| *d <= REACH)
        .min_by(|a, b| a.1.total_cmp(&b.1));
    if let Some((at, _)) = near {
        return Grab::Point(at);
    }
    let at = sample_at(s, tl, p.x).max(0);
    if (auto_y(area, range, value_at(track, param, at)) - p.y).abs() > REACH {
        return Grab::Area;
    }
    let sel = s.edit.selection;
    if s.edit.selected_clips.is_empty() && sel.contains(at) && !sel.is_empty() && s.edit.selected_tracks.contains(&track.id) {
        return Grab::Selected(sel);
    }
    Grab::Line
}

/// A drag on a line.
#[derive(Clone, Debug)]
pub(super) enum Edit {
    Point {
        from: Samples,
        value: f32,
        /// The pointer has moved sideways; until then the point keeps its time.
        slid: bool,
    },
    /// The points at both ends of the segment move up or down.
    Segment,
    Selected(Range),
    Curve,
    Draw(Vec<(Samples, f32)>),
    /// The Automation Select tool's rubber band, with what was picked before it.
    Band {
        kept: Vec<Samples>,
    },
    /// The picked points move together, to the times `to`; `grabbed` is the one under the pointer.
    Picked {
        from: Vec<Samples>,
        to: Vec<Samples>,
        grabbed: Samples,
        slid: bool,
    },
    /// The Eraser crossing points; `last` is where the pointer was.
    Erase {
        marked: BTreeSet<Samples>,
        last: Pos2,
    },
}

/// The automation a drag leaves: `points` in the place of those from `start` to `end`.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Change {
    pub start: Samples,
    pub end: Samples,
    pub points: Vec<(Samples, f32)>,
}

impl Change {
    pub fn apply(&self, s: &mut Session, line: &Line) {
        let points: Vec<AutomationPoint> = self.points.iter().map(|(at, value)| AutomationPoint { at: *at, value: *value }).collect();
        if let Some(t) = s.track_mut(line.track) {
            soundcraft_engine::arrange::shape_automation(t, &line.param, self.start, self.end, &points);
        }
    }

    pub fn params(&self, line: &Line) -> Value {
        json!({"track": line.track.0, "param": automation_id(&line.param), "start": self.start, "end": self.end, "points": self.points})
    }
}

/// Where the pointer has taken a drag: from `origin` to `p` on the screen, at `at` in the song.
pub(super) struct Pull {
    pub origin: Pos2,
    pub p: Pos2,
    /// Where the press was in the song, and where the pointer is.
    pub pressed: Samples,
    pub at: Samples,
    pub fine: bool,
}

impl Edit {
    pub fn change(&mut self, s: &Session, line: &Line, area: Rect, pull: &Pull) -> Option<Change> {
        let track = s.track(line.track)?;
        let (lo, hi) = lane_range(track, &line.param);
        let points = track.lane(&line.param).map_or(&[][..], |l| &l.points);
        let up = (pull.origin.y - pull.p.y) * if pull.fine { 0.1 } else { 1.0 };
        let by = up * (hi - lo) / (area.height() - 8.0).max(1.0);
        let held = |v: f32| (v.clamp(lo, hi) + by).clamp(lo, hi);
        let value = |at| value_at(track, &line.param, at);
        let last = MAX_POSITION - 1;
        // The points round the press.
        let next = points.partition_point(|q| q.at <= pull.pressed);
        let ends = (next.checked_sub(1).and_then(|i| points.get(i)), points.get(next));
        match self {
            Edit::Band { .. } => None,
            Edit::Erase { marked, .. } => {
                let (start, end) = (*marked.first()?, *marked.last()?);
                let stay = points.iter().filter(|q| (start..=end).contains(&q.at) && !marked.contains(&q.at));
                Some(Change { start, end, points: stay.map(|q| (q.at, q.value)).collect() })
            }
            Edit::Picked { from, to: landed, grabbed, slid } => {
                *slid |= (pull.p.x - pull.origin.x).abs() >= 3.0;
                let to = grabbed.saturating_add(pull.at.saturating_sub(pull.pressed));
                let dt = if *slid { snap_to(s, to, pull.fine).saturating_sub(*grabbed) } else { 0 };
                super::auto_select::moved(track, line, from, dt, by).map(|(change, now)| {
                    *landed = now;
                    change
                })
            }
            Edit::Point { from, value, slid } => {
                let i = points.iter().position(|q| q.at == *from)?;
                *slid |= (pull.p.x - pull.origin.x).abs() >= 3.0;
                let after = i.checked_sub(1).and_then(|j| points.get(j)).map_or(0, |q| q.at.saturating_add(1));
                let before = points.get(i + 1).map_or(last, |q| q.at.saturating_sub(1));
                let to = if *slid { snap_to(s, pull.at, pull.fine).clamp(after, before.max(after)) } else { *from };
                Some(Change { start: to.min(*from), end: to.max(*from), points: vec![(to, held(*value))] })
            }
            Edit::Segment => Some(match ends {
                (None, None) => Change { start: 0, end: 0, points: vec![(0, held(value(0)))] },
                (Some(a), Some(b)) => Change { start: a.at, end: b.at, points: vec![(a.at, held(a.value)), (b.at, held(b.value))] },
                (Some(q), None) | (None, Some(q)) => Change { start: q.at, end: q.at, points: vec![(q.at, held(q.value))] },
            }),
            Edit::Selected(r) => {
                let (a, b) = (r.start.max(1), r.end.min(last).max(r.start.max(1).saturating_add(2)));
                let mut to = vec![(a - 1, value(a - 1)), (a, held(value(a)))];
                to.extend(points.iter().filter(|q| a < q.at && q.at < b - 1).map(|q| (q.at, held(q.value))));
                to.extend([(b - 1, held(value(b - 1))), (b, value(b))]);
                Some(Change { start: a - 1, end: b, points: to })
            }
            Edit::Curve => {
                let (Some(a), Some(b)) = ends else { return None };
                let bend = (up / (area.height() * 0.5).max(1.0)).clamp(-1.0, 1.0);
                // A line that falls bends the same way on the screen as one that rises.
                let power = 2_f32.powf(-3.0 * bend * (b.value - a.value).signum());
                let span = b.at.saturating_sub(a.at);
                let mut to = vec![(a.at, a.value)];
                if span > BENDS * 2 && bend != 0.0 {
                    to.extend((1..BENDS).map(|i| {
                        let x = i as f32 / BENDS as f32;
                        (a.at + span / BENDS * i, a.value + (b.value - a.value) * x.powf(power))
                    }));
                }
                to.push((b.at, b.value));
                Some(Change { start: a.at, end: b.at, points: to })
            }
            Edit::Draw(stroke) => {
                let q = (pull.at.clamp(0, last), auto_value(area, (lo, hi), pull.p.y));
                if stroke.last() != Some(&q) {
                    stroke.push(q);
                }
                let curve: Vec<(Samples, f32)> = crate::edit_window::stroke_curve(stroke).into_iter().collect();
                Some(Change { start: curve.first()?.0, end: curve.last()?.0, points: curve })
            }
        }
    }
}

/// The drag a press on `grab` starts with `tool`; `None` where it does nothing.
pub(super) fn begin(s: &Session, line: &Line, grab: &Grab, tool: ArrangeTool, p: Pos2) -> Option<Edit> {
    Some(match (tool, grab) {
        (ArrangeTool::Eraser, grab) => {
            let first = if let Grab::Point(at) = grab { Some(*at) } else { None };
            Edit::Erase { marked: first.into_iter().collect(), last: p }
        }
        (ArrangeTool::Pencil, _) => Edit::Draw(Vec::new()),
        (ArrangeTool::AutomationCurve, _) => Edit::Curve,
        (_, Grab::Point(at)) => {
            let value = s.track(line.track)?.lane(&line.param)?.points.iter().find(|q| q.at == *at)?.value;
            Edit::Point { from: *at, value, slid: false }
        }
        (_, Grab::Line) => Edit::Segment,
        (_, Grab::Selected(r)) => Edit::Selected(*r),
        (_, Grab::Area) => return None,
    })
}

/// Mark the points the Eraser crosses on its way to `p`.
pub(super) fn erase(s: &Session, line: &Line, (tl, area): (Rect, Rect), p: Pos2, marked: &mut BTreeSet<Samples>, last: &mut Pos2) {
    let Some(track) = s.track(line.track) else { return };
    let steps = (last.distance(p) / REACH).ceil().clamp(1.0, 2000.0) as usize;
    for k in 0..=steps {
        if let Grab::Point(at) = hit(s, track, &line.param, tl, area, last.lerp(p, k as f32 / steps as f32)) {
            marked.insert(at);
        }
    }
    *last = p;
}

/// Where a click fell and what was held with it.
pub(super) struct Click {
    pub at: Samples,
    pub p: Pos2,
    pub tool: ArrangeTool,
    pub double: bool,
    pub m: Modifiers,
}

/// A click: on the line it adds a point. On a point it picks it with the Pointer (Shift adds it or takes it away), a
/// double-click, Option or the Eraser deletes it, and Control asks for its value. Beside the line a double-click (or the
/// Pencil) adds one. A double-click whose first click added the point leaves it there.
pub(super) fn click(app: &mut SoundApp, line: &Line, grab: &Grab, area: Rect, click: &Click) {
    let Click { at, p, tool, double, m } = *click;
    let alt = m.alt;
    let added = std::mem::take(&mut app.ui.studio.point_added);
    let s = app.engine.session_arc();
    let Some(track) = s.track(line.track) else { return };
    let param = automation_id(&line.param);
    let set = |app: &mut SoundApp, at: Samples, value: f32| {
        if let Err(e) = app.run("automation.set_point", json!({"track": line.track.0, "param": param, "at": at, "value": value})) {
            app.ui.say(e);
        }
    };
    match grab {
        // Off a Mac, Control is Command, and that is the other tool.
        Grab::Point(at) if m.ctrl && !m.command => ask_value(app, line, *at, p),
        Grab::Point(at) if alt || tool == ArrangeTool::Eraser || double && !added && !m.shift => remove(app, line, *at),
        Grab::Point(_) if double => {}
        Grab::Point(_) if tool == ArrangeTool::Pointer => super::auto_select::click(app, line, grab, m.shift, false),
        Grab::Point(_) => {}
        _ if tool == ArrangeTool::Eraser || m.shift => {}
        Grab::Line | Grab::Selected(_) if !double && !alt => {
            // The first point of a line without any goes where the song starts.
            let empty = track.lane(&line.param).is_none_or(|l| l.points.is_empty());
            let to = if empty { 0 } else { snap_to(&s, at, false).max(0) };
            set(app, to, value_at(track, &line.param, to));
            app.ui.studio.point_added = true;
        }
        Grab::Area if !alt && (double || tool == ArrangeTool::Pencil) => {
            set(app, snap_to(&s, at, false).max(0), auto_value(area, lane_range(track, &line.param), p.y));
            app.ui.studio.point_added = true;
        }
        _ => {}
    }
}

fn remove(app: &mut SoundApp, line: &Line, at: Samples) {
    let params = json!({"track": line.track.0, "param": automation_id(&line.param), "at": at});
    if let Err(e) = app.run("automation.remove_point", params) {
        app.ui.say(crate::localization::error_text(&e));
    }
}

/// Open the field for the value of the point at `at`, beside `p`.
fn ask_value(app: &mut SoundApp, line: &Line, at: Samples, p: Pos2) {
    let Some(track) = app.engine.session().track(line.track) else { return };
    let text = format!("{:.2}", value_at(track, &line.param, at));
    app.ui.studio.entry = Some(Entry { track: line.track, param: automation_id(&line.param), at, text, place: [p.x, p.y], fresh: true });
}

/// What the menu of an automation line was opened on.
#[derive(Clone, Debug)]
pub(crate) struct MenuAt {
    line: Line,
    point: Option<Samples>,
    /// Where a new point goes.
    at: Samples,
    p: Pos2,
}

/// The menu for a right-click at `p` on the line of `param` in `area`; `None` beside the line, unless the area is all its own.
pub(crate) fn menu_at(s: &Session, track: &Track, line: Line, (tl, area): (Rect, Rect), p: Pos2, own: bool) -> Option<MenuAt> {
    let grab = hit(s, track, &line.param, tl, area, p);
    if grab == Grab::Area && !own {
        return None;
    }
    let point = if let Grab::Point(at) = grab { Some(at) } else { None };
    Some(MenuAt { line, point, at: snap_to(s, sample_at(s, tl, p.x), false).max(0), p })
}

/// The menu of an automation line or of one of its points.
pub(crate) fn menu(app: &mut SoundApp, ui: &mut Ui, on: &MenuAt) {
    let text = crate::localization::text;
    let line = &on.line;
    let params = json!({"track": line.track.0, "param": automation_id(&line.param)});
    let run = |app: &mut SoundApp, id: &str, p: Value| {
        if let Err(e) = app.run(id, p) {
            app.ui.say(crate::localization::error_text(&e));
        }
    };
    if let Some(at) = on.point {
        if ui.button(text("Set Value…")).clicked() {
            ask_value(app, line, at, on.p);
        }
        if ui.button(text("Delete Point")).clicked() {
            remove(app, line, at);
        }
    } else if ui.button(text("Add Point")).clicked()
        && let Some(track) = app.engine.session().track(line.track)
    {
        let mut p = params.clone();
        (p["at"], p["value"]) = (json!(on.at), json!(value_at(track, &line.param, on.at)));
        run(app, "automation.set_point", p);
    }
    if super::auto_select::any_on(app, line) && ui.button(text("Delete Selected Points")).clicked() {
        super::auto_select::delete(app);
    }
    if ui.button(text("Select All Points")).clicked() {
        super::auto_select::click(app, line, &Grab::Line, false, true);
    }
    ui.separator();
    if ui.button(text("Delete This Automation")).clicked() {
        let mut p = params;
        (p["start"], p["end"]) = (json!(0), json!(MAX_POSITION));
        run(app, "automation.clear", p);
    }
}

/// A point's value being typed.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    track: TrackId,
    param: String,
    at: Samples,
    text: String,
    place: [f32; 2],
    fresh: bool,
}

/// The field a point's value is typed into: Enter sets it, Escape and a click elsewhere leave it.
pub(super) fn entry(app: &mut SoundApp, ui: &Ui) {
    let Some(mut e) = app.ui.studio.entry.take() else { return };
    let ctx = ui.ctx();
    if crate::framework::take_escape(ctx) {
        return;
    }
    let t = Tokens::current();
    let mut keep = true;
    egui::Area::new(egui::Id::unique("studio_automation_value"))
        .order(egui::Order::Foreground)
        .fixed_pos(pos2(e.place[0] + 8.0, e.place[1] - 30.0))
        .constrain(true)
        .show(ctx, |ui| {
            let (r, _) = ui.allocate_exact_size(vec2(84.0, 26.0), egui::Sense::hover());
            ui.painter().rect(r, 4.0, t.panel_bg, Stroke::new(1.0, t.accent), StrokeKind::Outside);
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r.shrink(3.0)));
            let resp = child.add(egui::TextEdit::singleline(&mut e.text).desired_width(76.0));
            resp.widget_info(|| {
                let mut info = egui::WidgetInfo::text_edit(true, "", &e.text, "");
                info.label = Some(crate::localization::text("Automation value").to_owned());
                info
            });
            if std::mem::take(&mut e.fresh) {
                resp.request_focus();
            } else if resp.lost_focus() || !resp.has_focus() {
                keep = false;
                if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    let number = e.text.trim().trim_end_matches(|c: char| c.is_alphabetic() || c.is_whitespace() || c == '%').replace(',', ".");
                    match number.parse::<f32>() {
                        Ok(v) if v.is_finite() => {
                            let params = json!({"track": e.track.0, "param": e.param, "at": e.at, "value": v});
                            if let Err(why) = app.run("automation.set_point", params) {
                                app.ui.say(why);
                            }
                        }
                        _ => app.ui.say(crate::localized_format!("“{text}” is not a number", text = e.text)),
                    }
                }
            }
        });
    if keep {
        app.ui.studio.entry = Some(e);
    }
}
