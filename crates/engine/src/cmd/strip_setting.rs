//! A channel strip's setting as a whole: copied, pasted onto another strip, or cleared.

use super::{bad, has_selection, tracks_required};
use crate::{CommandSpec, Engine, Result, cmd};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use soundcraft_model::{Insert, Mixer, SAMPLER_KEY, SendSlot, TrackKind};

pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            query "strip.copy",
            "Copy Channel Setting",
            [],
            None,
            "{track?} → {setting} — the strip's plug-ins, instrument and sends, for `strip.paste` in this session",
            has_selection,
            copy
        ),
        cmd!(
            "strip.paste",
            "Paste Channel Setting",
            [],
            None,
            "{tracks?, setting} — replaces the plug-ins and sends; the instrument goes onto instrument tracks",
            has_selection,
            paste
        ),
        cmd!(
            "strip.clear",
            "Clear Channel Setting",
            [],
            None,
            "{tracks?, what?: inserts|sends|all} — all also puts volume and pan back",
            has_selection,
            clear
        ),
        cmd!(
            "strip.paste_plugin",
            "Paste Plug-in Setting",
            [],
            None,
            "{track?, slot: 0..9 | \"instrument\", plugin: the id the setting was taken from, params: {id: number}, state?: base64 (a hosted plug-in's own), preset?} — sets all of it on the same plug-in, as one undo step",
            has_selection,
            paste_plugin
        ),
    ]
}

#[derive(Serialize, Deserialize)]
struct Setting {
    inserts: Vec<Option<Insert>>,
    sends: Vec<Option<SendSlot>>,
    instrument: Option<Insert>,
    sampler: Option<Value>,
}

fn copy(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "strip.copy";
    let id = *tracks_required(e, CMD, p)?.first().ok_or_else(|| bad(CMD, "no track"))?;
    let t = e.session().track(id).ok_or_else(|| bad(CMD, "no such track"))?;
    let setting = Setting {
        inserts: t.mixer.inserts.clone(),
        sends: t.mixer.sends.clone(),
        instrument: t.instrument.clone(),
        sampler: t.extensions.get(SAMPLER_KEY).cloned(),
    };
    Ok(json!({"setting": serde_json::to_value(setting).map_err(|err| bad(CMD, err.to_string()))?}))
}

fn paste(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "strip.paste";
    let tracks = tracks_required(e, CMD, p)?;
    let setting = Setting::deserialize(p.get("setting").unwrap_or(&Value::Null)).map_err(|err| bad(CMD, format!("`setting`: {err}")))?;
    let s = e.session_mut();
    for id in &tracks {
        let Some(t) = s.track_mut(*id) else { continue };
        if matches!(t.kind, TrackKind::Folder | TrackKind::Vca | TrackKind::Midi | TrackKind::Video) {
            return Err(bad(CMD, format!("`{}` has no strip to paste onto", t.name)));
        }
        for (slot, x) in t.mixer.inserts.iter_mut().zip(setting.inserts.iter().chain(std::iter::repeat(&None))) {
            slot.clone_from(x);
        }
        for (slot, x) in t.mixer.sends.iter_mut().zip(setting.sends.iter().chain(std::iter::repeat(&None))) {
            // A send to the bus that feeds the track would feed back.
            *slot = x.clone().filter(|x| x.target != t.mixer.input);
            if let Some(send) = slot {
                send.level_db = if send.level_db.is_finite() { send.level_db.clamp(-144.0, 12.0) } else { -144.0 };
            }
        }
        if t.kind == TrackKind::Instrument && setting.instrument.is_some() {
            t.instrument.clone_from(&setting.instrument);
            match &setting.sampler {
                Some(v) => t.extensions.insert(SAMPLER_KEY.into(), v.clone()),
                None => t.extensions.remove(SAMPLER_KEY),
            };
        }
    }
    // The players load the pasted states into new instances.
    for id in &tracks {
        for slot in (0..soundcraft_model::INSERT_SLOTS).chain([soundcraft_mix::INSTRUMENT_SLOT]) {
            e.replace_plugin_state(*id, slot);
        }
    }
    Ok(json!({"pasted": tracks.len()}))
}

fn paste_plugin(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "strip.paste_plugin";
    let id = *tracks_required(e, CMD, p)?.first().ok_or_else(|| bad(CMD, "no track"))?;
    let slot = match p.get("slot") {
        Some(Value::String(s)) if s == "instrument" => soundcraft_mix::INSTRUMENT_SLOT,
        v => v.and_then(Value::as_u64).and_then(|v| usize::try_from(v).ok()).ok_or_else(|| bad(CMD, "`slot` must be 0..9 or \"instrument\""))?,
    };
    let params: std::collections::BTreeMap<String, f32> =
        Deserialize::deserialize(p.get("params").unwrap_or(&Value::Null)).map_err(|err: serde_json::Error| bad(CMD, format!("`params`: {err}")))?;
    let state = match p.get("state") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_str().filter(|s| soundcraft_model::b64::decode(s).is_some()).ok_or_else(|| bad(CMD, "`state` is not valid base64"))?),
    };
    let s = e.session_mut();
    let t = s.track_mut(id).ok_or_else(|| bad(CMD, "no such track"))?;
    let held = if slot == soundcraft_mix::INSTRUMENT_SLOT { t.instrument.as_mut() } else { t.mixer.inserts.get_mut(slot).and_then(Option::as_mut) };
    let held = held.ok_or_else(|| bad(CMD, "there is no plugin in that slot"))?;
    if p.get("plugin").and_then(Value::as_str) != Some(held.plugin.as_str()) {
        return Err(bad(CMD, "the slot holds another plugin"));
    }
    held.params = params.into_iter().filter(|(_, v)| v.is_finite()).collect();
    held.state = state.map(str::to_owned);
    if let Some(preset) = p.get("preset").and_then(Value::as_str) {
        held.preset = preset.chars().take(128).collect();
    }
    e.replace_plugin_state(id, slot);
    Ok(json!({"track": id}))
}

fn clear(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "strip.clear";
    let what = super::str_param(p, "what").unwrap_or("all");
    if !["inserts", "sends", "all"].contains(&what) {
        return Err(bad(CMD, "`what` must be `inserts`, `sends` or `all`"));
    }
    let tracks = tracks_required(e, CMD, p)?;
    let s = e.session_mut();
    for id in &tracks {
        let Some(t) = s.track_mut(*id) else { continue };
        if what != "sends" {
            t.mixer.inserts.iter_mut().for_each(|x| *x = None);
        }
        if what != "inserts" {
            t.mixer.sends.iter_mut().for_each(|x| *x = None);
        }
        if what == "all" {
            t.mixer.volume_db = 0.0;
            t.mixer.pan = Mixer::new(t.format).pan;
        }
    }
    Ok(json!({"cleared": tracks.len()}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copied_setting_pastes_onto_another_strip_and_clears_in_one_step() {
        let mut e = crate::demo::demo_engine();
        let paste = json!({"tracks": ["Kick"], "slot": 0, "plugin": "eq_7band", "params": {}, "state": "c3RhdGU="});
        e.execute("strip.paste_plugin", &paste).unwrap();
        assert_eq!(e.session().track_by_name("Kick").unwrap().mixer.inserts[0].as_ref().unwrap().state.as_deref(), Some("c3RhdGU="));
        let setting = e.execute("strip.copy", &json!({"tracks": ["Kick"]})).unwrap()["setting"].clone();
        let strip = |e: &Engine, name: &str| e.session().track_by_name(name).unwrap().mixer.inserts.clone();
        let before = strip(&e, "Snare");
        e.execute("strip.paste", &json!({"tracks": ["Snare"], "setting": setting})).unwrap();
        assert_eq!(strip(&e, "Snare"), strip(&e, "Kick"));
        e.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(strip(&e, "Snare"), before);
        e.execute("strip.clear", &json!({"tracks": ["Kick"]})).unwrap();
        assert!(strip(&e, "Kick").iter().all(Option::is_none));
    }
}
