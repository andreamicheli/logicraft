//! The area under the tracks: Quick Controls, the mixer or the editors, one at a time.

use super::state::{Bottom, Pane};
use crate::SoundApp;
use egui::Ui;

pub(super) fn show(app: &mut SoundApp, ui: &mut Ui) {
    let Some(shown) = app.ui.studio.bottom else { return };
    let area = super::pane_title(app, ui, Pane::Bottom(shown));
    let mut body = ui.new_child(egui::UiBuilder::new().id_salt(("body", Pane::Bottom(shown).id())).max_rect(area));
    body.set_clip_rect(area);
    match shown {
        Bottom::QuickControls => super::quick_controls::show(app, &mut body),
        Bottom::Mixer => super::mixer::show(app, &mut body),
        Bottom::Editors => editors(app, &mut body),
    }
}

/// The MIDI editor, as its dock hosts it: where it is tells the keys whether it is drawn.
fn editors(app: &mut SoundApp, ui: &mut Ui) {
    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique("soundcraft-midi-body"), ui.max_rect()));
    let least = crate::midi_editor::least_size(app.engine.session());
    crate::docking::minimum_body(ui, least, |ui| crate::midi_editor::show(app, ui));
}
