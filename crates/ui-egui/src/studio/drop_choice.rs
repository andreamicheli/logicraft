//! Audio let go on the empty tracks area. One file or loop makes its track at once; a labelled zone
//! along the bottom, shown while audio is dragged, makes a sampler track instead. Several files let
//! go above the zone are asked about: one track each, or one sampler track.

use crate::SoundApp;
use crate::edit_window::rect;
use crate::import::Prepared;
use crate::theme::Tokens;
use egui::{Align2, Area, Context, Id, LayerId, Order, Pos2, Rect, Stroke, StrokeKind, Ui, pos2};
use serde_json::json;
use soundcraft_time::Samples;

const ZONE_H: f32 = 48.0;

/// Where a drop makes a sampler track: the bottom of the empty area below the last track, when
/// that leaves room above it for a plain drop.
pub(crate) fn zone(app: &SoundApp) -> Option<Rect> {
    let tl = rect(app.edit_layout.timeline);
    let last = app.edit_layout.rows.iter().map(|(_, r)| r[3]).fold(tl.min.y, f32::max);
    let top = tl.max.y - ZONE_H;
    (tl.is_positive() && top > last + ZONE_H * 0.5).then(|| Rect::from_min_max(pos2(tl.min.x + 6.0, top), pos2(tl.max.x - 6.0, tl.max.y - 6.0)))
}

/// One sampler track playing `paths`.
pub(crate) fn sampler_track(app: &mut SoundApp, paths: &[String]) {
    let params = match paths {
        [one] => json!({"path": one}),
        many => json!({"paths": many}),
    };
    if let Err(e) = app.run("sampler.create_track", params).and_then(|_| {
        // The new track is what is worked on: a region still selected elsewhere would take the next key.
        app.run("arrange.select", json!({"what": "none"}))
    }) {
        app.ui.say(e);
    }
}

/// Several files that were let go, waiting for the answer.
#[derive(Clone)]
struct Choice {
    paths: Vec<String>,
    at: Samples,
    pos: Pos2,
    /// Not yet shown: the first button takes the keyboard.
    fresh: bool,
}

fn key() -> Id {
    Id::unique("studio_drop_choice")
}

/// Takes audio files out of `drops` when they were let go in the sampler zone, or two or more of
/// them on the empty tracks area.
pub(crate) fn intercept(
    app: &mut SoundApp,
    ctx: &Context,
    drops: &mut Vec<(egui::DroppedFileHandle, Option<Pos2>)>,
    released: Option<Pos2>,
    flip: bool,
) {
    if !super::on(app) {
        return;
    }
    let Some(pos) = released else { return };
    let audio = |f: &egui::DroppedFileHandle| f.path().is_absolute() && crate::sampler_window::is_audio_name(f.path());
    let paths: Vec<String> =
        drops.iter().filter(|d| audio(&d.0)).filter_map(|d| crate::dialogs::unicode(d.0.path()).ok().map(str::to_string)).collect();
    let Some(land) = crate::edit_window::file_drop::landing(app, pos, flip).filter(|l| l.track.is_none()) else { return };
    let zoned = zone(app).is_some_and(|z| z.contains(pos));
    if paths.is_empty() || (paths.len() < 2 && !zoned) {
        return;
    }
    drops.retain(|d| !audio(&d.0));
    if zoned {
        sampler_track(app, &paths);
    } else {
        ctx.data_mut(|d| d.insert_temp(key(), Choice { paths, at: land.at, pos, fresh: true }));
        ctx.request_repaint();
    }
}

/// The sampler zone while audio from the loop browser or from outside is dragged.
fn draw_zone(app: &SoundApp, ctx: &Context) {
    let files = ctx.input(|i| i.raw.hovered_files.iter().any(|f| f.path.as_deref().is_some_and(crate::sampler_window::is_audio_name)));
    let loop_drag = app.loop_browser.dragging_audio() && ctx.input(|i| i.pointer.primary_down());
    let Some(r) = zone(app).filter(|_| files || loop_drag) else { return };
    let t = Tokens::current();
    let over = ctx.input(|i| i.pointer.latest_pos()).is_some_and(|p| r.contains(p));
    let painter = ctx.layer_painter(LayerId::new(Order::Foreground, Id::unique("studio_sampler_zone")));
    let fill = if over { t.accent.gamma_multiply(0.45) } else { t.panel_bg2 };
    painter.rect(r, 6.0, fill, Stroke::new(if over { 2.0 } else { 1.0 }, t.accent), StrokeKind::Inside);
    let label = crate::localization::text("Drop here for a sampler track");
    painter.text(r.center(), Align2::CENTER_CENTER, label, crate::theme::bold(12.0), t.text);
}

/// Draws the question while there is one, and does what is answered. Escape or a click elsewhere
/// drops nothing.
pub(crate) fn show(app: &mut SoundApp, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    draw_zone(app, &ctx);
    let Some(mut choice) = ctx.data(|d| d.get_temp::<Choice>(key())) else { return };
    let mut each = false;
    let mut sampler = false;
    let area = Area::new(key()).order(Order::Foreground).fixed_pos(choice.pos).constrain(true).show(&ctx, |ui| {
        egui::Frame::menu(ui.style()).show(ui, |ui| {
            ui.label(crate::localized_format!("{count} audio files", count = choice.paths.len()));
            let first = ui.button(crate::localization::text("One Track Each"));
            if choice.fresh {
                first.request_focus();
            }
            each = first.clicked();
            sampler = ui.button(crate::localization::text("One Sampler Track")).clicked();
        });
    });
    let away = !choice.fresh && area.response.clicked_elsewhere();
    let done = each || sampler || away || ctx.input(|i| i.key_pressed(egui::Key::Escape));
    if done {
        ctx.data_mut(|d| d.remove::<Choice>(key()));
    } else {
        choice.fresh = false;
        ctx.data_mut(|d| d.insert_temp(key(), choice.clone()));
    }
    if each {
        for path in &choice.paths {
            crate::import::place(app, json!({"path": path, "at": choice.at}), Prepared::No);
        }
    } else if sampler {
        sampler_track(app, &choice.paths);
    }
}
