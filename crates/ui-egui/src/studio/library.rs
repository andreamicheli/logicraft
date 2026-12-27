//! The library pane. Nothing in the engine lists sounds for a track yet, so it says so.

use super::icons::Icon;
use super::state::Pane;
use crate::SoundApp;
use egui::Ui;

pub(super) fn show(app: &mut SoundApp, ui: &mut Ui) {
    let area = super::pane_title(app, ui, Pane::Library);
    let text = crate::localization::text;
    super::not_available(ui, area, Icon::Library, text("Not available yet"), text("The sounds for the selected track will be listed here."));
}
