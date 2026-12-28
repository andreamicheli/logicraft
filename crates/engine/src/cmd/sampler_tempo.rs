//! `sampler.follow_tempo`: the Sampler's sample keeps to the session tempo, pitch and slices unchanged. The command
//! says so in the track's data; [`crate::warp::follow_samplers`] stretches the audio, in the same undo step.

use super::sampler_instrument::{insert, program, region, sampler_track, store};
use super::{CommandSpec, always, bad, str_param};
use crate::warp::RATIOS;
use crate::{Engine, Result, cmd};
use serde_json::{Value, json};
use soundcraft_dsp::warp::Algorithm;
use soundcraft_model::{SamplerFollow, SamplerProgram};

const FOLLOW: &str = "sampler.follow_tempo";

pub fn specs() -> Vec<CommandSpec> {
    vec![cmd!(
        "sampler.follow_tempo",
        "Sampler Follows Tempo",
        [],
        None,
        "{track?, on?: bool (toggles without it), bpm?: the sample's own tempo (else a guess from its length, as a loop of 1, 2, 4, 8.. beats), algorithm?: slicing|rhythmic|monophonic|polyphonic|speed}: stretch the sample and its slices to the tempo at the start of the session, at the same pitch; zones keep their speed → {track, follow_tempo: {source, bpm, algorithm} | null}",
        always,
        follow
    )]
}

pub(super) fn told(f: Option<&SamplerFollow>) -> Value {
    f.map_or(Value::Null, |f| json!({"source": f.source, "bpm": f.bpm, "algorithm": f.algorithm}))
}

/// Whether the zones play in place of the sample.
fn plays_zones(p: &SamplerProgram, mode: f32) -> bool {
    !p.zones.is_empty() && mode.round() != 2.0
}

fn follow(e: &mut Engine, p: &Value) -> Result<Value> {
    let t = sampler_track(e, FOLLOW, p)?;
    let mut prog = program(e, t);
    let changes = p.get("bpm").is_some() || p.get("algorithm").is_some();
    let on = p.get("on").and_then(Value::as_bool).unwrap_or(changes || prog.follow.is_none());
    let old = prog.follow.take();
    if !on {
        // The audio as it was loaded.
        if let Some(source) = old.map(|f| f.source) {
            super::sampler_instrument::insert_mut(e, FOLLOW, t)?.sample = Some(source);
        }
        store(e, t, prog)?;
        return Ok(json!({"track": t, "follow_tempo": null}));
    }
    let mode = insert(e, FOLLOW, t)?.params.get("play_mode").copied().unwrap_or(0.0);
    if plays_zones(&prog, mode) {
        return Err(bad(FOLLOW, "this Sampler plays its zones, and zones keep their own speed"));
    }
    let session = e.session().tempo.tempo_at_tick(0);
    let (sample, _, from, to) = region(e, FOLLOW, t)?;
    let bpm = match (p.get("bpm"), &old) {
        (Some(v), _) => v.as_f64().filter(|b| (20.0..=999.0).contains(b)).ok_or_else(|| bad(FOLLOW, "`bpm` must be 20 to 999"))?,
        (None, Some(f)) => f.bpm,
        (None, None) => guess(to.saturating_sub(from) as f64 / e.session().sample_rate.as_f64(), session),
    };
    if !RATIOS.contains(&(bpm / session)) {
        return Err(bad(FOLLOW, "the sample's tempo must be within a quarter and four times the session's"));
    }
    let algorithm = match (str_param(p, "algorithm"), &old) {
        (Some(id), _) => Algorithm::from_id(id)
            .ok_or_else(|| bad(FOLLOW, "`algorithm` must be slicing, rhythmic, monophonic, polyphonic or speed"))?
            .id()
            .to_owned(),
        (None, Some(f)) => f.algorithm.clone(),
        // What is cut into slices is mostly drums.
        (None, None) => if prog.slices.is_empty() { Algorithm::Polyphonic } else { Algorithm::Rhythmic }.id().to_owned(),
    };
    let (source, made) = old.map_or((sample, None), |f| (f.source, f.made));
    let follow = SamplerFollow { source, bpm, algorithm, made };
    let reply = told(Some(&follow));
    prog.follow = Some(follow);
    store(e, t, prog)?;
    Ok(json!({"track": t, "follow_tempo": reply}))
}

/// The tempo nearest `session` at which `seconds` is 1, 2, 4, 8.. beats.
fn guess(seconds: f64, session: f64) -> f64 {
    let doublings = (seconds * session / 60.0).max(1e-3).log2().round().max(0.0);
    let bpm = 60.0 * doublings.exp2() / seconds.max(1e-3);
    // Shorter than a beat: it says nothing of a tempo.
    if (20.0..=999.0).contains(&bpm) && RATIOS.contains(&(bpm / session)) { (bpm * 1000.0).round() / 1000.0 } else { session }
}
