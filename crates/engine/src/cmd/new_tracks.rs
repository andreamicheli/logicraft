//! New tracks set up in one step: what kind, how many, their input and output, and a patch from
//! the library. The parts run inside this one command, so one undo takes them all back.

use serde_json::{Value, json};

use super::{always, bad, str_param};
use crate::{CommandSpec, Engine, Result, cmd};

const ID: &str = "track.new_setup";
const MOST: u64 = 32;

pub fn specs() -> Vec<CommandSpec> {
    vec![cmd!(
        "track.new_setup",
        "New Tracks with a Setup",
        [],
        None,
        "{kind: audio|instrument|sampler|pattern (a drum instrument with a step pattern)|external (External MIDI; then port?, channel?, clock? as in midi.external_set), count?: 1..32, name?, format?: mono|stereo (audio), input? (audio), output?, patch?: a library patch name (not for sampler or pattern), at?: where a pattern region starts} → {tracks}",
        always,
        new_setup
    )]
}

/// Runs a command's handler as a part of this one.
fn part(e: &mut Engine, id: &str, p: &Value) -> Result<Value> {
    let c = crate::find_command(id).ok_or_else(|| bad(ID, format!("`{id}` is missing")))?;
    (c.run)(e, p)
}

fn new_setup(e: &mut Engine, p: &Value) -> Result<Value> {
    let kind = str_param(p, "kind").unwrap_or("audio");
    let (track_kind, instrument) = match kind {
        "audio" => ("audio", None),
        "instrument" => ("instrument", None),
        "sampler" => ("instrument", Some("sampler")),
        "pattern" => ("instrument", Some("drum_synth")),
        "external" => ("instrument", Some(soundcraft_dsp::plugins::external_midi::ID)),
        _ => return Err(bad(ID, "`kind` must be audio, instrument, sampler, pattern or external")),
    };
    let patch = str_param(p, "patch").filter(|n| !n.is_empty());
    if patch.is_some() && instrument.is_some() {
        return Err(bad(ID, "a patch replaces the instrument: not for sampler or pattern tracks"));
    }
    let count = p.get("count").and_then(Value::as_u64).unwrap_or(1).clamp(1, MOST);
    let mut row = json!({"kind": track_kind, "count": count});
    if let Some(i) = instrument {
        row["instrument"] = json!(i);
    }
    let fallback = match kind {
        "sampler" => Some("Sampler"),
        "external" => Some("External MIDI"),
        "pattern" => Some("Drums"),
        _ => None,
    };
    if let Some(name) = str_param(p, "name").filter(|n| !n.is_empty()).or(fallback) {
        row["name"] = json!(name);
    }
    if track_kind == "audio"
        && let Some(format) = str_param(p, "format")
    {
        row["format"] = json!(format);
    }
    let made = part(e, "track.new", &row)?;
    let tracks: Vec<u64> = made.get("tracks").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_u64).collect();
    if let Some(input) = str_param(p, "input").filter(|i| track_kind == "audio" && !i.is_empty()) {
        part(
            e,
            "track.input",
            &json!({"tracks": tracks, "input": input, "hardware": true, "cascade": input.starts_with("In ") && !input.contains('-')}),
        )?;
    }
    if let Some(output) = str_param(p, "output").filter(|o| !o.is_empty()) {
        part(e, "track.output", &json!({"tracks": tracks, "output": output}))?;
    }
    for t in &tracks {
        if let Some(name) = patch {
            part(e, "patch.load", &json!({"name": name, "track": t}))?;
        }
        if kind == "external" {
            let mut set = json!({"track": t});
            for key in ["port", "channel", "clock"] {
                if let Some(v) = p.get(key) {
                    set[key] = v.clone();
                }
            }
            part(e, "midi.external_set", &set)?;
        }
        if kind == "pattern" {
            let at = p.get("at").cloned().unwrap_or(json!(0));
            part(e, "pattern.create", &json!({"track": t, "at": at}))?;
        }
    }
    Ok(json!({"tracks": tracks}))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn a_setup_makes_tracks_with_their_parts_as_one_undo_step() {
        let mut e = crate::demo::demo_engine();
        let before = e.session().tracks.len();
        let r = e.execute("track.new_setup", &json!({"kind": "pattern", "count": 2})).unwrap();
        assert_eq!(e.session().tracks.len(), before + 2);
        let first = soundcraft_model::TrackId(r["tracks"][0].as_u64().unwrap());
        let t = e.session().track(first).unwrap();
        assert_eq!(t.instrument.as_ref().unwrap().plugin, "drum_synth");
        assert!(!t.clips().is_empty(), "with its pattern region");
        assert!(e.undo());
        assert_eq!(e.session().tracks.len(), before);
        assert!(e.execute("track.new_setup", &json!({"kind": "sampler", "patch": "x"})).is_err());
        assert!(e.execute("track.new_setup", &json!({"kind": "audio", "input": "In 3"})).is_ok());
    }
}
