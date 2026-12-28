//! The region's waveform: its edges trim it, the knobs at its top make the fades, a drag inside a fade bends it, and a click
//! moves the playhead. What a drag does is what the tracks area does: the same grid, drag mode and commands.

use super::{Shown, near, on_zero};
use crate::SoundApp;
use crate::studio::warp::run;
use crate::theme::Tokens;
use egui::{Color32, CursorIcon, Pos2, Sense, Shape, Stroke, Ui, pos2};
use serde_json::json;
use soundcraft_model::{Clip, ClipContent, Fade};
use soundcraft_time::Samples;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Grab {
    Start,
    End,
    FadeIn,
    FadeOut,
    /// Inside a fade, with how bent it was: the fade in or the fade out.
    Curve(bool, f32),
}

/// What a drag holds, and how high it began.
type Held = Option<(Grab, f32)>;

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
        ui.data_mut(|d| d.insert_temp(key, origin.and_then(|p| Some((under(v, p)?, p.y)))));
    }
    let mut grab = ui.data(|d| d.get_temp::<Held>(key)).flatten();
    if grab.is_some() && crate::framework::take_escape(ui.ctx()) {
        ui.data_mut(|d| d.insert_temp(key, None::<(Grab, f32)>));
        grab = None;
    }
    if let (Some((g, from)), Some(p)) = (grab, resp.interact_pointer_pos()) {
        // Fades are free of the grid, as the Fade tool's are.
        let at = if matches!(g, Grab::Start | Grab::End) && !app.ui.studio.editor.audio.zero_crossings {
            crate::studio::arrange::snapped(app, ui, v.at(p.x))
        } else {
            on_zero(app, v.clip, v.at(p.x))
        };
        pull(&mut clip, g, at, from - p.y);
        crate::studio::gestures::help_tag(ui.ctx(), p, &says(v, &clip, g));
        if resp.drag_stopped() {
            ui.data_mut(|d| d.insert_temp(key, None::<(Grab, f32)>));
            commit(app, v.clip, g, &clip);
        }
    }

    ghost(app, ui, v, &clip);
    super::waveform(app, ui, v, &clip, false);
    let hover = grab.map(|g| g.0).or_else(|| resp.hover_pos().and_then(|p| under(v, p)));
    fades(ui, v, &clip, hover);
    edges(ui, v, &clip, hover);
    if let Some(g) = hover {
        ui.ctx().set_cursor_icon(if matches!(g, Grab::Curve(..)) { CursorIcon::ResizeVertical } else { CursorIcon::ResizeHorizontal });
        let tip = match g {
            Grab::Start | Grab::End => "Drag to trim the region",
            Grab::FadeIn => "Drag to make a fade in; Option-click removes it",
            Grab::FadeOut => "Drag to make a fade out; Option-click removes it",
            Grab::Curve(..) => "Drag up or down to bend the fade; Option-click removes it",
        };
        if grab.is_none() {
            resp.clone().on_hover_text_at_pointer(crate::localization::text(tip));
        }
    }
    if resp.clicked()
        && let Some(p) = resp.interact_pointer_pos()
    {
        resp.request_focus();
        let side = match under(v, p) {
            Some(Grab::FadeIn | Grab::Curve(true, _)) => Some("in"),
            Some(Grab::FadeOut | Grab::Curve(false, _)) => Some("out"),
            _ => None,
        };
        match side.filter(|_| ui.input(|i| i.modifiers.alt)) {
            Some(side) => run(app, "arrange.fade", &json!({"clips": [v.clip.id.0], "side": side, "length": 0})),
            None => run(app, "studio.locate", &json!({"at": v.at(p.x).max(0)})),
        }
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
    } else if c.fade_in.len > 0 && (from..fade_in).contains(&p.x) {
        Some(Grab::Curve(true, c.fade_in.curvature))
    } else if c.fade_out.len > 0 && (fade_out..to).contains(&p.x) {
        Some(Grab::Curve(false, c.fade_out.curvature))
    } else {
        None
    }
}

/// What the tag beside the pointer says, as in the tracks area.
fn says(v: &Shown<'_>, clip: &Clip, g: Grab) -> String {
    use crate::studio::gestures::{length, ms};
    let fade = |len| crate::localized_format!("Fade {length}", length = crate::localized_format!("{ms} ms", ms = ms(v.view, len)));
    match g {
        Grab::Start | Grab::End => crate::localized_format!(
            "Position {position}\nLength {length}",
            position = v.view.format_position(clip.start, soundcraft_time::TimeFormat::BarsBeats),
            length = length(v.view, clip.start, clip.end())
        ),
        Grab::FadeIn => fade(clip.fade_in.len),
        Grab::FadeOut => fade(clip.fade_out.len),
        Grab::Curve(first, _) => {
            let bent = if first { clip.fade_in } else { clip.fade_out }.curvature;
            crate::localized_format!("Curve {value}", value = format!("{:+.0}", bent * 100.0))
        }
    }
}

/// What `clip` is when `g` is dragged to `to` and `up`.
fn pull(clip: &mut Clip, g: Grab, to: Samples, up: f32) {
    let length = clip.length;
    let fade = |old: Fade, len: Samples, other: Samples| Fade { len: len.clamp(0, (length - other).max(0)), ..old };
    match g {
        Grab::Curve(first, was) => {
            let fade = if first { &mut clip.fade_in } else { &mut clip.fade_out };
            fade.curvature = (was + up / 60.0).clamp(-1.0, 1.0);
        }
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
        Grab::Start if now.start != was.start => run(app, "arrange.resize", &json!({"clip": id, "edge": "start", "to": now.start})),
        Grab::End if now.end() != was.end() => run(app, "arrange.resize", &json!({"clip": id, "edge": "end", "to": now.end()})),
        Grab::FadeIn | Grab::Curve(true, _) if now.fade_in != was.fade_in => fade(app, id, "in", now.fade_in),
        Grab::FadeOut | Grab::Curve(false, _) if now.fade_out != was.fade_out => fade(app, id, "out", now.fade_out),
        _ => {}
    }
}

fn fade(app: &mut SoundApp, clip: u64, side: &str, fade: Fade) {
    run(app, "arrange.fade", &json!({"clips": [clip], "side": side, "length": fade.len, "curvature": fade.curvature}));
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
