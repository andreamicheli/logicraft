//! The Automation Select tool: a rubber band picks points of one line, and they are moved,
//! nudged or deleted together. Every edit is one `arrange.automation`.

use super::automation::{Change, Edit, Grab, Line};
use super::tools::ArrangeTool;
use crate::SoundApp;
use crate::edit_window::{auto_y, lane_range, x_of};
use crate::theme::Tokens;
use egui::{Key, Modifiers, Painter, Pos2, Rect, Stroke, pos2};
use soundcraft_model::{AutomationPoint, Session, Track};
use soundcraft_time::{MAX_POSITION, Samples};

/// The points picked on one line, by their times in order.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Picked {
    pub line: Line,
    pub at: Vec<Samples>,
}

impl Picked {
    fn on(&self, line: &Line) -> bool {
        self.line.track == line.track && self.line.param == line.param
    }
}

fn points<'a>(s: &'a Session, line: &Line) -> &'a [AutomationPoint] {
    s.track(line.track).and_then(|t| t.lane(&line.param)).map_or(&[], |l| &l.points)
}

fn picked_on(app: &SoundApp, line: &Line) -> Vec<Samples> {
    app.ui.studio.picked.as_ref().filter(|p| p.on(line)).map_or_else(Vec::new, |p| p.at.clone())
}

fn pick(app: &mut SoundApp, line: &Line, mut at: Vec<Samples>) {
    at.sort_unstable();
    at.dedup();
    app.ui.studio.picked = (!at.is_empty()).then(|| Picked { line: line.clone(), at });
}

/// Say how many points are picked.
pub(super) fn announce(app: &mut SoundApp) {
    let n = app.ui.studio.picked.as_ref().map_or(0, |p| p.at.len());
    if n > 0 {
        app.ui.say(crate::localized_format!("Automation points selected: {n}", n = n));
    }
}

/// The drag a press starts: on a point the picked points move, anywhere else a rubber band picks.
/// Shift adds to what is picked.
pub(super) fn begin(app: &mut SoundApp, line: &Line, grab: &Grab, add: bool) -> Edit {
    let mut at = picked_on(app, line);
    match grab {
        Grab::Point(point) => {
            if !at.contains(point) {
                if !add {
                    at.clear();
                }
                at.push(*point);
                pick(app, line, at.clone());
            }
            at.sort_unstable();
            Edit::Picked { from: at, grabbed: *point, slid: false }
        }
        _ => Edit::Band { kept: if add { at } else { Vec::new() } },
    }
}

/// A click picks a point (Shift adds or takes it away), a double-click the whole line, and a
/// click beside the points lets them go.
pub(super) fn click(app: &mut SoundApp, line: &Line, grab: &Grab, add: bool, double: bool) {
    let mut at = picked_on(app, line);
    match grab {
        _ if double => at = points(app.engine.session(), line).iter().map(|p| p.at).collect(),
        Grab::Point(point) if add && at.contains(point) => at.retain(|a| a != point),
        Grab::Point(point) => {
            if !add {
                at.clear();
            }
            at.push(*point);
        }
        _ if !add => at.clear(),
        _ => {}
    }
    pick(app, line, at);
    announce(app);
}

/// What the rubber band from `from` to `to` holds.
pub(super) fn band(app: &mut SoundApp, line: &Line, area: Rect, tl: Rect, from: Pos2, to: Pos2, kept: &[Samples]) {
    let s = app.engine.session_arc();
    let Some(track) = s.track(line.track) else { return };
    let range = lane_range(track, &line.param);
    let r = Rect::from_two_pos(from, to);
    let inside = |p: &&AutomationPoint| r.expand(1.0).contains(pos2(x_of(&s, tl, p.at), auto_y(area, range, p.value)));
    let mut at: Vec<Samples> = points(&s, line).iter().filter(inside).map(|p| p.at).collect();
    at.extend_from_slice(kept);
    pick(app, line, at);
}

/// The change that moves the points at `from` by `dt` in time and `dv` in value. They keep between
/// the points that stay, so none of those is lost. Also their new times.
pub(super) fn moved(track: &Track, line: &Line, from: &[Samples], dt: Samples, dv: f32) -> Option<(Change, Vec<Samples>)> {
    let points = track.lane(&line.param).map_or(&[][..], |l| &l.points);
    let (lo, hi) = lane_range(track, &line.param);
    let picked = |p: &AutomationPoint| from.binary_search(&p.at).is_ok();
    let (mut least, mut most) = (Samples::MIN, Samples::MAX);
    for (i, p) in points.iter().enumerate().filter(|(_, p)| picked(p)) {
        let before = points.iter().take(i).rev().find(|q| !picked(q)).map_or(0, |q| q.at.saturating_add(1));
        let after = points.iter().skip(i + 1).find(|q| !picked(q)).map_or(MAX_POSITION - 1, |q| q.at.saturating_sub(1));
        least = least.max(before.saturating_sub(p.at));
        most = most.min(after.saturating_sub(p.at));
    }
    let dt = dt.clamp(least.min(0), most.max(0));
    let (first, last) = (*from.first()?, *from.last()?);
    let (start, end) = (first.min(first.saturating_add(dt)), last.max(last.saturating_add(dt)));
    let mut to = Vec::new();
    let mut now = Vec::new();
    for p in points {
        if picked(p) {
            let at = p.at.saturating_add(dt);
            now.push(at);
            to.push((at, (p.value + dv).clamp(lo, hi)));
        } else if (first..=last).contains(&p.at) {
            to.push((p.at, p.value));
        }
    }
    to.sort_by_key(|q| q.0);
    (!now.is_empty()).then_some((Change { start, end, points: to }, now))
}

fn commit(app: &mut SoundApp, line: &Line, change: &Change) -> bool {
    match app.run("arrange.automation", change.params(line)) {
        Ok(_) => true,
        Err(e) => {
            app.ui.say(e);
            false
        }
    }
}

/// The keys of the tool: Delete removes the picked points, Up and Down move them (Shift by more),
/// Escape lets them go, and Command-A picks every point of the selected track's line.
pub(crate) fn keys(app: &mut SoundApp, ctx: &egui::Context) {
    if !crate::studio::on(app) || app.ui.studio.tool != ArrangeTool::AutomationSelect || ctx.text_edit_focused() {
        return;
    }
    if app.dialogs.open.is_some() {
        return;
    }
    let pressed = |m: Modifiers, k: Key| ctx.input_mut(|i| i.consume_key(m, k));
    let s = app.engine.session_arc();
    if ctx.input(|i| i.modifiers.command && i.key_pressed(Key::A)) {
        let line = s.edit.selected_tracks.iter().find_map(|t| {
            let track = s.track(*t)?;
            Some(Line { track: track.id, param: crate::edit_window::shown_automation(track)? })
        });
        if let Some(line) = line {
            pressed(Modifiers::COMMAND, Key::A);
            pick(app, &line, points(&s, &line).iter().map(|p| p.at).collect());
            announce(app);
        }
        return;
    }
    let Some(mut picked) = app.ui.studio.picked.clone() else { return };
    // Points edited away elsewhere are no longer picked.
    picked.at.retain(|at| points(&s, &picked.line).iter().any(|p| p.at == *at));
    let (Some(&first), Some(&last)) = (picked.at.first(), picked.at.last()) else { return };
    let Some(track) = s.track(picked.line.track) else { return };
    if pressed(Modifiers::NONE, Key::Delete) || pressed(Modifiers::NONE, Key::Backspace) {
        let stay = points(&s, &picked.line).iter().filter(|p| (first..=last).contains(&p.at) && !picked.at.contains(&p.at));
        let change = Change { start: first, end: last, points: stay.map(|p| (p.at, p.value)).collect() };
        if commit(app, &picked.line, &change) {
            app.ui.studio.picked = None;
        }
    } else if crate::framework::take_escape(ctx) {
        app.ui.studio.picked = None;
    } else {
        let (lo, hi) = lane_range(track, &picked.line.param);
        let steps = [(Modifiers::SHIFT, 0.1), (Modifiers::NONE, 0.01)];
        let by = steps.iter().find_map(|(m, part)| {
            let up = pressed(*m, Key::ArrowUp);
            (up || pressed(*m, Key::ArrowDown)).then_some(if up { *part } else { -*part } * (hi - lo))
        });
        if let Some((change, _)) = by.and_then(|by| moved(track, &picked.line, &picked.at, 0, by)) {
            commit(app, &picked.line, &change);
        }
    }
}

/// Ring the picked points of `line`, drawn in `area`.
pub(super) fn draw(app: &SoundApp, painter: &Painter, s: &Session, line: &Line, area: Rect, tl: Rect) {
    if app.ui.studio.tool != ArrangeTool::AutomationSelect {
        return;
    }
    let (Some(picked), Some(track)) = (app.ui.studio.picked.as_ref().filter(|p| p.on(line)), s.track(line.track)) else { return };
    let t = Tokens::current();
    let range = lane_range(track, &line.param);
    for p in points(s, line).iter().filter(|p| picked.at.contains(&p.at)) {
        let c = pos2(x_of(s, tl, p.at), auto_y(area, range, p.value));
        if area.expand(4.0).contains(c) {
            painter.circle(c, 4.5, t.accent, Stroke::new(1.5, t.studio.region_edge_on));
        }
    }
}
