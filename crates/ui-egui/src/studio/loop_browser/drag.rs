//! A loop dragged from the list onto the tracks: the ghost of the region it would make, snapped to the bars, and the
//! drop, which is one `loops.insert`.

use crate::SoundApp;
use crate::edit_window::{rect, sample_at, x_of};
use crate::theme::Tokens;
use egui::{Align2, Color32, CornerRadius, Id, LayerId, Order, Pos2, Rect, Stroke, StrokeKind, Ui, pos2, vec2};
use soundcraft_engine::loops::{self, ItemKind};
use soundcraft_model::{TrackId, TrackKind};
use soundcraft_time::{BarBeat, Samples};

/// The height of the lane drawn for a track that a drop would make.
const NEW_LANE: f32 = 64.0;

/// The loop being dragged.
#[derive(Clone)]
pub(super) struct Drag {
    pub path: String,
    pub name: String,
    pub kind: ItemKind,
    /// All that are dragged, when they are several.
    pub all: Vec<String>,
    /// A file and no loop: it goes on a track as it is, at its own tempo and key.
    pub plain: bool,
}

/// Takes the file at `path` along with the pointer, when it is one that goes on a track.
pub(crate) fn drag_file(app: &mut SoundApp, path: &std::path::Path, name: &str) {
    let Some(kind) = ItemKind::of(path) else { return };
    match crate::dialogs::unicode(path) {
        Ok(p) => app.loop_browser.drag = Some(Drag { path: p.to_owned(), name: name.to_owned(), kind, all: Vec::new(), plain: true }),
        Err(e) => app.ui.say(crate::localization::error_text(&e.to_string())),
    }
}

/// Whether a window is over the panes at `p`.
fn covered(ctx: &egui::Context, p: Pos2) -> bool {
    ctx.layer_id_at(p).is_some_and(|layer| layer.order != Order::Background)
}

/// What is dragged over a window: a sampler's takes audio. Once a frame, after the windows, whose places are known then.
pub(crate) fn sampler_drop(app: &mut SoundApp, ctx: &egui::Context) {
    let Some(drag) = app.loop_browser.drag.clone() else { return };
    let (pointer, released) = ctx.input(|i| (i.pointer.latest_pos(), i.pointer.primary_released()));
    let Some(p) = pointer.filter(|p| covered(ctx, *p)) else { return };
    let track = app.drop_track_in_front(Some(p)).map(|(t, _)| t).filter(|_| drag.kind == ItemKind::Audio && drag.all.is_empty());
    if released {
        app.loop_browser.drag = None;
        if let Some(track) = track {
            let done = app.run("mix.sampler_load", serde_json::json!({"track": track.0, "path": drag.path}));
            app.sample_loaded(track, &drag.name, done);
        }
        return;
    }
    let label = if track.is_some() { crate::localization::text("Load into the sampler") } else { drag.name.as_str() };
    crate::studio::clip_grid::drag::draw(ctx, p, None, track.is_none(), label);
}

/// Where a drop would put the loop.
struct Target {
    /// `None` makes a new track.
    track: Option<TrackId>,
    at: Samples,
    ghost: Rect,
    /// The track can't take this kind of file.
    refused: bool,
}

/// The start of the bar `at` is in.
fn bar_start(app: &SoundApp, at: Samples) -> Samples {
    let s = app.engine.session();
    let bar = s.tempo.bar_beat_at(at.max(0), s.sample_rate).bar;
    s.tempo.samples_at_bar_beat(BarBeat { bar, beat: 1, tick: 0 }, s.sample_rate).max(0)
}

fn target(app: &mut SoundApp, drag: &Drag, pointer: Pos2) -> Option<Target> {
    let tl = rect(app.edit_layout.timeline);
    if !tl.contains(pointer) {
        return None;
    }
    let at = bar_start(app, sample_at(app.engine.session(), tl, pointer.x));
    let length = loops::clip_length(&mut app.engine, &drag.path, at).filter(|n| *n > 0).unwrap_or_else(|| {
        let s = app.engine.session();
        let tick = s.tempo.samples_to_ticks(at, s.sample_rate);
        let bar = s.tempo.meter_at_tick(tick).ticks_per_bar();
        s.tempo.tick_to_samples(tick.saturating_add(bar), s.sample_rate).saturating_sub(at)
    });
    let s = app.engine.session();
    let x = x_of(s, tl, at);
    let end = x_of(s, tl, at.saturating_add(length));
    let row = app.edit_layout.rows.iter().find(|(_, r)| pointer.y >= r[1] && pointer.y < r[3]);
    let (track, top, bottom, refused) = match row {
        Some((id, r)) => {
            let id = TrackId(*id);
            let fits = s.track(id).is_some_and(|t| match drag.kind {
                ItemKind::Audio => t.kind == TrackKind::Audio,
                ItemKind::Midi => matches!(t.kind, TrackKind::Instrument | TrackKind::Midi),
            });
            (Some(id), r[1], r[3], !fits)
        }
        None => {
            // Below the last track.
            let last = app.edit_layout.rows.iter().map(|(_, r)| r[3]).fold(tl.min.y, f32::max);
            if pointer.y < last {
                return None;
            }
            let top = (last + 2.0).min((tl.max.y - NEW_LANE).max(tl.min.y));
            (None, top, top + NEW_LANE, false)
        }
    };
    let ghost = Rect::from_min_max(pos2(x, top + 1.0), pos2(end, bottom - 1.0)).intersect(tl);
    Some(Target { track, at, ghost, refused })
}

/// Draw the ghost of what is dragged, over everything, and drop it when the button is let go. Once a frame, after the
/// panes.
pub(crate) fn drop_overlay(app: &mut SoundApp, ui: &mut Ui) {
    crate::studio::drop_choice::show(app, ui);
    let Some(drag) = app.loop_browser.drag.clone() else { return };
    let ctx = ui.ctx().clone();
    let (pointer, down, released, escape) =
        ctx.input(|i| (i.pointer.latest_pos(), i.pointer.primary_down(), i.pointer.primary_released(), i.key_pressed(egui::Key::Escape)));
    if escape || (!down && !released) {
        app.loop_browser.drag = None;
        return;
    }
    // Over a window, [`sampler_drop`] has the drag.
    let Some(pointer) = pointer.filter(|p| !covered(&ctx, *p)) else { return };
    if !drag.all.is_empty() {
        if !crate::studio::clip_grid::drag::loops_over(app, &ctx, &drag.all, pointer, released) && !released {
            crate::studio::clip_grid::drag::draw(
                &ctx,
                pointer,
                None,
                true,
                crate::localization::text("Several loops go into a scene of the Clip Grid"),
            );
        }
        app.loop_browser.drag = (!released).then_some(drag);
        return;
    }
    if crate::studio::clip_grid::drag::loop_over(app, &ctx, (&drag.path, &drag.name, drag.kind), pointer, released) {
        app.loop_browser.drag = (!released).then_some(drag);
        return;
    }
    let found = target(app, &drag, pointer);
    if released {
        app.loop_browser.drag = None;
        if let Some(t) = found.filter(|t| !t.refused) {
            if drag.kind == ItemKind::Audio && crate::studio::drop_choice::zone(app).is_some_and(|z| z.contains(pointer)) {
                crate::studio::drop_choice::sampler_track(app, &[drag.path]);
                return;
            }
            super::insert(app, (&drag.path, drag.plain), t.track.map(|t| t.0), t.at);
        }
        return;
    }
    let t = Tokens::current();
    let painter = ctx.layer_painter(LayerId::new(Order::Tooltip, Id::unique("studio_loop_drag")));
    let text = crate::localization::text;
    let colour = if drag.kind == ItemKind::Midi { t.studio.play_on } else { t.accent };
    // Over the sampler zone the drop makes a sampler track: no region ghost.
    let zoned = drag.kind == ItemKind::Audio && crate::studio::drop_choice::zone(app).is_some_and(|z| z.contains(pointer));
    let found = found.filter(|_| !zoned);
    let note = match &found {
        None if zoned => Some(text("New sampler track")),
        Some(f) if f.refused => Some(match drag.kind {
            ItemKind::Audio => text("Audio files go on audio tracks"),
            ItemKind::Midi => text("MIDI files go on instrument or MIDI tracks"),
        }),
        Some(f) if f.track.is_none() => Some(match drag.kind {
            ItemKind::Audio => text("New audio track"),
            ItemKind::Midi => text("New instrument track"),
        }),
        _ => None,
    };
    if let Some(f) = &found {
        let colour = if f.refused { t.meter_red } else { colour };
        let fill = Color32::from_rgba_unmultiplied(colour.r(), colour.g(), colour.b(), 90);
        painter.rect(f.ghost, CornerRadius::same(4), fill, Stroke::new(1.5, colour), StrokeKind::Inside);
        let clipped = painter.with_clip_rect(f.ghost);
        clipped.text(f.ghost.min + vec2(6.0, 3.0), Align2::LEFT_TOP, &drag.name, crate::theme::bold(11.0), t.text);
    }
    let label = note.map_or_else(|| drag.name.clone(), str::to_owned);
    let galley = painter.layout_no_wrap(label, crate::theme::regular(11.5), t.text);
    let tag = Rect::from_min_size(pointer + vec2(14.0, 14.0), galley.size() + vec2(12.0, 8.0));
    let back = (tag.max.x - ctx.content_rect().max.x + 4.0).max(0.0);
    let tag = tag.translate(vec2(-back, 0.0));
    painter.rect(tag, 4.0, t.panel_bg2, Stroke::new(1.0, t.border_light), StrokeKind::Outside);
    painter.galley(tag.min + vec2(6.0, 4.0), galley, t.text);
    ctx.set_cursor_icon(match &found {
        Some(f) if !f.refused => egui::CursorIcon::Copy,
        None if zoned => egui::CursorIcon::Copy,
        _ => egui::CursorIcon::NotAllowed,
    });
    ctx.request_repaint();
}
