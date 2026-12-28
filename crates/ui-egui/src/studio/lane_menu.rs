//! The menu of empty lane, the waveform zoom button, and the focused track's zoom.

use crate::SoundApp;
use crate::edit_window::new_midi_clip;
use crate::localization::text;
use egui::Ui;
use serde_json::{Value, json};
use soundcraft_model::{TrackId, TrackKind};
use soundcraft_time::Samples;

/// The height the focused track zooms to.
const ZOOMED: f32 = 240.0;

fn run(app: &mut SoundApp, id: &str, params: Value) {
    if let Err(e) = crate::dialogs::run_or_ask(app, id, params) {
        app.ui.say(e);
    }
}

fn item(ui: &mut Ui, enabled: bool, label: &str) -> bool {
    let clicked = ui.add_enabled(enabled, egui::Button::new(text(label))).clicked();
    if clicked {
        ui.close();
    }
    clicked
}

/// The menu at `at` on the empty lane of `track`.
pub(crate) fn empty(app: &mut SoundApp, ui: &mut Ui, track: TrackId, at: Samples) {
    let s = app.engine.session_arc();
    let Some(t) = s.track(track) else { return };
    let midi = t.kind.is_midi();
    let at = super::arrange::snap_at(app, egui::Modifiers::NONE, at);
    if item(ui, midi, "Create MIDI Region") {
        new_midi_clip(app, &s, track, at, at);
    }
    if item(ui, midi, "Create Pattern Region") {
        run(app, "pattern.create", json!({"track": track.0, "at": at}));
    }
    if item(ui, t.kind == TrackKind::Audio, "Add Audio File...") {
        run(app, "file.import_audio", json!({}));
        app.dialogs.import_target = Some((track, at));
    }
    ui.separator();
    let paste = soundcraft_engine::find_command("edit.paste").is_some_and(|c| (c.enabled)(&app.engine).is_ok());
    if item(ui, paste, "Paste") {
        run(app, "edit.paste", json!({"tracks": [track.0], "at": at}));
    }
    if item(ui, !t.clips().is_empty(), "Select All in Track") {
        let clips: Vec<u64> = t.clips().iter().map(|c| c.id.0).collect();
        run(app, "edit.select", json!({"tracks": [track.0], "clips": clips}));
    }
}

/// `studio.zoom_focused_track`: the selected tracks tall, or back as they were.
pub(super) fn zoom_focused(app: &mut SoundApp) -> Result<Value, String> {
    let s = app.engine.session_arc();
    let tracks: Vec<u64> = s.edit.selected_tracks.iter().map(|t| t.0).collect();
    let first = s.edit.selected_tracks.first().and_then(|t| s.track(*t)).ok_or_else(|| text("Select a track first").to_owned())?;
    let height = app.engine.shown_height(first).points();
    let height = if height >= ZOOMED { app.ui.studio.unzoomed.take().unwrap_or(80.0) } else { ZOOMED };
    if height == ZOOMED {
        app.ui.studio.unzoomed = Some(app.engine.shown_height(first).points());
    }
    app.run("track.height", json!({"tracks": tracks, "height": height}))
}

/// A button in the tracks menu bar that opens a slider for how tall waveforms are drawn.
pub(super) fn waveform_zoom(app: &mut SoundApp, ui: &mut Ui) {
    let name = text("Waveform zoom");
    let (at, _) = ui.allocate_exact_size(egui::vec2(26.0, 19.0), egui::Sense::hover());
    let button = ui.interact(at, ui.scope_id().with("waveform zoom"), egui::Sense::click());
    button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    let t = crate::theme::Tokens::current();
    if button.hovered() {
        ui.painter().rect_filled(at, 4.0, t.button);
    }
    super::icons::draw(ui.painter(), at.shrink(1.0), super::icons::Icon::Waveform, t.text);
    crate::widgets::show_focus(ui.painter(), at, &button);
    let button = button.on_hover_text(name);
    egui::Popup::menu(&button).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
        ui.label(name);
        let mut zoom = app.engine.session().edit.zoom.waveform_zoom.log2();
        let slider = egui::Slider::new(&mut zoom, -2.0..=6.0).show_value(false);
        let resp = crate::widgets::add_slider(ui, slider).accessible_name(name);
        if resp.changed()
            && let Err(e) = app.run("view.waveform_zoom", json!({"value": f64::from(zoom.exp2())}))
        {
            app.ui.say(e);
        }
    });
}
