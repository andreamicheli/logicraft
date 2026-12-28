//! Quick Control knobs driven by the knobs and faders of a MIDI controller. The bindings are saved with the session.
//! They take controller messages only, so note pads can be mapped to other things beside them.

use super::{knob_index, knobs_of, set_value, track_of};
use crate::cmd::extension::{self, Scope};
use crate::cmd::{always, bad, has_selection};

use crate::{CommandSpec, Engine, Result, cmd};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use soundcraft_model::TrackId;

const KEY: &str = "controls.midi";
/// The most bindings a session has.
const MAX: usize = 256;
/// How near a controller must come to a knob to pick it up, on the knob's 0..1 travel.
const NEAR: f32 = 3.0 / 127.0;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Binding {
    /// 1..16.
    channel: u8,
    cc: u8,
    track: u64,
    knob: usize,
    /// The controller has to reach the knob's value before it moves it.
    #[serde(default)]
    takeover: bool,
}

pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "controls.midi_learn",
            "Assign Hardware Control",
            [],
            None,
            "{track?, knob: index, channel: 1..16, cc: 0..127, takeover?: false} — the controller drives the knob, in place of what it drove and of the knob's other controller",
            has_selection,
            learn
        ),
        cmd!("controls.midi_forget", "Forget Hardware Control", [], None, "{track?, knob: index} → {removed}", has_selection, forget),
        cmd!(
            "controls.midi",
            "Play Hardware Control",
            [],
            None,
            "{channel: 1..16, cc: 0..127, value: 0..127, previous?: 0..127} — turns the knob the controller is assigned to; with takeover, only once `previous`..`value` passes the knob → {applied, track?, knob?}",
            always,
            play
        ),
        cmd!(query "controls.midi_map", "Get Hardware Controls", [], None, "{} → {bindings: [{channel, cc, track, knob, takeover}]}", always, map),
    ]
}

fn bindings(e: &Engine) -> Vec<Binding> {
    let mut all: Vec<Binding> = extension::get(e.session(), Scope::Session, KEY).ok().flatten().unwrap_or_default();
    all.truncate(MAX);
    all
}

fn store(e: &mut Engine, all: &[Binding]) -> Result<()> {
    extension::set(e.session_mut(), Scope::Session, KEY, (!all.is_empty()).then_some(&all))?;
    Ok(())
}

fn whole(cmd: &str, p: &Value, key: &str, range: std::ops::RangeInclusive<u8>) -> Result<u8> {
    p.get(key)
        .and_then(Value::as_u64)
        .and_then(|v| u8::try_from(v).ok())
        .filter(|v| range.contains(v))
        .ok_or_else(|| bad(cmd, format!("`{key}` must be a whole number from {} to {}", range.start(), range.end())))
}

fn knob_of(e: &Engine, cmd: &str, p: &Value) -> Result<(TrackId, usize)> {
    let t = track_of(e, cmd, p)?;
    Ok((t, knob_index(cmd, p, knobs_of(e, t)?.0.len())?))
}

fn learn(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "controls.midi_learn";
    let (t, knob) = knob_of(e, CMD, p)?;
    let new = Binding {
        channel: whole(CMD, p, "channel", 1..=16)?,
        cc: whole(CMD, p, "cc", 0..=127)?,
        track: t.0,
        knob,
        takeover: crate::cmd::flag_param(p, CMD, "takeover")?,
    };
    let mut all = bindings(e);
    all.retain(|b| (b.channel, b.cc) != (new.channel, new.cc) && (b.track, b.knob) != (new.track, new.knob));
    if all.len() >= MAX {
        return Err(bad(CMD, format!("a session has at most {MAX} hardware controls")));
    }
    all.push(new);
    store(e, &all)?;
    Ok(json!({"track": t, "knob": knob}))
}

fn forget(e: &mut Engine, p: &Value) -> Result<Value> {
    let (t, knob) = knob_of(e, "controls.midi_forget", p)?;
    let mut all = bindings(e);
    let before = all.len();
    all.retain(|b| (b.track, b.knob) != (t.0, knob));
    let removed = before - all.len();
    if removed > 0 {
        store(e, &all)?;
    }
    Ok(json!({"removed": removed}))
}

/// Knob `knob` of `t` was removed: its binding goes, and those of the knobs after it move down.
pub(super) fn knob_removed(e: &mut Engine, t: TrackId, knob: usize) -> Result<()> {
    let mut all = bindings(e);
    all.retain(|b| (b.track, b.knob) != (t.0, knob));
    all.iter_mut().filter(|b| b.track == t.0 && b.knob > knob).for_each(|b| b.knob -= 1);
    store(e, &all)
}

fn map(e: &mut Engine, _: &Value) -> Result<Value> {
    Ok(json!({"bindings": bindings(e)}))
}

fn play(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "controls.midi";
    let (channel, cc) = (whole(CMD, p, "channel", 1..=16)?, whole(CMD, p, "cc", 0..=127)?);
    let value = f32::from(whole(CMD, p, "value", 0..=127)?) / 127.0;
    let previous = whole(CMD, p, "previous", 0..=127).map_or(value, |v| f32::from(v) / 127.0);
    let idle = Ok(json!({"applied": false}));
    let Some(b) = bindings(e).into_iter().find(|b| (b.channel, b.cc) == (channel, cc)) else { return idle };
    let t = TrackId(b.track);
    if e.session().track(t).is_none() {
        return idle;
    }
    if b.takeover {
        let knobs = super::get(e, &json!({"track": t.0}))?;
        let at = knobs["knobs"].get(b.knob).and_then(|k| k["value"].as_f64()).map(|v| v as f32);
        if !at.is_some_and(|at| (value.min(previous) - NEAR..=value.max(previous) + NEAR).contains(&at)) {
            return idle;
        }
    }
    let done = set_value(e, &json!({"track": t.0, "knob": b.knob, "value": value}))?;
    Ok(json!({"applied": done["applied"], "track": t, "knob": b.knob}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_learned_controller_turns_its_knob_and_takeover_waits_for_it() {
        let mut e = crate::demo::demo_engine();
        let at = |e: &mut Engine| e.execute("controls.get", &json!({"tracks": ["Keys"]})).unwrap()["knobs"][0]["value"].as_f64().unwrap();
        let play = |e: &mut Engine, value: u8, previous: u8| {
            e.execute("controls.midi", &json!({"channel": 1, "cc": 21, "value": value, "previous": previous})).unwrap()
        };
        e.execute("controls.midi_learn", &json!({"tracks": ["Keys"], "knob": 0, "channel": 1, "cc": 21, "takeover": true})).unwrap();
        let start = at(&mut e);
        let far = if start < 0.5 { 127 } else { 0 };
        assert_eq!(play(&mut e, far, far)["applied"], false);
        assert_eq!(at(&mut e), start);
        // Sweeping through the knob's value picks it up.
        assert_ne!(play(&mut e, far, 127 - far)["applied"], false);
        assert_ne!(at(&mut e), start);
        e.execute("controls.unmap", &json!({"tracks": ["Keys"], "knob": 0})).unwrap();
        assert!(bindings(&e).is_empty());
    }
}
