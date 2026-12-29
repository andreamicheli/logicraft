//! The knobs and faders of a MIDI controller, on the Quick Control knobs: learning one, and playing it.

use crate::SoundApp;
use crate::localization::text;
use egui::{Id, Ui};
use serde_json::{Value, json};
use soundcraft_model::TrackId;
use std::collections::HashMap;

/// The knob that waits for a controller, and whether with soft takeover.
#[derive(Clone, Copy)]
struct Learning {
    track: TrackId,
    knob: usize,
    takeover: bool,
}

fn learning() -> Id {
    Id::unique("studio_hardware_learning")
}

/// Takes what was moved on the controller since the last frame: assigns it, or turns its knob.
pub(crate) fn poll(app: &mut SoundApp, ctx: &egui::Context) {
    let Some(feed) = app.midi_inputs.as_ref().map(|m| std::sync::Arc::clone(m.feed())) else { return };
    let wake = ctx.clone();
    feed.on_control(move || wake.request_repaint());
    let waiting = ctx.data(|d| d.get_temp::<Learning>(learning()));
    if waiting.is_some() && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        ctx.data_mut(|d| d.remove::<Learning>(learning()));
        app.ui.say(text("No control was assigned").to_owned());
    }
    let last = Id::unique("studio_hardware_last");
    let mut heard: HashMap<(u8, u8), u8> = ctx.data(|d| d.get_temp(last)).unwrap_or_default();
    while let Some(hit) = feed.next_control() {
        let previous = heard.insert((hit.channel, hit.cc), hit.value);
        if let Some(l) = ctx.data(|d| d.get_temp::<Learning>(learning())) {
            ctx.data_mut(|d| d.remove::<Learning>(learning()));
            let params = json!({"track": l.track.0, "knob": l.knob, "channel": hit.channel, "cc": hit.cc, "takeover": l.takeover});
            match app.run("controls.midi_learn", params) {
                Ok(_) => app.ui.say(crate::localized_format!("Controller {cc} assigned", cc = hit.cc)),
                Err(e) => app.ui.say(e),
            }
        } else if bound(app, hit.channel, hit.cc) {
            let params = json!({"channel": hit.channel, "cc": hit.cc, "value": hit.value, "previous": previous});
            let step = format!("hardware:{}:{}", hit.channel, hit.cc);
            match app.engine.execute_merged("controls.midi", &params, &step) {
                Ok(reply) => {
                    if let Some(track) = reply.get("track").and_then(Value::as_u64) {
                        super::quick_controls::tell_editors(app, TrackId(track), &reply);
                    }
                }
                Err(e) => app.ui.say(e.to_string()),
            }
        }
    }
    ctx.data_mut(|d| d.insert_temp(last, heard));
    // Assigned controllers stop reaching the instruments; while one is being learned, every controller does.
    let assigned: Vec<(u8, u8)> = bindings(app).iter().filter_map(|b| Some((byte(b, "channel")?, byte(b, "cc")?))).collect();
    feed.want_controls(&assigned, ctx.data(|d| d.get_temp::<Learning>(learning())).is_some());
}

fn byte(v: &Value, key: &str) -> Option<u8> {
    v.get(key)?.as_u64().and_then(|n| u8::try_from(n).ok())
}

/// Whether the session gives the controller something to do; other messages make no command.
fn bound(app: &mut SoundApp, channel: u8, cc: u8) -> bool {
    bindings(app).iter().any(|b| b["channel"] == channel && b["cc"] == cc)
}

fn bindings(app: &mut SoundApp) -> Vec<Value> {
    let map = app.engine.execute("controls.midi_map", &json!({}));
    map.ok().and_then(|v| v.get("bindings")?.as_array().cloned()).unwrap_or_default()
}

/// The menu items that give knob `knob` of `track` a hardware control.
pub(super) fn items(app: &mut SoundApp, ui: &mut Ui, track: TrackId, knob: usize) {
    for (label, takeover) in [("Learn Hardware Control", false), ("Learn with Soft Takeover", true)] {
        if ui.button(text(label)).clicked() {
            let connected = app.midi_connected();
            if connected {
                ui.data_mut(|d| d.insert_temp(learning(), Learning { track, knob, takeover }));
            }
            app.ui.say(if connected {
                text("Move a knob or fader on the controller, or press Escape").to_owned()
            } else {
                text("No MIDI input is connected: switch one on in Playback Engine").to_owned()
            });
            ui.close();
        }
    }
    let now = bindings(app).into_iter().find(|b| b["track"] == track.0 && b["knob"] == knob);
    if let Some(b) = now
        && ui.button(crate::localized_format!("Forget Hardware Control (controller {cc})", cc = b["cc"])).clicked()
    {
        if let Err(e) = app.run("controls.midi_forget", json!({"track": track.0, "knob": knob})) {
            app.ui.say(e);
        }
        ui.close();
    }
}
