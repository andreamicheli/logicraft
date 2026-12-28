//! The mixer pane: the Studio channel strip for each channel, filtered by what is shown (the arrange's tracks or
//! all channels) and by type (`studio.mixer_filter`).

use super::strip::{self, Rows};
use crate::SoundApp;
use crate::theme::Tokens;
use egui::{Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use serde_json::json;
use soundcraft_model::{Session, Track, TrackId, TrackKind};

const BAR_H: f32 = 26.0;
const STRIP_W: f32 = 100.0;
const GAP: f32 = 3.0;

/// The type filters: the id `studio.mixer_filter` takes and the label.
pub(super) const KINDS: [(&str, &str); 6] =
    [("audio", "Audio"), ("instrument", "Inst"), ("midi", "MIDI"), ("aux", "Aux"), ("master", "Master"), ("other", "Other")];

fn kind_of(kind: TrackKind) -> &'static str {
    match kind {
        TrackKind::Audio => "audio",
        TrackKind::Instrument => "instrument",
        TrackKind::Midi => "midi",
        TrackKind::Aux => "aux",
        TrackKind::Master => "master",
        TrackKind::Vca | TrackKind::Folder | TrackKind::Video => "other",
    }
}

/// The channels the pane shows. "Tracks" is the arrange's tracks that hold regions; "All" adds the busses, the
/// master and the other channels.
pub(super) fn channels(app: &SoundApp, s: &Session) -> Vec<TrackId> {
    let st = &app.ui.studio;
    let wanted = |t: &&Track| {
        let listed = if st.mixer_all { crate::mix_window::in_mix(s, t) } else { crate::edit_window::in_edit_window(s, t) && t.kind.has_playlist() };
        listed && t.kind != TrackKind::Video && !st.mixer_hidden.iter().any(|k| k == kind_of(t.kind))
    };
    s.tracks.iter().filter(wanted).map(|t| t.id).collect()
}

/// A key of the filter bar.
fn toggle(ui: &mut Ui, text: &str, name: &str, on: bool) -> bool {
    let t = Tokens::current();
    let galley = ui.painter().layout_no_wrap(text.to_owned(), crate::theme::regular(11.0), t.text);
    let (r, resp) = ui.allocate_exact_size(vec2(galley.size().x + 16.0, 18.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), on, name));
    let fill = if on { t.accent } else { t.button };
    let fill = if resp.hovered() { crate::widgets::shade(fill, 0.08) } else { fill };
    ui.painter().rect(r, 4.0, fill, Stroke::new(1.0, t.button_border), StrokeKind::Inside);
    let ink = if on { t.ink_on(t.accent) } else { t.text };
    ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, text, crate::theme::regular(11.0), ink);
    crate::widgets::show_focus(ui.painter(), r, &resp);
    resp.on_hover_text(name).clicked()
}

fn filter_bar(app: &mut SoundApp, ui: &mut Ui) {
    let text = crate::localization::text;
    let (all, hidden) = (app.ui.studio.mixer_all, app.ui.studio.mixer_hidden.clone());
    let mut ask = None;
    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.add_space(8.0);
        if toggle(ui, text("Tracks"), text("Show the tracks"), !all) {
            ask = Some(json!({"all": false}));
        }
        if toggle(ui, text("All"), text("Show all channels"), all) {
            ask = Some(json!({"all": true}));
        }
        ui.add_space(12.0);
        for (id, label) in KINDS {
            let on = !hidden.iter().any(|k| k == id);
            let name = crate::localized_format!("Show {kind} channels", kind = text(label));
            if toggle(ui, text(label), &name, on) {
                ask = Some(json!({"kind": id, "value": !on}));
            }
        }
    });
    if let Some(params) = ask
        && let Err(e) = app.run("studio.mixer_filter", params)
    {
        app.ui.say(e);
    }
}

pub(super) fn show(app: &mut SoundApp, ui: &mut Ui) {
    let area = ui.max_rect();
    let (bar, body) = area.split_top_bottom_at_y(area.min.y + BAR_H);
    let t = Tokens::current();
    ui.painter().rect_filled(bar, 0.0, t.studio.menu_row);
    let mut bar_ui = ui.new_child(egui::UiBuilder::new().id_salt("mixer_filters").max_rect(bar));
    filter_bar(app, &mut bar_ui);
    ui.painter().rect_filled(body, 0.0, t.window_bg);
    let s = app.engine.session_arc();
    let ids = channels(app, &s);
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt("mixer_strips").max_rect(body));
    child.set_clip_rect(body);
    if ids.is_empty() {
        child.add_space(16.0);
        child.vertical_centered(|ui| ui.label(crate::localization::text("No channels to show")));
        return;
    }
    let rows = Rows::of(ids.iter().filter_map(|id| s.track(*id)));
    // A strip is as tall as the pane; its slots scroll. Only a pane too short for any strip scrolls the whole thing.
    let h = body.height().max(Rows::min_height() + 9.0);
    let scroll = egui::Id::unique("studio_mixer_slots");
    egui::ScrollArea::both().id_salt("studio_mixer").auto_shrink([false, false]).show(&mut child, |ui| {
        let width = ids.len() as f32 * (STRIP_W + GAP) + GAP;
        let (all, _) = ui.allocate_exact_size(vec2(width, h - 1.0), Sense::hover());
        // A long session draws the strips on screen only.
        let cull = ids.len() > 64;
        follow(ui, &ids, &s.edit.selected_tracks, all, h);
        for (i, id) in ids.iter().enumerate() {
            let r = Rect::from_min_size(pos2(all.min.x + GAP + i as f32 * (STRIP_W + GAP), all.min.y + 4.0), vec2(STRIP_W, h - 9.0));
            if cull && !ui.clip_rect().intersects(r) {
                continue;
            }
            let mut child = ui.new_child(egui::UiBuilder::new().id_salt(("mixer_strip", id.0)).max_rect(r));
            child.set_clip_rect(r.expand(1.0).intersect(ui.clip_rect()));
            strip::show(app, &mut child, *id, rows, scroll, r);
        }
    });
}

/// Scrolls to the selected track's strip when the selection moves to another track.
fn follow(ui: &mut Ui, ids: &[TrackId], selected: &[TrackId], all: Rect, h: f32) {
    let key = egui::Id::unique("studio_mixer_followed");
    let now = selected.first().copied();
    if ui.data(|d| d.get_temp::<Option<TrackId>>(key)) == Some(now) {
        return;
    }
    ui.data_mut(|d| d.insert_temp(key, now));
    if let Some(i) = now.and_then(|id| ids.iter().position(|x| *x == id)) {
        let r = Rect::from_min_size(pos2(all.min.x + i as f32 * (STRIP_W + GAP), all.min.y), vec2(STRIP_W + GAP * 2.0, h - 9.0));
        ui.scroll_to_rect(r, None);
    }
}
