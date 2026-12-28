//! The roll's local menu row, its inspector and its tool menu.

use super::{Edited, SCALE_NAMES, note_command, on_targets, regions, transpose};
use crate::SoundApp;
use crate::studio::controls::menu_button;
use crate::studio::editors::{Others, QUANTIZE_GRIDS, RollTool, Snap, ZOOM_X, ZOOM_Y};
use crate::theme::Tokens;
use crate::widgets::show_focus;
use egui::{Align2, Color32, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use serde_json::json;
use soundcraft_model::ClipContent;

const ROOTS: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];

fn text(source: &'static str) -> &'static str {
    // The catalogs are keyed by these English strings.
    crate::localization::text(source)
}

fn run(app: &mut SoundApp, id: &str, params: serde_json::Value) {
    if let Err(e) = app.run(id, params) {
        app.ui.say(e);
    }
}

/// An item of a local menu, with its key.
pub(super) fn item(ui: &mut Ui, enabled: bool, label: &'static str, key: &str) -> bool {
    let clicked = ui.add_enabled(enabled, egui::Button::new(text(label)).shortcut_text(key)).clicked();
    if clicked {
        ui.close();
    }
    clicked
}

fn chord(ui: &Ui, mac: &str, other: &str) -> String {
    if ui.ctx().os() == egui::os::OperatingSystem::Mac { mac.to_owned() } else { other.to_owned() }
}

/// The paste position: the playhead inside the clip, in ticks from its start.
fn paste_tick(app: &SoundApp, clip: &Edited) -> i64 {
    let s = app.engine.session();
    let Some((_, c)) = s.find_clip(clip.id) else { return 0 };
    let tick = |at| s.tempo.samples_to_ticks(at, s.sample_rate);
    (tick(app.position()) - tick(c.start)).max(0)
}

pub(super) fn edit_menu(app: &mut SoundApp, ui: &mut Ui, clip: Option<&Edited>) {
    let some = !app.midi.selected.is_empty() && clip.is_some();
    if item(ui, true, "Undo", &chord(ui, "⌘Z", "Ctrl+Z")) {
        run(app, "edit.undo", json!({}));
    }
    if item(ui, true, "Redo", &chord(ui, "⇧⌘Z", "Ctrl+Shift+Z")) {
        run(app, "edit.redo", json!({}));
    }
    ui.separator();
    let Some(clip) = clip else { return };
    let chosen = json!({"clip": clip.id.0, "indices": app.midi.selected});
    if item(ui, some, "Cut Notes", &chord(ui, "⌘X", "Ctrl+X")) {
        note_command(app, "midi.notes_cut", chosen.clone());
        regions::clear(app);
    }
    if item(ui, some, "Copy Notes", &chord(ui, "⌘C", "Ctrl+C")) {
        run(app, "midi.notes_copy", chosen.clone());
    }
    if item(ui, !app.engine.note_clipboard.is_empty(), "Paste Notes at Playhead", &chord(ui, "⌘V", "Ctrl+V")) {
        let at = paste_tick(app, clip);
        note_command(app, "midi.notes_paste", json!({"clip": clip.id.0, "at_ticks": at}));
    }
    if item(ui, some, "Duplicate Notes", &chord(ui, "⌘D", "Ctrl+D")) {
        note_command(app, "midi.notes_duplicate", chosen.clone());
    }
    let any = regions::any_selected(app);
    if item(ui, any, "Delete Notes", &chord(ui, "⌫", "Backspace")) {
        super::delete_selected(app);
    }
    if item(ui, any, "Mute Notes On/Off", "M") {
        super::mute_selected(app);
    }
    if item(ui, !clip.notes.is_empty(), "Split Notes at Playhead", &chord(ui, "⌘T", "Ctrl+T")) {
        super::split_at_playhead(app);
    }
    ui.separator();
    if item(ui, !clip.notes.is_empty(), "Select All Notes", &chord(ui, "⌘A", "Ctrl+A")) {
        regions::select_where(app, clip, 0, false, |_, _| true);
    }
}

pub(super) fn functions_menu(app: &mut SoundApp, ui: &mut Ui, clip: Option<&Edited>) {
    let Some(clip) = clip else { return };
    let any = !clip.notes.is_empty();
    let some = regions::any_selected(app);
    if item(ui, any, "Quantize Timing", "Q") {
        super::quantize(app);
    }
    if item(ui, any, "Quantize to Scale", "") {
        super::scale_quantize(app);
    }
    ui.separator();
    // The arrows and the option mark are only in Apple's fonts, so other systems spell the keys out.
    for (label, by, mac, other) in [
        ("Transpose Up a Semitone", 1, "⌥↑", "Alt+Up"),
        ("Transpose Down a Semitone", -1, "⌥↓", "Alt+Down"),
        ("Transpose Up an Octave", 12, "⇧⌥↑", "Shift+Alt+Up"),
        ("Transpose Down an Octave", -12, "⇧⌥↓", "Shift+Alt+Down"),
    ] {
        if item(ui, some, label, &chord(ui, mac, other)) {
            transpose(app, by);
        }
    }
    ui.separator();
    if item(ui, any, "Note Legato", "") {
        on_targets(app, "midi.notes_legato", json!({}));
    }
    if item(ui, any, "Note Legato, Cutting Overlaps", "") {
        on_targets(app, "midi.notes_legato", json!({"force": true}));
    }
    if item(ui, some, "Glue Notes", "") {
        regions::command(app, "midi.notes_glue", json!({}));
    }
    if item(ui, any, "Fix Overlapping Notes", "") {
        on_targets(app, "midi.notes_fix_overlaps", json!({}));
        regions::clear(app);
    }
    ui.separator();
    let on = super::step_input_on(app);
    if item(ui, true, if on { "Turn Step Input Off" } else { "Step Input" }, "") {
        run(app, "studio.roll", json!({"step_input": !on}));
    }
    if item(ui, true, "Musical Typing", &chord(ui, "⌘K", "Ctrl+K")) {
        run(app, "studio.musical_typing", json!({}));
    }
}

fn view_menu(app: &mut SoundApp, ui: &mut Ui) {
    let ed = &app.ui.studio.editor;
    let (inspector, lane_open, lane, drums, others) = (ed.inspector, ed.lane_open, ed.lane, ed.drum_view, ed.others);
    let chord_tones = ed.chord_tones;
    let names = soundcraft_engine::cmd::midi_editor_note_names(app.engine.session());
    let toggle = |ui: &mut Ui, on: bool, label: &'static str| {
        let clicked = ui.selectable_label(on, text(label)).clicked();
        if clicked {
            ui.close();
        }
        clicked
    };
    if toggle(ui, inspector, "Inspector") {
        run(app, "studio.roll", json!({"inspector": !inspector}));
    }
    if toggle(ui, lane_open, "Controller Lane") {
        run(app, "studio.roll", json!({"lane_open": !lane_open}));
    }
    if toggle(ui, names, "Note Names") {
        run(app, "midi.editor_note_names", json!({}));
    }
    if toggle(ui, chord_tones, "Chord Tones") {
        run(app, "studio.roll", json!({"chord_tones": !chord_tones}));
    }
    if toggle(ui, drums, "Drum View") {
        run(app, "studio.roll", json!({"drum_view": !drums}));
    }
    ui.separator();
    for other in Others::ALL {
        if toggle(ui, others == other, other.label()) {
            run(app, "studio.roll", json!({"others": other.id()}));
        }
    }
    ui.separator();
    for other in crate::studio::editors::Lane::ALL {
        if toggle(ui, lane_open && lane == other, other.label()) {
            run(app, "studio.roll", json!({"lane": other.id()}));
        }
    }
}

/// A tool's mark: the shared ones, and our own for the rest.
fn tool_icon(p: &egui::Painter, r: Rect, tool: RollTool, c: Color32) {
    let at = |x: f32, y: f32| pos2(r.min.x + r.width() * x, r.min.y + r.height() * y);
    let s = Stroke::new(1.5, c);
    let line = |a, b| {
        p.line_segment([a, b], s);
    };
    match tool {
        RollTool::Pointer => crate::icons::draw(p, r, "arrow", c),
        RollTool::Pencil => crate::icons::draw(p, r, "pencil", c),
        RollTool::Eraser => crate::icons::draw(p, r, "eraser", c),
        RollTool::Scissors => {
            line(at(0.2, 0.15), at(0.68, 0.68));
            line(at(0.8, 0.15), at(0.32, 0.68));
            p.circle_stroke(at(0.24, 0.78), r.width() * 0.12, s);
            p.circle_stroke(at(0.76, 0.78), r.width() * 0.12, s);
        }
        RollTool::Glue => {
            // A tube over the two pieces it joins.
            line(at(0.35, 0.18), at(0.65, 0.18));
            line(at(0.35, 0.18), at(0.45, 0.55));
            line(at(0.65, 0.18), at(0.55, 0.55));
            p.rect_stroke(Rect::from_min_max(at(0.1, 0.66), at(0.45, 0.86)), 1.0, s, StrokeKind::Middle);
            p.rect_stroke(Rect::from_min_max(at(0.55, 0.66), at(0.9, 0.86)), 1.0, s, StrokeKind::Middle);
        }
        RollTool::Velocity => {
            for (x, top) in [(0.25, 0.55), (0.5, 0.15), (0.75, 0.38)] {
                line(at(x, 0.85), at(x, top));
                p.circle_filled(at(x, top), r.width() * 0.08, c);
            }
        }
        RollTool::Mute => {
            p.circle_stroke(at(0.5, 0.5), r.width() * 0.32, s);
            line(at(0.27, 0.73), at(0.73, 0.27));
        }
        RollTool::Brush => {
            // A row of notes under a slanted handle.
            line(at(0.85, 0.08), at(0.5, 0.5));
            for x in [0.08, 0.4, 0.72] {
                p.rect_filled(Rect::from_min_max(at(x, 0.68), at(x + 0.22, 0.88)), 1.0, c);
            }
        }
        RollTool::TimeRange => {
            for x in [0.2, 0.8] {
                line(at(x, 0.1), at(x, 0.9));
            }
            line(at(0.32, 0.5), at(0.68, 0.5));
        }
    }
}

/// A tool menu's button, showing the tool in force.
fn tool_button(app: &mut SoundApp, ui: &mut Ui, alternate: bool) {
    let t = Tokens::current();
    let ed = &app.ui.studio.editor;
    let now = if alternate { ed.command_tool } else { ed.tool };
    let what = if alternate { "Command-click tool" } else { "Left-click tool" };
    let name = crate::localized_format!("{what}: {tool}", what = text(what), tool = text(now.label()));
    let (r, resp) = ui.allocate_exact_size(vec2(38.0, 19.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
    ui.painter().rect(r, 4.0, if resp.hovered() { t.button_hi } else { t.button }, Stroke::new(1.0, t.button_border), StrokeKind::Inside);
    tool_icon(ui.painter(), Rect::from_center_size(pos2(r.min.x + 13.0, r.center().y), vec2(14.0, 14.0)), now, t.text);
    crate::edit_window::arrow(ui.painter(), pos2(r.max.x - 8.0, r.center().y), true, t.text_dim);
    show_focus(ui.painter(), r, &resp);
    if resp.clicked() {
        let open = app.ui.studio.editor.run.tool_menu;
        app.ui.studio.editor.run.tool_menu = open.is_none_or(|m| m.1 != alternate).then_some((pos2(r.min.x, r.max.y + 2.0), alternate));
    }
    resp.on_hover_text(name);
}

/// The open tool menu. Its keys are read with the roll's (`take_key`).
pub(super) fn tool_popup(app: &mut SoundApp, ui: &mut Ui) {
    let t = Tokens::current();
    let Some((at, alternate)) = app.ui.studio.editor.run.tool_menu else { return };
    let ed = &app.ui.studio.editor;
    let now = if alternate { ed.command_tool } else { ed.tool };
    let mut picked = None;
    let area =
        egui::Area::new(egui::Id::unique("studio_roll_tools")).order(egui::Order::Foreground).fixed_pos(at).constrain(true).show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_width(170.0);
                ui.spacing_mut().item_spacing.y = 2.0;
                for tool in RollTool::ALL {
                    let (r, resp) = ui.allocate_exact_size(vec2(170.0, 22.0), Sense::click());
                    let on = tool == now;
                    let name = text(tool.label());
                    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, name));
                    if on || resp.hovered() {
                        ui.painter().rect_filled(r, 4.0, if on { t.accent } else { t.button_hi });
                    }
                    let ink = if on { t.ink_on(t.accent) } else { t.text };
                    tool_icon(ui.painter(), Rect::from_center_size(pos2(r.min.x + 13.0, r.center().y), vec2(14.0, 14.0)), tool, ink);
                    ui.painter().text(pos2(r.min.x + 28.0, r.center().y), Align2::LEFT_CENTER, text(tool.label()), crate::theme::regular(12.0), ink);
                    ui.painter().text(
                        pos2(r.max.x - 8.0, r.center().y),
                        Align2::RIGHT_CENTER,
                        tool.letter().name(),
                        crate::theme::regular(11.0),
                        ink,
                    );
                    show_focus(ui.painter(), r, &resp);
                    if resp.clicked() {
                        picked = Some(tool);
                    }
                }
            });
        });
    let outside = ui.input(|i| i.pointer.any_pressed() && i.pointer.press_origin().is_some_and(|p| !area.response.rect.contains(p)));
    if let Some(tool) = picked {
        let which = if alternate { "command_tool" } else { "tool" };
        run(app, "studio.roll", json!({which: tool.id()}));
    }
    if picked.is_some() || outside {
        app.ui.studio.editor.run.tool_menu = None;
    }
}

pub(super) fn menu_row(app: &mut SoundApp, ui: &mut Ui, r: Rect, clip: Option<&Edited>) {
    let t = Tokens::current();
    ui.painter().rect_filled(r, 0.0, t.studio.menu_row);
    ui.painter().hline(r.x_range(), r.max.y - 0.5, Stroke::new(1.0, t.border));
    let inner = r.shrink2(vec2(6.0, 3.0));
    let mut left = ui.new_child(egui::UiBuilder::new().id_salt("roll_menu").max_rect(inner).layout(egui::Layout::left_to_right(egui::Align::Center)));
    left.set_clip_rect(r);
    left.spacing_mut().item_spacing.x = 3.0;
    let shown = app.ui.studio.editor.inspector;
    let (at, _) = left.allocate_exact_size(vec2(24.0, 19.0), Sense::hover());
    let resp = left.interact(at, left.scope_id().with("roll_inspector"), Sense::click());
    let name = text("Piano roll inspector");
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, shown, name));
    if shown || resp.hovered() {
        left.painter().rect_filled(at, 4.0, if shown { t.accent } else { t.button });
    }
    crate::studio::icons::draw(
        left.painter(),
        at.shrink(3.0),
        crate::studio::icons::Icon::Inspector,
        if shown { t.ink_on(t.accent) } else { t.text },
    );
    show_focus(left.painter(), at, &resp);
    if resp.on_hover_text(name).clicked() {
        run(app, "studio.roll", json!({"inspector": !shown}));
    }
    left.add_space(3.0);
    menu_button(&mut left, text("Edit"), text("Edit menu of the piano roll"), |ui| edit_menu(app, ui, clip));
    menu_button(&mut left, text("Functions"), text("Functions menu of the piano roll"), |ui| functions_menu(app, ui, clip));
    menu_button(&mut left, text("View"), text("View menu of the piano roll"), |ui| view_menu(app, ui));
    left.add_space(8.0);
    tool_button(app, &mut left, false);
    tool_button(app, &mut left, true);
    left.add_space(8.0);
    let snap = app.ui.studio.editor.snap;
    let label = crate::localized_format!("Snap: {value}", value = text(snap.label()));
    menu_button(&mut left, &label, &label, |ui| {
        for other in Snap::ALL {
            if ui.selectable_label(other == snap, text(other.label())).clicked() {
                run(app, "studio.roll", json!({"snap": other.id()}));
                ui.close();
            }
        }
    });
    step_buttons(app, &mut left);
    let taken = left.min_rect().max.x;

    let mut right = ui.new_child(
        egui::UiBuilder::new().id_salt("roll_zoom").max_rect(inner.with_min_x(taken + 6.0)).layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    right.set_clip_rect(r.with_min_x(taken + 6.0));
    zoom_sliders(app, &mut right);
    let room = right.min_rect().min.x;

    // What the pointer is over.
    if let Some((pitch, tick)) = app.ui.studio.editor.run.pointer {
        let say = super::grid::describe(app.engine.session(), tick, pitch);
        let area = r.with_min_x(taken + 14.0).with_max_x((room - 10.0).max(taken + 14.0));
        ui.painter().with_clip_rect(area).text(pos2(area.min.x, r.center().y), Align2::LEFT_CENTER, say, crate::theme::mono(11.0), t.text_dim);
    }
}

/// Step input's switch and, while it is on, how long its steps are.
fn step_buttons(app: &mut SoundApp, ui: &mut Ui) {
    let t = Tokens::current();
    let on = super::step_input_on(app);
    let label = egui::RichText::new(text("Step Input")).font(crate::theme::regular(11.5)).color(if on { t.ink_on(t.rec) } else { t.text });
    let button = egui::Button::new(label).fill(if on { t.rec } else { t.button }).min_size(vec2(0.0, 19.0));
    let resp = ui.add(button);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, text("Step Input")));
    let hint = text("Write what you play at the playhead, step by step. Right is a rest, Left goes back, Backspace takes the last step back.");
    if resp.on_hover_text(hint).clicked() {
        run(app, "studio.roll", json!({"step_input": !on}));
    }
    if !on {
        return;
    }
    let now = app.ui.studio.editor.step_length.clone();
    let name = crate::localized_format!("Step length: {value}", value = now);
    menu_button(ui, &now, &name, |ui| {
        for value in QUANTIZE_GRIDS {
            if ui.selectable_label(value == now, value).clicked() {
                run(app, "studio.roll", json!({"step_length": value}));
                ui.close();
            }
        }
    });
}

fn zoom_sliders(app: &mut SoundApp, ui: &mut Ui) {
    ui.spacing_mut().slider_width = 70.0;
    ui.spacing_mut().item_spacing.x = 4.0;
    let (x, y) = (app.ui.studio.editor.zoom_x, app.ui.studio.editor.zoom_y);
    let slider = |ui: &mut Ui, v: &mut f32, range: std::ops::RangeInclusive<f32>, log: bool, name: &'static str, icon: &str| {
        let name = text(name);
        let slider = egui::Slider::new(v, range).show_value(false).logarithmic(log);
        let resp = crate::widgets::add_slider(ui, slider).accessible_name(name).on_hover_text(name);
        let (r, _) = ui.allocate_exact_size(vec2(12.0, 14.0), Sense::hover());
        ui.painter().text(r.center(), Align2::CENTER_CENTER, icon, crate::theme::regular(12.0), Tokens::current().text_dim);
        resp.changed()
    };
    let mut across = x;
    if slider(ui, &mut across, ZOOM_X, true, "Piano roll horizontal zoom", "↔") {
        run(app, "studio.roll", json!({"zoom_x": across}));
    }
    let mut down = y;
    if slider(ui, &mut down, ZOOM_Y, false, "Piano roll vertical zoom", "↕") {
        run(app, "studio.roll", json!({"zoom_y": down}));
    }
}

/// A titled part of the inspector.
fn section(ui: &mut Ui, title: &'static str, body: impl FnOnce(&mut Ui)) {
    let t = Tokens::current();
    let w = ui.available_width();
    egui::Frame::NONE.fill(t.studio.card).inner_margin(egui::Margin::symmetric(8, 5)).show(ui, |ui| {
        ui.set_width(w - 16.0);
        ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
        let title = egui::RichText::new(text(title)).font(crate::theme::bold(11.5)).color(t.text);
        egui::CollapsingHeader::new(title).default_open(true).show_unindented(ui, body);
    });
    ui.add_space(1.0);
}

fn caption(ui: &mut Ui, label: &str) {
    ui.label(egui::RichText::new(label).font(crate::theme::regular(11.0)).color(Tokens::current().text_dim));
}

fn percent(app: &mut SoundApp, ui: &mut Ui, label: &'static str, key: &str, value: f32) {
    caption(ui, &format!("{}  {value:.0}%", text(label)));
    let mut v = value;
    ui.spacing_mut().slider_width = ui.available_width() - 4.0;
    if crate::widgets::add_slider(ui, egui::Slider::new(&mut v, 0.0..=100.0).show_value(false).integer()).accessible_name(text(label)).changed() {
        run(app, "studio.roll", json!({key: v}));
    }
}

fn combo(ui: &mut Ui, id: &str, name: &'static str, width: f32, selected: String, rows: impl FnOnce(&mut Ui)) {
    egui::ComboBox::from_id_salt(id).width(width).selected_text(selected).show_ui(ui, rows).response.accessible_name(text(name));
}

fn q_button(ui: &mut Ui, name: &'static str, enabled: bool) -> bool {
    let resp = ui.add_enabled(enabled, egui::Button::new("Q").min_size(vec2(26.0, 18.0)));
    let name = text(name);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, name));
    resp.on_hover_text(name).clicked()
}

pub(super) fn inspector(app: &mut SoundApp, ui: &mut Ui, r: Rect) {
    let t = Tokens::current();
    ui.painter().rect_filled(r, 0.0, t.panel_bg);
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt("roll_inspector").max_rect(r));
    child.set_clip_rect(r);
    child.spacing_mut().item_spacing.y = 0.0;
    egui::ScrollArea::vertical().id_salt("studio_roll_inspector").auto_shrink([false, false]).show(&mut child, |ui| {
        let Some(clip) = super::edited(app) else { return };
        let any = !clip.notes.is_empty();
        let region = app.engine.session().find_clip(clip.id).map_or(String::new(), |(_, c)| c.name.clone());
        let line = match app.midi.selected.len() {
            0 => crate::localized_format!("{region}: {n} notes", region = region, n = clip.notes.len()),
            n => crate::localized_format!("{region}: {n} selected", region = region, n = n),
        };
        egui::Frame::NONE.inner_margin(egui::Margin::symmetric(8, 4)).show(ui, |ui| {
            ui.add(egui::Label::new(egui::RichText::new(line).font(crate::theme::regular(11.0)).color(t.text_dim)).truncate());
        });
        let ed = &app.ui.studio.editor;
        let (grid, strength, swing, root, scale) = (ed.quantize_grid.clone(), ed.strength, ed.swing, ed.root, ed.scale.clone());
        section(ui, "Time Quantize", |ui| {
            ui.horizontal(|ui| {
                combo(ui, "roll_q_grid", "Time quantize value", 80.0, grid.clone(), |ui| {
                    for value in QUANTIZE_GRIDS {
                        if ui.selectable_label(grid == value, value).clicked() {
                            run(app, "studio.roll", json!({"quantize_grid": value}));
                        }
                    }
                });
                if q_button(ui, "Quantize timing", any) {
                    super::quantize(app);
                }
            });
            percent(app, ui, "Strength", "strength", strength);
            percent(app, ui, "Swing", "swing", swing);
        });
        section(ui, "Scale Quantize", |ui| {
            ui.horizontal(|ui| {
                let shown = ROOTS.get(usize::from(root)).copied().unwrap_or("C").to_owned();
                combo(ui, "roll_q_root", "Scale root", 40.0, shown, |ui| {
                    for (i, name) in ROOTS.into_iter().enumerate() {
                        if ui.selectable_label(usize::from(root) == i, name).clicked() {
                            run(app, "studio.roll", json!({"root": i}));
                        }
                    }
                });
                if q_button(ui, "Quantize to scale", any) {
                    super::scale_quantize(app);
                }
            });
            let shown = SCALE_NAMES.iter().find(|s| s.0 == scale).map_or("", |s| s.1);
            combo(ui, "roll_q_scale", "Scale", 130.0, text(shown).to_owned(), |ui| {
                for (id, name) in SCALE_NAMES {
                    if ui.selectable_label(scale == id, text(name)).clicked() {
                        run(app, "studio.roll", json!({"scale": id}));
                    }
                }
            });
        });
        section(ui, "Velocity", |ui| velocity(app, ui, &clip));
    });
}

/// The velocity of the selection: the slider shows its first note's and moves them all together, once on release.
fn velocity(app: &mut SoundApp, ui: &mut Ui, clip: &Edited) {
    let first = app.midi.selected.first().and_then(|&i| clip.notes.get(i)).map(|n| i64::from(n.velocity));
    let Some(first) = first else {
        caption(ui, text("Select notes to set their velocity."));
        return;
    };
    let id = ui.scope_id().with("roll_velocity");
    let mut value = ui.data(|d| d.get_temp::<i64>(id)).unwrap_or(first);
    caption(ui, &value.to_string());
    ui.spacing_mut().slider_width = ui.available_width() - 4.0;
    let resp = crate::widgets::add_slider(ui, egui::Slider::new(&mut value, 1..=127).show_value(false))
        .accessible_name(text("Velocity of the selected notes"));
    if resp.dragged() {
        ui.data_mut(|d| d.insert_temp(id, value));
        return;
    }
    ui.data_mut(|d| d.remove::<i64>(id));
    if (resp.changed() || resp.drag_stopped())
        && value != first
        && matches!(app.engine.session().find_clip(clip.id).map(|c| &c.1.content), Some(ClipContent::Midi { .. }))
    {
        regions::command(app, "midi.notes_velocity", json!({"add": value - first}));
        app.ui.studio.editor.run.velocity = Some(value.clamp(1, 127) as u8);
    }
}
