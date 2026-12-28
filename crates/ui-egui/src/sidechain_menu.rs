//! The side chain menu of a plugin window, and "Duck From" in a track's menu. Both act only through
//! `plugin.sidechain.set` and `track.duck_from`.

use crate::SoundApp;
use egui::Ui;
use serde_json::{Value, json};
use soundcraft_engine::cmd::sidechain::{SourceChoice, key_support, source_choices, source_value};
use soundcraft_model::{Insert, InsertKey, KeySource, Session, TrackId, TrackKind};

/// The key's name as the menu button shows it.
fn source_name(s: &Session, source: &KeySource) -> Option<String> {
    match source {
        KeySource::Track(id) => s.track(*id).map(|t| t.name.clone()),
        KeySource::Bus(id) => s.busses.iter().find(|b| b.id == *id).map(|b| b.name.clone()),
        KeySource::Input(name) => Some(name.clone()),
    }
}

/// The "Side Chain" row of the window of the insert in `slot`. Nothing for a built-in plugin that
/// has no key input; a hosted plugin that can't be keyed says why.
pub(crate) fn row(app: &mut SoundApp, ui: &mut Ui, track: TrackId, slot: usize, ins: &Insert) -> bool {
    let support = key_support(ins);
    let hosted = soundcraft_mix::is_third_party(&ins.plugin);
    if support.is_err() && !hosted {
        return false;
    }
    let key = ins.sidechain.clone().unwrap_or_default();
    let current = key.source.as_ref().and_then(|src| source_name(app.engine.session(), src));
    let none = crate::localization::text("None");
    let label = crate::localized_format!("Side Chain: {source}", source = current.as_deref().unwrap_or(none));
    let mut open = false;
    ui.horizontal(|ui| match support {
        Err(why) => {
            let why = crate::localization::text(why);
            ui.add_enabled(false, egui::Button::new(&label)).on_disabled_hover_text(why);
            ui.label(egui::RichText::new(why).color(crate::theme::Tokens::current().text_dim));
        }
        Ok(()) => {
            let menu = crate::widgets::menu_with_a_field(ui, &label, |ui| items(app, ui, track, slot, &key, hosted));
            open = menu.inner.is_some();
            ui.ctx().accesskit_node_builder(menu.response.id, |node| {
                node.set_has_popup(egui::accesskit::HasPopup::Menu);
                node.set_expanded(open);
            });
        }
    });
    open
}

fn set(app: &mut SoundApp, track: TrackId, slot: usize, mut change: Value) {
    change["track"] = json!(track.0);
    change["slot"] = json!(slot);
    if let Err(e) = app.run("plugin.sidechain.set", change) {
        app.ui.say(crate::localization::error_text(&e));
    }
}

fn items(app: &mut SoundApp, ui: &mut Ui, track: TrackId, slot: usize, key: &InsertKey, hosted: bool) {
    let choices = source_choices(app.engine.session(), track);
    egui::ScrollArea::vertical().max_height((ui.ctx().content_rect().height() - 220.0).clamp(120.0, 460.0)).show(ui, |ui| {
        if ui.radio(key.source.is_none(), crate::localization::text("None")).clicked() {
            set(app, track, slot, json!({"source": "none"}));
        }
        for (heading, of) in [
            (crate::localization::text("Tracks"), (|s| matches!(s, KeySource::Track(_))) as fn(&KeySource) -> bool),
            (crate::localization::text("Buses"), |s| matches!(s, KeySource::Bus(_))),
            (crate::localization::text("Inputs"), |s| matches!(s, KeySource::Input(_))),
        ] {
            let group: Vec<&SourceChoice> = choices.iter().filter(|c| of(&c.source)).collect();
            if group.is_empty() {
                continue;
            }
            ui.menu_button(heading, |ui| {
                egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                    for c in group {
                        let chosen = key.source.as_ref() == Some(&c.source);
                        let item = ui.add_enabled(!c.loops, egui::RadioButton::new(chosen, &c.name));
                        let item = item.on_disabled_hover_text(crate::localization::text("Would create a feedback loop"));
                        if item.clicked() {
                            set(app, track, slot, json!({"source": source_value(&c.source)}));
                        }
                    }
                });
            });
        }
    });
    // Where a track is tapped only matters for a track.
    if matches!(key.source, Some(KeySource::Track(_))) {
        ui.separator();
        ui.label(crate::localization::text("Tap"));
        for (post, text) in [(false, crate::localization::text("Before the fader")), (true, crate::localization::text("After the fader"))] {
            if ui.radio(key.post_fader == post, text).clicked() {
                set(app, track, slot, json!({"tap": if post { "post" } else { "pre" }}));
            }
        }
    }
    if !hosted {
        ui.separator();
        ui.label(crate::localization::text("Key filter"));
        filter(app, ui, (track, slot), "hpf", crate::localization::text("High-pass"), key.hpf_hz, 100.0);
        filter(app, ui, (track, slot), "lpf", crate::localization::text("Low-pass"), key.lpf_hz, 5_000.0);
        let mut listen = key.listen;
        if ui.checkbox(&mut listen, crate::localization::text("Listen to the key")).changed() {
            set(app, track, slot, json!({"listen": listen}));
        }
    }
}

/// An on/off filter with its corner frequency. A drag writes once, when it ends.
fn filter(app: &mut SoundApp, ui: &mut Ui, at: (TrackId, usize), field: &str, name: &str, value: Option<f32>, start: f32) {
    ui.horizontal(|ui| {
        let mut on = value.is_some();
        if ui.checkbox(&mut on, name).changed() {
            set(app, at.0, at.1, json!({ field: if on { Some(start) } else { None } }));
        }
        let id = ui.scope_id().with(field);
        let mut hz = ui.data(|d| d.get_temp::<f32>(id)).unwrap_or(value.unwrap_or(start));
        let drag = ui.add_enabled(value.is_some(), egui::DragValue::new(&mut hz).range(20.0..=20_000.0).speed(5.0).suffix(" Hz"));
        drag.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, value.is_some(), name));
        if drag.dragged() {
            ui.data_mut(|d| d.insert_temp(id, hz));
        } else if drag.drag_stopped() || drag.changed() {
            ui.data_mut(|d| d.remove::<f32>(id));
            set(app, at.0, at.1, json!({ field: hz }));
        }
    });
}

/// "Duck From" in the menu of `track`: a compressor keyed from the chosen track or bus.
pub(crate) fn duck_menu(app: &mut SoundApp, ui: &mut Ui, track: TrackId) {
    let s = app.engine.session();
    if s.track(track).is_none_or(|t| matches!(t.kind, TrackKind::Vca | TrackKind::Folder)) {
        return;
    }
    ui.menu_button(crate::localization::text("Duck From"), |ui| {
        let choices: Vec<SourceChoice> =
            source_choices(app.engine.session(), track).into_iter().filter(|c| !matches!(c.source, KeySource::Input(_))).collect();
        if choices.is_empty() {
            ui.label(crate::localization::text("No other track or bus to duck from"));
        }
        egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
            for c in &choices {
                let item = ui.add_enabled(!c.loops, egui::Button::new(&c.name));
                let item = item.on_disabled_hover_text(crate::localization::text("Would create a feedback loop"));
                if item.clicked() {
                    if let Err(e) = app.run("track.duck_from", json!({"track": track.0, "source": source_value(&c.source)})) {
                        app.ui.say(crate::localization::error_text(&e));
                    }
                    ui.close();
                }
            }
        });
    });
}
