//! The MIDI effects of a track ([`soundcraft_mix::MidiFx`]): a chain its notes go through on their way to the instrument.

use super::extension::{self, Scope};
use super::{CommandSpec, always, bad, flag_param, track_param};
use crate::{Engine, Result, cmd};
use serde_json::{Map, Value, json};
use soundcraft_mix::{FxParam, FxType, FxValue, MAX_MIDI_FX, MIDI_FX_KEY, MIDI_FX_TYPES, MidiFx, midi_fx_type, read_midi_fx};
use soundcraft_model::{Session, TrackId, TrackKind};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            query "midifx.list_types",
            "List MIDI Effect Types",
            [],
            None,
            "{} — {types: [{type, label, about, params: [{id, label, kind, default, min?, max?, choices?}]}], most}",
            always,
            |_, _| Ok(json!({"types": MIDI_FX_TYPES.iter().map(type_json).collect::<Vec<_>>(), "most": MAX_MIDI_FX}))
        ),
        cmd!(
            query "midifx.get",
            "Get MIDI Effects",
            [],
            None,
            "{track?} — {track, effects: [{id, type, label, bypass, supported, params}]} in the order notes go through them",
            always,
            |e, p| {
                let t = track(e, "midifx.get", p)?;
                Ok(reply(e.session(), t))
            }
        ),
        cmd!(
            "midifx.add",
            "Add MIDI Effect",
            [],
            None,
            "{track?, type (midifx.list_types), params?: {..}, bypass?, index?: place in the chain, default last} — {id, track, effects}",
            always,
            add
        ),
        cmd!("midifx.remove", "Remove MIDI Effect", [], None, "{track?, id} — {track, effects}", always, |e, p| {
            edit(e, "midifx.remove", p, |chain, at| {
                chain.remove(at);
                Ok(())
            })
        }),
        cmd!("midifx.move", "Move MIDI Effect", [], None, "{track?, id, index: its new place} — {track, effects}", always, |e, p| {
            let to = index(p, "midifx.move")?.ok_or_else(|| bad("midifx.move", "`index` is required"))?;
            edit(e, "midifx.move", p, |chain, at| {
                let fx = chain.remove(at);
                chain.insert(to.min(chain.len()), fx);
                Ok(())
            })
        }),
        cmd!("midifx.bypass", "Bypass MIDI Effect", [], None, "{track?, id, value?: toggles without it} — {track, effects}", always, |e, p| {
            let value = p.get("value").map(|_| flag_param(p, "midifx.bypass", "value")).transpose()?;
            edit(e, "midifx.bypass", p, |chain, at| {
                if let Some(fx) = chain.get_mut(at) {
                    fx.bypass = value.unwrap_or(!fx.bypass);
                }
                Ok(())
            })
        }),
        cmd!(
            "midifx.set_params",
            "Set MIDI Effect Parameters",
            [],
            None,
            "{track?, id, params: {..}: those to change, null resets one} — {track, effects}",
            always,
            |e, p| {
                edit(e, "midifx.set_params", p, |chain, at| {
                    let Some(fx) = chain.get_mut(at) else { return Ok(()) };
                    let ty = midi_fx_type(&fx.kind)
                        .ok_or_else(|| bad("midifx.set_params", format!("this version of SoundCraft has no MIDI effect `{}`", fx.kind)))?;
                    patch("midifx.set_params", ty, p, &mut fx.params)
                })
            }
        ),
    ]
}

/// The track `p` names, or the selected one, when notes go through it.
fn track(e: &Engine, cmd: &str, p: &Value) -> Result<TrackId> {
    let id = match track_param(e, cmd, p, "track")? {
        Some(id) => id,
        None => match e.target_tracks()[..] {
            [id] => id,
            _ => return Err(bad(cmd, "pass `track` or select one track")),
        },
    };
    let t = e.session().track(id).ok_or_else(|| bad(cmd, format!("no track with id {}", id.0)))?;
    if !matches!(t.kind, TrackKind::Instrument | TrackKind::Midi) {
        return Err(bad(cmd, format!("“{}” is not an instrument or MIDI track", t.name)));
    }
    Ok(id)
}

fn chain(s: &Session, t: TrackId) -> Vec<MidiFx> {
    s.track(t).map(|t| read_midi_fx(&t.extensions)).unwrap_or_default()
}

/// The chain of `t`, to be changed and stored again.
fn chain_to_edit(e: &Engine, cmd: &str, t: TrackId) -> Result<Vec<MidiFx>> {
    let chain = chain(e.session(), t);
    let kept = e.session().track(t).and_then(|t| t.extensions.get(MIDI_FX_KEY)).map_or(0, |v| v.as_array().map_or(1, Vec::len));
    if chain.len() != kept {
        return Err(bad(cmd, format!("the track's `{MIDI_FX_KEY}` data can't be read whole; clear it with `extension.set` to start over")));
    }
    Ok(chain)
}

fn store(e: &mut Engine, t: TrackId, chain: &[MidiFx]) -> Result<()> {
    extension::set(e.session_mut(), Scope::Track(t), MIDI_FX_KEY, (!chain.is_empty()).then_some(&chain))?;
    Ok(())
}

pub(crate) fn add(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "midifx.add";
    let t = track(e, CMD, p)?;
    let mut chain = chain_to_edit(e, CMD, t)?;
    let known = || MIDI_FX_TYPES.iter().map(|t| t.id).collect::<Vec<_>>().join(", ");
    let kind = p.get("type").and_then(Value::as_str).ok_or_else(|| bad(CMD, format!("`type` is required: {}", known())))?;
    let ty = midi_fx_type(kind).ok_or_else(|| bad(CMD, format!("no MIDI effect `{kind}`; there are {}", known())))?;
    if chain.len() >= MAX_MIDI_FX {
        return Err(bad(CMD, format!("a track has at most {MAX_MIDI_FX} MIDI effects")));
    }
    let at = index(p, CMD)?.unwrap_or(chain.len()).min(chain.len());
    let mut params = Map::new();
    if p.get("params").is_some() {
        patch(CMD, ty, p, &mut params)?;
    }
    let id = chain.iter().map(|fx| fx.id).max().map_or(1, |id| id.saturating_add(1));
    chain.insert(at, MidiFx { id, kind: kind.into(), bypass: flag_param(p, CMD, "bypass")?, params });
    store(e, t, &chain)?;
    let mut out = reply(e.session(), t);
    if let Some(out) = out.as_object_mut() {
        out.insert("id".into(), id.into());
    }
    Ok(out)
}

/// Changes the effect `id` of a track with `f`, which gets the chain and its place there.
fn edit(e: &mut Engine, cmd: &str, p: &Value, f: impl FnOnce(&mut Vec<MidiFx>, usize) -> Result<()>) -> Result<Value> {
    let t = track(e, cmd, p)?;
    let was = chain_to_edit(e, cmd, t)?;
    let id = p.get("id").and_then(Value::as_u64).ok_or_else(|| bad(cmd, "`id` of an effect is required (`midifx.get`)"))?;
    let at = was.iter().position(|fx| fx.id == id).ok_or_else(|| bad(cmd, format!("the track has no MIDI effect with id {id}")))?;
    let mut chain = was.clone();
    f(&mut chain, at)?;
    if chain != was {
        store(e, t, &chain)?;
    }
    Ok(reply(e.session(), t))
}

fn index(p: &Value, cmd: &str) -> Result<Option<usize>> {
    match p.get("index") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_u64().and_then(|n| usize::try_from(n).ok()).map(Some).ok_or_else(|| bad(cmd, "`index` must be a whole number from 0")),
    }
}

/// Puts the checked `params` of `p` into `into`. All of them fit or nothing changes.
fn patch(cmd: &str, ty: &FxType, p: &Value, into: &mut Map<String, Value>) -> Result<()> {
    let given = p.get("params").and_then(Value::as_object).ok_or_else(|| bad(cmd, "`params` must be an object"))?;
    let mut new = into.clone();
    for (id, value) in given {
        let param = ty.params.iter().find(|p| p.id == id).ok_or_else(|| {
            let known: Vec<&str> = ty.params.iter().map(|p| p.id).collect();
            bad(cmd, format!("`{}` has no parameter `{id}`; there are {}", ty.id, known.join(", ")))
        })?;
        if value.is_null() {
            new.remove(id);
        } else {
            param.value.check(value).map_err(|e| bad(cmd, format!("`{id}` {e}")))?;
            new.insert(id.clone(), value.clone());
        }
    }
    *into = new;
    Ok(())
}

/// The kinds of effect on `t` that aren't bypassed, in order.
pub(super) fn types_on(t: &soundcraft_model::Track) -> Vec<String> {
    read_midi_fx(&t.extensions).into_iter().filter(|fx| !fx.bypass).map(|fx| fx.kind).collect()
}

fn reply(s: &Session, t: TrackId) -> Value {
    let effects = chain(s, t).into_iter().map(|fx| {
        let ty = midi_fx_type(&fx.kind);
        // What plays: the default where nothing is set, or where what is set doesn't fit.
        let params = ty.map_or(fx.params.clone(), |ty| {
            let value = |p: &FxParam| fx.params.get(p.id).filter(|v| p.value.check(v).is_ok()).cloned().unwrap_or_else(|| p.value.default_value());
            ty.params.iter().map(|p| (p.id.to_string(), value(p))).collect()
        });
        json!({
            "id": fx.id,
            "type": fx.kind,
            "label": ty.map_or(fx.kind.as_str(), |t| t.label),
            "bypass": fx.bypass,
            // One from a newer version passes notes on as they are.
            "supported": ty.is_some(),
            "params": params,
        })
    });
    json!({"track": t.0, "effects": effects.collect::<Vec<_>>()})
}

fn type_json(t: &FxType) -> Value {
    let params = t.params.iter().map(|p| {
        let mut out = json!({"id": p.id, "label": p.label, "default": p.value.default_value()});
        let more = match p.value {
            FxValue::Int { min, max, .. } => json!({"kind": "number", "min": min, "max": max}),
            FxValue::Switch { .. } => json!({"kind": "switch"}),
            FxValue::Choice { of, .. } => json!({"kind": "choice", "choices": of}),
            FxValue::List { min, max, .. } => json!({"kind": "numbers", "min": min, "max": max}),
        };
        if let (Some(out), Value::Object(more)) = (out.as_object_mut(), more) {
            out.extend(more);
        }
        out
    });
    json!({"type": t.id, "label": t.label, "about": t.about, "params": params.collect::<Vec<_>>()})
}
