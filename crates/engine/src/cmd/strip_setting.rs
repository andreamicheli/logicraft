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
            "{track? | tracks?: the first is copied} → {setting} — the strip's plug-ins, instrument and sends, for `strip.paste` in this session",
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
    Ok(json!({"pasted": tracks.len()}))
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
