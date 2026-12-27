//! The waveform: zoom and scroll, the start, end, loop and crossfade markers, and the slices.

use egui::{Align2, Color32, CursorIcon, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use serde_json::json;
use soundcraft_model::{SamplerLoop, SamplerZone, SourceId};

use super::{Cx, Tab, run_merged};
use crate::SoundApp;
use crate::localization::text;
use crate::theme::{Tokens, regular};

const HEIGHT: f32 = 210.0;
/// The part of the sample on show, as fractions.
#[derive(Debug, Clone, Copy)]
struct View {
    from: f32,
    span: f32,
}

impl Default for View {
    fn default() -> Self {
        Self { from: 0.0, span: 1.0 }
    }
}

impl View {
    fn x(self, r: Rect, f: f32) -> f32 {
        r.min.x + r.width() * (f - self.from) / self.span
    }
    fn at(self, r: Rect, x: f32) -> f32 {
        (self.from + (x - r.min.x) / r.width().max(1.0) * self.span).clamp(0.0, 1.0)
    }
    /// Zoomed by `factor` about the fraction `about`.
    fn zoom(self, factor: f32, about: f32) -> Self {
        let span = (self.span * factor).clamp(0.002, 1.0);
        let from = about - (about - self.from) * span / self.span;
        Self { from: from.clamp(0.0, 1.0 - span), span }
    }
}

/// A flag on the waveform that drags.
#[derive(Clone)]
struct Marker {
    key: &'static str,
    tag: &'static str,
    name: &'static str,
    at: f32,
    colour: Color32,
    /// Its flag hangs at the bottom.
    low: bool,
}

/// What dragging or pressing on the waveform asks for.
enum Ask {
    Move(&'static str, f32),
    Slice(usize, f32),
    AddSlice(f32),
    RemoveSlice(usize),
    Hear(u8),
}

fn markers(start: f32, end: f32, looping: Option<(f32, f32, Option<f32>)>) -> Vec<Marker> {
    let t = Tokens::current();
    let mark = |key, tag, name, at, colour, low| Marker { key, tag, name, at, colour, low };
    let mut out = vec![mark("end", "End", "Sample End", end, t.playhead, true), mark("start", "S", "Sample Start", start, t.playhead, false)];
    if let Some((from, to, fade)) = looping {
        out.push(mark("loop_start", "L", "Loop Start", from, t.accent, false));
        out.push(mark("loop_end", "E", "Loop End", to, t.accent, false));
        if let Some(fade) = fade {
            out.push(mark("crossfade", "X", "Loop Crossfade", (to - fade).max(0.0), t.accent, true));
        }
    }
    out
}

/// The editor of the Sampler's own sample.
pub(super) fn sample(app: &mut SoundApp, ui: &mut Ui, cx: &Cx) {
    let pct = |id: &str| (cx.get(id) / 100.0).clamp(0.0, 1.0);
    let seconds = seconds_of(app, cx.ins.sample);
    let slicing = cx.tab == Tab::Slice;
    let looping = (!slicing && cx.tab == Tab::Classic && cx.get("loop_mode") >= 0.5).then(|| {
        let (a, b) = (pct("loop_start"), pct("loop_end"));
        let fade = (cx.get("loop_mode").round() == 1.0).then(|| (cx.get("crossfade") / 1000.0 / seconds.max(1e-3)).clamp(0.0, b.min((b - a).abs())));
        (a.min(b), a.max(b), fade)
    });
    let marks = markers(pct("start"), pct("end"), looping);
    let slices = if slicing { cx.program.slices.as_slice() } else { &[] };
    let Some(ask) = waveform(app, ui, cx, Wave { salt: "sample", source: cx.ins.sample, marks: &marks, slices, slicing }) else { return };
    match ask {
        Ask::Move("crossfade", x) => {
            let to = looping.map_or(1.0, |l| l.1);
            cx.set(app, "crossfade", ((to - x).max(0.0) * seconds * 1000.0).min(500.0));
        }
        Ask::Move(id, x) => cx.set(app, id, x * 100.0),
        Ask::Slice(i, x) => {
            // A slice stays between its neighbours, so it stays the same one.
            let before = i.checked_sub(1).and_then(|j| cx.program.slices.get(j)).map_or(0.0, |v| v + 0.001);
            let after = cx.program.slices.get(i + 1).map_or(0.999, |v| v - 0.001);
            let params = json!({"track": cx.track.0, "move": {"index": i, "to": x.clamp(before.min(after), after.max(before))}});
            run_merged(app, "sampler.slice", &params, &format!("sampler_slice:{}:{i}", cx.track.0));
        }
        Ask::AddSlice(x) => {
            let _ = app.run("sampler.slice", json!({"track": cx.track.0, "add": x.min(0.999)}));
        }
        Ask::RemoveSlice(i) => {
            let _ = app.run("sampler.slice", json!({"track": cx.track.0, "remove": i}));
        }
        Ask::Hear(key) => crate::panels::midi_editor::audition_tap(app, cx.track, key, 100),
    }
}

/// The waveform of a zone's audio, its markers editing the zone.
pub(super) fn zone(app: &mut SoundApp, ui: &mut Ui, cx: &Cx, z: &SamplerZone) {
    let seconds = seconds_of(app, Some(z.source));
    let looping = (z.loop_mode != SamplerLoop::Off).then(|| {
        let fade = (z.loop_mode == SamplerLoop::Forward).then(|| (z.crossfade_ms / 1000.0 / seconds.max(1e-3)).min(z.loop_end - z.loop_start));
        (z.loop_start, z.loop_end, fade)
    });
    let marks = markers(z.start, z.end, looping);
    let Some(Ask::Move(key, x)) = waveform(app, ui, cx, Wave { salt: "zone", source: Some(z.source), marks: &marks, slices: &[], slicing: false })
    else {
        return;
    };
    let (key, value) = match key {
        "crossfade" => ("crossfade_ms", ((z.loop_end - x).max(0.0) * seconds * 1000.0).min(500.0)),
        key => (key, x),
    };
    let mut params = json!({"track": cx.track.0, "zone": z.id});
    if let Some(o) = params.as_object_mut() {
        o.insert(key.into(), json!(value));
    }
    run_merged(app, "sampler.set_zone", &params, &format!("sampler_zone:{}:{}:{key}", cx.track.0, z.id));
}

fn seconds_of(app: &SoundApp, source: Option<SourceId>) -> f32 {
    let audio = source.and_then(|id| app.engine.session().pool.get(id));
    audio.map_or(0.0, |a| a.frames() as f32 / a.buffer.sample_rate.max(1) as f32)
}

/// What one waveform shows.
struct Wave<'a> {
    /// Tells the waveforms of a window apart.
    salt: &'a str,
    source: Option<SourceId>,
    marks: &'a [Marker],
    slices: &'a [f32],
    slicing: bool,
}

fn waveform(app: &mut SoundApp, ui: &mut Ui, cx: &Cx, wave: Wave) -> Option<Ask> {
    let Wave { salt, source, marks, slices, slicing } = wave;
    let t = Tokens::current();
    let id = egui::Id::unique(("sampler_wave", cx.track.0, salt, source.map(|s| s.0)));
    let mut view = ui.data(|d| d.get_temp::<View>(id)).unwrap_or_default();
    let audio = source.and_then(|s| app.engine.session().pool.get(s)).cloned();
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::click_and_drag());
    let name = text("Sample waveform");
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, name));
    let p = ui.painter_at(r);
    p.rect_filled(r, 6.0, t.playlist_bg);
    p.rect_stroke(r, 6.0, Stroke::new(1.0, t.border), StrokeKind::Inside);
    let grab = id.with("grab");
    let press = id.with("press");
    let pressed = ui.input(|i| {
        i.events.iter().rev().find_map(|e| match e {
            egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, .. } => Some(*pos),
            _ => None,
        })
    });
    if let Some(pos) = pressed {
        ui.ctx().data_mut(|d| d.insert_temp(press, pos));
    }
    let Some(audio) = audio else {
        ui.ctx().data_mut(|d| d.remove::<Grab>(grab));
        p.text(r.center(), Align2::CENTER_CENTER, text("Drop an audio file here"), regular(14.0), t.text_dim);
        return None;
    };
    // The wheel zooms about the pointer; a horizontal scroll or a drag on the wave moves.
    if let Some(at) = resp.hover_pos() {
        let (up, across) = ui.input_mut(|i| {
            let d = i.smooth_scroll_delta;
            i.smooth_scroll_delta = egui::Vec2::ZERO;
            (d.y, d.x)
        });
        let zoom = ui.input(|i| i.zoom_delta());
        if up != 0.0 || zoom != 1.0 {
            view = view.zoom((-up * 0.004).exp() / zoom, view.at(r, at.x));
        }
        if across != 0.0 {
            view.from = (view.from - across / r.width() * view.span).clamp(0.0, 1.0 - view.span);
        }
    }
    let frames = audio.frames().max(1);
    let area = r.shrink2(vec2(0.0, 14.0));
    for (s, e, on) in shading(marks, slices) {
        let band = Rect::from_x_y_ranges(view.x(r, s)..=view.x(r, e), r.y_range());
        p.rect_filled(band, 0.0, on);
    }
    let lanes = audio.peaks.len().clamp(1, 2);
    let lane_h = area.height() / lanes as f32;
    let cols = r.width().max(1.0) as usize;
    let frame_at = |i: usize| ((f64::from(view.from) + f64::from(view.span) * i as f64 / cols as f64) * frames as f64) as usize;
    for (c, peaks) in audio.peaks.iter().take(lanes).enumerate() {
        let mid = area.min.y + lane_h * (c as f32 + 0.5);
        let half = lane_h * 0.48;
        let samples = audio.channel(c).unwrap_or_default();
        p.line_segment([pos2(r.min.x, mid), pos2(r.max.x, mid)], Stroke::new(1.0, t.border_light.gamma_multiply(0.4)));
        for i in 0..cols {
            let a = frame_at(i).min(frames - 1);
            let (lo, hi) = peaks.minmax(samples, a, frame_at(i + 1).max(a + 1));
            let x = r.min.x + i as f32 + 0.5;
            let (top, bottom) = (mid - hi.clamp(-1.0, 1.0) * half, mid - lo.clamp(-1.0, 1.0) * half);
            p.line_segment([pos2(x, top), pos2(x, bottom.max(top + 1.0))], Stroke::new(1.0, t.text.gamma_multiply(0.85)));
        }
    }
    let mut ask = None;
    // The crossfade as the two ramps it mixes.
    if let (Some(x), Some(e)) = (marks.iter().find(|m| m.key == "crossfade"), marks.iter().find(|m| m.key == "loop_end"))
        && e.at > x.at
    {
        let (a, b) = (view.x(r, x.at), view.x(r, e.at));
        p.line_segment([pos2(a, area.max.y), pos2(b, area.min.y)], Stroke::new(1.0, t.accent.gamma_multiply(0.7)));
        p.line_segment([pos2(a, area.min.y), pos2(b, area.max.y)], Stroke::new(1.0, t.accent.gamma_multiply(0.7)));
    }
    let flag_of = |m: &Marker| {
        let w = if m.tag.len() > 1 { 26.0 } else { 12.0 };
        let x = view.x(r, m.at);
        // A flag near the right edge hangs to the left of its line.
        let left = if x + w > r.max.x { x - w } else { x };
        Rect::from_min_size(pos2(left, if m.low { r.max.y - 12.0 } else { r.min.y }), vec2(w, 12.0))
    };
    // Slices: a line and a number each.
    let slice_flag = |i: usize, x: f32| Rect::from_min_size(pos2(view.x(r, x), r.min.y + 13.0), vec2(if i < 99 { 16.0 } else { 22.0 }, 12.0));
    let selected = id.with("slice");
    let chosen = ui.data(|d| d.get_temp::<usize>(selected)).filter(|i| *i < slices.len());
    for (i, x) in slices.iter().enumerate() {
        let at = view.x(r, *x);
        let colour = if chosen == Some(i) { t.accent } else { t.text_dim };
        p.line_segment([pos2(at, r.min.y), pos2(at, r.max.y)], Stroke::new(if chosen == Some(i) { 2.0 } else { 1.0 }, colour));
        let flag = slice_flag(i, *x);
        p.rect_filled(flag, 2.0, colour);
        p.text(flag.center(), Align2::CENTER_CENTER, (i + 1).to_string(), regular(9.0), t.ink_on(colour));
    }
    for m in marks {
        let x = view.x(r, m.at);
        p.line_segment([pos2(x, r.min.y), pos2(x, r.max.y)], Stroke::new(1.5, m.colour));
        let flag = flag_of(m);
        p.rect_filled(flag, 2.0, m.colour);
        p.text(flag.center(), Align2::CENTER_CENTER, m.tag, regular(9.0), t.ink_on(m.colour));
        // By keyboard: each flag takes focus and the arrows move it.
        let focus = ui.interact(flag, id.with(m.key), Sense::focusable_noninteractive());
        let label = text(m.name);
        focus.widget_info(|| egui::WidgetInfo::slider(true, f64::from(m.at * 100.0), label));
        if focus.has_focus() {
            ui.memory_mut(|mem| mem.set_focus_lock_filter(focus.id, egui::EventFilter { horizontal_arrows: true, ..Default::default() }));
            let by = ui.input(|i| i.num_presses(egui::Key::ArrowRight) as f32 - i.num_presses(egui::Key::ArrowLeft) as f32);
            if by != 0.0 {
                ask = Some(Ask::Move(m.key, (m.at + by * view.span / 200.0).clamp(0.0, 1.0)));
            }
            p.rect_stroke(flag.expand(2.0), 2.0, Stroke::new(1.5, t.text), StrokeKind::Outside);
        }
    }
    let marker_at = |at: egui::Pos2| {
        // Of several in one place, the one drawn last, on top of the others.
        let flag = marks.iter().rev().find(|m| flag_of(m).contains(at)).map(|m| Grab::Marker(m.key));
        flag.or_else(|| slices.iter().enumerate().rev().find(|(i, x)| slice_flag(*i, **x).contains(at)).map(|(i, _)| Grab::Slice(i))).or_else(|| {
            let near = marks.iter().rev().map(|m| (Grab::Marker(m.key), (view.x(r, m.at) - at.x).abs()));
            let lines = slices.iter().enumerate().map(|(i, x)| (Grab::Slice(i), (view.x(r, *x) - at.x).abs()));
            near.chain(lines).filter(|(_, d)| *d <= 8.0).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(g, _)| g)
        })
    };
    if let Some(at) = resp.hover_pos()
        && marker_at(at).is_some()
    {
        ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
    }
    // The marker that was pressed on: a quick drag is past it before it counts as one.
    if resp.drag_started()
        && let Some(pos) = ui
            .input(|i| i.pointer.primary_down())
            .then(|| ui.ctx().data(|d| d.get_temp::<egui::Pos2>(press)))
            .flatten()
            .or_else(|| ui.input(|i| i.pointer.press_origin()))
            .or(resp.interact_pointer_pos())
    {
        let grabbed = marker_at(pos).unwrap_or(Grab::Pan);
        ui.ctx().data_mut(|d| d.insert_temp(grab, grabbed));
        if let Grab::Slice(i) = grabbed {
            ui.data_mut(|d| d.insert_temp(selected, i));
        }
    }
    let grabbed = ui.ctx().data(|d| d.get_temp::<Grab>(grab));
    if resp.dragged()
        && let Some(pos) = resp.interact_pointer_pos()
    {
        match grabbed {
            Some(Grab::Marker(key)) => ask = Some(Ask::Move(key, view.at(r, pos.x))),
            Some(Grab::Slice(i)) => ask = Some(Ask::Slice(i, view.at(r, pos.x))),
            Some(Grab::Pan) => view.from = (view.from - resp.drag_delta().x / r.width() * view.span).clamp(0.0, 1.0 - view.span),
            None => {}
        }
    }
    if resp.drag_stopped() {
        ui.ctx().data_mut(|d| d.remove::<Grab>(grab));
    }
    if slicing && let Some(pos) = resp.interact_pointer_pos() {
        let x = view.at(r, pos.x);
        if resp.double_clicked() {
            ask = Some(Ask::AddSlice(x));
        } else if resp.clicked()
            && let Some(i) = slices.iter().rposition(|s| *s <= x)
        {
            ui.data_mut(|d| d.insert_temp(selected, i));
            resp.request_focus();
            let key = cx.get("slice_root").round() as usize + i;
            if let Ok(key) = u8::try_from(key.min(127)) {
                ask = Some(Ask::Hear(key));
            }
        }
    }
    if slicing && resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::Backspace)) {
        ask = chosen.map(Ask::RemoveSlice).or(ask);
    }
    ui.horizontal(|ui| {
        for (label, factor) in [("Zoom In", 0.5), ("Zoom Out", 2.0)] {
            if ui.small_button(text(label)).clicked() {
                view = view.zoom(factor, view.from + view.span * 0.5);
            }
        }
        if ui.small_button(text("Show All")).clicked() {
            view = View::default();
        }
        let hint = if slicing {
            text("Click a slice to hear it, double-click to add one, Delete removes the chosen one.")
        } else {
            text("Drag the flags; scroll to zoom, drag the wave to move.")
        };
        ui.label(egui::RichText::new(hint).font(regular(11.0)).color(t.text_dim));
    });
    ui.data_mut(|d| d.insert_temp(id, view));
    ask
}

#[derive(Debug, Clone, Copy)]
enum Grab {
    Marker(&'static str),
    Slice(usize),
    Pan,
}

/// The parts of the wave to tint: what plays, the loop, and every other slice.
fn shading(marks: &[Marker], slices: &[f32]) -> Vec<(f32, f32, Color32)> {
    let t = Tokens::current();
    let at = |key| marks.iter().find(|m: &&Marker| m.key == key).map(|m| m.at);
    let mut out = Vec::new();
    if let (Some(s), Some(e)) = (at("start"), at("end")) {
        // What is outside start and end is dimmed.
        let dim = t.window_bg.gamma_multiply(0.7);
        out.push((0.0, s.min(e), dim));
        out.push((s.max(e), 1.0, dim));
    }
    if let (Some(a), Some(b)) = (at("loop_start"), at("loop_end")) {
        out.push((a.min(b), a.max(b), t.accent.gamma_multiply(0.14)));
    }
    for (i, s) in slices.iter().enumerate().filter(|(i, _)| i % 2 == 1) {
        out.push((*s, slices.get(i + 1).copied().unwrap_or(1.0), t.accent.gamma_multiply(0.08)));
    }
    out
}
