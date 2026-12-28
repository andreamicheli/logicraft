//! The audio file behind a region: changing it for all regions that play it, and where it crosses zero. A change makes
//! a new file and leaves the old one as it was.

use super::{CommandSpec, always, bad, clip_id, position_param, str_param};
use crate::warp::{self, Layout, WarpClip};
use crate::{Engine, Result, cmd};
use craft_audio::AudioBuffer;
use serde_json::{Value, json};
use soundcraft_dsp::offline;
use soundcraft_model::{Clip, ClipContent, FadeShape, Session, SourceAudio, SourceId};
use soundcraft_time::{SampleRate, Samples};
use std::ops::Range;
use std::sync::Arc;

const PROCESS: &str = "file.process";
const ZERO: &str = "file.zero_crossing";

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "file.process",
            "Process Audio File",
            [],
            None,
            "{clip, op: normalize|gain|fade_in|fade_out|reverse|silence|trim|remove_dc, start?, end?: samples of the file (all of it), db?: the peak of normalize (-0.1) or the amount of gain} — changes the file an audio region plays, for every region that plays it; the changed audio is a new file and the original stays in the session. trim keeps only start..end, and shortens the region given to it. Files whose regions have Warp markers or tuned notes can't be reversed — {source, regions: count, start, end}",
            always,
            process
        ),
        cmd!(
            query "file.zero_crossing",
            "Find Zero Crossing",
            [],
            None,
            "{clip, at: position} — the place nearest to `at` where the region's audio crosses zero, within 20 ms; an edge there doesn't click — {at, found}. Without one, `at` stays",
            always,
            zero
        ),
    ]
}

fn zero(e: &mut Engine, p: &Value) -> Result<Value> {
    let s = e.session();
    let c = s.find_clip(clip_id(p, ZERO)?).ok_or_else(|| bad(ZERO, "no such clip on a playlist shown"))?.1;
    let at = position_param(e, ZERO, p, "at")?.ok_or_else(|| bad(ZERO, "`at` is required"))?;
    let found = zero_crossing(s, c, at);
    Ok(json!({"at": found.unwrap_or(at), "found": found.is_some()}))
}

/// The place on the timeline nearest to `at` where `c`'s source crosses zero, all its channels together.
pub fn zero_crossing(s: &Session, c: &Clip, at: Samples) -> Option<Samples> {
    let ClipContent::Audio { source, offset } = &c.content else { return None };
    let audio = s.pool.get(*source)?;
    let stretch = if c.stretch > 0.0 { c.stretch } else { 1.0 };
    let here = *offset as f64 + (at - c.start) as f64 / stretch;
    let reach = (s.sample_rate.as_f64() * 0.02) as usize;
    let from = (here - reach as f64).max(0.0) as usize;
    let ch = soundcraft_mix::source_span(audio, from, 2 * reach).ok()?;
    let sum: Vec<f32> = (0..ch.first()?.len()).map(|i| ch.iter().filter_map(|c| c.get(i)).sum()).collect();
    let crossings = sum.windows(2).enumerate().filter_map(|(i, w)| match w {
        [a, b] if (*a <= 0.0) != (*b <= 0.0) => Some(from + i + usize::from(b.abs() < a.abs())),
        _ => None,
    });
    let nearest = crossings.min_by(|a, b| (*a as f64 - here).abs().total_cmp(&(*b as f64 - here).abs()))?;
    Some(c.start + ((nearest as f64 - *offset as f64) * stretch).round() as Samples)
}

/// The file `c` plays or, when Warp or Tune rendered another from it, the one it was made from.
pub fn original(s: &Session, c: &Clip) -> Option<SourceId> {
    WarpClip::of(s, c).map(|w| SourceId(w.source)).or_else(|| c.source())
}

/// The part of the file that `c` plays, in samples of it.
pub fn played(s: &Session, c: &Clip) -> Option<(f64, f64)> {
    if let Some(w) = WarpClip::of(s, c) {
        let l = Layout::new(s, c, &w);
        return Some((l.from, l.to));
    }
    let ClipContent::Audio { offset, .. } = c.content else { return None };
    let stretch = if c.stretch > 0.0 { c.stretch } else { 1.0 };
    Some((offset as f64, offset as f64 + c.length as f64 / stretch))
}

/// What `file.process` does to an audio file.
#[derive(Clone, PartialEq)]
pub(crate) struct Change {
    op: Op,
    at: Range<usize>,
}

impl Change {
    /// The changed audio. Slow for a long file, and needs nothing of the session: any thread can do it.
    pub(crate) fn make(&self, audio: &SourceAudio, rate: SampleRate) -> std::result::Result<AudioBuffer, String> {
        let mut channels = soundcraft_mix::source_span(audio, 0, soundcraft_mix::source_frames(audio))?;
        self.op.apply(&mut channels, &self.at, rate.as_f64());
        Ok(AudioBuffer { sample_rate: rate.hz(), channels })
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Op {
    Normalize(f32),
    Gain(f32),
    FadeIn,
    FadeOut,
    Reverse,
    Silence,
    Trim,
    RemoveDc,
}

impl Op {
    fn of(p: &Value) -> Result<Op> {
        let db = |usual: Option<f32>, range: std::ops::RangeInclusive<f64>| match p.get("db").filter(|v| !v.is_null()) {
            None => usual.ok_or_else(|| bad(PROCESS, "`db` is required")),
            Some(v) => {
                let out = || bad(PROCESS, format!("`db` must be a number from {} to {}", range.start(), range.end()));
                v.as_f64().filter(|v| range.contains(v)).map(|v| v as f32).ok_or_else(out)
            }
        };
        Ok(match str_param(p, "op").unwrap_or("") {
            "normalize" => Op::Normalize(db(Some(-0.1), -60.0..=0.0)?),
            "gain" => Op::Gain(db(None, -96.0..=36.0)?),
            "fade_in" => Op::FadeIn,
            "fade_out" => Op::FadeOut,
            "reverse" => Op::Reverse,
            "silence" => Op::Silence,
            "trim" => Op::Trim,
            "remove_dc" => Op::RemoveDc,
            _ => return Err(bad(PROCESS, "`op` must be normalize, gain, fade_in, fade_out, reverse, silence, trim or remove_dc")),
        })
    }

    /// Does it to the part `at` of `ch`. At its ends the changed audio gives way to the rest over 3 ms.
    fn apply(self, ch: &mut Vec<Vec<f32>>, at: &Range<usize>, sr: f64) {
        let frames = ch.first().map_or(0, Vec::len);
        let mut part: Vec<Vec<f32>> = ch.iter().map(|c| c.get(at.clone()).unwrap_or(&[]).to_vec()).collect();
        let len = at.len().max(1) as f32;
        let fade = |part: &mut Vec<Vec<f32>>, up: bool| {
            for c in part {
                for (i, v) in c.iter_mut().enumerate() {
                    let k = (i as f32 + 0.5) / len;
                    *v *= FadeShape::SCurve.gain(if up { k } else { 1.0 - k });
                }
            }
        };
        match self {
            Op::Trim => {
                *ch = part;
                return;
            }
            Op::Normalize(db) => offline::normalize(&mut part, db, false),
            Op::Gain(db) => offline::gain(&mut part, db),
            Op::FadeIn => fade(&mut part, true),
            Op::FadeOut => fade(&mut part, false),
            Op::Reverse => offline::reverse(&mut part),
            Op::Silence => part.iter_mut().flatten().for_each(|v| *v = 0.0),
            Op::RemoveDc => offline::remove_dc(&mut part),
        }
        let edge = ((sr * 0.003) as usize).min(at.len() / 2);
        // A fade joins the rest at the end that keeps its level.
        let soft = |inner: bool, other: Op| inner && edge > 0 && self != other;
        let (soft_start, soft_end) = (soft(at.start > 0, Op::FadeOut), soft(at.end < frames, Op::FadeIn));
        for (c, new) in ch.iter_mut().zip(&part) {
            for (i, (v, new)) in c.get_mut(at.clone()).unwrap_or(&mut []).iter_mut().zip(new).enumerate() {
                let from_end = at.len() - 1 - i;
                let mut w = 1.0;
                if soft_start && i < edge {
                    w *= (i + 1) as f32 / (edge + 1) as f32;
                }
                if soft_end && from_end < edge {
                    w *= (from_end + 1) as f32 / (edge + 1) as f32;
                }
                *v += (new - *v) * w;
            }
        }
    }
}

fn process(e: &mut Engine, p: &Value) -> Result<Value> {
    let id = clip_id(p, PROCESS)?;
    let op = Op::of(p)?;
    let s = e.session();
    let (track, clip) = s.find_clip(id).ok_or_else(|| bad(PROCESS, "no such clip on a playlist shown"))?;
    let old = original(s, clip).ok_or_else(|| bad(PROCESS, format!("“{}” is not an audio region", clip.name)))?;
    crate::io::refuse_missing_clip(s, PROCESS, clip)?;
    let audio = s.pool.get(old).ok_or_else(|| bad(PROCESS, "its audio file is missing"))?;
    let name = s.source(old).map_or_else(|| clip.name.clone(), |x| x.name.clone());
    let frames = soundcraft_mix::source_frames(audio);
    let place = |key: &str, usual: usize| match p.get(key).filter(|v| !v.is_null()) {
        None => Ok(usual),
        Some(v) => v
            .as_f64()
            .filter(|v| *v >= 0.0)
            .map(|v| (v.round() as usize).min(frames))
            .ok_or_else(|| bad(PROCESS, format!("`{key}` must be a sample of the file"))),
    };
    let at = place("start", 0)?..place("end", frames)?;
    if at.start >= at.end {
        return Err(bad(PROCESS, "`start` must be before `end`"));
    }
    let channels = s.track(track).map_or(1, soundcraft_model::Track::channels);
    crate::io::refuse_longer(s, PROCESS, &clip.name, "process", frames as i64, crate::io::render_limit(channels.max(1)))?;
    let shortened = check(s, clip, old, op, &at)?;

    let name = if name.ends_with("-Edited") { name } else { format!("{name}-Edited") };
    let new_len = if op == Op::Trim { at.len() } else { frames };
    let samples = (new_len as u64).saturating_mul(u64::from(audio.buffer.num_channels()));
    let place = crate::io::RenderFolder::for_session(e).and_then(|f| crate::io::RenderPlace::new(s, &f, &name, samples));
    let task = warp::Task::Change { audio: Arc::clone(audio), rate: s.sample_rate, change: Change { op, at: at.clone() }, place };
    let Some(warp::Made::Stored(changed)) = e.slow(task).map_err(|why| bad(PROCESS, why))? else { return Ok(Value::Null) };
    let new_frames = changed.frames() as u64;
    let s = e.session_mut();
    if let Some((start, end)) = shortened {
        crate::edit::trim_clip(s, id, Some(start), Some(end), false);
    }
    let new = changed.add(s, &name);
    let cut = if op == Op::Trim { at.start } else { 0 };
    if op != Op::Reverse {
        keep_transients(s, old, new, cut, new_frames as usize);
    }
    let mut regions = 0;
    for c in s.tracks.iter_mut().flat_map(|t| &mut t.playlists).flat_map(|p| &mut p.clips) {
        if warp::sources(c).any(|x| x == old) {
            warp::exchange(c, old, new, new_frames, cut as i64);
            regions += 1;
        }
    }
    let end = if op == Op::Trim { new_frames as usize } else { at.end };
    Ok(json!({"source": new.0, "regions": regions, "start": at.start - cut, "end": end}))
}

/// Refuses what would take audio away from under a region, or its markers and notes. For a trim it gives the times
/// `clip` has to be cut to.
fn check(s: &Session, clip: &Clip, old: SourceId, op: Op, at: &Range<usize>) -> Result<Option<(Samples, Samples)>> {
    let mut shortened = None;
    for c in s.tracks.iter().flat_map(|t| &t.playlists).flat_map(|p| &p.clips).filter(|c| warp::sources(c).any(|x| x == old)) {
        let w = WarpClip::of(s, c);
        if op == Op::Reverse && w.as_ref().is_some_and(|w| !w.markers.is_empty() || !w.notes.is_empty()) {
            return Err(bad(PROCESS, format!("“{}” has Warp markers or tuned notes in this file; revert them before reversing it", c.name)));
        }
        let (Op::Trim, Some((from, to))) = (op, played(s, c)) else { continue };
        if from >= at.start as f64 - 1.0 && to <= at.end as f64 + 1.0 {
            continue;
        }
        if c.id != clip.id || c.source() != Some(old) {
            return Err(bad(PROCESS, format!("“{}” plays audio outside that part of the file; shorten it first", c.name)));
        }
        let stretch = if c.stretch > 0.0 { c.stretch } else { 1.0 };
        let time = |src: f64| c.start + ((src - from) * stretch).round() as Samples;
        let (start, end) = (time(from.max(at.start as f64)), time(to.min(at.end as f64)));
        if start >= end {
            return Err(bad(PROCESS, format!("“{}” plays nothing of that part of the file", c.name)));
        }
        shortened = Some((start, end));
    }
    Ok(shortened)
}

/// The transients of the old file, moved ones included, are where they were.
fn keep_transients(s: &mut Session, old: SourceId, new: SourceId, cut: usize, frames: usize) {
    let Some(list) = warp::transients(s, old.0) else { return };
    let list: Vec<usize> = list.into_iter().filter_map(|t| t.checked_sub(cut)).filter(|t| *t < frames).collect();
    warp::set_transients(s, new.0, Some(list));
}

#[cfg(test)]
mod tests {
    use super::*;
    use soundcraft_dsp::watch::Watch;
    use soundcraft_model::{ChannelFormat, FileFormat, TrackKind};

    #[test]
    fn a_long_files_change_is_written_on_the_other_thread_and_leaves_no_file_when_it_is_not_wanted() {
        let _streams = crate::io::StreamThreshold::set(1_000);
        let dir = tempfile::tempdir().unwrap();
        let mut s = Session::default();
        let t = s.add_track(TrackKind::Audio, ChannelFormat::Mono, Some("A"));
        let x: Vec<f32> = (0..20_000).map(|i| 0.2 * (i as f32 * 0.03).sin()).collect();
        let src = crate::io::add_source(&mut s, "a", AudioBuffer { sample_rate: 48_000, channels: vec![x] }, None, FileFormat::Wav);
        let id = s.new_clip_id();
        s.track_mut(t).unwrap().playlist_mut().unwrap().clips.push(Clip::audio(id, "a", src, 0, 0, 20_000));
        let mut e = Engine::new(s);
        e.execute("session.save", &json!({"path": dir.path().join("s.soundcraft")})).unwrap();
        let edited = || {
            std::fs::read_dir(dir.path().join("Audio Files"))
                .unwrap()
                .flatten()
                .filter(|f| f.file_name().to_string_lossy().contains("Edited"))
                .count()
        };
        e.defer_renders(true);
        for wanted in [false, true] {
            e.execute("file.process", &json!({"clip": id.0, "op": "gain", "db": -6.0})).unwrap();
            let p = e.pending_render().unwrap();
            let (serial, work) = (p.serial(), p.work());
            let done = std::thread::spawn(move || work.run(&Arc::new(Watch::default()))).join().unwrap().unwrap();
            assert_eq!(edited(), 1, "written before the edit is made");
            if !wanted {
                e.cancel_renders();
            }
            e.finish_render(serial, done);
            assert_eq!(edited(), usize::from(wanted));
        }
        assert!(e.made_renders().iter().all(|(_, _, made)| made.is_ok()));
        let playing = e.session().find_clip(id).unwrap().1.source().unwrap();
        assert!(playing != src && soundcraft_mix::streamed(e.session().pool.get(playing).unwrap()).is_some());
    }
}
