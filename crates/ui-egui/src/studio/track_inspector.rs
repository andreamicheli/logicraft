//! The inspector's Track section: icon, channel width, instrument, input, output and colour. An edit of the icon,
//! width, colour or Freeze goes to every selected track that can take it.

use super::inspector::{field, hint, section, shown};
use super::region_inspector::{common, palette_grid, swatch_button};
use super::{track_icons, value};
use crate::SoundApp;
use crate::theme::Tokens;
use crate::widgets::{SelectorLabels, selector_box_named};
use egui::{Sense, Stroke, StrokeKind, Ui, vec2};
use serde_json::{Value, json};
use soundcraft_engine::cmd::track_icon::TRACK_ICONS;
use soundcraft_model::{ChannelFormat, Session, Track, TrackKind};

pub(super) fn show(app: &mut SoundApp, ui: &mut Ui, s: &Session, track: Option<&Track>) {
    let text = crate::localization::text;
    let title = track.map_or_else(|| text("Track").to_owned(), |t| crate::localized_format!("Track: {name}", name = t.name));
    section(ui, &title, false, |ui| {
        let Some(track) = track else { return hint(ui, text("Select a track to see it here.")) };
        let selected: Vec<&Track> = s.edit.selected_tracks.iter().filter_map(|id| s.track(*id)).collect();
        let ids: Vec<u64> = selected.iter().map(|t| t.id.0).collect();
        field(ui, text("Icon"), |ui| icon(app, ui, track, &ids));
        field(ui, text("Color"), |ui| {
            let color = common(selected.iter().map(|t| t.color));
            let resp = swatch_button(ui, color, text("Track color"));
            egui::Popup::menu(&resp).show(|ui| {
                if let Some(color) = palette_grid(ui) {
                    let _ = app.run("track.color", json!({"tracks": ids, "color": color}));
                }
                if ui.button(text("Automatic color")).clicked() {
                    let _ = app.run("track.color", json!({"tracks": ids, "color": "default"}));
                }
            });
        });
        let audible = |t: &Track| matches!(t.kind, TrackKind::Audio | TrackKind::Aux | TrackKind::Instrument | TrackKind::Master);
        if audible(track) {
            field(ui, text("Channel"), |ui| {
                let widths: Vec<&Track> = selected.iter().copied().filter(|t| audible(t)).collect();
                let format = common(widths.iter().map(|t| t.format));
                // Only the two widths this pane offers; a surround track keeps its own until one is picked.
                let items = [("mono", text("Mono").to_owned()), ("stereo", text("Stereo").to_owned())];
                let w = ui.available_width();
                let current = format.map(|f| match f {
                    ChannelFormat::Mono => "mono",
                    ChannelFormat::Stereo => "stereo",
                    _ => "other",
                });
                if let Some(picked) = value::choose(ui, egui::Id::unique("track_channel"), text("Channel"), current, &items, w) {
                    let tracks: Vec<u64> = widths.iter().map(|t| t.id.0).collect();
                    let _ = app.run("track.change_width", json!({"tracks": tracks, "format": picked}));
                }
            });
        }
        if matches!(track.kind, TrackKind::Instrument | TrackKind::Midi) {
            field(ui, text("Instrument"), |ui| {
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
                let mut child = ui.new_child(egui::UiBuilder::new().id_salt(("inspector_instrument", track.id.0)).max_rect(r));
                if !crate::mix_window::instrument_row(app, &mut child, track, r) {
                    shown(ui, text("None").to_owned());
                }
            });
        }
        if track.kind.has_playlist() && crate::mix_window::has_input_selector(track.kind) {
            field(ui, text("Input"), |ui| route(app, ui, track, true));
        }
        if track.kind != TrackKind::Vca && track.kind != TrackKind::Folder {
            field(ui, text("Output"), |ui| route(app, ui, track, false));
        }
        let freezes = |t: &Track| matches!(t.kind, TrackKind::Audio | TrackKind::Instrument) || (t.kind == TrackKind::Midi && t.instrument.is_some());
        if freezes(track) {
            field(ui, text("Freeze"), |ui| {
                let freezable: Vec<&Track> = selected.iter().copied().filter(|t| freezes(t)).collect();
                let frozen = common(freezable.iter().map(|t| t.frozen));
                let caption = if frozen == Some(true) { text("Frozen: plug-ins unloaded") } else { text("Freeze track") };
                if let Some(value) = value::tri_check(ui, egui::Id::unique("inspector_freeze"), text("Freeze"), caption, frozen) {
                    let tracks: Vec<u64> = freezable.iter().map(|t| t.id.0).collect();
                    let _ = app.run("track.freeze", json!({"tracks": tracks, "value": value}));
                }
            });
        }
        if selected.len() > 1 {
            let more = selected.len() - 1;
            hint(ui, &crate::localized_format!("and {n} more selected", n = more));
        }
    });
}

fn route(app: &mut SoundApp, ui: &mut Ui, track: &Track, input: bool) {
    let t = Tokens::current();
    let name = if input { crate::mix_window::input_name(app, track) } else { crate::mix_window::output_name(app, &track.mixer.output) };
    let tip = crate::localization::text(if input { "Input" } else { "Output" });
    let said = if input { crate::localized_format!("Input for {}", track.name) } else { crate::localized_format!("Output for {}", track.name) };
    let width = ui.available_width();
    let resp = selector_box_named(ui, width, 18.0, &name, t.text, SelectorLabels { name: &said, value: &name, tooltip: tip });
    crate::mix_window::route_popup(app, &resp, track.id, input);
    crate::mix_window::path_context_menu(app, &resp, track.id, input);
}

/// The track's icon as a button that opens the chooser.
fn icon(app: &mut SoundApp, ui: &mut Ui, track: &Track, ids: &[u64]) {
    let t = Tokens::current();
    let text = crate::localization::text;
    let current = track_icons::chosen(track);
    let (r, resp) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::click());
    let said = crate::localized_format!(
        "{name}, {value}",
        name = text("Track icon"),
        value = current.map_or(text("Automatic"), |id| text(track_icons::label(id)))
    );
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), &said));
    ui.painter().rect(r, 6.0, t.studio.icon_plate, Stroke::new(1.0, t.border_light), StrokeKind::Inside);
    track_icons::draw_for(ui.painter(), r.shrink(5.0), track, crate::theme::rgb(track.color).lerp_to_gamma(t.text, 0.35));
    crate::widgets::show_focus(ui.painter(), r, &resp);
    let resp = resp.on_hover_text(text("Choose an icon"));
    egui::Popup::menu(&resp).show(|ui| {
        ui.set_width(7.0 * 34.0);
        ui.spacing_mut().item_spacing = vec2(2.0, 2.0);
        let mut pick = None;
        ui.horizontal_wrapped(|ui| {
            for id in TRACK_ICONS {
                let (r, resp) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::click());
                let name = text(track_icons::label(id));
                resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), current == Some(id), name));
                if current == Some(id) || resp.hovered() {
                    ui.painter().rect_filled(r, 4.0, t.button_hi);
                }
                track_icons::draw(ui.painter(), r.shrink(6.0), id, t.text);
                crate::widgets::show_focus(ui.painter(), r, &resp);
                if resp.on_hover_text(name).clicked() {
                    pick = Some(Value::from(id));
                }
            }
        });
        if ui.button(text("Automatic")).clicked() {
            pick = Some(Value::Null);
        }
        if let Some(icon) = pick {
            let _ = app.run("track.icon", json!({"tracks": ids, "icon": icon}));
            ui.close();
        }
    });
}
