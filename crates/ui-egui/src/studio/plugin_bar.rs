//! The row of a plugin window in the Studio layout: previous and next preset, undo and redo, copy and paste of the
//! settings, and a comparison with the settings the window opened with.

use crate::SoundApp;
use crate::localization::text;
use egui::{Id, Ui};
use serde_json::{Map, Value, json};
use soundcraft_dsp::PluginInfo;
use soundcraft_model::{Insert, TrackId};

type Params = Map<String, Value>;

/// All that a plug-in is set to: its parameters, and a hosted one's own state.
#[derive(Clone, PartialEq)]
struct Setting {
    params: Params,
    state: Option<String>,
    preset: String,
}

/// What a window was opened with, and while comparing, what was set since.
#[derive(Clone)]
struct Compare {
    opened: Setting,
    edited: Option<Setting>,
    drawn: (egui::ViewportId, u64),
}

/// Every setting of `ins`, the ones it has not touched at their defaults.
fn setting(info: &PluginInfo, ins: &Insert) -> Setting {
    let held: Params = ins.params.iter().map(|(k, v)| (k.clone(), json!(v))).collect();
    Setting { params: crate::panels::plugins::recallable(info, &held), state: ins.state.clone(), preset: ins.preset.clone() }
}

fn run(app: &mut SoundApp, id: &str, params: Value) {
    if let Err(e) = app.run(id, params) {
        app.ui.say(e);
    }
}

/// The setting as the running plug-in has it now: a hosted one's state is read from it first.
fn read(app: &mut SoundApp, track: TrackId, slot: usize, info: &PluginInfo) -> Option<Setting> {
    if soundcraft_mix::is_third_party(info.id) {
        app.capture_plugin_states_of(&[(track, slot)], false);
    }
    let t = app.engine.session().track(track)?;
    let ins = if slot == soundcraft_mix::INSTRUMENT_SLOT { t.instrument.as_ref() } else { t.mixer.inserts.get(slot)?.as_ref() };
    Some(setting(info, ins?))
}

pub(crate) fn show(app: &mut SoundApp, ui: &mut Ui, track: TrackId, slot: usize, info: &PluginInfo, ins: &Insert) {
    let at = crate::plugin_windows::slot_value(slot);
    let now = setting(info, ins);
    let apply = |app: &mut SoundApp, to: &Setting| {
        let params = json!({"track": track.0, "slot": at, "plugin": info.id, "params": to.params, "state": to.state, "preset": to.preset});
        run(app, "strip.paste_plugin", params);
    };
    let id = Id::unique(("studio_plugin_bar", track.0, slot, info.id));
    let pass = crate::widgets::menu_pass(ui.ctx());
    let held = ui.data(|d| d.get_temp::<Compare>(id)).filter(|c| crate::widgets::drawn_last_pass(ui.ctx(), c.drawn));
    let mut compare =
        held.unwrap_or_else(|| Compare { opened: read(app, track, slot, info).unwrap_or_else(|| now.clone()), edited: None, drawn: pass });
    compare.drawn = pass;
    ui.horizontal(|ui| {
        for (icon, label, by) in [("<", "Previous Preset", -1isize), (">", "Next Preset", 1)] {
            let resp = ui.button(icon).on_hover_text(text(label));
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), text(label)));
            if resp.clicked() {
                step(app, track, &at, info, ins, by);
            }
        }
        if ui.button(text("Undo")).clicked() {
            run(app, "edit.undo", json!({}));
        }
        if ui.button(text("Redo")).clicked() {
            run(app, "edit.redo", json!({}));
        }
        let clipboard = Id::unique("studio_plugin_setting");
        if ui.button(text("Copy")).clicked()
            && let Some(copied) = read(app, track, slot, info)
        {
            ui.data_mut(|d| d.insert_temp(clipboard, (info.id.to_owned(), copied)));
        }
        let copied = ui.data(|d| d.get_temp::<(String, Setting)>(clipboard)).filter(|(plugin, _)| plugin == info.id);
        if ui.add_enabled(copied.is_some(), egui::Button::new(text("Paste"))).clicked()
            && let Some((_, copied)) = copied
        {
            apply(app, &copied);
        }
        let comparing = compare.edited.is_some();
        let button = egui::Button::selectable(comparing, text("Compare"));
        if ui.add_enabled(comparing || now != compare.opened, button).on_hover_text(text("Hear the settings the window opened with")).clicked() {
            match compare.edited.take() {
                Some(edited) => apply(app, &edited),
                None => {
                    compare.edited = read(app, track, slot, info);
                    apply(app, &compare.opened);
                }
            }
        }
    });
    if soundcraft_mix::is_third_party(info.id) && ins.state.is_none() {
        let note = text("This plug-in has given no state of its own: Copy and Compare carry its parameters only.");
        ui.label(egui::RichText::new(note).color(crate::theme::Tokens::current().text_dim));
    }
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
