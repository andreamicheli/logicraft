//! Keeps the samples of Samplers that follow the tempo in step with it. The whole sample is stretched evenly, so slices,
//! loops, start and end, which are fractions of it, stay where they are in the sound.

use super::render::Job;
use super::stock::{Made, Missing, Stock, Task};
use super::{set_transients, transients};
use soundcraft_dsp::warp::{Algorithm, Pin, WarpMap};
use soundcraft_model::{FileFormat, SAMPLER_KEY, SamplerFollow, SamplerProgram, SamplerStretched, Session, SourceId, Track, TrackId};
use std::collections::BTreeSet;
use std::sync::Arc;

/// The slowest and fastest a sample is stretched to, as its new length over the old.
pub(crate) const RATIOS: std::ops::RangeInclusive<f64> = 0.25..=4.0;
/// Ratios nearer than this play the same: under a millisecond in a minute.
const SAME: f64 = 1e-5;

/// Brings the stretched samples of `doc` up to date; as [`super::follow`].
pub(crate) fn follow_samplers(before: &Session, doc: &mut Arc<Session>, stock: &mut Stock) -> Vec<String> {
    let bpm = doc.tempo.tempo_at_tick(0);
    let stale: Vec<(TrackId, SamplerProgram, SamplerFollow)> = doc
        .tracks
        .iter()
        .filter(|t| t.extensions.get(SAMPLER_KEY).is_some_and(|v| v.get("follow").is_some()))
        .filter_map(|t| {
            let p = SamplerProgram::of(&t.extensions);
            let f = p.follow.clone()?;
            let playing = t.instrument.as_ref().filter(|i| i.plugin == "sampler").and_then(|i| i.sample);
            let fits = playing == Some(f.made.as_ref().map_or(f.source, |m| m.source)) && in_step(&f, bpm);
            (!fits).then_some((t.id, p, f))
        })
        .collect();
    let mut problems = Vec::new();
    for (t, program, f) in stale {
        let s = Arc::make_mut(doc);
        let old = f.made.as_ref().map(|m| m.source);
        let Some(sample) = s.track_mut(t).and_then(|t| t.instrument.as_mut()).filter(|i| i.plugin == "sampler").map(|i| &mut i.sample) else {
            keep(s, t, program, None);
            continue;
        };
        if *sample != Some(old.unwrap_or(f.source)) {
            // Another sample was loaded, or none.
            keep(s, t, program, None);
            continue;
        }
        let made = match stretched(s, &f, f.bpm / bpm, stock) {
            Ok(made) => made,
            Err(Missing::Listed) => continue,
            Err(Missing::Failed(why)) => {
                let name = s.track(t).map_or_else(String::new, |t| t.name.clone());
                problems.push(format!("The Sampler on “{name}” does not follow the tempo: {why}"));
                continue;
            }
        };
        if let Some(i) = s.track_mut(t).and_then(|t| t.instrument.as_mut()) {
            i.sample = Some(made.as_ref().map_or(f.source, |m| m.source));
        }
        keep(s, t, program, Some(SamplerFollow { made, ..f }));
    }
    let made = |s: &Session| -> BTreeSet<SourceId> {
        let made = |t: &Track| t.extensions.get(SAMPLER_KEY)?.get("follow")?.get("made")?.get("source")?.as_u64();
        s.tracks.iter().filter_map(made).map(SourceId).collect()
    };
    let now = made(doc);
    for old in made(before).difference(&now) {
        if doc.source(*old).is_some() {
            forget(Arc::make_mut(doc), *old);
        }
    }
    problems
}

fn in_step(f: &SamplerFollow, bpm: f64) -> bool {
    let ratio = f.bpm / bpm;
    match &f.made {
        Some(m) => (m.ratio - ratio).abs() < SAME && m.algorithm == f.algorithm,
        None => (ratio - 1.0).abs() < SAME,
    }
}

fn keep(s: &mut Session, t: TrackId, mut program: SamplerProgram, follow: Option<SamplerFollow>) {
    program.follow = follow;
    let Some(t) = s.track_mut(t) else { return };
    match program.to_value() {
        Some(v) => t.extensions.insert(SAMPLER_KEY.into(), v),
        None => t.extensions.remove(SAMPLER_KEY),
    };
}

/// The audio of `f` made `ratio` times as long; `None` when that is the audio itself.
fn stretched(s: &mut Session, f: &SamplerFollow, ratio: f64, stock: &mut Stock) -> Result<Option<SamplerStretched>, Missing> {
    if (ratio - 1.0).abs() < SAME {
        return Ok(None);
    }
    if !RATIOS.contains(&ratio) {
        return Err(Missing::Failed("the session's tempo is too far from the sample's".into()));
    }
    let audio = super::follow::audio_of(s, f.source)?;
    if transients(s, f.source.0).is_none() {
        let task = Task::Transients { audio: Arc::clone(&audio), rate: s.sample_rate, sensitivity: 0.5 };
        if let Made::Transients(found) = stock.get(task)? {
            set_transients(s, f.source.0, Some(found));
        }
    }
    let frames = soundcraft_mix::source_frames(&audio) as f64;
    let job = Job {
        audio,
        rate: s.sample_rate,
        attacks: transients(s, f.source.0).unwrap_or_default(),
        algorithm: Algorithm::from_id(&f.algorithm).unwrap_or_default(),
        map: WarpMap::new([Pin { src: 0.0, out: 0.0 }, Pin { src: frames, out: frames * ratio }]),
        notes: Vec::new(),
        len: (frames * ratio).round().max(1.0) as usize,
    };
    let Made::Audio(audio) = stock.get(Task::Render(job))? else { return Err(Missing::Failed("it could not be rendered".into())) };
    let name = s.source(f.source).map_or_else(|| "Sample".to_owned(), |x| x.name.clone());
    let source = crate::io::add_source(s, &format!("{name}-Tempo"), audio, None, FileFormat::Wav);
    Ok(Some(SamplerStretched { source, ratio, algorithm: f.algorithm.clone() }))
}

/// Lets go of stretched audio that nothing plays any more. Undo has it.
fn forget(s: &mut Session, old: SourceId) {
    let only = BTreeSet::from([old]);
    if s.clips_using(old).next().is_some() || crate::plugins_playing(s, &only).next().is_some() {
        return;
    }
    s.pool.discard(old);
    s.sources.retain(|x| x.id != old);
    s.edit.selected_sources.retain(|x| *x != old);
    set_transients(s, old.0, None);
}
