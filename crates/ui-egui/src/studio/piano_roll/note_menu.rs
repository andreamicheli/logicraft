//! The menu of a right-click on the notes, and the window it opens for their exact values.

use super::view::View;
use super::{Edited, chrome, regions};
use crate::SoundApp;
use crate::midi_editor::properties;

/// Run the menu of the grid `resp`. A note outside the selection becomes the selection first.
pub(super) fn show(app: &mut SoundApp, v: &View, resp: &egui::Response, clip: &Edited) {
    if resp.secondary_clicked()
        && let Some(p) = resp.interact_pointer_pos()
        && let Some((i, _)) = v.hit(&clip.notes, p)
        && !app.midi.selected.contains(&i)
    {
        regions::select_only(app, vec![i]);
    }
    resp.context_menu(|ui| {
        if chrome::item(ui, !app.midi.selected.is_empty(), "Note Properties…", "") {
            properties::open_on(app, &clip.notes);
        }
        ui.separator();
        chrome::edit_menu(app, ui, Some(clip));
        ui.separator();
        ui.menu_button(crate::localization::text("Functions"), |ui| chrome::functions_menu(app, ui, Some(clip)));
    });
    properties::window(app, &resp.ctx, clip.id);
}
