//! The two numbers beside an automation line's name: its value at the playhead, and a trim that moves the whole line up or
//! down. Both are dragged or typed; a drag is one undo step.

use super::automation::Change;
use super::track_header::value_text;
use crate::SoundApp;
use crate::edit_window::{automation_id, lane_range, param_label, value_at};
use egui::{DragValue, Rect, Ui, pos2};
use serde_json::{Value, json};
use soundcraft_model::{AutoParam, AutomationPoint, Track};

const VALUE_W: f32 = 50.0;
const TRIM_W: f32 = 38.0;

/// The room the fields take, when `free` is what they may have: without enough there is no Trim.
pub(super) fn width(free: f32) -> f32 {
    if free >= VALUE_W + TRIM_W { VALUE_W + TRIM_W } else { VALUE_W }
}

pub(super) fn show(app: &mut SoundApp, ui: &mut Ui, track: &Track, param: &AutoParam, r: Rect) {
    let trims = r.width() > VALUE_W + 20.0 && !is_switch(param);
    let (value_r, trim_r) = if trims { r.split_left_right_at_x(r.max.x - TRIM_W) } else { (r, r) };
    value(app, ui, track, param, value_r);
    if trims {
        trim(app, ui, track, param, trim_r.with_min_x(trim_r.min.x + 3.0));
    }
}

const fn is_switch(param: &AutoParam) -> bool {
    matches!(param, AutoParam::Mute | AutoParam::SendMute(_))
}

/// What is typed as text: as it is shown, or a plain number.
fn parsed(param: &AutoParam, text: &str) -> Option<f64> {
    let text = text.trim().replace(',', ".");
    let number = |s: &str| s.trim().parse::<f64>().ok().filter(|v| v.is_finite());
    match param {
        AutoParam::Mute | AutoParam::SendMute(_) => {
            let is = |word: &str| text.eq_ignore_ascii_case(crate::localization::text(word));
            if is("On") {
                Some(1.0)
            } else if is("Off") {
                Some(0.0)
            } else {
                number(&text)
            }
        }
        AutoParam::Pan(_) | AutoParam::SendPan(_) => {
            let left = text.starts_with('<');
            number(text.trim_matches(['<', '>'])).map(|v| if left { -v } else { v } / 100.0)
        }
        AutoParam::Volume | AutoParam::SendLevel(_) if text.eq_ignore_ascii_case("-inf") => Some(-144.0),
        AutoParam::Volume | AutoParam::SendLevel(_) => number(text.trim_end_matches(|c: char| c.is_alphabetic() || c.is_whitespace())),
        AutoParam::Plugin { .. } => number(&text),
    }
}

fn merged(app: &mut SoundApp, id: &str, params: &Value, key: &str) {
    if let Err(e) = app.engine.execute_merged(id, params, key) {
        app.ui.say(crate::localization::error_text(&e.to_string()));
    }
}

/// The value at the playhead. A new one sets a point there; on a line without points, the first at the start.
fn value(app: &mut SoundApp, ui: &mut Ui, track: &Track, param: &AutoParam, r: Rect) {
    let id = automation_id(param);
    let (lo, hi) = lane_range(track, param);
    let now = value_at(track, param, app.position());
    let mut v = f64::from(now);
    let shown = param_label(track, param);
    let name = crate::localized_format!("{parameter} of {track} at the playhead", parameter = shown, track = track.name);
    let speed = f64::from(hi - lo) / 200.0;
    let field = DragValue::new(&mut v)
        .range(f64::from(lo.min(now))..=f64::from(hi.max(now)))
        .speed(speed)
        .update_while_editing(false)
        .custom_formatter(|v, _| value_text(param, v as f32))
        .custom_parser(|text| parsed(param, text));
    let resp = place(ui, ("studio_automation_value_at", track.id.0, &id), r, field);
    let resp = resp.accessible_name(name.clone()).on_hover_text(name);
    if !resp.changed() || (v - f64::from(now)).abs() < 1e-6 {
        return;
    }
    let v = if is_switch(param) { v.round() } else { v };
    let empty = track.lane(param).is_none_or(|l| l.points.is_empty());
    let at = if empty { 0 } else { app.position().max(0) };
    let params = json!({"track": track.id.0, "param": id, "at": at, "value": v});
    merged(app, "automation.set_point", &params, &format!("studio:automation_value:{}:{id}:{at}", track.id.0));
}

/// The points of a line moved by `by` within what it can show. What is silent stays silent.
fn trimmed(points: &[AutomationPoint], (lo, hi): (f32, f32), by: f32) -> Option<Change> {
    let (first, last) = (points.first()?, points.last()?);
    let moved = |v: f32| if v < lo { v } else { (v + by).clamp(lo, hi) };
    Some(Change { start: first.at, end: last.at, points: points.iter().map(|p| (p.at, moved(p.value))).collect() })
}

/// The line as it was when a drag of its trim began, and how far the drag is.
type Held = Option<(Vec<AutomationPoint>, f64)>;

/// The trim: it is 0 until it is dragged or typed, and 0 again when that is done.
fn trim(app: &mut SoundApp, ui: &mut Ui, track: &Track, param: &AutoParam, r: Rect) {
    let id = automation_id(param);
    let key = egui::Id::unique(("studio_automation_trim_held", track.id.0, id.clone()));
    let (lo, hi) = lane_range(track, param);
    let held = ui.data(|d| d.get_temp::<Held>(key)).flatten();
    let points = track.lane(param).map_or(&[][..], |l| &l.points);
    let mut by = held.as_ref().map_or(0.0, |h| h.1);
    let shown = param_label(track, param);
    let name = crate::localized_format!("Trim: moves all of the {parameter} automation of {track}", parameter = shown, track = track.name);
    let span = f64::from(hi - lo);
    // Pan is shown in hundredths, as its value is.
    let scale = if matches!(param, AutoParam::Pan(_) | AutoParam::SendPan(_)) { 100.0 } else { 1.0 };
    let digits = if scale > 1.0 {
        0
    } else if span > 10.0 {
        1
    } else {
        2
    };
    let field = DragValue::new(&mut by)
        .range(-span..=span)
        .speed(span / 200.0)
        .update_while_editing(false)
        .custom_formatter(move |v, _| format!("{:+.digits$}", v * scale))
        .custom_parser(move |text| text.trim().replace(',', ".").parse::<f64>().ok().filter(|v| v.is_finite()).map(|v| v / scale));
    let resp = ui.add_enabled_ui(!points.is_empty(), |ui| place(ui, ("studio_automation_trim", track.id.0, &id), r, field)).inner;
    let resp = resp.accessible_name(name.clone()).on_hover_text(name);
    if resp.changed() && by != held.as_ref().map_or(0.0, |h| h.1) {
        let from = held.map_or_else(|| points.to_vec(), |h| h.0);
        if let Some(change) = trimmed(&from, (lo, hi), by as f32) {
            let line = super::automation::Line { track: track.id, param: param.clone() };
            merged(app, "arrange.automation", &change.params(&line), &format!("studio:automation_trim:{}:{id}", track.id.0));
        }
        ui.data_mut(|d| d.insert_temp::<Held>(key, resp.dragged().then_some((from, by))));
    }
    if !resp.dragged() {
        ui.data_mut(|d| d.remove::<Held>(key));
        if resp.drag_stopped() || resp.changed() {
            // The next trim is a step of its own.
            app.end_idle_merge();
        }
    }
}

/// A number field in `r`, with an id that stays when what is beside it changes.
fn place(ui: &mut Ui, id: impl std::hash::Hash + std::fmt::Debug, r: Rect, field: DragValue<'_>) -> egui::Response {
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt(id).max_rect(r));
    child.set_clip_rect(r.expand(1.0).intersect(ui.clip_rect()));
    child.spacing_mut().interact_size = r.size();
    child.spacing_mut().button_padding = egui::vec2(2.0, 0.0);
    child.style_mut().drag_value_text_style = egui::TextStyle::Small;
    child.put(Rect::from_min_max(r.min, pos2(r.max.x, r.max.y)), field)
}

#[cfg(test)]
mod tests {
    use super::*;
    use soundcraft_time::Samples;

    #[test]
    fn what_a_field_shows_can_be_typed_back() {
        let near = |param: &AutoParam, v: f32| (parsed(param, &value_text(param, v)).unwrap() as f32 - v).abs() < 0.011;
        for (param, v) in
            [(AutoParam::Volume, -6.5), (AutoParam::Volume, -144.0), (AutoParam::Pan(0), -0.4), (AutoParam::Pan(0), 0.25), (AutoParam::Mute, 1.0)]
        {
            assert!(near(&param, v), "{param:?} {v}");
        }
    }

    #[test]
    fn a_trim_keeps_the_shape_inside_the_range_and_silence_silent() {
        let at = |at: Samples, value| AutomationPoint { at, value };
        let change = trimmed(&[at(0, -144.0), at(5, -10.0), at(9, 10.0)], (-60.0, 12.0), 4.0).unwrap();
        assert_eq!(change.points, vec![(0, -144.0), (5, -6.0), (9, 12.0)]);
    }
}
