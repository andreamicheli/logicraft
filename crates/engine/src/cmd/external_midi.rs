//! External MIDI tracks: instrument tracks whose instrument sends to a MIDI output instead of sounding.

use super::{CommandSpec, always, bad, has_selection, tracks_required};
use crate::{Engine, Result, cmd};
use serde_json::{Value, json};
use soundcraft_dsp::plugins::external_midi::{ID, port_key};
use soundcraft_model::{Insert, Session, TrackId, TrackKind};

pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "midi.external_set",
            "Set External MIDI Output",
            [],
            None,
            "{track?, port?: the output's name (\"\" for none), channel?: 1..16, clock?: bool (MIDI clock, start, stop and song position), delay_ms?: -200..200 (sends later, or earlier)} — makes the instrument track an External MIDI track, or changes what it was given",
            has_selection,
            set
        ),
        cmd!(query "midi.external_get", "Get External MIDI Output", [], None, "{track?} → {external, port, channel, clock, delay_ms}", has_selection, get),
        cmd!(live "midi.panic", "All Notes Off", [], None, "{} — silences every channel of every MIDI output in use", always, panic),
    ]
}

fn track(e: &Engine, cmd: &str, p: &Value) -> Result<TrackId> {
    tracks_required(e, cmd, p)?.first().copied().ok_or_else(|| bad(cmd, "no track"))
}

fn external(s: &Session, t: TrackId) -> Option<&Insert> {
    s.track(t)?.instrument.as_ref().filter(|i| i.plugin == ID)
}

fn set(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "midi.external_set";
    let id = track(e, CMD, p)?;
    let number = |key: &str, range: std::ops::RangeInclusive<f64>| match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_f64()
            .filter(|v| range.contains(v))
            .map(Some)
            .ok_or_else(|| bad(CMD, format!("`{key}` must be a number from {} to {}", range.start(), range.end()))),
    };
    let channel = number("channel", 1.0..=16.0)?;
    let delay = number("delay_ms", -200.0..=200.0)?;
    let port = match p.get("port") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_str().ok_or_else(|| bad(CMD, "`port` must be a name"))?.chars().take(256).collect::<String>()),
    };
    let clock = p.get("clock").and_then(Value::as_bool);
    let new = external(e.session(), id).is_none();
    let t = e.session_mut().track_mut(id).ok_or_else(|| bad(CMD, "no such track"))?;
    if t.kind != TrackKind::Instrument {
        return Err(bad(CMD, "only an instrument track can be an External MIDI track"));
    }
    let mut ins = t.instrument.take().filter(|i| i.plugin == ID).unwrap_or_else(|| Insert::new(ID));
    if let Some(name) = port {
        let key = if name.is_empty() { 0 } else { port_key(&name) };
        ins.params.insert("port".into(), key as f32);
        // The name, to show and to find the port by again.
        ins.preset = name;
    }
    if let Some(c) = channel {
        ins.params.insert("channel".into(), c.round() as f32 - 1.0);
    }
    if let Some(on) = clock {
        ins.params.insert("clock".into(), if on { 1.0 } else { 0.0 });
    }
    if let Some(ms) = delay {
        ins.params.insert("offset".into(), ms as f32);
    }
    if new {
        ins.preset = p.get("port").and_then(Value::as_str).unwrap_or_default().chars().take(256).collect();
    }
    t.instrument = Some(ins);
    if new {
        e.replace_plugin_state(id, soundcraft_mix::INSTRUMENT_SLOT);
    }
    get(e, &json!({"track": id.0}))
}

fn get(e: &mut Engine, p: &Value) -> Result<Value> {
    let id = track(e, "midi.external_get", p)?;
    let Some(ins) = external(e.session(), id) else { return Ok(json!({"external": false})) };
    let value = |key: &str| ins.params.get(key).copied().unwrap_or(0.0);
    let port = if value("port") > 0.0 { ins.preset.as_str() } else { "" };
    Ok(json!({"external": true, "port": port, "channel": value("channel") as u8 + 1, "clock": value("clock") >= 0.5, "delay_ms": value("offset")}))
}

fn panic(_: &mut Engine, _: &Value) -> Result<Value> {
    soundcraft_dsp::plugins::external_midi::panic();
    Ok(json!({}))
}

/// The names of the External MIDI tracks a bounce leaves out: those not muted.
pub fn external_midi_tracks(s: &Session) -> Vec<&str> {
    s.tracks.iter().filter(|t| !t.mixer.mute && external(s, t.id).is_some()).map(|t| t.name.as_str()).collect()
}

/// A bounce renders no External MIDI track: says so in its reply.
pub(super) fn report_skipped(out: &mut Value, s: &Session) {
    let names = external_midi_tracks(s);
    let Some(o) = out.as_object_mut().filter(|_| !names.is_empty()) else { return };
    let said = format!("External MIDI tracks are not in the file: {}", names.join(", "));
    match o.get("warning").and_then(Value::as_str) {
        Some(other) => {
            let both = format!("{other}. {said}");
            o.insert("warning".into(), json!(both));
        }
        None => {
            o.insert("warning".into(), json!(said));
        }
    }
    o.insert("external_midi_skipped".into(), json!(names));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_instrument_track_is_given_a_port_and_keeps_it_through_undo_and_says_it_is_not_bounced() {
        let mut e = crate::demo::demo_engine();
        let set = json!({"tracks": ["Keys"], "port": "Synth A", "channel": 3, "clock": true});
        e.execute("midi.external_set", &set).unwrap();
        let got = e.execute("midi.external_get", &json!({"tracks": ["Keys"]})).unwrap();
        assert_eq!((got["port"].as_str(), got["channel"].as_u64(), got["clock"].as_bool()), (Some("Synth A"), Some(3), Some(true)));
        let mut reply = json!({});
        report_skipped(&mut reply, e.session());
        assert!(reply["warning"].as_str().is_some_and(|w| w.contains("Keys")));
        e.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(e.execute("midi.external_get", &json!({"tracks": ["Keys"]})).unwrap()["external"], false);
    }
}
