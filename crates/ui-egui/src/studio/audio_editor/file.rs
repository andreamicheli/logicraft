//! The Audio File tab: the whole file a region plays. A drag selects a part, and the operations change it with
//! `file.process`, in a new file that every region of the old one plays from then on.

use super::side::{Number, number, section};
use super::{MARGIN, Shown, hint, near, on_zero, state};
use crate::SoundApp;
use crate::theme::Tokens;
use egui::{Align2, Color32, CursorIcon, Key, Modifiers, Rect, Sense, Stroke, Ui, pos2, vec2};
use serde_json::{Value, json};
use soundcraft_engine::cmd::source_file;
use soundcraft_model::{Clip, Session};
use soundcraft_time::Samples;

/// The operations: the id `file.process` takes and the name.
const OPS: [(&str, &str); 8] = [
    ("normalize", "Normalize"),
    ("gain", "Change Gain"),
    ("fade_in", "Fade In"),
    ("fade_out", "Fade Out"),
    ("reverse", "Reverse"),
    ("silence", "Silence"),
    ("trim", "Trim to Selection"),
    ("remove_dc", "Remove DC Offset"),
];

/// The file of `clip`, as a region of its own that starts with the timeline. `None` when its audio is missing.
pub(super) fn whole(s: &Session, clip: &Clip) -> Option<Clip> {
    let source = source_file::original(s, clip)?;
    let frames = soundcraft_mix::source_frames(s.pool.get(source)?) as Samples;
    let name = s.source(source).map_or("", |x| x.name.as_str());
    let mut whole = Clip::audio(clip.id, name, source, 0, 0, frames.max(1));
    whole.color = clip.color;
    Some(whole)
}

/// A place in the file as minutes, seconds and thousandths.
fn time(s: &Session, at: Samples) -> String {
    let ms = (at as f64 / s.sample_rate.as_f64() * 1000.0).round() as i64;
    format!("{}:{:02}.{:03}", ms / 60_000, ms / 1000 % 60, ms % 1000)
}

pub(super) fn show(app: &mut SoundApp, ui: &mut Ui, v: &Shown<'_>, region: &Clip) {
    let id = ui.scope_id().with("studio_audio_file");
    let resp = ui.interact(v.body, id, Sense::click_and_drag());
    let part = selected(app, v.clip);
    let s = app.engine.session();
    let said = match part {
        Some((a, b)) => crate::localized_format!("File {name}, {start} to {end} selected", name = v.clip.name, start = time(s, a), end = time(s, b)),
        None => crate::localized_format!("File {name}, nothing selected", name = v.clip.name),
    };
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &said));
    super::waveform(app, ui, v, v.clip, false);
    played(app, ui, v, region);
    let part = drag(app, ui, v, &resp);
    if let Some((a, b)) = part {
        let t = Tokens::current();
        let r = Rect::from_x_y_ranges(v.x(a)..=v.x(b), v.body.y_range());
        let p = ui.painter().with_clip_rect(v.body);
        p.rect_filled(r, 0.0, t.text.gamma_multiply(0.22));
        for x in [r.min.x, r.max.x] {
            p.vline(x, r.y_range(), Stroke::new(1.5, t.studio.region_edge_on));
        }
    }
    if resp.has_focus() {
        crate::widgets::focus_ring(ui.painter(), v.body.shrink(1.0));
        if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            state(app).selection = None;
        }
    }
    resp.context_menu(|ui| functions(app, ui, region));
}

/// The selected part of the file, inside it.
fn selected(app: &SoundApp, whole: &Clip) -> Option<(Samples, Samples)> {
    let (a, b) = app.ui.studio.editor.audio.selection?;
    let (a, b) = (a.clamp(0, whole.length), b.clamp(0, whole.length));
    (a < b).then_some((a, b))
}

/// A drag selects, from an edge of the selection it moves that edge, and Shift-click moves the nearer one. A click takes
/// the selection away, a double-click selects the whole file.
fn drag(app: &mut SoundApp, ui: &Ui, v: &Shown<'_>, resp: &egui::Response) -> Option<(Samples, Samples)> {
    let key = resp.id.with("anchor");
    let now = selected(app, v.clip);
    let edge = |p| now.and_then(|(a, b)| if near(p, v.x(a)) { Some(b) } else { near(p, v.x(b)).then_some(a) });
    let place = |app: &SoundApp, x: f32| on_zero(app, v.clip, v.at(x)).clamp(0, v.clip.length);
    if resp.hover_pos().and_then(edge).is_some() || resp.dragged() {
        ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
    }
    if resp.drag_started_by(egui::PointerButton::Primary)
        && let Some(o) = ui.input(|i| i.pointer.press_origin())
    {
        let anchor = edge(o).unwrap_or_else(|| place(app, o.x));
        ui.data_mut(|d| d.insert_temp(key, anchor));
    }
    if (resp.dragged_by(egui::PointerButton::Primary) || resp.drag_stopped())
        && let (Some(p), Some(anchor)) = (resp.interact_pointer_pos(), ui.data(|d| d.get_temp::<Samples>(key)))
    {
        let to = place(app, p.x);
        state(app).selection = Some((anchor.min(to), anchor.max(to)));
    }
    if resp.clicked() {
        resp.request_focus();
        let to = resp.interact_pointer_pos().filter(|_| ui.input(|i| i.modifiers.shift)).map(|p| place(app, p.x));
        state(app).selection = now.zip(to).map(|((a, b), to)| if (to - a).abs() < (to - b).abs() { (to.min(b), b) } else { (a, to.max(a)) });
    }
    if resp.double_clicked() {
        state(app).selection = Some((0, v.clip.length));
    }
    selected(app, v.clip)
}

/// Darkens what the region does not play, and shows the playhead where the region plays.
fn played(app: &SoundApp, ui: &Ui, v: &Shown<'_>, region: &Clip) {
    let t = Tokens::current();
    let s = app.engine.session();
    let Some((from, to)) = source_file::played(s, region) else { return };
    let p = ui.painter().with_clip_rect(v.body);
    let (a, b) = (v.x(from.round() as Samples), v.x(to.round() as Samples));
    let (first, last) = (v.x(0), v.x(v.clip.length));
    for (l, r) in [(first, a), (b, last)] {
        if r - l > 0.5 {
            p.rect_filled(Rect::from_x_y_ranges(l..=r, v.body.y_range()), 0.0, Color32::from_black_alpha(110));
        }
    }
    let at = app.position();
    if (region.start..region.end()).contains(&at) {
        let src = match soundcraft_engine::warp::WarpClip::of(s, region) {
            Some(w) => soundcraft_engine::warp::Layout::new(s, region, &w).src(at as f64),
            None => from + (at - region.start) as f64 * (to - from) / region.length.max(1) as f64,
        };
        p.vline(v.x(src.round() as Samples), v.body.y_range(), Stroke::new(1.0, t.studio.playhead));
    }
}

/// Minutes and seconds over the file.
pub(super) fn ruler(ui: &Ui, v: &Shown<'_>, r: Rect) {
    let t = Tokens::current();
    let p = ui.painter().with_clip_rect(r);
    p.rect_filled(r, 0.0, t.ruler_bg);
    let sr = v.view.sample_rate.as_f64();
    let per_px = v.view.edit.zoom.samples_per_px / sr;
    let steps = [0.001, 0.002, 0.005, 0.01, 0.02, 0.05, 0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0];
    let step = steps.into_iter().find(|s| s / per_px >= 64.0).unwrap_or(1800.0);
    let first = (v.at(r.min.x) as f64 / sr / step).ceil().max(0.0) as i64;
    let end = (v.at(r.max.x).min(v.clip.length)) as f64 / sr;
    for i in (first..first + 1000).take_while(|i| *i as f64 * step <= end) {
        let secs = i as f64 * step;
        let x = v.x((secs * sr).round() as Samples);
        p.vline(x, r.y_range(), Stroke::new(1.0, t.ruler_tick));
        let digits = if step >= 1.0 { 0 } else { (-step.log10()).ceil() as usize };
        let (minutes, rest) = ((secs / 60.0 + 1e-9).floor(), secs - ((secs / 60.0 + 1e-9).floor()) * 60.0);
        let width = if digits == 0 { 2 } else { digits + 3 };
        let say = format!("{minutes:.0}:{:0width$.digits$}", rest.max(0.0));
        p.text(pos2(x + 4.0, r.center().y), Align2::LEFT_CENTER, say, crate::theme::regular(10.5), t.ruler_text);
    }
    p.hline(r.x_range(), r.max.y - 0.5, Stroke::new(1.0, t.border));
}

/// Does `op` to the selected part, or to the whole file.
fn process(app: &mut SoundApp, clip: &Clip, op: &str) {
    let ed = &app.ui.studio.editor.audio;
    let mut p = json!({"clip": clip.id.0, "op": op});
    if let Some((a, b)) = ed.selection {
        (p["start"], p["end"]) = (json!(a), json!(b));
    }
    match op {
        "gain" => p["db"] = json!(ed.gain_db),
        "normalize" => p["db"] = json!(ed.peak_db),
        _ => {}
    }
    let waiting = crate::rendering::newest(app);
    match app.run("file.process", p) {
        Ok(v) => match crate::rendering::newest(app).filter(|t| Some(*t) != waiting) {
            // Its audio is made on another thread first.
            Some(ticket) => state(app).processing = OPS.iter().find(|o| o.0 == op).map(|o| (ticket, o.0)),
            None => told(app, op, &v),
        },
        Err(e) => app.ui.say(crate::localization::error_text(&e)),
    }
}

/// An edit that waited for its audio is made.
pub(crate) fn made(app: &mut SoundApp, ticket: u64, v: &Value) {
    if let Some((_, op)) = state(app).processing.take_if(|p| p.0 == ticket) {
        told(app, op, v);
    }
}

/// Says what was done, and keeps the changed part selected.
fn told(app: &mut SoundApp, op: &str, v: &Value) {
    if state(app).selection.is_some() {
        state(app).selection = v["start"].as_i64().zip(v["end"].as_i64()).filter(|_| op != "trim");
    }
    let name = crate::localization::text(OPS.iter().find(|o| o.0 == op).map_or("", |o| o.1));
    app.ui.say(crate::localized_format!("{operation}: heard in {n} regions", operation = name, n = v["regions"].as_i64().unwrap_or(0)));
}

fn usable(app: &SoundApp, op: &str) -> bool {
    op != "trim" || app.ui.studio.editor.audio.selection.is_some()
}

pub(super) fn functions(app: &mut SoundApp, ui: &mut Ui, clip: &Clip) {
    for (op, name) in OPS {
        if ui.add_enabled(usable(app, op), egui::Button::new(crate::localization::text(name))).clicked() {
            process(app, clip, op);
            ui.close();
        }
    }
    ui.separator();
    if ui.button(crate::localization::text("Select All")).clicked() {
        state(app).selection = whole(app.engine.session(), clip).map(|w| (0, w.length));
        ui.close();
    }
}

/// The inspector: the selection in seconds, and the operations.
pub(super) fn side(app: &mut SoundApp, ui: &mut Ui, clip: &Clip) {
    let text = crate::localization::text;
    let s = app.engine.session_arc();
    let Some(whole) = whole(&s, clip) else { return };
    let sr = s.sample_rate.as_f64();
    let (a, b) = selected(app, &whole).unwrap_or((0, whole.length));
    section(ui, "Selection", |ui| {
        let row = |label, name| Number { label, name, range: 0.0..=whole.length as f64 / sr, speed: 0.01, decimals: 3, suffix: " s" };
        let at = |secs: f64| (secs * sr).round() as Samples;
        if let Some(v) = number(ui, &row("Start", "Start of the selection in the file"), a as f64 / sr) {
            state(app).selection = Some((at(v).min(b - 1), b));
        }
        if let Some(v) = number(ui, &row("End", "End of the selection in the file"), b as f64 / sr) {
            state(app).selection = Some((a, at(v).max(a + 1)));
        }
    });
    section(ui, "Process", |ui| {
        let t = Tokens::current();
        let of = if selected(app, &whole).is_some() {
            "Changes the selection, for every region of the file."
        } else {
            "Changes the whole file, for every region of it."
        };
        ui.label(egui::RichText::new(text(of)).font(crate::theme::regular(11.0)).color(t.text_dim));
        let ed = &app.ui.studio.editor.audio;
        let (gain, peak) = (ed.gain_db, ed.peak_db);
        let db = |label, name, range| Number { label, name, range, speed: 0.1, decimals: 1, suffix: " dB" };
        if let Some(v) = number(ui, &db("Peak", "The level Normalize brings the peak to", -60.0..=0.0), peak) {
            state(app).peak_db = v;
        }
        if let Some(v) = number(ui, &db("Gain", "How much Change Gain adds", -96.0..=36.0), gain) {
            state(app).gain_db = v;
        }
        for (op, name) in OPS {
            let enabled = usable(app, op);
            let button = egui::Button::new(text(name)).min_size(vec2(ui.available_width(), 19.0));
            if ui.add_enabled(enabled, button).clicked() {
                process(app, clip, op);
            }
        }
    });
}

/// What to say instead of a file.
pub(super) fn missing(ui: &Ui, body: Rect) {
    hint(ui, body.shrink(MARGIN), crate::localization::text("media offline"));
}
