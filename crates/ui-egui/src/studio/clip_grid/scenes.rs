//! The row under the cells: a trigger for each scene, and what acts on the whole grid.

use super::{icons, line, run};
use crate::SoundApp;
use crate::localization::text;
use crate::studio::icons::Icon;
use crate::theme::Tokens;
use crate::widgets::show_focus;
use egui::{Id, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use serde_json::json;
use soundcraft_engine::grid::Scene;
use soundcraft_mix::{Quantize, has_cells};
use soundcraft_model::Session;
use soundcraft_time::Samples;

/// The width of the button that adds a scene.
pub(super) const ADD_W: f32 = 32.0;

/// A scene's name, or its number.
pub(super) fn title(scenes: &[Scene], id: u64) -> String {
    let Some(at) = scenes.iter().position(|x| x.id == id) else { return String::new() };
    scenes.get(at).map(|x| x.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| (at + 1).to_string())
}

/// `foot` is the row from the headers' left edge on, with `cells` saying where the columns are.
pub(super) fn foot(app: &mut SoundApp, ui: &mut Ui, scenes: &[Scene], foot: Rect, cells: Rect) {
    let t = Tokens::current();
    // Under the lanes there is only their scrollbar.
    let r = foot.with_max_x(cells.max.x + super::SIDE_W);
    let beside = Rect::from_min_max(pos2(r.max.x, foot.min.y + 14.0), foot.max);
    ui.painter().rect_filled(beside, 0.0, t.panel_bg);
    ui.painter().rect_filled(r, 0.0, t.studio.menu_row);
    ui.painter().hline(r.x_range(), r.min.y + 0.5, Stroke::new(1.0, t.border));
    whole(app, ui, r.with_max_x(cells.min.x));
    let row = Rect::from_x_y_ranges(cells.x_range(), r.y_range());
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt("grid_scenes").max_rect(row));
    child.set_clip_rect(row.intersect(ui.clip_rect()));
    let x0 = cells.min.x - app.ui.studio.grid.scroll;
    for (i, scene) in scenes.iter().enumerate() {
        let at = Rect::from_min_size(pos2(x0 + i as f32 * super::CELL_W, row.min.y), vec2(super::CELL_W, row.height()));
        if at.max.x > row.min.x && at.min.x < row.max.x {
            trigger(app, &mut child, scenes, i, scene, at.shrink2(vec2(2.0, 5.0)));
        }
    }
    let at = Rect::from_min_size(pos2(x0 + scenes.len() as f32 * super::CELL_W + 4.0, row.center().y - 12.0), vec2(24.0, 24.0));
    if at.min.x < row.max.x && crate::studio::controls::flat_icon(&mut child, at, Icon::Plus, text("Add Scene")).clicked() {
        run(app, "grid.scene_add", json!({}));
    }
}

/// Under the headers: stop everything, and switch every track.
fn whole(app: &mut SoundApp, ui: &mut Ui, r: Rect) {
    let t = Tokens::current();
    let mut child = ui.new_child(
        egui::UiBuilder::new().id_salt("grid_whole").max_rect(r.shrink2(vec2(8.0, 5.0))).layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child.set_clip_rect(r.intersect(ui.clip_rect()));
    child.spacing_mut().item_spacing.x = 6.0;
    for (icon, label, id, params) in
        [(Icon::Stop, "Stop All", "grid.stop_all", json!({})), (Icon::TracksArea, "All to Regions", "grid.activate", json!({"plays": "regions"}))]
    {
        let label = text(label);
        let galley = child.painter().layout_no_wrap(label.to_owned(), crate::theme::regular(11.5), t.text);
        let (at, resp) = child.allocate_exact_size(vec2(galley.size().x + 32.0, 24.0), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
        let fill = if resp.hovered() { t.button_hi } else { t.button };
        child.painter().rect(at, 4.0, fill, Stroke::new(1.0, t.button_border), StrokeKind::Inside);
        icons::draw(child.painter(), Rect::from_center_size(pos2(at.min.x + 14.0, at.center().y), vec2(13.0, 13.0)), icon, t.text);
        child.painter().galley(pos2(at.min.x + 25.0, at.center().y - galley.size().y * 0.5), galley, t.text);
        show_focus(child.painter(), at, &resp);
        if resp.clicked() {
            run(app, id, params);
        }
    }
}

/// New scenes from what the tracks area plays: in the cycle, in what is selected there, or in a section.
fn from_song(app: &mut SoundApp, ui: &mut Ui, s: &Session, index: usize) {
    let mut item = |ui: &mut Ui, on: bool, label: &str, mut params: serde_json::Value| {
        if ui.add_enabled(on, egui::Button::new(label)).clicked() {
            params["index"] = json!(index);
            run(app, "grid.scene_from_range", params);
            ui.close();
        }
    };
    let cycle = crate::studio::cycle::range(s);
    let params = json!({"start": cycle.map(|r| r.start), "end": cycle.map(|r| r.end)});
    item(ui, cycle.is_some(), text("New Scene from the Cycle Range"), params);
    let chosen = !s.edit.selection.is_empty();
    item(ui, chosen, text("New Scene from the Selection"), json!({"from": "selection", "tracks": s.edit.selected_tracks}));
    let parts = soundcraft_engine::cmd::arrangement::parts(s);
    ui.add_enabled_ui(!parts.is_empty(), |ui| {
        ui.menu_button(text("New Scene from Section"), |ui| {
            for part in &parts {
                item(ui, true, &part.name, json!({"section": part.id}));
            }
        });
    });
}

/// The scene from the start of the bar at `at` on, for as long as its longest cell.
fn once(s: &Session, scene: u64, at: Samples) -> serde_json::Value {
    let tick = s.tempo.samples_to_ticks(at.max(0), s.sample_rate);
    let bar = s.tempo.bar_start_tick(s.tempo.bar_beat_at_tick(tick).bar);
    let long = s.tracks.iter().filter_map(|t| soundcraft_engine::grid::cell_in(t, scene)).map(|(_, cell)| cell.length).max().unwrap_or(0);
    let sample = |tick| s.tempo.tick_to_samples(tick, s.sample_rate);
    let launch = json!({"scene": scene, "quantize": "off"});
    json!({"start": sample(bar), "end": sample(bar.saturating_add(long)), "launches": [launch]})
}

fn trigger(app: &mut SoundApp, ui: &mut Ui, all: &[Scene], index: usize, scene: &Scene, r: Rect) {
    let t = Tokens::current();
    if let Some((_, name)) = app.ui.studio.grid.renaming.as_mut().filter(|(id, _)| *id == scene.id) {
        let field = egui::TextEdit::singleline(name).id(Id::unique("clip_grid_scene_name")).font(crate::theme::regular(11.5));
        let resp = crate::widgets::named_text_field(ui.put(r, field), text("Scene name"));
        let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
        if resp.lost_focus() {
            let typed = app.ui.studio.grid.renaming.take().map(|(_, name)| name).unwrap_or_default();
            if !escape && typed != scene.name {
                run(app, "grid.scene_rename", json!({"scene": scene.id, "name": typed}));
            }
        } else if !resp.has_focus() {
            resp.request_focus();
        }
        return;
    }
    let name = title(all, scene.id);
    // Lit while every cell of the scene plays, or waits to.
    let s = app.engine.session_arc();
    let mut states = s
        .tracks
        .iter()
        .filter(|t| has_cells(t.kind))
        .filter_map(|t| soundcraft_engine::grid::cell_in(t, scene.id).map(|(c, _)| (super::state(app, t.id), c.id)))
        .peekable();
    let filled = states.peek().is_some();
    let (mut plays, mut waits) = (filled, false);
    for (state, id) in states {
        plays &= state.playing == Some(id);
        waits |= state.queued == Some(id);
    }
    let resp = ui.interact(r, Id::unique(("clip_grid_scene", scene.id)), Sense::click());
    let said = crate::localized_format!("Start scene {scene}", scene = name);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, plays, &said));
    let lit = if waits { super::blink(ui) } else { plays };
    let fill = if lit {
        t.studio.play_on
    } else if resp.hovered() {
        t.button_hi
    } else {
        t.button
    };
    let ink = if lit { t.ink_on(t.studio.play_on) } else { t.text };
    ui.painter().rect(r, 4.0, fill, Stroke::new(1.0, t.button_border), StrokeKind::Inside);
    let icon = Rect::from_center_size(pos2(r.min.x + 13.0, r.center().y), vec2(12.0, 12.0));
    icons::draw(ui.painter(), icon, Icon::Play, if filled || lit { ink } else { t.text_dim });
    line(ui, r.with_min_x(r.min.x + 24.0).with_max_x(r.max.x - 4.0), &name, crate::theme::bold(11.5), ink);
    show_focus(ui.painter(), r, &resp);
    if resp.clicked() {
        run(app, "grid.launch_scene", json!({"scene": scene.id}));
    }
    let playhead = app.engine.transport.position;
    resp.context_menu(|ui| {
        let item = |app: &mut SoundApp, ui: &mut Ui, on: bool, label: &str, id: &str, params: serde_json::Value| {
            if ui.add_enabled(on, egui::Button::new(text(label))).clicked() {
                run(app, id, params);
                ui.close();
            }
        };
        let own = scene.quantize.as_deref();
        ui.menu_button(text("Quantize Start"), |ui| {
            let cells = [("cells", text("As Each Cell").to_owned())];
            let lines = Quantize::ALL.map(|(id, q)| (id, super::quantize_text(q, q)));
            for (id, label) in cells.into_iter().chain(lines) {
                if ui.selectable_label(own.unwrap_or("cells") == id, label).clicked() {
                    run(app, "grid.scene_set", json!({"scene": scene.id, "quantize": id}));
                    ui.close();
                }
            }
        });
        ui.separator();
        item(app, ui, true, "Duplicate Scene", "grid.scene_duplicate", json!({"scene": scene.id}));
        item(app, ui, true, "Insert Scene", "grid.scene_add", json!({"index": index}));
        item(app, ui, index > 0, "Move Scene Left", "grid.scene_move", json!({"scene": scene.id, "to": index.saturating_sub(1)}));
        item(app, ui, index + 1 < all.len(), "Move Scene Right", "grid.scene_move", json!({"scene": scene.id, "to": index + 1}));
        item(app, ui, all.len() > 1, "Delete Scene", "grid.scene_remove", json!({"scene": scene.id}));
        ui.separator();
        let plays = app.engine.session().tracks.iter().any(|t| super::state(app, t.id).playing.is_some());
        item(app, ui, plays, "Capture Playing Cells to a New Scene", "grid.scene_capture", json!({"index": index + 1}));
        super::menu::add_loops(app, ui, scene.id, None);
        item(app, ui, filled, "Copy Scene to the Tracks at the Playhead", "grid.perform", once(&s, scene.id, playhead));
        item(app, ui, filled, "Insert Scene into the Tracks at the Playhead", "grid.scene_to_tracks", json!({"scene": scene.id}));
        ui.separator();
        from_song(app, ui, &s, index + 1);
        ui.separator();
        super::pads::items(app, ui, (None, Some(scene.id)));
        ui.separator();
        if ui.button(text("Rename...")).clicked() {
            app.ui.studio.grid.renaming = Some((scene.id, scene.name.clone()));
            ui.close();
        }
    });
    resp.on_hover_text(said);
}
