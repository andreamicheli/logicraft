//! The Step Sequencer tab of the Editors. For now it is the step grid the classic layout uses.

use crate::SoundApp;
use egui::{Rect, Ui, pos2};

pub(super) fn show(app: &mut SoundApp, ui: &mut Ui) {
    let area = ui.max_rect();
    let Some(clip) = crate::midi_editor::target_clip(app) else {
        let t = crate::theme::Tokens::current();
        let say = crate::localization::text("Select a MIDI region to edit its steps");
        ui.painter().text(area.center(), egui::Align2::CENTER_CENTER, say, crate::theme::regular(12.0), t.text_dim);
        return;
    };
    app.midi.switch_clip(clip);
    let body = Rect::from_min_max(pos2(area.min.x + 6.0, area.min.y + 4.0), pos2(area.max.x - 4.0, area.max.y - 2.0));
    let focus = std::mem::take(&mut app.ui.focus_step_grid);
    crate::panels::step_grid_show(app, &mut ui.new_child(egui::UiBuilder::new().id_salt("studio_step_grid").max_rect(body)), focus);
}
