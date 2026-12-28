//! What a track's instrument plays on each key, for the drum view of the piano roll: a drum instrument's sounds, or the
//! sampler's slices and single-key zones.

use super::{CommandSpec, always, bad};
use crate::{Engine, Result, cmd};
use serde_json::{Value, json};
use soundcraft_model::{SamplerProgram, Track};
use std::collections::BTreeMap;

/// The sampler's `play_mode` in which each key plays a slice.
const SLICES: f32 = 2.0;
const FIRST_SLICE: f32 = 36.0;

pub fn specs() -> Vec<CommandSpec> {
    vec![cmd!(
        noundo
        "midi.note_names",
        "Names of an Instrument's Keys",
        [],
        None,
        "{track} — the keys that play a sound of their own: a drum instrument's, or the sampler's slices and single-key zones. An instrument that plays every key alike has none → {names: [{pitch, name}]}",
        always,
        names
    )]
}

fn sampler(track: &Track, params: &BTreeMap<String, f32>) -> Vec<(u8, String)> {
    let program = SamplerProgram::of(&track.extensions);
    let value = |key: &str, default: f32| params.get(key).copied().unwrap_or(default);
    if value("play_mode", 0.0).round() == SLICES {
        // A sample without marks is one slice.
        let count = program.slices.len().max(1);
        let root = value("slice_root", FIRST_SLICE).round().clamp(0.0, 127.0) as usize;
        return (root..128.min(root + count)).enumerate().map(|(i, key)| (key as u8, format!("Slice {}", i + 1))).collect();
    }
    program
        .zones
        .iter()
        .filter(|z| z.key_low == z.key_high)
        .map(|z| (z.key_low, if z.name.is_empty() { soundcraft_midi::note_name(z.key_low) } else { z.name.clone() }))
        .collect()
}

/// The keys of `track`'s instrument that have a sound of their own, lowest first.
#[must_use]
pub fn key_names(track: &Track) -> Vec<(u8, String)> {
    let Some(ins) = &track.instrument else { return Vec::new() };
    let mut names = match ins.plugin.as_str() {
        "sampler" => sampler(track, &ins.params),
        "drum_synth" => {
            (35..=59).filter(|p| soundcraft_dsp::drum_has_key(*p)).filter_map(|p| Some((p, soundcraft_midi::gm_drum_name(p)?.to_owned()))).collect()
        }
        _ => Vec::new(),
    };
    names.sort();
    names.dedup_by_key(|n| n.0);
    names
}

fn names(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "midi.note_names";
    let id = super::track_param(e, CMD, p, "track")?.ok_or_else(|| bad(CMD, "`track` must name a track"))?;
    let track = e.session().track(id).ok_or_else(|| bad(CMD, "no such track"))?;
    let names: Vec<Value> = key_names(track).into_iter().map(|(pitch, name)| json!({"pitch": pitch, "name": name})).collect();
    Ok(json!({"track": id, "names": names}))
}

#[cfg(test)]
mod tests {
    use super::key_names;
    use soundcraft_model::{Insert, SamplerProgram, TrackKind};

    #[test]
    fn a_drum_instrument_and_a_sliced_sample_name_their_keys_and_a_synth_has_none() {
        let mut e = crate::demo::demo_engine();
        let id = e.session().tracks.iter().find(|t| t.kind == TrackKind::Instrument).unwrap().id;
        let t = e.session_mut().track_mut(id).unwrap();
        t.instrument = Some(Insert::new("drum_synth"));
        let names = key_names(t);
        assert!(names.iter().any(|n| n.0 == 36) && names.iter().all(|n| n.0 != 60));
        let mut sampler = Insert::new("sampler");
        sampler.params.insert("play_mode".into(), 2.0);
        sampler.params.insert("slice_root".into(), 40.0);
        t.instrument = Some(sampler);
        let program = SamplerProgram { slices: vec![0.0, 0.25, 0.5], ..Default::default() };
        t.extensions.insert(soundcraft_model::SAMPLER_KEY.into(), program.to_value().unwrap());
        let keys: Vec<u8> = key_names(t).iter().map(|n| n.0).collect();
        assert_eq!(keys, [40, 41, 42]);
        t.instrument = Some(Insert::new("poly_synth"));
        assert!(key_names(t).is_empty());
    }
}
