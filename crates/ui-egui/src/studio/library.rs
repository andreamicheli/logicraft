//! The library pane: the factory and user patches, searched, filtered and marked as favorites,
//! loaded onto the selected track with a click, so they can be tried while the song plays. Up and
//! Down step to the next patch the track can take. Everything goes through the `patch.*` commands.

use super::state::Pane;
use super::value;
use crate::SoundApp;
use crate::theme::Tokens;
use crate::widgets::show_focus;
use egui::{Align2, Key, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use serde_json::{Value, json};
use std::sync::Arc;

/// How old the list may get before user files are read again, seconds.
const FRESH: f64 = 5.0;
/// The filter value that shows the favorites alone.
const FAVORITES: &str = "*favorites";

#[derive(Clone, Default)]
struct View {
    query: String,
    category: String,
    /// The save form's name and category, while it is open.
    saving: Option<(String, String)>,
    /// The patch being renamed, and the name typed.
    renaming: Option<(String, String)>,
    list: Option<(f64, Arc<Value>)>,
}

fn run(app: &mut SoundApp, id: &str, params: Value) -> Option<Value> {
    match app.run(id, params) {
        Ok(reply) => {
            if let Some(notes) = reply.get("notes").and_then(Value::as_array).filter(|n| !n.is_empty()) {
                let notes: Vec<&str> = notes.iter().filter_map(Value::as_str).collect();
                app.ui.say(notes.join("; "));
            }
            Some(reply)
        }
        Err(e) => {
            app.ui.say(e);
            None
        }
    }
}

pub(super) fn show(app: &mut SoundApp, ui: &mut Ui) {
    let area = super::pane_title(app, ui, Pane::Library);
    let key = egui::Id::unique("studio_library_view");
    let mut view: View = ui.data(|d| d.get_temp(key)).unwrap_or_default();
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt("studio_library").max_rect(area.shrink2(vec2(8.0, 6.0))));
    body(app, &mut child, &mut view);
    ui.data_mut(|d| d.insert_temp(key, view));
}

fn body(app: &mut SoundApp, ui: &mut Ui, view: &mut View) {
    let text = crate::localization::text;
    let t = Tokens::current();
    let now = ui.input(|i| i.time);
    let list = match &view.list {
        Some((at, list)) if now - at < FRESH => Arc::clone(list),
        _ => {
            let Some(list) = run(app, "patch.list", json!({})) else { return };
            let list = Arc::new(list);
            view.list = Some((now, Arc::clone(&list)));
            list
        }
    };
    let s = app.engine.session();
    let track = s.edit.selected_tracks.first().and_then(|id| s.track(*id)).map(|t| (t.id.0, t.name.clone()));
    let onto = match &track {
        Some((_, name)) => crate::localized_format!("Loads onto {track}", track = name),
        None => text("Loads onto a new track").to_owned(),
    };
    ui.label(egui::RichText::new(onto).font(crate::theme::regular(11.0)).color(t.text_dim));
    let search = egui::TextEdit::singleline(&mut view.query).hint_text(text("Search patches")).desired_width(f32::INFINITY);
    let resp = ui.add(search);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, ui.is_enabled(), text("Search patches")));

    let categories: Vec<&str> = list["categories"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let mut items = vec![("", text("All categories").to_owned()), (FAVORITES, text("Favorites").to_owned())];
    items.extend(categories.iter().map(|c| (*c, text(c).to_owned())));
    let width = ui.available_width();
    if let Some(picked) = value::choose(ui, egui::Id::unique("library_category"), text("Category"), Some(&view.category), &items, width) {
        view.category = picked.to_owned();
    }

    let can_save = list["can_save"].as_bool().unwrap_or(false);
    save_form(app, ui, view, track.as_ref().map(|t| t.0), can_save, &categories);
    ui.separator();

    let query = view.query.trim().to_lowercase();
    let patches = list["patches"].as_array().map(Vec::as_slice).unwrap_or_default();
    let favorites = view.category == FAVORITES;
    let wanted = |p: &Value, heading: &str| {
        p["category"].as_str().is_some_and(|c| c.eq_ignore_ascii_case(heading))
            && (!favorites || p["favorite"] == true)
            && (heading.to_lowercase().contains(&query) || p["name"].as_str().is_some_and(|n| n.to_lowercase().contains(&query)))
    };
    let shown: Vec<(&str, Vec<&Value>)> = categories
        .iter()
        .filter(|c| view.category.is_empty() || favorites || view.category == **c)
        .map(|c| (*c, patches.iter().filter(|p| wanted(p, c)).collect::<Vec<_>>()))
        .filter(|(_, rows)| !rows.is_empty())
        .collect();
    let track = track.map(|t| t.0);
    let stepped = step(app, ui, &shown, track);
    egui::ScrollArea::vertical().id_salt("studio_library_list").auto_shrink([false, false]).show(ui, |ui| {
        for (heading, rows) in &shown {
            ui.label(egui::RichText::new(text(heading)).font(crate::theme::bold(11.0)).color(t.text_dim));
            for patch in rows {
                row(app, ui, view, patch, track, stepped);
            }
            ui.add_space(4.0);
        }
        if shown.is_empty() {
            ui.label(egui::RichText::new(text("No patch matches.")).color(t.text_dim));
        }
    });
}

fn row_id(name: &str) -> egui::Id {
    egui::Id::unique(("studio_library_row", name))
}

/// Up or Down on a focused row loads the next patch the track can take, and returns its row.
fn step(app: &mut SoundApp, ui: &mut Ui, shown: &[(&str, Vec<&Value>)], track: Option<u64>) -> Option<egui::Id> {
    let rows: Vec<&Value> = shown.iter().flat_map(|(_, rows)| rows.iter().copied()).collect();
    let focused = ui.memory(|m| m.focused())?;
    let at = rows.iter().position(|p| row_id(p["name"].as_str().unwrap_or_default()) == focused)?;
    let filter = egui::EventFilter { vertical_arrows: true, ..Default::default() };
    ui.memory_mut(|m| m.set_focus_lock_filter(focused, filter));
    let down = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::ArrowDown));
    let up = !down && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::ArrowUp));
    if !down && !up {
        return None;
    }
    let takes = |p: &&&Value| track.is_none_or(|id| fits(app, id, p));
    let next = if down { rows.iter().skip(at + 1).find(takes) } else { rows.iter().take(at).rev().find(takes) }?;
    let name = next["name"].as_str()?;
    run(app, "patch.load", json!({"name": name, "track": track}));
    let id = row_id(name);
    ui.memory_mut(|m| m.request_focus(id));
    Some(id)
}

fn save_form(app: &mut SoundApp, ui: &mut Ui, view: &mut View, track: Option<u64>, can_save: bool, categories: &[&str]) {
    let text = crate::localization::text;
    let Some((mut name, mut category)) = view.saving.clone() else {
        let button = ui.add_enabled(can_save && track.is_some(), egui::Button::new(text("Save patch…")));
        let why = if can_save { text("Select a track to save its sound.") } else { text("There is no settings folder to keep patches in.") };
        if button.on_disabled_hover_text(why).clicked() {
            view.saving = Some((String::new(), categories.first().map(|c| (*c).to_owned()).unwrap_or_default()));
        }
        return;
    };
    let resp = ui.add(egui::TextEdit::singleline(&mut name).hint_text(text("Patch name")).desired_width(f32::INFINITY));
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, ui.is_enabled(), text("Patch name")));
    let items: Vec<(&str, String)> = categories.iter().map(|c| (*c, text(c).to_owned())).collect();
    let width = ui.available_width();
    if let Some(picked) = value::choose(ui, egui::Id::unique("library_save_category"), text("Category"), Some(&category), &items, width) {
        category = picked.to_owned();
    }
    let entered = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    let (mut save, mut cancel) = (entered, false);
    ui.horizontal(|ui| {
        save |= ui.add_enabled(!name.trim().is_empty(), egui::Button::new(text("Save"))).clicked();
        cancel = ui.button(text("Cancel")).clicked();
    });
    view.saving = Some((name.clone(), category.clone()));
    if save && run(app, "patch.save", json!({"name": name, "category": category, "track": track})).is_some() {
        view.saving = None;
        view.list = None;
    } else if cancel {
        view.saving = None;
    }
}

fn row(app: &mut SoundApp, ui: &mut Ui, view: &mut View, patch: &Value, track: Option<u64>, stepped: Option<egui::Id>) {
    let text = crate::localization::text;
    let t = Tokens::current();
    let name = patch["name"].as_str().unwrap_or_default();
    let user = patch["source"] == "user";
    if let Some((old, mut typed)) = view.renaming.clone()
        && old == name
    {
        let resp = ui.add(egui::TextEdit::singleline(&mut typed).desired_width(f32::INFINITY));
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, ui.is_enabled(), text("Patch name")));
        let escaped = ui.input(|i| i.key_pressed(Key::Escape));
        if resp.lost_focus() {
            view.renaming = None;
            if !escaped && typed.trim() != old && run(app, "patch.rename", json!({"name": old, "to": typed})).is_some() {
                view.list = None;
            }
        } else {
            resp.request_focus();
            view.renaming = Some((old, typed));
        }
        return;
    }
    let (whole, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
    let (r, star) = whole.split_left_right_at_x(whole.max.x - 20.0);
    let resp = ui.interact(r, row_id(name), Sense::click());
    if stepped == Some(resp.id) {
        resp.scroll_to_me(None);
    }
    favorite(app, ui, view, name, patch["favorite"] == true, star);
    let said = crate::localized_format!("{patch}, {kind}", patch = name, kind = kind_label(patch["kind"].as_str().unwrap_or_default()));
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), &said));
    if resp.hovered() || resp.has_focus() {
        ui.painter().rect(r, 3.0, t.slot_bg, Stroke::NONE, StrokeKind::Inside);
    }
    let p = ui.painter().with_clip_rect(r);
    p.text(pos2(r.min.x + 6.0, r.center().y), Align2::LEFT_CENTER, name, crate::theme::regular(12.0), t.text);
    let note = if user { text("User") } else { kind_label(patch["kind"].as_str().unwrap_or_default()) };
    p.text(pos2(r.max.x - 6.0, r.center().y), Align2::RIGHT_CENTER, note, crate::theme::regular(10.0), t.text_dim);
    show_focus(ui.painter(), r, &resp);
    if resp.clicked() {
        resp.request_focus();
        run(app, "patch.load", json!({"name": name, "track": track.filter(|id| fits(app, *id, patch))}));
    }
    resp.context_menu(|ui| {
        if ui.button(text("Load on a new track")).clicked() {
            run(app, "patch.load", json!({"name": name, "new": true}));
            ui.close();
        }
        if user {
            if ui.button(text("Rename…")).clicked() {
                view.renaming = Some((name.to_owned(), name.to_owned()));
                ui.close();
            }
            ui.menu_button(text("Delete"), |ui| {
                if ui.button(crate::localized_format!("Delete {patch} for good", patch = name)).clicked() {
                    if run(app, "patch.delete", json!({"name": name})).is_some() {
                        view.list = None;
                    }
                    ui.close();
                }
            });
        }
    });
}

/// The star at the end of a row.
fn favorite(app: &mut SoundApp, ui: &mut Ui, view: &mut View, name: &str, on: bool, r: egui::Rect) {
    let t = Tokens::current();
    let resp = ui.interact(r, row_id(name).with("favorite"), Sense::click());
    let said = crate::localized_format!("Favorite {patch}", patch = name);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), on, &said));
    let color = if on {
        t.accent
    } else if resp.hovered() {
        t.text
    } else {
        t.text_dim.gamma_multiply(0.5)
    };
    super::track_icons::draw(ui.painter(), r.shrink(4.0), "star", color);
    show_focus(ui.painter(), r, &resp);
    if resp.on_hover_text(crate::localization::text("Favorite")).clicked()
        && run(app, "patch.favorite", json!({"name": name, "value": !on})).is_some()
    {
        view.list = None;
    }
}

/// Whether the track can take `patch`; a selection that can't is left alone and a new track is made.
fn fits(app: &SoundApp, track: u64, patch: &Value) -> bool {
    use soundcraft_engine::cmd::patch::PatchKind;
    let kind = match patch["kind"].as_str() {
        Some("instrument") => PatchKind::Instrument,
        Some("audio") => PatchKind::Audio,
        Some("stack") => PatchKind::Stack,
        _ => PatchKind::Aux,
    };
    app.engine.session().track(soundcraft_model::TrackId(track)).is_some_and(|t| kind.fits(t.kind))
}

fn kind_label(kind: &str) -> &'static str {
    let text = crate::localization::text;
    match kind {
        "instrument" => text("Instrument"),
        "audio" => text("Effects"),
        "stack" => text("Stack"),
        _ => text("Bus"),
    }
}
