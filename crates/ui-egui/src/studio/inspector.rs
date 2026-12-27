//! The inspector: the selected region, the selected track, and two channel strips, the track's own and the one its
//! output goes to.

use super::state::Pane;
use crate::SoundApp;
use crate::theme::Tokens;
use egui::{Align2, Rect, Stroke, Ui, pos2, vec2};
use serde_json::json;
use soundcraft_model::{Clip, Route, Session, Track, TrackId, TrackKind};

/// The least a channel strip is drawn at; a shorter pane scrolls.
const STRIP_H: f32 = 560.0;

pub(super) fn show(app: &mut SoundApp, ui: &mut Ui) {
    let area = super::pane_title(app, ui, Pane::Inspector);
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt("body").max_rect(area));
    child.set_clip_rect(area);
    child.spacing_mut().item_spacing.y = 0.0;
    let s = app.engine.session_arc();
    egui::ScrollArea::vertical().id_salt("studio_inspector").auto_shrink([false, false]).show(&mut child, |ui| {
        region(app, ui, &s);
        let track = s.edit.selected_tracks.first().and_then(|id| s.track(*id));
        track_section(app, ui, &s, track);
        let h = (area.max.y - ui.cursor().min.y).max(STRIP_H);
        strips(app, ui, &s, track, h);
    });
}

/// A titled section, open or closed by its title.
fn section(ui: &mut Ui, title: &str, body: impl FnOnce(&mut Ui)) {
    let t = Tokens::current();
    let w = ui.available_width();
    egui::Frame::NONE.fill(t.studio.card).inner_margin(egui::Margin::symmetric(8, 5)).show(ui, |ui| {
        ui.set_width(w - 16.0);
        ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
        egui::CollapsingHeader::new(egui::RichText::new(title).font(crate::theme::bold(11.5)).color(t.text)).default_open(true).show(ui, body);
    });
    let y = ui.cursor().min.y;
    ui.painter().hline(ui.max_rect().x_range(), y, Stroke::new(1.0, t.border));
    ui.add_space(1.0);
}

/// A row of a section: its caption, dim, and `value` at a column of its own.
pub(super) fn field(ui: &mut Ui, name: &str, value: impl FnOnce(&mut Ui)) {
    let t = Tokens::current();
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(62.0, 18.0), egui::Sense::hover());
        ui.painter().text(pos2(r.max.x, r.center().y), Align2::RIGHT_CENTER, name, crate::theme::regular(11.0), t.text_dim);
        value(ui);
    });
}

fn shown(ui: &mut Ui, text: String) {
    let t = Tokens::current();
    ui.add(egui::Label::new(egui::RichText::new(text).font(crate::theme::regular(11.5)).color(t.text)).truncate());
}

fn hint(ui: &mut Ui, text: &str) {
    ui.label(egui::RichText::new(text).font(crate::theme::regular(11.0)).color(Tokens::current().text_dim));
}

fn region(app: &mut SoundApp, ui: &mut Ui, s: &Session) {
    let text = crate::localization::text;
    let clips: Vec<&Clip> = s.edit.selected_clips.iter().filter_map(|id| s.find_clip(*id)).map(|(_, c)| c).collect();
    let title = match clips.as_slice() {
        [] => text("Region").to_owned(),
        [clip] => crate::localized_format!("Region: {name}", name = clip.name),
        many => crate::localized_format!("Region: {n} selected", n = many.len()),
    };
    section(ui, &title, |ui| {
        let Some(first) = clips.first() else { return hint(ui, text("Select a region to see it here.")) };
        let all = |same: fn(&Clip) -> bool| clips.iter().all(|c| same(c));
        field(ui, text("Mute"), |ui| {
            let mut muted = all(|c| c.muted);
            if crate::widgets::checkbox(ui, &mut muted, text("Muted")).changed() {
                let _ = app.run("edit.mute_clips", json!({"muted": muted}));
            }
        });
        field(ui, text("Loop"), |ui| {
            let mut looped = clips.iter().any(|c| c.loop_id.is_some());
            if crate::widgets::checkbox(ui, &mut looped, text("Looped")).changed()
                && let Err(e) = app.run("studio.loop_regions", json!({}))
            {
                app.ui.say(e);
            }
        });
        if !first.is_video() && first.source().is_some() {
            field(ui, text("Gain"), |ui| {
                let mut db = first.gain_db;
                let step = "studio_region_gain";
                let drag = egui::DragValue::new(&mut db).speed(0.1).range(-60.0..=36.0).max_decimals(1).suffix(" dB");
                let resp = ui.add(drag).accessible_name(text("Region gain"));
                if resp.changed() {
                    let _ = app.engine.execute_merged("clip.gain", &json!({"db": db}), step);
                }
                crate::widgets::end_value_edit(&mut app.engine, &resp, step);
            });
        }
        super::warp::region_fields(app, ui, &clips);
        if let [clip] = clips.as_slice() {
            field(ui, text("Position"), |ui| shown(ui, s.format_position(clip.start, s.edit.main_counter)));
            field(ui, text("End"), |ui| shown(ui, s.format_position(clip.end(), s.edit.main_counter)));
        }
    });
}

fn track_section(app: &SoundApp, ui: &mut Ui, s: &Session, track: Option<&Track>) {
    let text = crate::localization::text;
    let title = track.map_or_else(|| text("Track").to_owned(), |t| crate::localized_format!("Track: {name}", name = t.name));
    section(ui, &title, |ui| {
        let Some(track) = track else { return hint(ui, text("Select a track to see it here.")) };
        field(ui, text("Kind"), |ui| shown(ui, text(track.kind.label()).to_owned()));
        if track.kind.has_playlist() {
            field(ui, text("Input"), |ui| shown(ui, crate::mix_window::input_name(app, track)));
        }
        field(ui, text("Output"), |ui| shown(ui, crate::mix_window::output_name(app, &track.mixer.output)));
        if s.edit.selected_tracks.len() > 1 {
            let more = s.edit.selected_tracks.len() - 1;
            hint(ui, &crate::localized_format!("and {n} more selected", n = more));
        }
    });
}

/// The track that `track`'s output goes to: one that takes its bus as input, or the master for the main output.
pub(super) fn output_of(s: &Session, track: &Track) -> Option<TrackId> {
    if track.kind == TrackKind::Master {
        return None;
    }
    let takes = |other: &&Track| other.id != track.id && matches!(other.mixer.input, Route::Bus(_)) && other.mixer.input == track.mixer.output;
    let bus = s.tracks.iter().find(takes);
    let master = || s.tracks.iter().find(|t| t.kind == TrackKind::Master).filter(|_| track.mixer.output == Route::Main);
    bus.or_else(master).map(|t| t.id)
}

fn strips(app: &mut SoundApp, ui: &mut Ui, s: &Session, track: Option<&Track>, h: f32) {
    let t = Tokens::current();
    let area = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), h));
    ui.allocate_rect(area, egui::Sense::hover());
    ui.painter().rect_filled(area, 0.0, t.window_bg);
    let Some(track) = track else { return };
    let w = crate::mix_window::strip_width(app.ui.narrow_mix);
    let gap = 4.0;
    let x = area.min.x + ((area.width() - 2.0 * w - gap) * 0.5).max(2.0);
    let shown = [Some(track.id), output_of(s, track)];
    for (i, id) in shown.into_iter().enumerate() {
        let r = Rect::from_min_size(pos2(x + i as f32 * (w + gap), area.min.y + 4.0), vec2(w, h - 8.0));
        match id {
            Some(id) => {
                let mut child = ui.new_child(egui::UiBuilder::new().id_salt(("studio_strip", i)).max_rect(r));
                child.set_clip_rect(r.expand(1.0).intersect(ui.clip_rect()));
                crate::mix_window::single_strip(app, &mut child, id, r.height());
            }
            None => {
                ui.painter().rect_filled(r, 4.0, t.panel_bg);
                let text = crate::localization::text(if track.kind == TrackKind::Master {
                    "This is the last channel."
                } else {
                    "Its output has no channel here."
                });
                let galley = ui.painter().layout(text.to_owned(), crate::theme::regular(11.0), t.text_dim, w - 12.0);
                ui.painter().galley(pos2(r.min.x + 6.0, r.min.y + 40.0), galley, t.text_dim);
            }
        }
    }
}
