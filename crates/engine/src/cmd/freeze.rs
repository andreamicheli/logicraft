//! `track.freeze`: render a track's clips through its instrument and inserts, play that render
//! instead with the plugins unloaded, and refuse what would change the sound until it is unfrozen.
use super::{CommandSpec, bad, has_selection};

use crate::{Engine, EngineError, Result, cmd};
use serde_json::{Value, json};
use soundcraft_model::{AutoParam, Session, Track, TrackId};

const ID: &str = "track.freeze";

pub fn specs() -> Vec<CommandSpec> {
    vec![cmd!(
        "track.freeze",
        "Freeze",
        ["Track"],
        None,
        "{tracks?, value?: bool} → {value, tracks} — freezes audio and instrument tracks: their clips are rendered through trim, instrument and inserts, the render plays instead and the plugins are unloaded; `value: false` unfreezes. Volume, pan, mute and sends stay live",
        has_selection,
        freeze
    )]
}

fn freeze(e: &mut Engine, p: &Value) -> Result<Value> {
    let tracks = super::tracks_required(e, ID, p)?;
    let s = e.session();
    let target = p.get("value").and_then(Value::as_bool).unwrap_or_else(|| !tracks.iter().all(|t| s.track(*t).is_some_and(|tr| tr.frozen)));
    for t in &tracks {
        if target {
            if e.grid_feed().track(*t).is_some_and(|x| x.cells) {
                return Err(bad(ID, "cells of the Clip Grid play on the track: switch it to its regions first"));
            }
            crate::io::freeze_track(e, *t)?;
        } else {
            unfreeze(e.session_mut(), *t);
        }
    }
    Ok(json!({"value": target, "tracks": tracks}))
}

fn unfreeze(s: &mut Session, t: TrackId) {
    let Some(tr) = s.track_mut(t) else { return };
    let render = tr.freeze().map(|f| f.source);
    tr.frozen = false;
    tr.extensions.remove(soundcraft_model::FREEZE_EXTENSION);
    // The render goes with it, unless a copy of the track or a clip plays it too.
    let Some(src) = render else { return };
    if s.clips_using(src).next().is_none() && !s.tracks.iter().any(|t| t.freeze().is_some_and(|f| f.source == src)) {
        s.sources.retain(|f| f.id != src);
        s.pool.remove(src);
    }
}

/// What the render of a frozen track was made from.
fn made_from(s: &Session, t: &Track) -> Value {
    let clips: Vec<_> = t
        .clips()
        .iter()
        .map(|c| (c.start, c.length, &c.content, c.gain_db, &c.gain_env, &c.fade_in, &c.fade_out, c.muted, c.stretch, &c.extensions))
        .collect();
    let curves: Vec<_> = t.automation.iter().filter(|l| matches!(l.param, AutoParam::Plugin { .. })).collect();
    let mut extensions = t.extensions.clone();
    extensions.remove(soundcraft_model::FREEZE_EXTENSION);
    let m = &t.mixer;
    // Warp renders its regions anew after a change of tempo, and an instrument plays by it.
    let warped = t.clips().iter().any(|c| c.extensions.contains_key(crate::warp::KEY));
    let tempo = (t.instrument.is_some() || warped).then_some(&s.tempo);
    // Clip Effects, the MIDI offset and the MIDI real-time properties are kept beside the clips.
    let settings: Vec<_> = s.edit.values.iter().filter(|(key, _)| plays_into(key, t)).collect();
    // Cells of the Clip Grid are not in the render, so none may come to a frozen track.
    let cells: Vec<_> = soundcraft_mix::cells(t).map(|(c, _)| c.id).collect();
    let render = t.freeze().is_some_and(|f| s.source(f.source).is_some());
    json!([
        clips,
        cells,
        settings,
        curves,
        extensions,
        t.instrument,
        m.inserts,
        m.trim_db,
        m.phase_invert,
        m.record_arm,
        m.input_monitor,
        t.format,
        tempo,
        render
    ])
}

/// Whether the edit value called `key` is a setting of the sound of `t`.
fn plays_into(key: &str, t: &Track) -> bool {
    let ends = |rest: &str, id: u64| rest.split('.').any(|part| part.parse() == Ok(id));
    if let Some(rest) = key.strip_prefix("clip_fx.") {
        return t.clips().iter().any(|c| ends(rest, c.id.0));
    }
    let of_track = key.strip_prefix("midi.offset.").or_else(|| key.strip_prefix("rtp."));
    of_track.is_some_and(|rest| rest.split('.').next().and_then(|id| id.parse().ok()) == Some(t.id.0))
}

/// Refuses a change to what a track that stays frozen was rendered from.
pub(crate) fn guard(command: &str, before: &Session, after: &Session) -> Result<()> {
    for old in before.tracks.iter().filter(|t| t.freeze().is_some()) {
        let Some(new) = after.track(old.id).filter(|n| n.freeze() == old.freeze()) else { continue };
        if made_from(before, old) != made_from(after, new) {
            return Err(EngineError::Disabled(command.into(), format!("`{}` is frozen. Unfreeze it first.", old.name)));
        }
    }
    Ok(())
}

pub(crate) fn refuse(message: String) -> EngineError {
    bad(ID, message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use soundcraft_model::time::Range;

    fn bounce(e: &Engine) -> Vec<Vec<f32>> {
        soundcraft_mix::render_range(e.session(), Range::new(0, e.session().sample_rate.samples(6.0)), 512)
    }

    fn close(a: &[Vec<f32>], b: &[Vec<f32>]) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 2.0e-3))
    }

    #[test]
    fn a_frozen_instrument_track_bounces_the_same_with_nothing_loaded_and_refuses_edits() {
        let mut e = crate::demo::demo_engine();
        let t = e.session().track_by_name("Keys").map(|t| t.id).unwrap();
        e.execute("mix.insert", &json!({"track": t.0, "slot": 0, "plugin": "compressor"})).unwrap();
        let live = bounce(&e);
        e.execute("track.freeze", &json!({"tracks": [t.0], "value": true})).unwrap();
        let track = e.session().track(t).unwrap();
        assert!(track.freeze().is_some() && track.loaded_instrument().is_none() && track.loaded_inserts().is_empty());
        assert!(close(&live, &bounce(&e)), "the bounce is as before");
        // Saved with the session, the render included.
        let saved = Session::from_json(&e.session().to_json().unwrap()).unwrap();
        assert_eq!(saved.track(t).unwrap().freeze(), e.session().track(t).unwrap().freeze());

        let held = e.session_arc();
        for (id, params) in [
            ("mix.insert_bypass", json!({"track": t.0, "slot": 0, "value": true})),
            ("mix.insert_param", json!({"track": t.0, "slot": "instrument", "param": "cutoff", "value": 500.0})),
        ] {
            let refused = e.execute(id, &params).unwrap_err().to_string();
            assert!(refused.contains("frozen"), "{id}: {refused}");
        }
        assert_eq!(e.session(), &*held);
        // The fader stays live.
        e.execute("mix.volume", &json!({"tracks": [t.0], "db": -6.0})).unwrap();

        e.execute("edit.undo", &json!({})).unwrap();
        e.execute("edit.undo", &json!({})).unwrap();
        assert!(e.session().track(t).unwrap().freeze().is_none());
        assert!(close(&live, &bounce(&e)));
    }

    fn refused(e: &mut Engine, id: &str, params: Value) {
        let held = e.session_arc();
        let message = e.execute(id, &params).unwrap_err().to_string();
        assert!(message.contains("is frozen. Unfreeze it first."), "{id}: {message}");
        assert_eq!(e.session(), &*held, "{id} changed something");
    }

    /// The edits that reach a track's sound without touching its plugins.
    #[test]
    fn edits_kept_beside_the_regions_are_refused_on_a_frozen_track_too() {
        let mut e = crate::demo::demo_engine();
        let track = |e: &Engine, name: &str| e.session().track_by_name(name).unwrap().id;
        let (bass, keys) = (track(&e, "Bass"), track(&e, "Keys"));
        e.execute("warp.track", &json!({"tracks": [bass.0], "on": true})).unwrap();
        let clip = |e: &Engine, t| e.session().track(t).unwrap().clips()[0].id.0;
        let (audio, midi) = (clip(&e, bass), clip(&e, keys));
        e.execute("track.freeze", &json!({"tracks": [bass.0, keys.0], "value": true})).unwrap();

        // Warp would render the region anew at another tempo.
        refused(&mut e, "event.tempo", json!({"bpm": 90.0}));
        refused(&mut e, "clip.effects_set", json!({"clips": [audio], "params": {"gain": 6.0}}));
        refused(&mut e, "region.set_params", json!({"clips": [midi], "transpose": 5}));
        refused(&mut e, "grid.cell_new", json!({"track": keys.0, "scene": 1}));

        // And a track with cells doesn't freeze: they would fall silent.
        let pad = track(&e, "Lead");
        e.execute("grid.cell_new", &json!({"track": pad.0, "scene": 1})).unwrap();
        let message = e.execute("track.freeze", &json!({"tracks": [pad.0], "value": true})).unwrap_err().to_string();
        assert!(message.contains("Clip Grid"), "{message}");
    }
}
