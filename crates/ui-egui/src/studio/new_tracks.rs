//! The Studio layout's New Tracks dialog.

use crate::SoundApp;
use crate::localization::text;
use egui::{Id, Key, Ui};
use serde_json::{Value, json};

const KINDS: [(&str, &str); 5] =
    [("audio", "Audio"), ("instrument", "Software Instrument"), ("sampler", "Sampler"), ("pattern", "Drum Pattern"), ("external", "External MIDI")];

#[derive(Clone, Default)]
struct Ask {
    kind: &'static str,
    count: u32,
    name: String,
    stereo: bool,
    input: String,
    output: String,
    patch: String,
    port: String,
    channel: u8,
    clock: bool,
    /// The names of the MIDI outputs, read once when the dialog opens.
    ports: Vec<String>,
    /// Patch names with their kinds, read once when the dialog opens.
    patches: Vec<(String, String)>,
    fresh: bool,
}

fn key() -> Id {
    Id::unique("studio_new_tracks")
}

/// `studio.new_tracks_dialog`.
pub(super) fn open(app: &mut SoundApp) -> Result<Value, String> {
    app.ui.studio.new_tracks_asked = true;
    Ok(json!({}))
}

fn patches(app: &mut SoundApp) -> Vec<(String, String)> {
    let listed = app.engine.execute("patch.list", &json!({})).ok();
    let list = listed.as_ref().and_then(|v| v.get("patches")).and_then(Value::as_array);
    let field = |p: &Value, k: &str| p.get(k).and_then(Value::as_str).unwrap_or_default().to_owned();
    list.into_iter().flatten().map(|p| (field(p, "name"), field(p, "kind"))).collect()
}

fn pick(ui: &mut Ui, label: &str, value: &mut String, none: &str, choices: impl Iterator<Item = String>) {
    ui.label(text(label));
    let shown = if value.is_empty() { text(none).to_owned() } else { value.clone() };
    let r = egui::ComboBox::from_id_salt(label).selected_text(shown).show_ui(ui, |ui| {
        ui.selectable_value(value, String::new(), text(none));
        for c in choices {
            ui.selectable_value(value, c.clone(), c);
        }
    });
    r.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, text(label)));
    ui.end_row();
}

/// Draws the dialog while it is open. Enter creates, Escape leaves it.
pub(crate) fn show(app: &mut SoundApp, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    if std::mem::take(&mut app.ui.studio.new_tracks_asked) {
        let ports = soundcraft_playback::midi_out::output_port_names();
        let ask = Ask { kind: "audio", count: 1, channel: 1, patches: patches(app), ports, fresh: true, ..Ask::default() };
        ctx.data_mut(|d| d.insert_temp(key(), ask));
    }
    let Some(mut ask) = ctx.data(|d| d.get_temp::<Ask>(key())) else { return };
    let outputs: Vec<String> = app.engine.session().outputs.iter().map(|o| o.name.clone()).collect();
    let (mut ok, mut cancel) = (false, false);
    egui::Window::new(text("New Tracks")).id(key()).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO).show(
        &ctx,
        |ui| {
            ui.horizontal(|ui| {
                for (kind, label) in KINDS.into_iter().filter(|k| k.0 != "external" || crate::external_midi::SUPPORTED) {
                    let r = ui.radio_value(&mut ask.kind, kind, text(label));
                    if ask.fresh && kind == ask.kind {
                        r.request_focus();
                    }
                }
            });
            ask.fresh = false;
            egui::Grid::new("new_tracks_grid").num_columns(2).show(ui, |ui| {
                ui.label(text("Tracks"));
                let count = ui.add(egui::DragValue::new(&mut ask.count).range(1..=32));
                count.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, text("Tracks")));
                ui.end_row();
                ui.label(text("Name"));
                let name = ui.text_edit_singleline(&mut ask.name);
                crate::widgets::named_text_field(name, text("Name"));
                ui.end_row();
                if ask.kind == "audio" {
                    ui.label(text("Channels"));
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut ask.stereo, false, text("Mono"));
                        ui.radio_value(&mut ask.stereo, true, text("Stereo"));
                    });
                    ui.end_row();
                    pick(ui, "Input", &mut ask.input, "No input", (1..=8).map(|n| format!("In {n}")));
                }
                if ask.kind == "external" {
                    pick(ui, "MIDI output", &mut ask.port, "No port", ask.ports.iter().cloned());
                    ui.label(text("Channel"));
                    let channel = ui.add(egui::DragValue::new(&mut ask.channel).range(1..=16));
                    channel.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, text("Channel")));
                    ui.end_row();
                    ui.label(text("Send MIDI clock"));
                    let clock = ui.checkbox(&mut ask.clock, "");
                    clock.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, ask.clock, text("Send MIDI clock")));
                    ui.end_row();
                } else {
                    pick(ui, "Output", &mut ask.output, "Main output", outputs.iter().cloned());
                }
                if matches!(ask.kind, "audio" | "instrument") {
                    let kind = ask.kind;
                    let fitting = ask.patches.iter().filter(|p| p.1 == kind).map(|p| p.0.clone());
                    pick(ui, "Load patch from Library", &mut ask.patch, "No patch", fitting);
                }
            });
            ui.horizontal(|ui| {
                ok = ui.button(text("Create")).clicked();
                cancel = ui.button(text("Cancel")).clicked();
            });
        },
    );
    ok |= ctx.input(|i| i.key_pressed(Key::Enter));
    cancel |= crate::framework::take_escape(&ctx);
    if ok && !cancel {
        let fits = ask.patches.iter().any(|p| p.0 == ask.patch && p.1 == ask.kind);
        let mut params = json!({
            "kind": ask.kind,
            "count": ask.count,
            "name": ask.name,
            "format": if ask.stereo { "stereo" } else { "mono" },
            "input": ask.input,
            "output": ask.output,
            "patch": if fits { ask.patch.as_str() } else { "" },
            "at": app.position(),
        });
        if ask.kind == "external" {
            (params["port"], params["channel"], params["clock"]) = (json!(ask.port), json!(ask.channel), json!(ask.clock));
        }
        if let Err(e) = app.run("track.new_setup", params) {
            app.ui.say(e);
        }
    }
    if ok || cancel {
        ctx.data_mut(|d| d.remove::<Ask>(key()));
    } else {
        ctx.data_mut(|d| d.insert_temp(key(), ask));
    }
}
