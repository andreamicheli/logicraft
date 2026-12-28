//! Drags that end or begin in the grid: a cell to another place or into the tracks area, and a loop or a region into a
//! cell. Each drop is one command.

use super::{CELL_W, run};
use crate::SoundApp;
use crate::edit_window::{rect, sample_at, x_of};
use crate::localization::text;
use crate::theme::Tokens;
use egui::{Id, LayerId, Order, Pos2, Rect, Stroke, StrokeKind, pos2, vec2};
use serde_json::json;
use soundcraft_engine::grid::{cell, refusal, scenes};
use soundcraft_engine::loops::ItemKind;
use soundcraft_mix::has_cells;
use soundcraft_model::{ClipContent, ClipId, TrackId, TrackKind};
use soundcraft_time::BarBeat;

/// The place under the pointer: its track and scene, or no track below the last one.
pub(super) struct Spot {
    pub track: Option<TrackId>,
    pub scene: Option<u64>,
    pub r: Rect,
}

/// The place under a file from outside, unless a window is over it there.
pub(super) fn spot_at(app: &SoundApp, ctx: &egui::Context, p: Pos2) -> Option<Spot> {
    let covered = crate::framework::overlay_open(app, ctx) || ctx.layer_id_at(p).is_some_and(|layer| layer.order != Order::Background);
    if covered { None } else { spot(app, p) }
}

fn spot(app: &SoundApp, p: Pos2) -> Option<Spot> {
    let grid = &app.ui.studio.grid;
    let area = grid.cells.filter(|r| r.contains(p))?;
    let row = app.edit_layout.rows.iter().find(|(_, r)| p.y >= r[1] && p.y < r[3]);
    let below = app.edit_layout.rows.iter().map(|(_, r)| r[3]).fold(area.min.y, f32::max);
    let (top, bottom) = row.map_or((below, below + 64.0), |(_, r)| (r[1], r[3]));
    let column = ((p.x - area.min.x + grid.scroll) / CELL_W).floor().max(0.0);
    let left = area.min.x - grid.scroll + column * CELL_W;
    let r = Rect::from_min_max(pos2(left, top), pos2(left + CELL_W, bottom)).shrink(1.0).intersect(area);
    let scene = scenes(app.engine.session()).get(column as usize).map(|x| x.id);
    Some(Spot { track: row.map(|(id, _)| TrackId(*id)), scene, r })
}

/// The place that takes the drop, and what is beside the pointer.
pub(crate) fn draw(ctx: &egui::Context, p: Pos2, spot: Option<Rect>, refused: bool, label: &str) {
    let t = Tokens::current();
    let painter = ctx.layer_painter(LayerId::new(Order::Tooltip, Id::unique("clip_grid_drag")));
    if let Some(r) = spot {
        let ink = if refused { t.meter_red } else { t.accent };
        painter.rect(r, 5.0, ink.gamma_multiply(0.3), Stroke::new(1.5, ink), StrokeKind::Inside);
    }
    let galley = painter.layout_no_wrap(label.to_owned(), crate::theme::regular(11.5), t.text);
    let tag = Rect::from_min_size(p + vec2(14.0, 14.0), galley.size() + vec2(12.0, 8.0));
    painter.rect(tag, 4.0, t.panel_bg2, Stroke::new(1.0, t.border_light), StrokeKind::Outside);
    painter.galley(tag.min + vec2(6.0, 4.0), galley, t.text);
    ctx.set_cursor_icon(if refused || spot.is_none() { egui::CursorIcon::NotAllowed } else { egui::CursorIcon::Grabbing });
    ctx.request_repaint();
}

/// Several loops over the grid: a drop fills the scene with them, from the track under the pointer down. False while the
/// pointer is elsewhere.
pub(crate) fn loops_over(app: &mut SoundApp, ctx: &egui::Context, paths: &[String], p: Pos2, released: bool) -> bool {
    let Some(spot) = spot(app, p) else { return false };
    if !released {
        let label = crate::localized_format!("{n} loops", n = paths.len());
        draw(ctx, p, Some(spot.r), spot.scene.is_none(), &label);
    } else if let Some(scene) = spot.scene {
        super::menu::fill(app, paths, scene, spot.track);
    }
    true
}

/// A loop over the grid. False while the pointer is elsewhere.
pub(crate) fn loop_over(app: &mut SoundApp, ctx: &egui::Context, (path, name, kind): (&str, &str, ItemKind), p: Pos2, released: bool) -> bool {
    let Some(spot) = spot(app, p) else { return false };
    let fits = spot.track.is_none_or(|t| {
        app.engine.session().track(t).is_some_and(|t| match kind {
            ItemKind::Audio => t.kind == TrackKind::Audio,
            ItemKind::Midi => matches!(t.kind, TrackKind::Instrument | TrackKind::Midi),
        })
    });
    let refused = !fits || spot.scene.is_none();
    let label = match (fits, kind) {
        (true, _) => name,
        (_, ItemKind::Audio) => text("Audio files go on audio tracks"),
        (_, ItemKind::Midi) => text("MIDI files go on instrument or MIDI tracks"),
    };
    if released && !fits {
        app.ui.say(label.to_owned());
    } else if !released {
        draw(ctx, p, Some(spot.r), refused, label);
    } else if !refused {
        let transpose = !app.ui.studio.loop_original_key;
        run(app, "grid.cell_from_file", json!({"path": path, "track": spot.track.map(|t| t.0), "scene": spot.scene, "transpose": transpose}));
    }
    true
}

/// Regions of the tracks area over the grid: a drop copies them. False while the pointer is elsewhere.
pub(crate) fn regions_over(app: &mut SoundApp, ctx: &egui::Context, clips: &[ClipId], p: Pos2, released: bool) -> bool {
    let Some(spot) = spot(app, p) else { return false };
    let s = app.engine.session_arc();
    let one = match clips {
        [clip] => s.find_clip(*clip),
        _ => None,
    };
    // Several stay on their own tracks, one goes where it is dropped.
    let refused = match one {
        Some((_, clip)) => spot.track.is_some_and(|t| refusal(&s, clip, t).is_some()) || matches!(clip.content, ClipContent::Video { .. }),
        None => !clips.iter().filter_map(|c| s.find_clip(*c)).any(|(t, _)| s.track(t).is_some_and(|t| has_cells(t.kind))),
    } || spot.scene.is_none();
    if !released {
        let label = match one {
            Some((_, clip)) => with_new_track(&clip.name, spot.track.is_none()),
            None => crate::localized_format!("{n} regions", n = clips.len()),
        };
        draw(ctx, p, Some(spot.r), refused, &label);
    } else if !refused {
        let mut params = json!({"clips": clips, "scene": spot.scene});
        if one.is_some() {
            params["track"] = json!(spot.track);
            params["new_track"] = json!(spot.track.is_none());
        }
        run(app, "grid.cell_from_region", params);
    }
    true
}

/// What is dragged, where letting go makes a track for it.
fn with_new_track(name: &str, new: bool) -> String {
    if new { crate::localized_format!("{name} on a new track", name = name) } else { name.to_owned() }
}

/// A cell on its way to another place or into the tracks area. Once a frame, over everything.
pub(crate) fn overlay(app: &mut SoundApp, ctx: &egui::Context) {
    super::files::hover(app, ctx);
    let Some(id) = app.ui.studio.grid.dragged else { return };
    let (p, down, released, escape, copy) = ctx.input(|i| {
        (i.pointer.latest_pos(), i.pointer.primary_down(), i.pointer.primary_released(), i.key_pressed(egui::Key::Escape), i.modifiers.alt)
    });
    let s = app.engine.session_arc();
    let found = cell(&s, id).zip(p).filter(|_| !escape && (down || released));
    let Some(((own, clip, of), p)) = found else {
        app.ui.studio.grid.dragged = None;
        return;
    };
    let tl = rect(app.edit_layout.timeline);
    let label = if copy { crate::localized_format!("Copy {name}", name = clip.name) } else { clip.name.clone() };
    if released {
        app.ui.studio.grid.dragged = None;
    }
    if let Some(spot) = spot(app, p) {
        let there = spot.track.zip(spot.scene);
        let refused = spot.scene.is_none() || spot.track.is_some_and(|t| refusal(&s, clip, t).is_some());
        let new = spot.track.is_none();
        if !released {
            draw(ctx, p, Some(spot.r), refused, &with_new_track(&label, new));
        } else if !refused && there != Some((own, of.scene)) {
            run(app, "grid.cell_move", json!({"cell": id, "track": spot.track, "new_track": new, "scene": spot.scene, "copy": copy}));
        }
    } else if tl.contains(p) {
        // At the start of the bar under the pointer, one round.
        let bar = s.tempo.bar_beat_at(sample_at(&s, tl, p.x).max(0), s.sample_rate).bar;
        let at = s.tempo.samples_at_bar_beat(BarBeat { bar, beat: 1, tick: 0 }, s.sample_rate).max(0);
        let end = s.tempo.tick_to_samples(s.tempo.samples_to_ticks(at, s.sample_rate).saturating_add(of.length), s.sample_rate);
        let row = app.edit_layout.rows.iter().find(|(_, r)| p.y >= r[1] && p.y < r[3]).map(|(id, r)| (TrackId(*id), *r));
        let refused = row.is_some_and(|(t, _)| refusal(&s, clip, t).is_some());
        if !released {
            // Under the last track where it gets one of its own.
            let last = app.edit_layout.rows.iter().map(|(_, r)| r[3]).fold(tl.min.y, f32::max);
            let (top, bottom) = row.map_or((last, last + 64.0), |(_, r)| (r[1], r[3]));
            let ghost = Rect::from_min_max(pos2(x_of(&s, tl, at), top), pos2(x_of(&s, tl, end), bottom)).intersect(tl);
            draw(ctx, p, Some(ghost), refused, &with_new_track(&label, row.is_none()));
        } else if !refused {
            run(app, "grid.cell_to_tracks", json!({"cell": id, "track": row.map(|(t, _)| t), "new_track": row.is_none(), "at": at}));
        }
    } else if !released {
        draw(ctx, p, None, true, &label);
    }
}
