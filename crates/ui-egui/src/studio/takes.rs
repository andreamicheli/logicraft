//! Take folders in the tracks area. The track's own lane plays the comp, drawn as ordinary regions; a
//! badge on the folder opens its menu and the take lanes under the track. Swiping across a take uses
//! that part of it, the comp's edges drag, and with Edit Takes on a take itself moves and trims.
//! Everything runs a `take.*` or `comp.*` command.

use super::controls::letter;
use super::track_header::menu_box;
use crate::SoundApp;
use crate::edit_window::{draw_loose, sample_at, snap_to, x_of};
use crate::theme::{Tokens, rgb};
use egui::{Align2, CursorIcon, Id, Rect, Sense, Shape, Stroke, StrokeKind, Ui, pos2, vec2};
use serde_json::{Value, json};
use soundcraft_engine::takes::{self, Folder, Instance, Segment, Take};
use soundcraft_model::{Clip, ClipId, Session, Track};
use soundcraft_time::Samples;

const TAKE_H: f32 = 40.0;
const BADGE_W: f32 = 56.0;
const GRAB: f32 = 5.0;

fn open(s: &Session, inst: &Instance) -> bool {
    s.edit.flag(&takes::open_flag(inst.folder))
}

/// The folders of `track` whose take lanes are open, with their data.
fn opened(s: &Session, track: &Track) -> Vec<(Instance, Folder)> {
    takes::instances(s, track.id).into_iter().filter(|i| open(s, i)).filter_map(|i| takes::folder(s, i.folder).map(|f| (i, f))).collect()
}

/// How much of the track's row the take lanes need.
pub(super) fn height(s: &Session, track: &Track) -> f32 {
    opened(s, track).iter().map(|(_, f)| f.takes.len()).max().unwrap_or(0) as f32 * TAKE_H
}

/// Room a region's name leaves for the folder's badge, on the first region of a folder.
pub(super) fn name_indent(s: &Session, clip: &Clip) -> f32 {
    if takes::tag(clip).is_none() {
        return 0.0;
    }
    match takes::instance_of(s, clip.id) {
        Some(i) if i.parts.first() == Some(&clip.id) => BADGE_W,
        _ => 0.0,
    }
}

fn run(app: &mut SoundApp, id: &str, params: Value) {
    if let Err(e) = app.run(id, params) {
        app.ui.say(e);
    }
}

fn edit_key(folder: u64) -> Id {
    Id::unique(("take_edit", folder))
}

/// The badges of `track`'s folders, and the take lanes of the open ones, `below` points above the
/// row's bottom.
pub(super) fn show(app: &mut SoundApp, ui: &mut Ui, s: &Session, track: &Track, row: Rect, tl: Rect, below: f32) {
    let all = takes::instances(s, track.id);
    if all.is_empty() {
        return;
    }
    for inst in &all {
        if let Some(folder) = takes::folder(s, inst.folder) {
            badge(app, ui, s, row, tl, inst, &folder);
        }
    }
    let lanes = opened(s, track);
    let count = lanes.iter().map(|(_, f)| f.takes.len()).max().unwrap_or(0);
    let top = row.max.y - below - count as f32 * TAKE_H;
    let t = Tokens::current();
    for n in 0..count {
        let y = top + n as f32 * TAKE_H;
        let area = Rect::from_min_max(pos2(tl.min.x, y + 1.0), pos2(tl.max.x, y + TAKE_H));
        let head = Rect::from_min_max(pos2(row.min.x, y + 1.0), pos2(tl.min.x, y + TAKE_H));
        ui.painter().rect_filled(area.union(head), 0.0, t.playlist_lane);
        ui.painter().hline(row.min.x..=tl.max.x, y + 0.5, Stroke::new(1.0, t.border));
        ui.painter().vline(tl.min.x - 0.5, area.y_range(), Stroke::new(1.0, t.border));
        if let Some((inst, folder, take)) = lanes.iter().find_map(|(i, f)| f.takes.get(n).map(|k| (i, f, k))) {
            header(app, ui, head, inst, folder, take);
        }
        for (inst, folder) in &lanes {
            if let Some(take) = folder.takes.get(n) {
                lane(app, ui, (s, track), tl, area, inst, take);
            }
        }
    }
}

/// The triangle and the folder's menu, over the start of the folder.
fn badge(app: &mut SoundApp, ui: &mut Ui, s: &Session, row: Rect, tl: Rect, inst: &Instance, folder: &Folder) {
    let t = Tokens::current();
    let (x0, x1) = (x_of(s, tl, inst.range.start), x_of(s, tl, inst.range.end));
    let left = x0.max(tl.min.x) + 3.0;
    if left + BADGE_W > x1 || left > tl.max.x {
        return;
    }
    let id = inst.parts.first().map_or(0, |c| c.0);
    let shown = open(s, inst);
    let tri = Rect::from_min_size(pos2(left, row.min.y + 2.0), vec2(14.0, 13.0));
    let resp = ui.interact(tri, ui.scope_id().with(("take_open", id)), Sense::click());
    let name = crate::localized_format!("Takes of {folder}", folder = folder.name);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, shown, &name));
    ui.painter().rect_filled(tri, 3.0, if resp.hovered() { t.button_hi } else { t.button });
    let c = tri.center();
    let points = if shown {
        vec![pos2(c.x - 4.0, c.y - 2.0), pos2(c.x + 4.0, c.y - 2.0), pos2(c.x, c.y + 3.0)]
    } else {
        vec![pos2(c.x - 2.0, c.y - 4.0), pos2(c.x + 3.0, c.y), pos2(c.x - 2.0, c.y + 4.0)]
    };
    ui.painter().add(Shape::convex_polygon(points, t.text, Stroke::NONE));
    crate::widgets::show_focus(ui.painter(), tri, &resp);
    if resp.clicked() {
        run(app, "take.open", json!({"clip": id}));
    }
    resp.on_hover_text(name);
    let menu = Rect::from_min_size(pos2(tri.max.x + 2.0, tri.min.y), vec2(36.0, 13.0));
    let label = folder.takes.len().to_string();
    let name = if folder.comp.is_empty() {
        crate::localized_format!("{count} takes: take folder menu of {folder}", count = label, folder = folder.name)
    } else {
        crate::localized_format!("{count} takes, {comp}: take folder menu of {folder}", count = label, comp = folder.comp, folder = folder.name)
    };
    menu_box(ui, menu, Id::unique(("take_menu", id)), &label, &name, |ui| folder_menu(app, ui, inst, folder));
}

fn item(app: &mut SoundApp, ui: &mut Ui, label: &str, id: &str, params: Value) {
    if ui.button(crate::localization::text(label)).clicked() {
        run(app, id, params);
        ui.close();
    }
}

/// A line of text in a menu, run on Return.
fn name_field(ui: &mut Ui, key: Id, label: &str, current: &str) -> Option<String> {
    let label = crate::localization::text(label);
    let mut text = ui.data(|d| d.get_temp::<String>(key)).unwrap_or_else(|| current.to_string());
    let shown = ui.label(label);
    let resp = ui.add(egui::TextEdit::singleline(&mut text).desired_width(140.0).char_limit(100)).labelled_by(shown.id);
    let entered = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    if entered {
        ui.data_mut(|d| d.remove::<String>(key));
        return Some(text).filter(|t| !t.trim().is_empty() && t != current);
    }
    ui.data_mut(|d| d.insert_temp(key, text));
    None
}

fn folder_menu(app: &mut SoundApp, ui: &mut Ui, inst: &Instance, folder: &Folder) {
    let clip = inst.parts.first().map_or(0, |c| c.0);
    let shown = open(app.engine.session(), inst);
    if ui.selectable_label(shown, crate::localization::text("Show Takes")).clicked() {
        run(app, "take.open", json!({"clip": clip}));
        ui.close();
    }
    let editing = ui.data(|d| d.get_temp::<bool>(edit_key(inst.folder))).unwrap_or(false);
    if ui.selectable_label(editing, crate::localization::text("Edit Takes (move and trim)")).clicked() {
        ui.data_mut(|d| d.insert_temp(edit_key(inst.folder), !editing));
        if !editing && !shown {
            run(app, "take.open", json!({"clip": clip, "value": true}));
        }
        ui.close();
    }
    ui.separator();
    for comp in &folder.comps {
        if ui.selectable_label(folder.comp == comp.name, &comp.name).clicked() {
            run(app, "comp.select", json!({"clip": clip, "name": comp.name}));
            ui.close();
        }
    }
    item(app, ui, "Save Comp", "comp.save", json!({"clip": clip}));
    if folder.comps.iter().any(|c| c.name == folder.comp) {
        let comp = folder.comp.clone();
        item(app, ui, "Duplicate Comp", "comp.duplicate", json!({"clip": clip, "name": comp}));
        item(app, ui, "Delete Comp", "comp.delete", json!({"clip": clip, "name": comp}));
        if let Some(to) = name_field(ui, Id::unique(("comp_name", inst.folder, &comp)), "Rename comp", &comp) {
            run(app, "comp.rename", json!({"clip": clip, "name": comp, "to": to}));
        }
    }
    ui.separator();
    item(app, ui, "Flatten", "take.flatten", json!({"clip": clip}));
    item(app, ui, "Flatten and Merge", "take.flatten_merge", json!({"clip": clip}));
    item(app, ui, "Send Comp to New Track", "take.to_track", json!({"clip": clip}));
    item(app, ui, "Unpack Takes to New Tracks", "take.unpack", json!({"clip": clip}));
    ui.separator();
    preferences(app, ui);
}

/// What recording over a region does, and how long the comp's crossfades are.
fn preferences(app: &mut SoundApp, ui: &mut Ui) {
    ui.menu_button(crate::localization::text("Take Recording"), |ui| {
        let Ok(now) = app.run("take.preferences", json!({})) else { return };
        let choices: [(&str, &str, &[(&str, &str)]); 2] = [
            ("audio", "Audio over a region", &[("auto", "Automatic"), ("folder", "Take folder"), ("playlists", "New playlist")]),
            (
                "midi",
                "MIDI over a region",
                &[("auto", "Automatic"), ("replace", "Replace"), ("folder", "Take folder"), ("merge", "Merge"), ("new_track", "New track")],
            ),
        ];
        for (key, title, options) in choices {
            ui.label(crate::localization::text(title));
            for (value, label) in options {
                if ui.radio(now[key] == *value, crate::localization::text(label)).clicked() {
                    run(app, "take.preferences", json!({ key: value }));
                }
            }
            ui.separator();
        }
        let mut ms = now["crossfade_ms"].as_f64().unwrap_or(takes::DEFAULT_CROSSFADE_MS);
        let title = ui.label(crate::localization::text("Comp crossfade (ms)"));
        let drag = ui.add(egui::DragValue::new(&mut ms).range(0.0..=takes::MAX_CROSSFADE_MS).speed(0.5)).labelled_by(title.id);
        if drag.changed() {
            run(app, "take.preferences", json!({"crossfade_ms": ms}));
        }
    });
}

/// Opens the take lanes of the folders among the selected regions, or else on the selected tracks; when all of
/// them are open, closes them.
pub(super) fn toggle_selected(app: &mut SoundApp) -> Result<Value, String> {
    let s = app.engine.session();
    let mut found: Vec<Instance> = s.edit.selected_clips.iter().filter_map(|c| takes::instance_of(s, *c)).collect();
    if found.is_empty() {
        found = s.edit.selected_tracks.iter().flat_map(|t| takes::instances(s, *t)).collect();
    }
    found.sort_by_key(|i| i.folder);
    found.dedup_by_key(|i| i.folder);
    if found.is_empty() {
        return Err(crate::localization::text("Select a take folder first").to_owned());
    }
    let value = found.iter().any(|i| !open(s, i));
    let clips: Vec<u64> = found.iter().filter_map(|i| i.parts.first().map(|c| c.0)).collect();
    for clip in clips {
        app.run("take.open", json!({"clip": clip, "value": value}))?;
    }
    Ok(json!({"open": value}))
}

/// The folder items of the region menu.
pub(super) fn region_items(app: &mut SoundApp, ui: &mut Ui) {
    let s = app.engine.session();
    let inst = s.edit.selected_clips.first().and_then(|c| takes::instance_of(s, *c));
    match inst.and_then(|i| takes::folder(s, i.folder).map(|f| (i, f))) {
        Some((inst, folder)) => {
            ui.menu_button(crate::localization::text("Take Folder"), |ui| folder_menu(app, ui, &inst, &folder));
        }
        None => {
            let can = s.edit.selected_clips.len() > 1;
            if ui.add_enabled(can, egui::Button::new(crate::localization::text("Pack Into Take Folder"))).clicked() {
                run(app, "take.pack", json!({}));
                ui.close();
            }
            preferences(app, ui);
        }
    }
}

fn header(app: &mut SoundApp, ui: &mut Ui, r: Rect, inst: &Instance, folder: &Folder, take: &Take) {
    let t = Tokens::current();
    let clip = inst.parts.first().map_or(0, |c| c.0);
    let y = r.center().y;
    ui.painter().rect_filled(Rect::from_min_max(pos2(r.min.x + 16.0, r.min.y + 4.0), pos2(r.min.x + 22.0, r.max.y - 4.0)), 2.0, rgb(take.colour));
    let right = r.max.x - 10.0;
    let mute = Rect::from_center_size(pos2(right - 10.0, y), vec2(20.0, 20.0));
    let name = crate::localized_format!("M, mute {take} of {folder}", take = take.name, folder = folder.name);
    if letter(ui, mute, "M", take.muted, false, t.mute, &name).clicked() {
        run(app, "take.mute", json!({"clip": clip, "take": take.id}));
    }
    let menu = Rect::from_min_max(pos2(r.min.x + 28.0, y - 10.0), pos2((mute.min.x - 8.0).min(r.min.x + 160.0), y + 10.0));
    if menu.width() < 30.0 {
        return;
    }
    let name = crate::localized_format!("{take}: menu of this take of {folder}", take = take.name, folder = folder.name);
    menu_box(ui, menu, Id::unique(("take_header", clip, take.id)), &take.name, &name, |ui| take_menu(app, ui, inst, take));
}

fn take_menu(app: &mut SoundApp, ui: &mut Ui, inst: &Instance, take: &Take) {
    let clip = inst.parts.first().map_or(0, |c| c.0);
    item(app, ui, "Use Whole Take", "comp.use", json!({"clip": clip, "take": take.id}));
    let selection = app.engine.session().edit.selection;
    if ui.add_enabled(!selection.is_empty(), egui::Button::new(crate::localization::text("Use Take for Selection"))).clicked() {
        run(app, "comp.set", json!({"clip": clip, "take": take.id, "from": selection.start, "to": selection.end}));
        ui.close();
    }
    item(app, ui, "Send Take to New Track", "take.to_track", json!({"clip": clip, "take": take.id}));
    item(app, ui, if take.muted { "Unmute Take" } else { "Mute Take" }, "take.mute", json!({"clip": clip, "take": take.id}));
    item(app, ui, "Delete Take", "take.delete", json!({"clip": clip, "take": take.id}));
    if let Some(name) = name_field(ui, Id::unique(("take_name", inst.folder, take.id)), "Rename take", &take.name) {
        run(app, "take.rename", json!({"clip": clip, "take": take.id, "name": name}));
    }
    ui.label(crate::localization::text("Colour"));
    ui.horizontal(|ui| {
        for (i, c) in takes::COLOURS.iter().enumerate() {
            let (r, resp) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::click());
            let name = crate::localized_format!("Take colour {number}", number = i + 1);
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, take.colour == *c, &name));
            ui.painter().rect_filled(r, 3.0, rgb(*c));
            if take.colour == *c {
                ui.painter().rect_stroke(r, 3.0, Stroke::new(2.0, Tokens::current().text), StrokeKind::Inside);
            }
            crate::widgets::show_focus(ui.painter(), r, &resp);
            if resp.clicked() {
                run(app, "take.color", json!({"clip": clip, "take": take.id, "color": c}));
            }
        }
    });
}

/// What a drag on a take lane is doing, from where it was pressed.
#[derive(Debug, Clone, Copy)]
enum Drag {
    Swipe { from: Samples },
    Edge { at: Samples },
    Move { from: Samples },
    Trim { start: bool },
}

fn lane(app: &mut SoundApp, ui: &mut Ui, (s, track): (&Session, &Track), tl: Rect, area: Rect, inst: &Instance, take: &Take) {
    let t = Tokens::current();
    let (x0, x1) = (x_of(s, tl, inst.range.start), x_of(s, tl, inst.range.end));
    let r = Rect::from_min_max(pos2(x0.max(area.min.x), area.min.y), pos2(x1.min(area.max.x), area.max.y));
    if !r.is_positive() {
        return;
    }
    let painter = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
    let clips: Vec<Clip> = take
        .clips
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let mut clip = c.clip.clone();
            // An id no real region has, so none of the selection's or a drag's looks reach it.
            clip.id = ClipId(u64::MAX - i as u64);
            clip.start = inst.origin.saturating_add(c.rel);
            clip.name.clone_from(&take.name);
            clip.color = Some(take.colour);
            clip.muted = take.muted;
            clip.extensions.clear();
            clip
        })
        .collect();
    draw_loose(app, &painter, s, track, &clips, tl, area);
    // The parts of the take that play are lit and outlined; the rest is veiled.
    let segments: Vec<Segment> = takes::segments(s, inst).into_iter().filter(|g| g.take == take.id).collect();
    let span_x = |from: Samples, to: Samples| (x_of(s, tl, inst.origin.saturating_add(from)), x_of(s, tl, inst.origin.saturating_add(to)));
    let veil = t.playlist_lane.gamma_multiply(0.6);
    let mut quiet_from = r.min.x;
    for g in &segments {
        let (a, b) = span_x(g.from, g.to);
        painter.rect_filled(Rect::from_x_y_ranges(quiet_from..=a.max(quiet_from), area.y_range()), 0.0, veil);
        quiet_from = b.max(quiet_from);
    }
    painter.rect_filled(Rect::from_x_y_ranges(quiet_from..=r.max.x.max(quiet_from), area.y_range()), 0.0, veil);
    for g in &segments {
        let (a, b) = span_x(g.from, g.to);
        let on = Rect::from_x_y_ranges(a..=b, area.y_range()).shrink(1.0);
        painter.rect_stroke(on, 3.0, Stroke::new(2.0, t.text), StrokeKind::Inside);
    }

    let folder_clip = inst.parts.first().map_or(0, |c| c.0);
    let id = Id::unique(("take_lane", inst.folder, inst.piece, inst.origin, take.id));
    let resp = ui.interact(r, id, Sense::click_and_drag());
    let used: Samples = segments.iter().map(|g| g.to - g.from).sum();
    let length = (inst.range.end - inst.range.start).max(1);
    let name = crate::localized_format!(
        "{take}, {percent}% in use; press Return to use all of it",
        take = take.name,
        percent = (used.saturating_mul(100) + length / 2) / length
    );
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, used > 0, &name));
    crate::widgets::show_focus(ui.painter(), r, &resp);

    let editing = ui.data(|d| d.get_temp::<bool>(edit_key(inst.folder))).unwrap_or(false);
    let fine = ui.input(|i| i.modifiers.command || i.modifiers.ctrl);
    let at = |x: f32| snap_to(s, sample_at(s, tl, x), fine).clamp(inst.range.start, inst.range.end);
    let near = |x: f32, sample: Samples| (x_of(s, tl, sample) - x).abs() <= GRAB;
    let take_span = clips.iter().map(|c| c.start).min().zip(clips.iter().map(Clip::end).max());
    // What a press at `x` would take hold of.
    let grip = |x: f32| {
        if editing {
            return match take_span {
                Some((a, _)) if near(x, a) => Drag::Trim { start: true },
                Some((_, b)) if near(x, b) => Drag::Trim { start: false },
                _ => Drag::Move { from: at(x) },
            };
        }
        let edges = segments.iter().flat_map(|g| [g.from, g.to]).map(|rel| inst.origin.saturating_add(rel));
        let edge = edges.filter(|e| near(x, *e)).min_by_key(|e| e.abs_diff(sample_at(s, tl, x)));
        match edge {
            Some(at) => Drag::Edge { at },
            None => Drag::Swipe { from: at(x) },
        }
    };
    if let Some(p) = resp.hover_pos() {
        ui.ctx().set_cursor_icon(match grip(p.x) {
            Drag::Swipe { .. } => CursorIcon::Crosshair,
            Drag::Move { .. } => CursorIcon::Grab,
            Drag::Edge { .. } | Drag::Trim { .. } => CursorIcon::ResizeHorizontal,
        });
    }
    if resp.drag_started()
        && let Some(p) = ui.input(|i| i.pointer.press_origin())
    {
        ui.data_mut(|d| d.insert_temp(id, grip(p.x)));
    }
    let drag = ui.data(|d| d.get_temp::<Drag>(id));
    let pointer = resp.interact_pointer_pos();
    if let (Some(drag), Some(p)) = (drag, pointer) {
        let now = at(p.x);
        let line = |x: f32| painter.vline(x, area.y_range(), Stroke::new(2.0, t.accent));
        match drag {
            Drag::Swipe { from } => {
                let (a, b) = (x_of(s, tl, from.min(now)), x_of(s, tl, from.max(now)));
                painter.rect(
                    Rect::from_x_y_ranges(a..=b, area.y_range()),
                    0.0,
                    t.accent.gamma_multiply(0.3),
                    Stroke::new(1.0, t.accent),
                    StrokeKind::Inside,
                );
            }
            Drag::Edge { .. } | Drag::Trim { .. } => {
                line(x_of(s, tl, now));
            }
            Drag::Move { from } => {
                if let Some((a, b)) = take_span {
                    let by = now - from;
                    line(x_of(s, tl, a.saturating_add(by)));
                    line(x_of(s, tl, b.saturating_add(by)));
                }
            }
        }
        painter.text(pos2(p.x + 8.0, area.min.y + 8.0), Align2::LEFT_CENTER, &take.name, crate::theme::bold(10.0), t.text);
    }
    if resp.drag_stopped() {
        ui.data_mut(|d| d.remove::<Drag>(id));
        if let (Some(drag), Some(p)) = (drag, pointer) {
            let to = at(p.x);
            match drag {
                Drag::Swipe { from } if from != to => {
                    run(app, "comp.set", json!({"clip": folder_clip, "take": take.id, "from": from.min(to), "to": from.max(to)}));
                }
                Drag::Edge { at } if at != to => run(app, "comp.move_edge", json!({"clip": folder_clip, "at": at, "to": to})),
                Drag::Move { from } if from != to => run(app, "take.move", json!({"clip": folder_clip, "take": take.id, "by": to - from})),
                Drag::Trim { start } => {
                    // A trim may pull the take out past the folder's ends.
                    let to = snap_to(s, sample_at(s, tl, p.x), fine).max(0);
                    let key = if start { "start" } else { "end" };
                    run(app, "take.trim", json!({"clip": folder_clip, "take": take.id, key: to}));
                }
                _ => {}
            }
        }
    } else if resp.clicked() && !editing {
        let selection = s.edit.selection;
        if ui.input(|i| i.modifiers.shift) && !selection.is_empty() {
            run(app, "comp.set", json!({"clip": folder_clip, "take": take.id, "from": selection.start, "to": selection.end}));
        } else {
            run(app, "comp.use", json!({"clip": folder_clip, "take": take.id}));
        }
    }
    resp.context_menu(|ui| take_menu(app, ui, inst, take));
}
