//! The wheel and the trackpad over the tracks and the editors: two fingers scroll, both ways and with the momentum the
//! system gives; a pinch, or the wheel with Command, zooms around the pointer; with Option held, scrolling along zooms the
//! time and scrolling up and down zooms the rows, as with a pinch around what is under the pointer.

use crate::SoundApp;
use crate::edit_window::{content_rows, track_height};
use egui::{Id, Rect, Ui, Vec2};
use serde_json::json;
use soundcraft_model::TrackId;

/// Points of scrolling that zoom by e, as egui's own zoom with Command.
const ZOOM_POINTS: f32 = 200.0;
/// How far a swipe goes before its direction is settled.
const SETTLED: f32 = 6.0;

/// What the wheel does in this frame. A zoom of 1 leaves things as they are.
pub(crate) struct Wheel {
    pub scroll: Vec2,
    /// Of the time, and of the rows.
    pub zoom: Vec2,
}

/// A swipe with Option held, from its first move until its momentum ends: letting the key go meanwhile must not turn the
/// rest of it into scrolling.
#[derive(Clone, Copy, Default)]
struct Swipe {
    zooms: bool,
    gone: Vec2,
}

/// Takes this frame's wheel. Only for the surface under the pointer.
pub(crate) fn take(ui: &Ui) -> Wheel {
    let (scroll, pinch, option, scrolling) = ui.ctx().input_mut(|i| {
        let pinch = if i.multi_touch().is_some() { 1.0 } else { i.zoom_delta() };
        (std::mem::take(&mut i.smooth_scroll_delta), pinch, i.modifiers.alt, i.is_scrolling())
    });
    let id = Id::unique("studio-wheel-swipe");
    let mut swipe = ui.data(|d| d.get_temp::<Swipe>(id)).filter(|_| scrolling).unwrap_or_default();
    swipe.zooms |= option && scroll != Vec2::ZERO;
    if swipe.gone.max_elem() < SETTLED {
        swipe.gone += scroll.abs();
    }
    ui.data_mut(|d| d.insert_temp(id, swipe));
    let pinch = if option { Vec2::new(1.0, pinch) } else { Vec2::new(pinch, 1.0) };
    if !swipe.zooms {
        return Wheel { scroll, zoom: pinch };
    }
    let zoom = |by: f32| (by / ZOOM_POINTS).exp();
    let by = if swipe.gone.x > swipe.gone.y { Vec2::new(zoom(scroll.x), 1.0) } else { Vec2::new(1.0, zoom(scroll.y)) };
    Wheel { scroll: Vec2::ZERO, zoom: pinch * by }
}

/// Zooms the rows of the tracks area by `factor`, keeping what is `at` points below its top where it is.
pub(crate) fn zoom_tracks(app: &mut SoundApp, ui: &Ui, tl: Rect, at: f32, factor: f32) {
    let place = app.edit_layout.scroll_y + at;
    let (rows, _) = content_rows(&app.engine);
    let height_of = |e: &soundcraft_engine::Engine, t| track_height(e, t).max(1.0);
    let Some((track, top, _)) = rows.iter().rev().find(|(_, top, _)| *top <= place).or(rows.first()) else { return };
    let (id, along) = (track.id, ((place - top) / height_of(&app.engine, track)).clamp(0.0, 1.0));
    let shown = app.engine.shown_height(track).points();
    // A command takes whole points: what a slow swipe adds up to in between is kept here.
    let memory = Id::unique("studio-wheel-rows");
    let exact = ui.data(|d| d.get_temp::<f32>(memory)).filter(|h| (h - shown).abs() <= 0.5).unwrap_or(shown) * factor;
    let exact = exact.clamp(24.0, 260.0);
    ui.data_mut(|d| d.insert_temp(memory, exact));
    if (exact.round() - shown).abs() < 0.5 {
        return;
    }
    if app.run("studio.track_zoom", json!({"height": exact})).is_ok() {
        hold(app, id, along, at, tl.height());
    }
}

/// Scrolls so that the point `along` the row of `id` is `at` points below the top of the view.
fn hold(app: &mut SoundApp, id: TrackId, along: f32, at: f32, view_h: f32) {
    let (rows, total) = content_rows(&app.engine);
    let Some(place) = rows.iter().find(|(t, ..)| t.id == id).map(|(t, top, _)| top + along * track_height(&app.engine, t)) else { return };
    let layout = &mut app.edit_layout;
    layout.content_h = total;
    layout.scroll_by(place - at - layout.scroll_y, view_h);
}
