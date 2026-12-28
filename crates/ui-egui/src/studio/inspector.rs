//! The inspector: the selected region, the selected track, and two channel strips, the track's own and the one its
//! output goes to.

use super::state::Pane;
use crate::SoundApp;
use crate::theme::Tokens;
use egui::{Align2, Rect, Stroke, Ui, pos2, vec2};
use soundcraft_model::{Route, Session, Track, TrackId, TrackKind};

pub(super) fn show(app: &mut SoundApp, ui: &mut Ui) {
    let area = super::pane_title(app, ui, Pane::Inspector);
    let s = super::gestures::shown(app);
    let track = s.edit.selected_tracks.first().and_then(|id| s.track(*id));
    let shown = track.map(|t| [Some(t.id), output_of(&s, t)]);
    let rows = super::strip::Rows::of(shown.iter().flatten().flatten().filter_map(|id| s.track(*id)));
    // The strips stay at the foot; the sections above them scroll on their own, and take no more than they need.
    let want = (rows.height() + 8.0).min(area.height() * 0.72).max(super::strip::Rows::min_height() + 8.0).min(area.height());
    let height_id = egui::Id::unique("studio_inspector_sections");
    let needed = ui.ctx().data(|d| d.get_temp::<f32>(height_id)).unwrap_or(f32::INFINITY);
    let (top, bottom) = area.split_top_bottom_at_y(area.min.y + needed.min(area.height() - want).max(0.0));
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt("body").max_rect(top));
    child.set_clip_rect(top);
    child.spacing_mut().item_spacing.y = 0.0;
    let out = egui::ScrollArea::vertical().id_salt("studio_inspector").auto_shrink([false, false]).show(&mut child, |ui| {
        super::clip_grid::inspector::show(app, ui, &s);
        super::region_inspector::show(app, ui, &s);
        super::track_inspector::show(app, ui, &s, track);
        if let Some(t) = track.filter(|t| crate::external_midi::is_external(t)) {
            section(ui, crate::localization::text("External MIDI"), true, |ui| crate::external_midi::settings(app, ui, t.id));
        }
    });
    if (out.content_size.y - needed).abs() > 0.5 {
        ui.ctx().data_mut(|d| d.insert_temp(height_id, out.content_size.y));
        ui.ctx().request_repaint();
    }
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt("strips").max_rect(bottom));
    child.set_clip_rect(bottom);
    child.spacing_mut().item_spacing.y = 0.0;
    egui::ScrollArea::vertical().id_salt("studio_inspector_strips").auto_shrink([false, false]).show(&mut child, |ui| {
        strips(app, ui, track, shown, rows);
    });
}

/// A titled section, open or closed by its title.
pub(super) fn section(ui: &mut Ui, title: &str, open: bool, body: impl FnOnce(&mut Ui)) {
    let t = Tokens::current();
    let w = ui.available_width();
    egui::Frame::NONE.fill(t.studio.card).inner_margin(egui::Margin::symmetric(8, 5)).show(ui, |ui| {
        ui.set_width(w - 16.0);
        ui.spacing_mut().item_spacing = vec2(6.0, 2.0);
        egui::CollapsingHeader::new(egui::RichText::new(title).font(crate::theme::bold(11.5)).color(t.text)).default_open(open).show(ui, body);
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

pub(super) fn shown(ui: &mut Ui, text: String) {
    let t = Tokens::current();
    ui.add(egui::Label::new(egui::RichText::new(text).font(crate::theme::regular(11.5)).color(t.text)).truncate());
}

pub(super) fn hint(ui: &mut Ui, text: &str) {
    ui.label(egui::RichText::new(text).font(crate::theme::regular(11.0)).color(Tokens::current().text_dim));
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

fn strips(app: &mut SoundApp, ui: &mut Ui, track: Option<&Track>, shown: Option<[Option<TrackId>; 2]>, rows: super::strip::Rows) {
    let t = Tokens::current();
    let h = ui.available_height().max(super::strip::Rows::min_height() + 8.0);
    let area = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), h));
    ui.allocate_rect(area, egui::Sense::hover());
    ui.painter().rect_filled(area, 0.0, t.window_bg);
    let (Some(track), Some(shown)) = (track, shown) else { return };
    let gap = 4.0;
    let w = ((area.width() - gap - 4.0) * 0.5).clamp(96.0, 124.0);
    let x = area.min.x + ((area.width() - 2.0 * w - gap) * 0.5).max(2.0);
    for (i, id) in shown.into_iter().enumerate() {
        let r = Rect::from_min_size(pos2(x + i as f32 * (w + gap), area.min.y + 4.0), vec2(w, h - 8.0));
        match id {
            Some(id) => {
                let mut child = ui.new_child(egui::UiBuilder::new().id_salt(("studio_strip", i)).max_rect(r));
                child.set_clip_rect(r.expand(1.0).intersect(ui.clip_rect()));
                super::strip::show(app, &mut child, id, rows, egui::Id::unique("studio_inspector_slots"), r);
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
