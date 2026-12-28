//! The region's waveform: its edges trim it, the knobs at its top make the fades, a click moves the playhead.

use super::{Shown, near, on_zero};
use crate::SoundApp;
use crate::studio::warp::run;
use crate::theme::Tokens;
use egui::{Color32, CursorIcon, Pos2, Sense, Shape, Stroke, Ui, pos2};
use serde_json::json;
use soundcraft_model::{Clip, ClipContent, Fade, FadeShape};
use soundcraft_time::Samples;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Grab {
    Start,
    End,
    FadeIn,
    FadeOut,
}

const KNOB: f32 = 5.0;

pub(super) fn show(app: &mut SoundApp, ui: &mut Ui, v: &Shown<'_>) {
    let id = ui.scope_id().with("studio_audio_region");
    let resp = ui.interact(v.body, id, Sense::click_and_drag());
    let s = app.engine.session();
    let at = |x: Samples| s.format_position(x, s.edit.main_counter);
    let said =
        crate::localized_format!("Waveform of {region}, {start} to {end}", region = v.clip.name, start = at(v.clip.start), end = at(v.clip.end()));
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &said));

    let mut clip = v.clip.clone();
    let key = id.with("grab");
    let origin = ui.input(|i| i.pointer.press_origin());
    if resp.drag_started_by(egui::PointerButton::Primary) {
        ui.data_mut(|d| d.insert_temp(key, origin.and_then(|p| under(v, p))));
    }
    let mut grab = ui.data(|d| d.get_temp::<Option<Grab>>(key)).flatten();
    if grab.is_some() && crate::framework::take_escape(ui.ctx()) {
        ui.data_mut(|d| d.insert_temp(key, None::<Grab>));
        grab = None;
    }
    if let (Some(g), Some(p)) = (grab, resp.interact_pointer_pos()) {
        let to = on_zero(app, v.clip, v.at(p.x));
        pull(&mut clip, g, to);
        if resp.drag_stopped() {
            ui.data_mut(|d| d.insert_temp(key, None::<Grab>));
            commit(app, v.clip, g, &clip);
        }
    }

    ghost(app, ui, v, &clip);
    super::waveform(app, ui, v, &clip, false);
    let hover = grab.or_else(|| resp.hover_pos().and_then(|p| under(v, p)));
    fades(ui, v, &clip, hover);
    edges(ui, v, &clip, hover);
    if let Some(g) = hover {
        ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
        let tip = match g {
            Grab::Start | Grab::End => "Drag to trim the region",
            Grab::FadeIn => "Drag to make a fade in",
            Grab::FadeOut => "Drag to make a fade out",
        };
        if grab.is_none() {
            resp.clone().on_hover_text_at_pointer(crate::localization::text(tip));
        }
    }
    if resp.clicked()
        && let Some(p) = resp.interact_pointer_pos()
    {
        resp.request_focus();
        run(app, "studio.locate", &json!({"at": v.at(p.x).max(0)}));
    }
    crate::widgets::show_focus(ui.painter(), v.body, &resp);
}

fn under(v: &Shown<'_>, p: Pos2) -> Option<Grab> {
    let c = v.clip;
    let top = p.y < v.body.min.y + 16.0;
    let (from, to) = (v.x(c.start), v.x(c.end()));
    let (fade_in, fade_out) = (v.x(c.start + c.fade_in.len), v.x(c.end() - c.fade_out.len));
    if top && (p.x - fade_in).abs() <= 8.0 {
        Some(Grab::FadeIn)
    } else if top && (p.x - fade_out).abs() <= 8.0 {
        Some(Grab::FadeOut)
    } else if near(p, from) {
        Some(Grab::Start)
    } else if near(p, to) {
        Some(Grab::End)
    } else {
        None
    }
}

/// What `clip` is when `g` is dragged to `to`.
fn pull(clip: &mut Clip, g: Grab, to: Samples) {
    let length = clip.length;
    let fade = |old: Fade, len: Samples, other: Samples| {
        let shape = if old.len > 0 { old.shape } else { FadeShape::SCurve };
        Fade { len: len.clamp(0, (length - other).max(0)), shape, ..old }
    };
    match g {
        Grab::Start => {
            let ClipContent::Audio { offset, .. } = &mut clip.content else { return };
            let stretch = if clip.stretch > 0.0 { clip.stretch } else { 1.0 };
            let least = clip.start - (*offset as f64 * stretch) as Samples;
            let to = to.clamp(least.max(0), clip.start + length - 1);
            *offset += ((to - clip.start) as f64 / stretch) as i64;
            clip.length -= to - clip.start;
            clip.start = to;
        }
        Grab::End => clip.length = (to - clip.start).max(1),
        Grab::FadeIn => clip.fade_in = fade(clip.fade_in, to - clip.start, clip.fade_out.len),
        Grab::FadeOut => clip.fade_out = fade(clip.fade_out, clip.end() - to, clip.fade_in.len),
    }
}

fn commit(app: &mut SoundApp, was: &Clip, g: Grab, now: &Clip) {
    let id = was.id.0;
    match g {
        Grab::Start if now.start != was.start => run(app, "edit.trim_clip", &json!({"clip": id, "start": now.start})),
        Grab::End if now.end() != was.end() => run(app, "edit.trim_clip", &json!({"clip": id, "end": now.end()})),
        Grab::FadeIn => set_fade(app, was, true, now.fade_in),
        Grab::FadeOut => set_fade(app, was, false, now.fade_out),
        _ => {}
    }
}

/// Makes, changes or, at no length, removes one of the region's fades.
pub(super) fn set_fade(app: &mut SoundApp, clip: &Clip, fade_in: bool, fade: Fade) {
    let old = if fade_in { clip.fade_in } else { clip.fade_out };
    if fade == old {
        return;
    }
    if fade.len > 0 {
        let side = if fade_in { "in" } else { "out" };
        let params =
            json!({"clip": clip.id.0, "side": side, "length": fade.len, "shape": fade.shape.label().to_lowercase(), "curvature": fade.curvature});
        run(app, "edit.fades_create", &params);
    } else if let Some((track, _)) = app.engine.session().find_clip(clip.id) {
        let (start, end) = if fade_in { (clip.start, clip.start + old.len) } else { (clip.end() - old.len, clip.end()) };
        run(app, "edit.fades_delete", &json!({"track": track.0, "start": start, "end": end}));
    }
}

/// What the file has on both sides of the region, faintly: how far the edges can go.
fn ghost(app: &SoundApp, ui: &Ui, v: &Shown<'_>, clip: &Clip) {
    let s = app.engine.session();
    let ClipContent::Audio { source, offset } = &clip.content else { return };
    let warped = soundcraft_engine::warp::WarpClip::of(s, clip).is_some_and(|w| w.source != source.0);
    let Some(audio) = s.pool.get(*source).filter(|_| !warped) else { return };
    let stretch = if clip.stretch > 0.0 { clip.stretch } else { 1.0 };
    let mut whole = clip.clone();
    whole.start = clip.start - (*offset as f64 * stretch) as Samples;
    whole.length = (soundcraft_mix::source_frames(audio) as f64 * stretch) as Samples;
    whole.content = ClipContent::Audio { source: *source, offset: 0 };
    super::waveform(app, ui, v, &whole, true);
}

fn edges(ui: &Ui, v: &Shown<'_>, clip: &Clip, hover: Option<Grab>) {
    let t = Tokens::current();
    let p = ui.painter().with_clip_rect(v.body.expand2(egui::vec2(2.0, 0.0)));
    for (at, own) in [(clip.start, Grab::Start), (clip.end(), Grab::End)] {
        let width = if hover == Some(own) { 3.0 } else { 1.5 };
        p.vline(v.x(at), v.body.y_range(), Stroke::new(width, t.studio.region_edge_on));
    }
}

/// The curves of the fades, darker outside them, and the knobs at their ends.
fn fades(ui: &Ui, v: &Shown<'_>, clip: &Clip, hover: Option<Grab>) {
    let t = Tokens::current();
    let p = ui.painter().with_clip_rect(v.body);
    let (from, to) = (v.x(clip.start), v.x(clip.end()));
    let sides = [
        (true, clip.fade_in, from, v.x(clip.start + clip.fade_in.len), Grab::FadeIn),
        (false, clip.fade_out, v.x(clip.end() - clip.fade_out.len), to, Grab::FadeOut),
    ];
    for (fade_in, fade, a, b, own) in sides {
        let r = v.body;
        if fade.len > 0 {
            let curve = crate::edit_window::fade_curve_points(fade, fade_in, a, b, r, ui.ctx().pixels_per_point());
            // One mesh: strips next to each other would show their edges.
            let mut above = egui::Mesh::default();
            for (q, i) in curve.iter().zip(0u32..) {
                above.colored_vertex(pos2(q.x, r.min.y), Color32::from_black_alpha(70));
                above.colored_vertex(*q, Color32::from_black_alpha(70));
                if i > 0 {
                    above.add_triangle(2 * i - 2, 2 * i - 1, 2 * i);
                    above.add_triangle(2 * i - 1, 2 * i, 2 * i + 1);
                }
            }
            p.add(Shape::mesh(above));
            p.add(Shape::line(curve, Stroke::new(1.5, t.studio.region_edge_on)));
        }
        let knob = pos2(if fade_in { b } else { a }, r.min.y + KNOB + 2.0);
        let radius = if hover == Some(own) { KNOB + 1.5 } else { KNOB };
        p.circle(knob, radius, t.studio.region_edge_on, Stroke::new(1.0, t.border));
    }
}
