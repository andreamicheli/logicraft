//! Quick Controls: a row of large knobs for the selected track, each driving parameters of its instrument and
//! effects. The assignments live in the engine (`controls.*`); a knob's menu chooses what it drives, its range and
//! its direction.

use super::value::{Change, Spec, drag_value, tri_check};
use crate::SoundApp;
use crate::knob::Knob;
use crate::theme::Tokens;
use crate::widgets::show_focus;
use egui::{Align2, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use serde_json::{Value, json};
use soundcraft_dsp::{ParamInfo, Taper, Unit};
use soundcraft_model::{Track, TrackId};

/// The width of one knob and its labels.
const CELL: f32 = 84.0;
/// The height of a group: its title, the knob, its name, value and menu button.
const GROUP_H: f32 = 140.0;
const PAD: f32 = 6.0;

/// A knob as `controls.get` describes it.
struct Dial {
    index: usize,
    name: String,
    group: String,
    value: Option<f32>,
    text: String,
    targets: Vec<Target>,
}

struct Target {
    slot: Value,
    plugin: String,
    param: String,
    name: String,
    min: f32,
    max: f32,
    invert: bool,
    available: bool,
}

fn str_of(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or_default().to_owned()
}

fn num_of(v: &Value, key: &str) -> Option<f32> {
    v.get(key).and_then(Value::as_f64).map(|x| x as f32)
}

fn read(v: &Value) -> Vec<Dial> {
    let list = |v: &Value, key: &str| v.get(key).and_then(Value::as_array).cloned().unwrap_or_default();
    list(v, "knobs")
        .iter()
        .enumerate()
        .map(|(index, k)| Dial {
            index,
            name: str_of(k, "name"),
            group: str_of(k, "group"),
            value: num_of(k, "value"),
            text: str_of(k, "text"),
            targets: list(k, "targets")
                .iter()
                .map(|x| Target {
                    slot: x.get("slot").cloned().unwrap_or(Value::Null),
                    plugin: str_of(x, "plugin"),
                    param: str_of(x, "param"),
                    name: str_of(x, "name"),
                    min: num_of(x, "min").unwrap_or(0.0),
                    max: num_of(x, "max").unwrap_or(1.0),
                    invert: x.get("invert").and_then(Value::as_bool).unwrap_or(false),
                    available: x.get("available").and_then(Value::as_bool).unwrap_or(false),
                })
                .collect(),
        })
        .collect()
}

fn run(app: &mut SoundApp, id: &str, params: Value) {
    if let Err(e) = app.run(id, params) {
        app.ui.say(e);
    }
}

pub(super) fn show(app: &mut SoundApp, ui: &mut Ui) {
    let text = crate::localization::text;
    let t = Tokens::current();
    let s = app.engine.session_arc();
    let area = ui.max_rect();
    let Some(track) = s.edit.selected_tracks.first().and_then(|id| s.track(*id)) else {
        let what = text("Select a track to see the knobs for its instrument and effects.");
        super::not_available(ui, area, super::icons::Icon::QuickControls, text("No track selected"), what);
        return;
    };
    // While playing, the knobs stand where the automation has them.
    let mut ask = json!({"track": track.id.0});
    if app.is_playing() {
        ask["at"] = json!(app.engine.transport.position);
        ui.ctx().request_repaint();
    }
    let reply = match app.engine.execute("controls.get", &ask) {
        Ok(v) => v,
        Err(e) => {
            ui.label(e.to_string());
            return;
        }
    };
    let custom = reply.get("custom").and_then(Value::as_bool).unwrap_or(false);
    let dials = read(&reply);
    egui::Frame::NONE.inner_margin(egui::Margin::symmetric(10, 4)).show(ui, |ui| {
        header(app, ui, track, custom, !dials.is_empty());
        if dials.is_empty() {
            ui.add_space(8.0);
            let hint = text("This track has no instrument or effects with knobs yet. Add one, then assign its parameters here.");
            ui.label(egui::RichText::new(hint).font(crate::theme::regular(12.0)).color(t.text_dim));
            return;
        }
        egui::ScrollArea::vertical().id_salt("quick_controls").auto_shrink([false, false]).show(ui, |ui| {
            groups(app, ui, track, &dials);
        });
    });
}

fn header(app: &mut SoundApp, ui: &mut Ui, track: &Track, custom: bool, any: bool) {
    let text = crate::localization::text;
    let t = Tokens::current();
    ui.horizontal(|ui| {
        let (dot, _) = ui.allocate_exact_size(vec2(10.0, 18.0), Sense::hover());
        let color = egui::Color32::from_rgb(track.color[0], track.color[1], track.color[2]);
        ui.painter().circle_filled(dot.center(), 4.5, color);
        ui.label(egui::RichText::new(&track.name).font(crate::theme::bold(12.0)).color(t.text));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let reset = ui.add_enabled(custom, egui::Button::new(text("Reset"))).on_hover_text(text("Back to the default knobs"));
            if reset.clicked() {
                run(app, "controls.reset", json!({"track": track.id.0}));
            }
            let has_plugin = track.instrument.is_some() || track.mixer.inserts.iter().any(Option::is_some);
            ui.add_enabled_ui(has_plugin, |ui| {
                ui.menu_button(text("Add Knob"), |ui| {
                    plugin_menu(ui, track, |slot, param| {
                        run(app, "controls.map", json!({"track": track.id.0, "slot": slot, "param": param}));
                    });
                });
            });
            if any && custom {
                ui.label(egui::RichText::new(text("Custom")).font(crate::theme::regular(11.0)).color(t.text_dim));
            }
        });
    });
}

/// The track's plugins, each with its parameters; `pick` is given the slot and the parameter chosen.
fn plugin_menu(ui: &mut Ui, track: &Track, mut pick: impl FnMut(Value, &'static str)) {
    let inserts = track.mixer.inserts.iter().enumerate().filter_map(|(i, x)| Some((json!(i), x.as_ref()?)));
    let plugins = track.instrument.iter().map(|i| (json!("instrument"), i)).chain(inserts);
    for (slot, insert) in plugins {
        let Some(info) = crate::mix_window::plugin_info(&insert.plugin) else { continue };
        ui.menu_button(info.name, |ui| {
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                for p in info.params.iter().filter(|p| p.automatable) {
                    if ui.button(p.name).clicked() {
                        pick(slot.clone(), p.id);
                        ui.close();
                    }
                }
            });
        });
    }
}

/// Knobs that share a group sit in one framed box; boxes wrap, and a box wider than the pane splits.
fn groups(app: &mut SoundApp, ui: &mut Ui, track: &Track, dials: &[Dial]) {
    let cols = (((ui.available_width() - 2.0 * PAD) / CELL).floor() as usize).max(1);
    ui.with_layout(egui::Layout::left_to_right(egui::Align::Min).with_main_wrap(true), |ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        for group in dials.chunk_by(|a, b| a.group == b.group) {
            for part in group.chunks(cols) {
                let (r, _) = ui.allocate_exact_size(vec2(CELL * part.len() as f32 + 2.0 * PAD, GROUP_H), Sense::hover());
                if !ui.is_rect_visible(r) {
                    continue;
                }
                let t = Tokens::current();
                ui.painter().rect(r, 6.0, t.studio.card, Stroke::new(1.0, t.border), StrokeKind::Inside);
                let title = part.first().map_or("", |d| d.group.as_str());
                ui.painter().with_clip_rect(r.shrink(2.0)).text(
                    pos2(r.min.x + PAD + 2.0, r.min.y + 11.0),
                    Align2::LEFT_CENTER,
                    crate::localization::text(title),
                    crate::theme::bold(10.5),
                    t.text_dim,
                );
                for (i, d) in part.iter().enumerate() {
                    let x = r.min.x + PAD + CELL * i as f32;
                    let cell = Rect::from_min_size(pos2(x, r.min.y + 20.0), vec2(CELL, GROUP_H - 22.0));
                    ui.push_id(("quick_knob", track.id.0, d.index), |ui| dial(app, ui, track, d, cell));
                }
            }
        }
    });
}

fn dial(app: &mut SoundApp, ui: &mut Ui, track: &Track, d: &Dial, cell: Rect) {
    let t = Tokens::current();
    let text = crate::localization::text;
    // Where the person holds the knob, kept while the parameter reads back what that position set: a stepped
    // parameter would otherwise round a slow drag away.
    let held_id = egui::Id::unique(("quick_held", track.id.0, d.index));
    let engine = d.value.unwrap_or(0.0);
    let held = ui.ctx().data(|m| m.get_temp::<(f32, Option<f32>)>(held_id));
    let mut value = match held {
        Some((at, None)) => {
            ui.ctx().data_mut(|m| m.insert_temp(held_id, (at, Some(engine))));
            at
        }
        Some((at, Some(back))) if (back - engine).abs() < 1e-4 => at,
        _ => engine,
    };
    let info = ParamInfo {
        id: "quick",
        name: "quick",
        min: 0.0,
        max: 1.0,
        default: 0.5,
        unit: Unit::None,
        taper: Taper::Linear,
        choices: &[],
        automatable: false,
    };
    let name = if d.value.is_some() {
        crate::localized_format!("{name} on {track}, {value}", name = d.name, track = track.name, value = d.text)
    } else {
        crate::localized_format!("{name} on {track}, not available", name = d.name, track = track.name)
    };
    let center = pos2(cell.center().x, cell.min.y + 32.0);
    let knob = Knob::new(&info, &name, t.accent, 22.0).lit(d.value.is_some());
    let resp = knob.show(ui, center, &mut value);
    // A double click or an Alt-click returns the parameter to its own default rather than the middle of the travel.
    let alt = ui.input(|i| i.modifiers.alt);
    let reset = d.value.is_some() && (resp.double_clicked() || (alt && resp.clicked()));
    if reset {
        reset_to_default(app, track, d);
        ui.ctx().data_mut(|m| m.remove::<(f32, Option<f32>)>(held_id));
    } else if resp.changed() && d.value.is_some() {
        ui.ctx().data_mut(|m| m.insert_temp(held_id, (value, None::<f32>)));
        turn(app, track.id, d.index, value);
    }
    if resp.drag_stopped() || (resp.changed() && !resp.dragged()) {
        app.engine.end_merge();
    }
    resp.context_menu(|ui| knob_menu(app, ui, track, d));

    let ink = if d.value.is_some() { t.text } else { t.text_dim };
    let label = |ui: &Ui, y: f32, s: &str, font: egui::FontId, color: egui::Color32| {
        let clip = Rect::from_min_max(pos2(cell.min.x + 1.0, y - 8.0), pos2(cell.max.x - 1.0, y + 8.0));
        let galley = ui.painter().layout_no_wrap(s.to_owned(), font, color);
        let x = (cell.center().x - galley.size().x * 0.5).max(clip.min.x);
        ui.painter().with_clip_rect(clip).galley(pos2(x, y - galley.size().y * 0.5), galley, color);
    };
    label(ui, cell.min.y + 68.0, &d.name, crate::theme::regular(11.0), ink);
    let shown = if d.value.is_some() { d.text.as_str() } else { text("Not available") };
    label(ui, cell.min.y + 83.0, shown, crate::theme::bold(11.0), ink);

    let more = Rect::from_center_size(pos2(cell.center().x, cell.min.y + 102.0), vec2(30.0, 14.0));
    let button = ui.interact(more, ui.scope_id().with("more"), Sense::click());
    let said = crate::localized_format!("Assign {name}", name = d.name);
    button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), &said));
    let face = if button.hovered() { t.button_hi } else { t.button };
    ui.painter().rect(more, 3.0, face, Stroke::new(1.0, t.button_border), StrokeKind::Inside);
    for i in -1..=1 {
        ui.painter().circle_filled(pos2(more.center().x + 5.0 * i as f32, more.center().y), 1.4, t.text_on(face));
    }
    show_focus(ui.painter(), more, &button);
    let button = button.on_hover_text(text("Choose what this knob drives"));
    egui::Popup::menu(&button).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| knob_menu(app, ui, track, d));
}

/// Turns knob `index` of `track` to `at`, and shows the values in the plugins' own editors.
fn turn(app: &mut SoundApp, track: TrackId, index: usize, at: f32) {
    let params = json!({"track": track.0, "knob": index, "value": at});
    let reply = match app.engine.execute_merged("controls.set_value", &params, &format!("quick:{}:{index}", track.0)) {
        Ok(v) => v,
        Err(e) => {
            app.ui.say(e.to_string());
            return;
        }
    };
    tell_editors(app, track, &reply);
}

/// Shows what a knob changed in the plugins' own editors.
pub(super) fn tell_editors(app: &mut SoundApp, track: TrackId, reply: &Value) {
    for x in reply.get("applied").and_then(Value::as_array).into_iter().flatten() {
        let (param, value) = (str_of(x, "param"), num_of(x, "value").unwrap_or(0.0));
        match x.get("slot").and_then(Value::as_u64) {
            Some(slot) => {
                app.correct_editor(track, slot as usize, &param, value);
            }
            None => app.instrument_value_set(track),
        }
    }
}

/// Every parameter the knob drives goes back to the plugin's default, in one undo step.
fn reset_to_default(app: &mut SoundApp, track: &Track, d: &Dial) {
    let key = format!("quick_reset:{}:{}", track.id.0, d.index);
    for x in d.targets.iter().filter(|x| x.available) {
        let Some(default) = crate::mix_window::plugin_info(&x.plugin).and_then(|i| i.param(&x.param)).map(|p| p.default) else { continue };
        let params = json!({"track": track.id.0, "slot": x.slot, "param": x.param, "value": default});
        if let Err(e) = app.engine.execute_merged("mix.insert_param", &params, &key) {
            app.ui.say(e.to_string());
        }
    }
    app.engine.end_merge();
}

/// The knob's name, edited where it stands in the menu; Enter keeps it.
fn rename_row(app: &mut SoundApp, ui: &mut Ui, track: TrackId, d: &Dial) {
    let id = ui.scope_id().with(("rename", track.0, d.index));
    let mut name = ui.data(|m| m.get_temp::<String>(id)).unwrap_or_else(|| d.name.clone());
    let label = ui.label(crate::localization::text("Name"));
    let field = ui.add(egui::TextEdit::singleline(&mut name).desired_width(180.0)).labelled_by(label.id);
    if field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && name != d.name {
        run(app, "controls.rename", json!({"track": track.0, "knob": d.index, "name": name}));
        ui.data_mut(|m| m.remove::<String>(id));
    } else if field.has_focus() {
        ui.data_mut(|m| m.insert_temp(id, name));
    } else {
        ui.data_mut(|m| m.remove::<String>(id));
    }
}

/// What a knob drives: choose a parameter, add another, set each one's range and direction, or remove the knob.
fn knob_menu(app: &mut SoundApp, ui: &mut Ui, track: &Track, d: &Dial) {
    let text = crate::localization::text;
    let t = Tokens::current();
    ui.set_min_width(230.0);
    let assign = |app: &mut SoundApp, slot: Value, param: &str, replace: bool| {
        run(app, "controls.map", json!({"track": track.id.0, "knob": d.index, "slot": slot, "param": param, "replace": replace}));
    };
    if let Some(x) = d.targets.iter().find(|x| x.available)
        && ui.button(text("Open Plug-in Window")).clicked()
    {
        run(app, "window.plugin", json!({"track": track.id.0, "slot": x.slot}));
        ui.close();
    }
    rename_row(app, ui, track.id, d);
    super::hardware::items(app, ui, track.id, d.index);
    ui.separator();
    ui.menu_button(text("Assign Parameter"), |ui| plugin_menu(ui, track, |slot, param| assign(app, slot, param, true)));
    ui.menu_button(text("Add Another Parameter"), |ui| plugin_menu(ui, track, |slot, param| assign(app, slot, param, false)));
    for (i, x) in d.targets.iter().enumerate() {
        ui.separator();
        ui.label(egui::RichText::new(&x.name).font(crate::theme::bold(11.0)).color(if x.available { t.text } else { t.text_dim }));
        let Some(p) = crate::mix_window::plugin_info(&x.plugin).and_then(|info| info.param(&x.param)) else {
            ui.label(egui::RichText::new(text("The plugin is no longer on this track.")).font(crate::theme::regular(11.0)).color(t.text_dim));
            remove_target(app, ui, track, d, x);
            continue;
        };
        if x.available {
            range_row(app, ui, track, d, i, x, p);
        }
        remove_target(app, ui, track, d, x);
    }
    ui.separator();
    if ui.button(text("Remove Knob")).clicked() {
        run(app, "controls.unmap", json!({"track": track.id.0, "knob": d.index}));
        ui.close();
    }
}

fn remove_target(app: &mut SoundApp, ui: &mut Ui, track: &Track, d: &Dial, x: &Target) {
    if ui.button(crate::localized_format!("Stop Driving {name}", name = x.name)).clicked() {
        run(app, "controls.unmap", json!({"track": track.id.0, "knob": d.index, "slot": x.slot, "param": x.param}));
        ui.close();
    }
}

/// The range a knob's travel covers on one parameter, and whether it runs backwards.
fn range_row(app: &mut SoundApp, ui: &mut Ui, track: &Track, d: &Dial, i: usize, x: &Target, p: &ParamInfo) {
    let text = crate::localization::text;
    let span = f64::from(p.max - p.min);
    let show = |v: f64| p.format(v as f32);
    let set = |app: &mut SoundApp, key: &str, v: Value| {
        let mut params =
            json!({"track": track.id.0, "knob": d.index, "slot": x.slot, "param": x.param, "min": x.min, "max": x.max, "invert": x.invert});
        params[key] = v;
        let step = format!("quick_range:{}:{}:{i}:{key}", track.id.0, d.index);
        if let Err(e) = app.engine.execute_merged("controls.map", &params, &step) {
            app.ui.say(e.to_string());
        }
    };
    ui.horizontal(|ui| {
        for (key, caption, now) in [("min", text("From"), x.min), ("max", text("To"), x.max)] {
            ui.label(caption);
            let spec = Spec {
                min: f64::from(p.min),
                max: f64::from(p.max),
                default: f64::from(if key == "min" { p.min } else { p.max }),
                per_point: span / 200.0,
                step: span / 1000.0,
                show: &show,
            };
            let name = crate::localized_format!("{caption} of {name}", caption = caption, name = x.name);
            match drag_value(ui, ui.scope_id().with((key, i)), &name, Some(f64::from(now)), 66.0, &spec) {
                Some(Change::Live(v) | Change::Set(v)) => set(app, key, json!(v)),
                Some(Change::Done) => app.engine.end_merge(),
                None => {}
            }
        }
    });
    let name = crate::localized_format!("Invert {name}", name = x.name);
    if let Some(invert) = tri_check(ui, ui.scope_id().with(("invert", i)), &name, text("Invert"), Some(x.invert)) {
        set(app, "invert", json!(invert));
        app.engine.end_merge();
    }
}
