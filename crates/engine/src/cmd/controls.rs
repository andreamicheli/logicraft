//! Quick controls: a row of knobs per track, each driving one or more parameters of the track's
//! instrument and inserts. The assignment lives in the track's extension data under
//! [`CONTROLS_KEY`]; a track without one gets a default map built from its plugins. A knob has no
//! value of its own: it is read back from the first parameter it drives, and turning it writes
//! each parameter through `mix.insert_param`, so linked inserts, live playback and undo behave as
//! they do for the plugin's own controls.

use super::extension::{self, Scope};
use super::mix::{PluginSlot, lookup_param};
use super::{CommandSpec, always, bad, has_selection, param_id, str_param, tracks_required};
use crate::{Engine, Result, cmd};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use soundcraft_dsp::{ParamInfo, PluginInfo, Unit};
use soundcraft_model::{AutoParam, INSTRUMENT_AUTO_SLOT, Insert, Track, TrackId};

/// Where a track keeps its own knob assignments.
pub const CONTROLS_KEY: &str = "controls.map";

/// The most knobs a track has.
pub const MAX_KNOBS: usize = 32;
/// The most parameters one knob drives.
pub const MAX_TARGETS: usize = 8;
/// The most knobs a default map makes.
const MAX_DEFAULT_KNOBS: usize = 24;
/// The most knobs a default map makes for one plugin it has no hand-picked list for.
const UNLISTED_INSTRUMENT_KNOBS: usize = 8;
const UNLISTED_EFFECT_KNOBS: usize = 4;

/// One parameter a knob drives. The knob's travel runs from `min` to `max` (in the parameter's
/// own units), backwards with `invert`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Target {
    /// The insert slot, or `None` for the instrument.
    pub slot: Option<u8>,
    /// The plugin that was in the slot; a target only drives that plugin.
    pub plugin: String,
    pub param: String,
    pub min: f32,
    pub max: f32,
    #[serde(default)]
    pub invert: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Knob {
    /// What the user called it; empty shows the first parameter's name.
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub group: String,
    #[serde(default)]
    pub targets: Vec<Target>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Stored {
    knobs: Vec<Knob>,
}

mod midi;

pub fn specs() -> Vec<CommandSpec> {
    let mut all = vec![
        cmd!(
            query "controls.get",
            "Get Quick Controls",
            [],
            None,
            "{track? | plugin?: a plugin's id | patch?: its name, for the knobs either gets without placing it on a track, at?: samples (show what the track's automation plays there)} — {track, custom, knobs: [{index, name, group, value: 0..1 or null, text, available, targets: [{slot, plugin, param, name, min, max, invert, available}]}]}",
            always,
            get
        ),
        cmd!(
            "controls.set_value",
            "Set Quick Control",
            [],
            None,
            "{track?, knob: index, value: 0..1} — turns a knob: every parameter it drives moves across its own range",
            has_selection,
            set_value
        ),
        cmd!(
            "controls.map",
            "Assign Quick Control",
            [],
            None,
            "{track?, knob?: index (omit for a new knob), slot: 0..9 or \"instrument\", param: id or name, min?, max? (parameter units), invert?: false, replace?: false (drop what the knob drove), name?, group?} — assigns a parameter to a knob; a knob may drive several",
            has_selection,
            map
        ),
        cmd!(
            "controls.unmap",
            "Remove Quick Control",
            [],
            None,
            "{track?, knob: index, slot?, param?} — stops a knob driving that parameter; without one, removes the knob",
            has_selection,
            unmap
        ),
        cmd!(
            "controls.reset",
            "Reset Quick Controls",
            [],
            None,
            "{track?} — back to the default knobs for the track's plugins",
            has_selection,
            reset
        ),
        cmd!(
            "controls.rename",
            "Rename Quick Control",
            [],
            None,
            "{track?, knob: index, name} — an empty name shows the parameter's own",
            has_selection,
            rename
        ),
    ];
    all.extend(midi::specs());
    all
}

fn rename(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "controls.rename";
    let t = track_of(e, CMD, p)?;
    let (mut knobs, _) = knobs_of(e, t)?;
    let index = knob_index(CMD, p, knobs.len())?;
    let name = p.get("name").and_then(Value::as_str).ok_or_else(|| bad(CMD, "`name` required"))?;
    let knob = knobs.get_mut(index).ok_or_else(|| bad(CMD, "no such knob"))?;
    knob.name = name.trim().chars().take(64).collect();
    store(e, t, knobs)?;
    Ok(json!({"track": t, "knob": index}))
}

/// The hand-picked knobs of a built-in plugin: (group, parameter ids). An empty group means the
/// plugin's name.
fn picked(plugin: &str) -> Option<&'static [(&'static str, &'static [&'static str])]> {
    Some(match plugin {
        "subtractive_synth" => &[
            ("Filter", &["cutoff", "resonance", "filter_env_amount"]),
            ("Envelope", &["amp_attack", "amp_decay", "amp_sustain", "amp_release"]),
            ("Oscillators", &["osc_mix", "osc2_detune"]),
            ("Output", &["level"]),
        ],
        "drum_synth" => &[
            ("Kick", &["kick_tune", "kick_decay"]),
            ("Snare", &["snare_tune", "snare_snappy"]),
            ("Hats", &["hat_decay", "open_hat_decay"]),
            ("Output", &["level"]),
        ],
        "sampler" => &[("Envelope", &["attack", "decay", "sustain", "release"]), ("Pitch", &["transpose", "fine_tune"]), ("Output", &["level"])],
        "eq_1band" => &[("", &["freq", "gain", "q"])],
        "eq_7band" => &[("", &["hpf_freq", "low_shelf_gain", "mid_gain", "high_shelf_gain"])],
        "compressor" => &[("", &["threshold", "ratio", "makeup", "mix"])],
        "expander_gate" => &[("", &["threshold", "ratio", "range"])],
        "de_esser" => &[("", &["freq", "threshold", "range"])],
        "maximizer" => &[("", &["threshold", "ceiling", "release"])],
        "channel_strip" => &[("", &["comp_threshold", "low_gain", "mid_gain", "high_gain"])],
        "room_reverb" | "plate_reverb" => &[("", &["mix", "decay", "damping"])],
        "ir_reverb" => &[("", &["mix", "pre_delay"])],
        "mod_delay" => &[("", &["time", "feedback", "mix"])],
        "chorus" | "flanger" => &[("", &["rate", "depth", "mix"])],
        "phaser" => &[("", &["rate", "depth", "feedback", "mix"])],
        "saturator" => &[("", &["drive", "tone", "mix"])],
        "lofi" => &[("", &["bits", "sample_rate", "mix"])],
        "auto_filter" => &[("", &["cutoff", "resonance", "env_amount", "lfo_amount", "mix"])],
        "pitch_shifter" => &[("", &["semitones", "mix"])],
        "gain" | "trim" => &[("", &["gain"])],
        _ => return None,
    })
}

fn slot_insert(t: &Track, slot: Option<u8>) -> Option<&Insert> {
    match slot {
        None => t.instrument.as_ref(),
        Some(i) => t.mixer.inserts.get(usize::from(i))?.as_ref(),
    }
}

/// The track's plugins: the instrument first, then the inserts in order.
fn plugins_of(t: &Track) -> impl Iterator<Item = (Option<u8>, &Insert)> {
    let inserts = t.mixer.inserts.iter().enumerate().filter_map(|(i, x)| Some((Some(u8::try_from(i).ok()?), x.as_ref()?)));
    t.instrument.iter().map(|i| (None, i)).chain(inserts)
}

fn whole(info: &PluginInfo, pi: &ParamInfo, slot: Option<u8>) -> Target {
    Target { slot, plugin: info.id.to_string(), param: pi.id.to_string(), min: pi.min, max: pi.max, invert: false }
}

/// The knobs a track without its own assignments shows.
pub fn default_knobs(t: &Track) -> Vec<Knob> {
    let mut knobs: Vec<Knob> = Vec::new();
    for (slot, insert) in plugins_of(t) {
        let Some(info) = super::clap::plugin_info(&insert.plugin) else { continue };
        let knob = |group: &str, pi: &ParamInfo| Knob {
            name: String::new(),
            group: if group.is_empty() { info.name.to_string() } else { group.to_string() },
            targets: vec![whole(info, pi, slot)],
        };
        if let Some(groups) = picked(info.id) {
            for (group, params) in groups {
                knobs.extend(params.iter().filter_map(|id| info.params.iter().find(|p| p.id == *id)).map(|pi| knob(group, pi)));
            }
        } else {
            let count = if slot.is_none() { UNLISTED_INSTRUMENT_KNOBS } else { UNLISTED_EFFECT_KNOBS };
            let dials = info.params.iter().filter(|p| p.automatable && !matches!(p.unit, Unit::Toggle | Unit::Choice));
            knobs.extend(dials.take(count).map(|pi| knob("", pi)));
        }
    }
    knobs.truncate(MAX_DEFAULT_KNOBS);
    knobs
}

/// The track's knobs, and whether they are its own.
fn knobs_of(e: &Engine, t: TrackId) -> Result<(Vec<Knob>, bool)> {
    if let Some(stored) = extension::get::<Stored>(e.session(), Scope::Track(t), CONTROLS_KEY)? {
        let mut knobs = stored.knobs;
        knobs.truncate(MAX_KNOBS);
        for k in &mut knobs {
            k.targets.truncate(MAX_TARGETS);
        }
        return Ok((knobs, true));
    }
    Ok((e.session().track(t).map(default_knobs).unwrap_or_default(), false))
}

/// A target with the plugin it drives, following the plugin if it moved to another slot.
struct Live<'a> {
    slot: Option<u8>,
    insert: &'a Insert,
    param: &'a ParamInfo,
}

fn resolve<'a>(t: &'a Track, target: &Target) -> Option<Live<'a>> {
    let (slot, insert) = match slot_insert(t, target.slot).filter(|i| i.plugin == target.plugin) {
        Some(insert) => (target.slot, insert),
        None => {
            let mut same = plugins_of(t).filter(|(_, i)| i.plugin == target.plugin);
            let only = same.next()?;
            if same.next().is_some() {
                return None;
            }
            only
        }
    };
    let param = super::clap::plugin_info(&insert.plugin)?.params.iter().find(|p| p.id == target.param)?;
    Some(Live { slot, insert, param })
}

/// What the parameter is set to, or what its automation plays at `at` on a track that reads it.
fn shown_value(t: &Track, live: &Live, at: Option<i64>) -> f32 {
    let held = live.insert.params.get(live.param.id).copied().unwrap_or(live.param.default);
    let Some(at) = at.filter(|_| t.mixer.automation_mode.reads()) else { return held };
    let slot = live.slot.unwrap_or(INSTRUMENT_AUTO_SLOT);
    let lane = t.lane(&AutoParam::Plugin { slot, param: live.param.id.to_string() });
    lane.filter(|l| l.enabled && !l.points.is_empty()).map_or(held, |l| l.value_at(at, held))
}

/// Where the knob stands with its parameter at `value`.
fn position(target: &Target, live: &Live, value: f32) -> f32 {
    let (lo, hi) = (live.param.to_normalized(target.min), live.param.to_normalized(target.max));
    let at = if (hi - lo).abs() < f32::EPSILON { 0.0 } else { ((live.param.to_normalized(value) - lo) / (hi - lo)).clamp(0.0, 1.0) };
    if target.invert { 1.0 - at } else { at }
}

/// The parameter value at knob position `at`.
fn value_at(target: &Target, param: &ParamInfo, at: f32) -> f32 {
    let at = if target.invert { 1.0 - at } else { at };
    let (lo, hi) = (param.to_normalized(target.min), param.to_normalized(target.max));
    param.from_normalized(lo + (hi - lo) * at)
}

fn slot_json(slot: Option<u8>) -> Value {
    slot.map_or_else(|| json!("instrument"), |i| json!(i))
}

fn track_of(e: &Engine, cmd: &str, p: &Value) -> Result<TrackId> {
    let t = tracks_required(e, cmd, p)?.first().copied().ok_or_else(|| bad(cmd, "no track"))?;
    e.session().track(t).map(|_| t).ok_or_else(|| bad(cmd, "no track"))
}

fn knob_index(cmd: &str, p: &Value, len: usize) -> Result<usize> {
    p.get("knob")
        .and_then(Value::as_u64)
        .and_then(|i| usize::try_from(i).ok())
        .filter(|i| *i < len)
        .ok_or_else(|| bad(cmd, format!("`knob` must be an index below {len}")))
}

fn describe(t: &Track, index: usize, knob: &Knob, at: Option<i64>) -> Value {
    let targets: Vec<Value> = knob
        .targets
        .iter()
        .map(|x| {
            let live = resolve(t, x);
            json!({
                "slot": slot_json(live.as_ref().map_or(x.slot, |l| l.slot)),
                "plugin": x.plugin, "param": x.param,
                "name": live.as_ref().map_or(x.param.as_str(), |l| l.param.name),
                "min": x.min, "max": x.max, "invert": x.invert,
                "available": live.is_some(),
            })
        })
        .collect();
    let first = knob.targets.iter().find_map(|x| resolve(t, x).map(|l| (x, l)));
    let name = match (&first, knob.name.as_str()) {
        (_, n) if !n.is_empty() => n.to_string(),
        (Some((_, l)), _) => l.param.name.to_string(),
        (None, _) => knob.targets.first().map(|x| x.param.clone()).unwrap_or_default(),
    };
    let value = first.as_ref().map(|(x, l)| position(x, l, shown_value(t, l, at)));
    let text = first.as_ref().map(|(_, l)| l.param.format(shown_value(t, l, at)));
    json!({"index": index, "name": name, "group": knob.group, "value": value, "text": text, "available": first.is_some(), "targets": targets})
}

fn get(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "controls.get";
    let alone = match (str_param(p, "plugin"), str_param(p, "patch")) {
        (Some(plugin), None) => Some(super::patch::try_plugin(CMD, plugin)?),
        (None, Some(name)) => Some(super::patch::try_patch(e, CMD, name)?.0),
        (Some(_), Some(_)) => return Err(bad(CMD, "give a `plugin` or a `patch`, not both")),
        _ => None,
    };
    if let Some((mut e, track)) = alone {
        let mut knobs = get(&mut e, &json!({"track": track}))?;
        knobs["track"] = Value::Null;
        return Ok(knobs);
    }
    let t = track_of(e, CMD, p)?;
    let (knobs, custom) = knobs_of(e, t)?;
    let track = e.session().track(t).ok_or_else(|| bad("controls.get", "no track"))?;
    let knobs: Vec<Value> = knobs.iter().enumerate().map(|(i, k)| describe(track, i, k, p.get("at").and_then(Value::as_i64))).collect();
    Ok(json!({"track": t, "custom": custom, "knobs": knobs}))
}

fn set_value(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "controls.set_value";
    let t = track_of(e, CMD, p)?;
    let at = p.get("value").and_then(Value::as_f64).filter(|v| v.is_finite()).ok_or_else(|| bad(CMD, "`value` must be a number from 0 to 1"))?;
    let at = (at as f32).clamp(0.0, 1.0);
    let (knobs, _) = knobs_of(e, t)?;
    let knob = knobs.get(knob_index(CMD, p, knobs.len())?).ok_or_else(|| bad(CMD, "no such knob"))?;
    let track = e.session().track(t).ok_or_else(|| bad(CMD, "no track"))?;
    let moves: Vec<(Option<u8>, &'static str, f32)> =
        knob.targets.iter().filter_map(|x| resolve(track, x).map(|l| (l.slot, l.param.id, value_at(x, l.param, at)))).collect();
    if moves.is_empty() {
        return Err(bad(CMD, "the knob drives no parameter of this track's plugins"));
    }
    let mut applied = Vec::with_capacity(moves.len());
    for (slot, param, value) in moves {
        let slot_value = slot_json(slot);
        let done = super::mix::insert_param(e, &json!({"track": t.0, "slot": slot_value, "param": param, "value": value}))?;
        applied.push(json!({"slot": slot_json(slot), "param": param, "value": done["value"]}));
    }
    Ok(json!({"track": t, "value": at, "applied": applied}))
}

fn store(e: &mut Engine, t: TrackId, knobs: Vec<Knob>) -> Result<()> {
    extension::set(e.session_mut(), Scope::Track(t), CONTROLS_KEY, Some(&Stored { knobs }))?;
    Ok(())
}

fn map(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "controls.map";
    let t = track_of(e, CMD, p)?;
    let (_, slot) = super::mix::track_plugin_slot(e, &with_track(p, t), CMD)?;
    let slot = match slot {
        PluginSlot::Instrument => None,
        PluginSlot::Insert(i) => u8::try_from(i).ok(),
    };
    let track = e.session().track(t).ok_or_else(|| bad(CMD, "no track"))?;
    let insert = slot_insert(track, slot).ok_or_else(|| bad(CMD, "there is no plugin in that slot"))?;
    let info = super::clap::plugin_info(&insert.plugin).ok_or_else(|| bad(CMD, format!("unknown plugin `{}`", insert.plugin)))?;
    let pi = lookup_param(CMD, info, &param_id(CMD, p, "param")?)?;
    let bound = |key: &str, otherwise: f32| match p.get(key) {
        None | Some(Value::Null) => Ok(otherwise),
        Some(v) => super::mix::finite_number(v).map(|v| pi.clamp(v)).ok_or_else(|| bad(CMD, format!("`{key}` must be a number"))),
    };
    let target =
        Target { min: bound("min", pi.min)?, max: bound("max", pi.max)?, invert: cmd::flag_param(p, CMD, "invert")?, ..whole(info, pi, slot) };

    let (mut knobs, _) = knobs_of(e, t)?;
    let index = match p.get("knob") {
        None | Some(Value::Null) => {
            if knobs.len() >= MAX_KNOBS {
                return Err(bad(CMD, format!("a track has at most {MAX_KNOBS} knobs")));
            }
            knobs.push(Knob { group: info.name.to_string(), ..Knob::default() });
            knobs.len() - 1
        }
        Some(_) => knob_index(CMD, p, knobs.len())?,
    };
    let knob = knobs.get_mut(index).ok_or_else(|| bad(CMD, "no such knob"))?;
    if cmd::flag_param(p, CMD, "replace")? {
        knob.targets.clear();
        knob.name.clear();
    }
    if let Some(held) = knob.targets.iter_mut().find(|x| x.slot == target.slot && x.param == target.param) {
        *held = target;
    } else if knob.targets.len() < MAX_TARGETS {
        knob.targets.push(target);
    } else {
        return Err(bad(CMD, format!("a knob drives at most {MAX_TARGETS} parameters")));
    }
    for (key, field) in [("name", &mut knob.name), ("group", &mut knob.group)] {
        if let Some(text) = p.get(key).and_then(Value::as_str) {
            *field = text.chars().take(64).collect();
        }
    }
    store(e, t, knobs)?;
    Ok(json!({"track": t, "knob": index}))
}

/// `p` naming track `t`, for a helper that reads the track from the parameters.
fn with_track(p: &Value, t: TrackId) -> Value {
    let mut p = p.clone();
    p["track"] = json!(t.0);
    p
}

fn unmap(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "controls.unmap";
    let t = track_of(e, CMD, p)?;
    let (mut knobs, _) = knobs_of(e, t)?;
    let index = knob_index(CMD, p, knobs.len())?;
    if p.get("slot").is_none() && p.get("param").is_none() {
        knobs.remove(index);
        midi::knob_removed(e, t, index)?;
    } else {
        let slot = match p.get("slot") {
            Some(Value::String(s)) if s.eq_ignore_ascii_case("instrument") => None,
            Some(v) => Some(v.as_u64().and_then(|i| u8::try_from(i).ok()).ok_or_else(|| bad(CMD, "`slot` must be 0..9 or \"instrument\""))?),
            None => return Err(bad(CMD, "`slot` required with `param`")),
        };
        let param = param_id(CMD, p, "param")?;
        let knob = knobs.get_mut(index).ok_or_else(|| bad(CMD, "no such knob"))?;
        let track = e.session().track(t).ok_or_else(|| bad(CMD, "no track"))?;
        let before = knob.targets.len();
        knob.targets.retain(|x| !(x.param == param && resolve(track, x).map_or(x.slot, |l| l.slot) == slot));
        if knob.targets.len() == before {
            return Err(bad(CMD, "the knob doesn't drive that parameter"));
        }
    }
    store(e, t, knobs)?;
    Ok(json!({"track": t}))
}

fn reset(e: &mut Engine, p: &Value) -> Result<Value> {
    let t = track_of(e, "controls.reset", p)?;
    extension::set::<Stored>(e.session_mut(), Scope::Track(t), CONTROLS_KEY, None)?;
    Ok(json!({"track": t}))
}

#[cfg(test)]
mod tests {
    use crate::Engine;
    use serde_json::{Value, json};
    use soundcraft_model::TrackId;

    fn synth(e: &mut Engine) -> TrackId {
        let t = e.execute("track.new", &json!({"kind": "instrument"})).unwrap()["tracks"][0].as_u64().unwrap();
        e.execute("mix.instrument", &json!({"track": t, "plugin": "subtractive_synth"})).unwrap();
        TrackId(t)
    }

    fn knobs(e: &mut Engine, t: TrackId) -> Vec<Value> {
        e.execute("controls.get", &json!({"track": t.0})).unwrap()["knobs"].as_array().unwrap().clone()
    }

    fn param(e: &Engine, t: TrackId, id: &str) -> f32 {
        e.session().track(t).unwrap().instrument.as_ref().unwrap().params[id]
    }

    #[test]
    fn a_knob_drives_every_parameter_across_its_range_and_undoes_as_one_step() {
        let mut e = Engine::default();
        let t = synth(&mut e);
        assert!(knobs(&mut e, t).iter().any(|k| k["name"] == "Cutoff"), "a synth has default knobs");
        e.execute("controls.map", &json!({"track": t.0, "knob": 0, "slot": "instrument", "param": "resonance", "invert": true})).unwrap();
        let before = (param(&e, t, "cutoff"), param(&e, t, "resonance"));
        e.execute("controls.set_value", &json!({"track": t.0, "knob": 0, "value": 1.0})).unwrap();
        let high = (param(&e, t, "cutoff"), param(&e, t, "resonance"));
        e.execute("controls.set_value", &json!({"track": t.0, "knob": 0, "value": 0.0})).unwrap();
        let low = (param(&e, t, "cutoff"), param(&e, t, "resonance"));
        assert!(high.0 > low.0 && high.1 < low.1, "one rises and the inverted one falls: {low:?} {high:?}");
        e.execute("edit.undo", &json!({})).unwrap();
        e.execute("edit.undo", &json!({})).unwrap();
        assert_eq!((param(&e, t, "cutoff"), param(&e, t, "resonance")), before);
    }

    #[test]
    fn a_knob_stands_where_its_automation_plays() {
        let mut e = Engine::default();
        let t = synth(&mut e);
        for (at, value) in [(0, 200.0), (48_000, 8000.0)] {
            e.execute("automation.set_point", &json!({"track": t.0, "param": "plugin:instrument:cutoff", "at": at, "value": value})).unwrap();
        }
        let at =
            |e: &mut Engine, at: i64| e.execute("controls.get", &json!({"track": t.0, "at": at})).unwrap()["knobs"][0]["value"].as_f64().unwrap();
        assert!(at(&mut e, 48_000) > at(&mut e, 0));
    }

    #[test]
    fn a_range_limits_the_knob_and_reset_brings_the_defaults_back() {
        let mut e = Engine::default();
        let t = synth(&mut e);
        let defaults = knobs(&mut e, t);
        e.execute(
            "controls.map",
            &json!({"track": t.0, "knob": 0, "replace": true, "slot": "instrument", "param": "cutoff", "min": 200.0, "max": 800.0}),
        )
        .unwrap();
        e.execute("controls.set_value", &json!({"track": t.0, "knob": 0, "value": 1.0})).unwrap();
        assert!(param(&e, t, "cutoff") <= 801.0);
        e.execute("controls.unmap", &json!({"track": t.0, "knob": 1})).unwrap();
        assert!(knobs(&mut e, t).len() < defaults.len());
        e.execute("controls.reset", &json!({"track": t.0})).unwrap();
        assert_eq!(knobs(&mut e, t).len(), defaults.len());
    }

    #[test]
    fn a_target_stops_driving_when_its_plugin_is_gone() {
        let mut e = Engine::default();
        let t = synth(&mut e);
        e.execute("mix.insert", &json!({"track": t.0, "slot": 0, "plugin": "compressor"})).unwrap();
        e.execute("controls.map", &json!({"track": t.0, "slot": 0, "param": "threshold"})).unwrap();
        let last = knobs(&mut e, t).len() - 1;
        e.execute("mix.insert", &json!({"track": t.0, "slot": 0, "plugin": "gain"})).unwrap();
        assert_eq!(knobs(&mut e, t)[last]["available"], false);
        assert!(e.execute("controls.set_value", &json!({"track": t.0, "knob": last, "value": 0.5})).is_err());
    }
}
