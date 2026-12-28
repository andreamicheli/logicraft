//! The window's part of External MIDI: it runs the thread that sends, and draws the settings of a track.

use crate::SoundApp;
use crate::localization::text;
use egui::Ui;
use serde_json::{Value, json};
use soundcraft_dsp::plugins::external_midi as instrument;
use soundcraft_model::{Track, TrackId};
use soundcraft_playback::midi_out::{MidiSender, SystemSink, output_port_names};

/// Whether this system has MIDI outputs at all.
pub(crate) const SUPPORTED: bool = cfg!(any(target_os = "linux", target_os = "macos", target_os = "windows"));

pub(crate) fn is_external(t: &Track) -> bool {
    t.instrument.as_ref().is_some_and(|i| i.plugin == instrument::ID)
}

/// `midi.output_ports`.
pub(crate) fn ports() -> Value {
    json!({"supported": SUPPORTED, "ports": output_port_names()})
}

/// Each frame: starts the sender once a session needs it, and tells it how late the audio is heard.
pub(crate) fn frame(app: &mut SoundApp) {
    let Some(player) = &app.player else { return };
    if app.midi_sender.is_none() {
        if !SUPPORTED || !app.engine.session().tracks.iter().any(is_external) {
            return;
        }
        app.midi_sender = MidiSender::start(Box::new(SystemSink::default()));
    }
    instrument::set_latency(player.output_latency().map_or(0.0, |l| l.as_secs_f64()));
}

/// The settings of the External MIDI track `id`: port, channel, clock, delay, and All Notes Off.
pub(crate) fn settings(app: &mut SoundApp, ui: &mut Ui, id: TrackId) {
    let Ok(now) = app.engine.execute("midi.external_get", &json!({"track": id.0})) else { return };
    if now.get("external").and_then(Value::as_bool) != Some(true) {
        return;
    }
    if !SUPPORTED {
        ui.label(text("There are no MIDI outputs on this system: this track sends nothing."));
        return;
    }
    let port = now.get("port").and_then(Value::as_str).unwrap_or_default().to_owned();
    let mut channel = now.get("channel").and_then(Value::as_u64).unwrap_or(1);
    let mut clock = now.get("clock").and_then(Value::as_bool).unwrap_or(false);
    let mut delay = now.get("delay_ms").and_then(Value::as_f64).unwrap_or(0.0);
    let mut change = None;

    ui.horizontal(|ui| {
        ui.label(text("MIDI output"));
        let shown = if port.is_empty() { text("No port").to_owned() } else { port.clone() };
        let r = egui::ComboBox::from_id_salt("external_midi_port").selected_text(shown).show_ui(ui, |ui| {
            let names = std::iter::once(String::new()).chain(output_port_names());
            for name in names {
                let label = if name.is_empty() { text("No port").to_owned() } else { name.clone() };
                if ui.selectable_label(name == port, label).clicked() {
                    change = Some(json!({"port": name}));
                }
            }
        });
        r.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, text("MIDI output")));
    });
    ui.horizontal(|ui| {
        ui.label(text("Channel"));
        let r = ui.add(egui::DragValue::new(&mut channel).range(1..=16));
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, text("Channel")));
        if r.changed() {
            change = Some(json!({"channel": channel}));
        }
    });
    if ui.checkbox(&mut clock, text("Send MIDI clock")).changed() {
        change = Some(json!({"clock": clock}));
    }
    ui.horizontal(|ui| {
        ui.label(text("Port delay"));
        let r = ui.add(egui::DragValue::new(&mut delay).range(-200.0..=200.0).suffix(" ms"));
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, text("Port delay")));
        if r.changed() {
            change = Some(json!({"delay_ms": delay}));
        }
    });
    if ui.button(text("All Notes Off")).clicked()
        && let Err(e) = app.run("midi.panic", json!({}))
    {
        app.ui.say(e);
    }

    if let Some(mut params) = change {
        params["track"] = json!(id.0);
        if let Err(e) = app.run("midi.external_set", params) {
            app.ui.say(e);
        }
    }
}
