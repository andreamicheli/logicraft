//! Automation in the tracks area: what the pointer grabs on a track's line and what a drag makes of it. A drag ends in
//! one `arrange.automation`; clicks set or remove one point.

use super::tools::ArrangeTool;
use crate::SoundApp;
use crate::edit_window::{auto_value, auto_y, automation_id, lane_range, sample_at, snap_to, value_at, x_of};
use crate::theme::Tokens;
use egui::{Pos2, Rect, Stroke, StrokeKind, Ui, pos2, vec2};
use serde_json::{Value, json};
use soundcraft_model::{AutoParam, AutomationPoint, Session, Track, TrackId};
use soundcraft_time::{MAX_POSITION, Range, Samples};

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
pub(super) struct Line {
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
    /// The picked points move together; `grabbed` is the one under the pointer.
    Picked {
        from: Vec<Samples>,
        grabbed: Samples,
        slid: bool,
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
            Edit::Picked { from, grabbed, slid } => {
                *slid |= (pull.p.x - pull.origin.x).abs() >= 3.0;
                let to = grabbed.saturating_add(pull.at.saturating_sub(pull.pressed));
                let dt = if *slid { snap_to(s, to, pull.fine).saturating_sub(*grabbed) } else { 0 };
                super::auto_select::moved(track, line, from, dt, by).map(|(change, _)| change)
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
pub(super) fn begin(s: &Session, line: &Line, grab: &Grab, tool: ArrangeTool) -> Option<Edit> {
    Some(match (tool, grab) {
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

/// Where a click fell and what was held with it.
pub(super) struct Click {
    pub at: Samples,
    pub p: Pos2,
    pub tool: ArrangeTool,
    pub double: bool,
    pub alt: bool,
}

/// A click: on the line it adds a point, on a point Option deletes it and a double-click asks for its value, and beside
/// the line a double-click (or the Pencil) adds one.
pub(super) fn click(app: &mut SoundApp, line: &Line, grab: &Grab, area: Rect, click: &Click) {
    let Click { at, p, tool, double, alt } = *click;
    let s = app.engine.session_arc();
    let Some(track) = s.track(line.track) else { return };
    let param = automation_id(&line.param);
    let set = |app: &mut SoundApp, at: Samples, value: f32| {
        if let Err(e) = app.run("automation.set_point", json!({"track": line.track.0, "param": param, "at": at, "value": value})) {
            app.ui.say(e);
        }
    };
    match grab {
        Grab::Point(at) if alt => {
            let _ = app.run("automation.remove_point", json!({"track": line.track.0, "param": param, "at": at}));
        }
        Grab::Point(at) if double => {
            let text = format!("{:.2}", value_at(track, &line.param, *at));
            app.ui.studio.entry = Some(Entry { track: line.track, param, at: *at, text, place: [p.x, p.y], fresh: true });
        }
        Grab::Point(_) => {}
        Grab::Line | Grab::Selected(_) if !double && !alt => {
            // The first point of a line without any goes where the song starts.
            let empty = track.lane(&line.param).is_none_or(|l| l.points.is_empty());
            let to = if empty { 0 } else { snap_to(&s, at, false).max(0) };
            set(app, to, value_at(track, &line.param, to));
        }
        Grab::Area if !alt && (double || tool == ArrangeTool::Pencil) => {
            set(app, snap_to(&s, at, false).max(0), auto_value(area, lane_range(track, &line.param), p.y));
        }
        _ => {}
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
