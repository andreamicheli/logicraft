//! The row of a plugin window in the Studio layout: previous and next preset, undo and redo, copy and paste of the
//! settings, and a comparison with the settings the window opened with.

use crate::SoundApp;
use crate::localization::text;
use egui::{Id, Ui};
use serde_json::{Map, Value, json};
use soundcraft_dsp::PluginInfo;
use soundcraft_model::{Insert, TrackId};

type Params = Map<String, Value>;

/// What a window was opened with, and while comparing, what was set since.
#[derive(Clone)]
struct Compare {
    opened: Params,
    edited: Option<Params>,
    drawn: (egui::ViewportId, u64),
}

/// Every setting of `ins`, the ones it has not touched at their defaults.
fn settings(info: &PluginInfo, ins: &Insert) -> Params {
    let held: Params = ins.params.iter().map(|(k, v)| (k.clone(), json!(v))).collect();
    crate::panels::plugins::recallable(info, &held)
}

fn run(app: &mut SoundApp, id: &str, params: Value) {
    if let Err(e) = app.run(id, params) {
        app.ui.say(e);
    }
}

pub(crate) fn show(app: &mut SoundApp, ui: &mut Ui, track: TrackId, slot: &Value, info: &PluginInfo, ins: &Insert) {
    let now = settings(info, ins);
    let apply = |app: &mut SoundApp, params: &Params, preset: &str| {
        run(app, "mix.insert_params", json!({"track": track.0, "slot": slot, "params": params, "preset": preset}));
    };
    let id = Id::unique(("studio_plugin_bar", track.0, slot.to_string(), info.id));
    let pass = crate::widgets::menu_pass(ui.ctx());
    let held = ui.data(|d| d.get_temp::<Compare>(id)).filter(|c| crate::widgets::drawn_last_pass(ui.ctx(), c.drawn));
    let mut compare = held.unwrap_or_else(|| Compare { opened: now.clone(), edited: None, drawn: pass });
    compare.drawn = pass;
    ui.horizontal(|ui| {
        for (icon, label, by) in [("<", "Previous Preset", -1isize), (">", "Next Preset", 1)] {
            let resp = ui.button(icon).on_hover_text(text(label));
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), text(label)));
            if resp.clicked() {
                step(app, track, slot, info, ins, by);
            }
        }
        if ui.button(text("Undo")).clicked() {
            run(app, "edit.undo", json!({}));
        }
        if ui.button(text("Redo")).clicked() {
            run(app, "edit.redo", json!({}));
        }
        let clipboard = Id::unique("studio_plugin_setting");
        if ui.button(text("Copy")).clicked() {
            ui.data_mut(|d| d.insert_temp(clipboard, (info.id.to_owned(), now.clone())));
        }
        let copied = ui.data(|d| d.get_temp::<(String, Params)>(clipboard)).filter(|(plugin, _)| plugin == info.id);
        if ui.add_enabled(copied.is_some(), egui::Button::new(text("Paste"))).clicked()
            && let Some((_, params)) = copied
        {
            apply(app, &params, &ins.preset);
        }
        let comparing = compare.edited.is_some();
        let button = egui::Button::selectable(comparing, text("Compare"));
        if ui.add_enabled(comparing || now != compare.opened, button).on_hover_text(text("Hear the settings the window opened with")).clicked() {
            match compare.edited.take() {
                Some(edited) => apply(app, &edited, &ins.preset),
                None => {
                    compare.edited = Some(now.clone());
                    apply(app, &compare.opened, &ins.preset);
                }
            }
        }
    });
    ui.data_mut(|d| d.insert_temp(id, compare));
}

/// Loads the preset `by` places from the one in use: the factory default, then the saved ones by name.
fn step(app: &mut SoundApp, track: TrackId, slot: &Value, info: &PluginInfo, ins: &Insert, by: isize) {
    const FACTORY: &str = "<factory default>";
    let dir = crate::panels::plugins::preset_dir(app, info.id);
    let mut names = dir.as_deref().map(crate::panels::plugins::preset_names).unwrap_or_default();
    names.sort();
    names.insert(0, FACTORY.to_owned());
    let at = names.iter().position(|n| *n == ins.preset).unwrap_or(0);
    let next = (at as isize + by).rem_euclid(names.len() as isize) as usize;
    let Some(name) = names.get(next) else { return };
    let params = if name == FACTORY {
        Some(info.params.iter().map(|p| (p.id.to_string(), json!(p.default))).collect())
    } else {
        dir.as_deref()
            .and_then(|dir| crate::panels::plugins::preset_file(dir, name, false).ok())
            .and_then(|file| std::fs::read_to_string(file).ok())
            .and_then(|body| serde_json::from_str::<Value>(&body).ok())
            .and_then(|v| v.get("params").and_then(Value::as_object).map(|p| crate::panels::plugins::recallable(info, p)))
    };
    match params {
        Some(params) => run(app, "mix.insert_params", json!({"track": track.0, "slot": slot, "params": params, "preset": name})),
        None => app.ui.say(crate::localized_format!("Could not read the preset {name}", name = name)),
    }
}
