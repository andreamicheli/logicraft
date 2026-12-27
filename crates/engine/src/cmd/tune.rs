//! Tune ([`crate::tune`]): the notes of an audio region with one voice in it, one by one or together. Like Warp, what
//! they change is rendered after the command, in the same undo step.

use super::{CommandSpec, always, bad, clip_id, midi_roll::SCALES, position_param};
use crate::tune::{self, Voice, changed, merged};
use crate::warp::{self, Layout, TRACK_KEY, WarpClip};
use crate::{Engine, Result, cmd};
use serde_json::{Value, json};
use soundcraft_dsp::tune::Note;
use soundcraft_midi::Sequence;
use soundcraft_model::{ChannelFormat, Clip, ClipId, TrackId, TrackKind};
use soundcraft_time::Samples;
use std::sync::Arc;

const GET: &str = "tune.get";
const SET: &str = "tune.set";
const PERFECT: &str = "tune.perfect";
const QUANTIZE: &str = "tune.quantize";
const MOVE: &str = "tune.move";
const SPLIT: &str = "tune.split";
const MERGE: &str = "tune.merge";
const REVERT: &str = "tune.revert";
const TO_MIDI: &str = "tune.to_midi";

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            query "tune.get",
            "Get Tune Notes",
            [],
            None,
            "{clip} — the notes of one voice in an audio region: {on, notes: [{note, start, end, sung, pitch, drift_in, drift_out, vibrato, gain_db, formant, changed}]}. `note` is the source sample the note begins at, which names it in the other commands; `start` and `end` are where it plays on the timeline; pitches are MIDI notes with fractions",
            always,
            get
        ),
        cmd!(
            "tune.set",
            "Change Tune Notes",
            [],
            None,
            "{clip, notes?: [note] (all in the region), pitch?: MIDI note with fractions, by?: semitones to add, drift_in?, drift_out?: percent of the glide that stays (100: as sung, 0: none, down to -100), vibrato?: percent of it that stays (0..300), gain_db?: -60..24, formant?: semitones (-12..12)}. Turns Warp on for the track when it is off, with the monophonic algorithm — {notes: count}",
            always,
            set
        ),
        cmd!(
            "tune.perfect",
            "Set Notes to Perfect Pitch",
            [],
            None,
            "{clip, notes?: [note] (all)} — each note to the nearest semitone; glide and vibrato stay — {notes: count}",
            always,
            perfect
        ),
        cmd!(
            "tune.quantize",
            "Quantize Pitch to a Scale",
            [],
            None,
            "{clip, notes?: [note] (all), scale?: chromatic|major|minor|harmonic_minor|melodic_minor|dorian|phrygian|lydian|mixolydian|major_pentatonic|minor_pentatonic|blues (chromatic), root?: 0-11 (0: C), amount?: 0..100 percent (100)} — moves each note that part of the way from its sung pitch to the nearest note of the scale — {notes: count}",
            always,
            quantize
        ),
        cmd!(
            "tune.move",
            "Move a Tune Note",
            [],
            None,
            "{clip, note, start?: position, end?: position} — with one of them that edge moves, with both the note does. The audio stretches; the notes on either side keep their other edge. Makes Warp markers — {start, end} as they are now",
            always,
            shift
        ),
        cmd!("tune.split", "Split a Tune Note", [], None, "{clip, at: position} — {notes: [note, note]}", always, split),
        cmd!(
            "tune.merge",
            "Merge Tune Notes",
            [],
            None,
            "{clip, notes: [note, ...]} — two or more that follow each other become one, with the changes of the first — {note}",
            always,
            merge
        ),
        cmd!(
            "tune.revert",
            "Revert Tune Notes",
            [],
            None,
            "{clip, notes?: [note]} — the notes as found, at their sung pitch. Without `notes` all of them, and the region's Warp markers go too — {notes: count}",
            always,
            revert
        ),
        cmd!(
            "tune.to_midi",
            "Make a MIDI Region from Tune Notes",
            [],
            None,
            "{clip, track?: a MIDI or instrument track (a new instrument track)} — the notes at their pitch now, to the semitone, as a MIDI region in the same place; glide and vibrato are left out — {track, clip, notes: count}",
            always,
            to_midi
        ),
    ]
}

/// A region with its notes, and where they play.
struct Open {
    clip: Clip,
    track: TrackId,
    on: bool,
    data: WarpClip,
    layout: Layout,
    voice: Arc<Voice>,
    notes: Vec<Note>,
}

impl Open {
    fn new(e: &Engine, cmd: &str, p: &Value) -> Result<Open> {
        let id = clip_id(p, cmd)?;
        let s = e.session();
        let (track, c) = s.find_clip(id).ok_or_else(|| bad(cmd, format!("no clip {} on a playlist shown", id.0)))?;
        if !c.is_audio() {
            return Err(bad(cmd, format!("“{}” is not an audio region", c.name)));
        }
        let data = WarpClip::of_or_new(s, c)
            .ok_or_else(|| bad(cmd, format!("“{}” can't be tuned: its speed was changed or its audio is missing", c.name)))?;
        let voice = tune::voice_of(s, data.source).map_err(|why| bad(cmd, why))?;
        let on = s.track(track).and_then(warp::algorithm).is_some() && !data.off;
        let notes = merged(&voice.notes, &data.notes);
        Ok(Open { clip: c.clone(), track, on, layout: Layout::new(s, c, &data), data, voice, notes })
    }

    /// Which of the notes play in the region.
    fn shown(&self, n: &Note) -> bool {
        n.to > self.layout.from && n.from < self.layout.to
    }

    /// The places in `notes` of those `p` names, or of all in the region.
    fn picked(&self, cmd: &str, p: &Value) -> Result<Vec<usize>> {
        let picked = match p.get("notes") {
            None | Some(Value::Null) => self.notes.iter().enumerate().filter(|(_, n)| self.shown(n)).map(|(i, _)| i).collect(),
            Some(v) => {
                let list = v.as_array().ok_or_else(|| bad(cmd, "`notes` must be a list of notes as `tune.get` gives them"))?;
                let mut all = list.iter().map(|v| self.named(cmd, v)).collect::<Result<Vec<usize>>>()?;
                all.sort_unstable();
                all.dedup();
                all
            }
        };
        if picked.is_empty() { Err(bad(cmd, "no notes were found in this region")) } else { Ok(picked) }
    }

    fn named(&self, cmd: &str, v: &Value) -> Result<usize> {
        let want = v.as_f64().ok_or_else(|| bad(cmd, "a note is named by the source sample it begins at"))?;
        self.notes
            .iter()
            .position(|n| (n.from - want).abs() <= 1.0)
            .ok_or_else(|| bad(cmd, format!("no note begins at {want}; `tune.get` lists them")))
    }

    fn change(&mut self, picked: &[usize], f: impl Fn(&mut Note)) {
        for i in picked {
            if let Some(n) = self.notes.get_mut(*i) {
                f(n);
            }
        }
    }

    /// Keeps what changed with the region, and turns Warp on, without which nothing would be heard of it.
    fn store(mut self, e: &mut Engine) {
        self.data.notes = changed(&self.voice.notes, &self.notes);
        self.data.off = false;
        let s = e.session_mut();
        if let Some(t) = s.track_mut(self.track)
            && warp::algorithm(t).is_none()
        {
            t.extensions.insert(TRACK_KEY.into(), json!({"algorithm": soundcraft_dsp::warp::Algorithm::Monophonic.id()}));
        }
        if let Some(c) = s.find_clip_mut(self.clip.id) {
            self.data.write(c);
        }
    }
}

fn get(e: &mut Engine, p: &Value) -> Result<Value> {
    let o = Open::new(e, GET, p)?;
    let at = |src: f64| o.layout.time(src).round() as i64;
    let round = |v: f64| (v * 1000.0).round() / 1000.0;
    let notes: Vec<Value> = o
        .notes
        .iter()
        .filter(|n| o.shown(n))
        .map(|n| {
            json!({
                "note": n.from.round() as i64,
                "start": at(n.from.max(o.layout.from)),
                "end": at(n.to.min(o.layout.to)),
                "sung": round(n.sung),
                "pitch": round(n.pitch),
                "drift_in": round(n.drift_in * 100.0),
                "drift_out": round(n.drift_out * 100.0),
                "vibrato": round(n.vibrato * 100.0),
                "gain_db": round(n.gain_db),
                "formant": round(n.formant),
                "changed": !n.plain(),
            })
        })
        .collect();
    Ok(json!({"on": o.on, "notes": notes}))
}

/// The number `key`, which must lie in `range`.
fn number(cmd: &str, p: &Value, key: &str, range: std::ops::RangeInclusive<f64>) -> Result<Option<f64>> {
    let v = p.get(key).and_then(Value::as_f64);
    if v.is_none() && p.get(key).is_some_and(|v| !v.is_null()) || v.is_some_and(|v| !range.contains(&v)) {
        return Err(bad(cmd, format!("`{key}` must be a number from {} to {}", range.start(), range.end())));
    }
    Ok(v)
}

fn set(e: &mut Engine, p: &Value) -> Result<Value> {
    let mut o = Open::new(e, SET, p)?;
    let picked = o.picked(SET, p)?;
    let get = |key: &str, range| number(SET, p, key, range);
    let (pitch, by) = (get("pitch", 0.0..=127.0)?, get("by", -48.0..=48.0)?);
    let (drift_in, drift_out, vibrato) = (get("drift_in", -100.0..=300.0)?, get("drift_out", -100.0..=300.0)?, get("vibrato", 0.0..=300.0)?);
    let (gain_db, formant) = (get("gain_db", -60.0..=24.0)?, get("formant", -12.0..=12.0)?);
    if [pitch, by, drift_in, drift_out, vibrato, gain_db, formant].iter().all(Option::is_none) {
        return Err(bad(SET, "nothing to change: pass `pitch`, `by`, `drift_in`, `drift_out`, `vibrato`, `gain_db` or `formant`"));
    }
    o.change(&picked, |n| {
        // Two octaves is as far as the voice goes.
        n.pitch = (pitch.unwrap_or(n.pitch) + by.unwrap_or(0.0)).clamp(n.sung - 24.0, n.sung + 24.0);
        n.drift_in = drift_in.map_or(n.drift_in, |v| v / 100.0);
        n.drift_out = drift_out.map_or(n.drift_out, |v| v / 100.0);
        n.vibrato = vibrato.map_or(n.vibrato, |v| v / 100.0);
        n.gain_db = gain_db.unwrap_or(n.gain_db);
        n.formant = formant.unwrap_or(n.formant);
    });
    o.store(e);
    Ok(json!({"notes": picked.len()}))
}

fn perfect(e: &mut Engine, p: &Value) -> Result<Value> {
    let mut o = Open::new(e, PERFECT, p)?;
    let picked = o.picked(PERFECT, p)?;
    o.change(&picked, |n| n.pitch = n.pitch.round());
    o.store(e);
    Ok(json!({"notes": picked.len()}))
}

/// The note of a scale nearest to `pitch`. The steps count from `root`.
fn nearest(pitch: f64, root: i64, steps: &[u8]) -> f64 {
    let around = pitch.round() as i64;
    let fits = |p: &i64| steps.iter().any(|s| (root + i64::from(*s) - p).rem_euclid(12) == 0);
    (around - 12..=around + 12).filter(fits).map(|p| p as f64).min_by(|a, b| (a - pitch).abs().total_cmp(&(b - pitch).abs())).unwrap_or(pitch)
}

fn quantize(e: &mut Engine, p: &Value) -> Result<Value> {
    const CHROMATIC: &[u8] = &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
    let mut o = Open::new(e, QUANTIZE, p)?;
    let picked = o.picked(QUANTIZE, p)?;
    let name = p.get("scale").and_then(Value::as_str).unwrap_or("chromatic");
    let steps = if name == "chromatic" { Some(CHROMATIC) } else { SCALES.iter().find(|s| s.0 == name).map(|s| s.1) };
    let steps = steps.ok_or_else(|| bad(QUANTIZE, format!("`scale` must be chromatic or one of {}", SCALES.map(|s| s.0).join(", "))))?;
    let root = number(QUANTIZE, p, "root", 0.0..=11.0)?.unwrap_or(0.0) as i64;
    let amount = number(QUANTIZE, p, "amount", 0.0..=100.0)?.unwrap_or(100.0) / 100.0;
    o.change(&picked, |n| n.pitch = n.sung + (nearest(n.sung, root, steps) - n.sung) * amount);
    o.store(e);
    Ok(json!({"notes": picked.len()}))
}

fn shift(e: &mut Engine, p: &Value) -> Result<Value> {
    let mut o = Open::new(e, MOVE, p)?;
    let i = o.named(MOVE, p.get("note").unwrap_or(&Value::Null))?;
    let (start, end) = (position_param(e, MOVE, p, "start")?, position_param(e, MOVE, p, "end")?);
    if start.is_none() && end.is_none() {
        return Err(bad(MOVE, "pass `start`, `end` or both"));
    }
    let l = &o.layout;
    let near = |a: f64, b: f64| (a - b).abs() < 1.0;
    let Some(n) = o.notes.get(i).copied() else { return Err(bad(MOVE, "no such note")) };
    let inside = |src: f64| src > l.from + 1.0 && src < l.to - 1.0;
    if start.is_some() && !inside(n.from) || end.is_some() && !inside(n.to) {
        return Err(bad(MOVE, "that edge is the region's own; trim the region instead"));
    }
    // Notes with hardly anything between them share the edge: one gets longer as the other gets shorter.
    let gap = e.session().sample_rate.as_f64() * 0.06;
    let before = i.checked_sub(1).and_then(|k| o.notes.get(k)).map(|b| if n.from - b.to < gap { b.from } else { b.to });
    let after = o.notes.get(i + 1).map(|a| if a.from - n.to < gap { a.to } else { a.from });
    // What is next to the note stays where it is.
    let mut data = o.data.clone();
    for src in [before, Some(n.from), Some(n.to), after].into_iter().flatten().filter(|src| inside(*src)) {
        if !data.markers.iter().any(|m| near(m.src, src)) {
            data.place_marker(l, src, l.time(src), None).map_err(|why| bad(MOVE, why))?;
        }
    }
    let was = l.time(n.from);
    let mut edges: Vec<(f64, Samples)> = [(n.from, start), (n.to, end)].into_iter().filter_map(|(src, to)| Some((src, to?))).collect();
    // Moving later, the end has to make room first.
    if start.is_some_and(|s| s as f64 > was) {
        edges.reverse();
    }
    for (src, to) in edges {
        data.place_marker(l, src, to as f64, None).map_err(|why| bad(MOVE, why))?;
    }
    let now = Layout::new(e.session(), &o.clip, &data);
    let at = |src: f64| now.time(src).round() as i64;
    let reply = json!({"start": at(n.from), "end": at(n.to)});
    o.data = data;
    o.store(e);
    Ok(reply)
}

fn split(e: &mut Engine, p: &Value) -> Result<Value> {
    let mut o = Open::new(e, SPLIT, p)?;
    let at = position_param(e, SPLIT, p, "at")?.ok_or_else(|| bad(SPLIT, "`at` is required"))?;
    let src = o.layout.src(at as f64).round();
    let least = e.session().sample_rate.as_f64() * 0.03;
    let found = o.notes.iter().position(|n| src > n.from + least && src < n.to - least);
    let i = found.ok_or_else(|| bad(SPLIT, "`at` is not inside a note, at least 30 ms from its ends"))?;
    let Some(n) = o.notes.get(i).copied() else { return Err(bad(SPLIT, "no such note")) };
    // Each part keeps its distance from what was sung there.
    let part = |from: f64, to: f64| {
        let whole = Note { from, to, ..n };
        let mut heard: Vec<f64> = whole.curve(&o.voice.track).iter().map(|c| c.1).collect();
        heard.sort_by(f64::total_cmp);
        let sung = heard.get(heard.len() / 2).copied().unwrap_or(n.sung);
        Note { sung, pitch: sung + (n.pitch - n.sung), ..whole }
    };
    let parts = [part(n.from, src), part(src, n.to)];
    o.notes.splice(i..=i, parts);
    o.store(e);
    Ok(json!({"notes": parts.map(|n| n.from.round() as i64)}))
}

fn merge(e: &mut Engine, p: &Value) -> Result<Value> {
    let mut o = Open::new(e, MERGE, p)?;
    let picked = if p.get("notes").is_some() { o.picked(MERGE, p)? } else { Vec::new() };
    let (Some(first), Some(last)) = (picked.first().copied(), picked.last().copied()) else { return Err(bad(MERGE, "`notes` is required")) };
    if picked.len() < 2 || last - first + 1 != picked.len() {
        return Err(bad(MERGE, "pass two or more notes that follow each other"));
    }
    let parts = o.notes.get(first..=last).unwrap_or(&[]).to_vec();
    let (Some(a), Some(b)) = (parts.first().copied(), parts.last().copied()) else { return Err(bad(MERGE, "no such notes")) };
    let length: f64 = parts.iter().map(|n| n.to - n.from).sum();
    let sung = parts.iter().map(|n| n.sung * (n.to - n.from)).sum::<f64>() / length.max(1.0);
    let one = Note { to: b.to, sung, pitch: sung + (a.pitch - a.sung), ..a };
    o.notes.splice(first..=last, [one]);
    o.store(e);
    Ok(json!({"note": one.from.round() as i64}))
}

fn revert(e: &mut Engine, p: &Value) -> Result<Value> {
    let mut o = Open::new(e, REVERT, p)?;
    let all = p.get("notes").is_none_or(Value::is_null);
    let picked = o.picked(REVERT, p)?;
    if all {
        o.notes.clone_from(&o.voice.notes);
        o.data.markers.clear();
        o.data.ends.clear();
    } else {
        let gone: Vec<Note> = picked.iter().filter_map(|i| o.notes.get(*i)).copied().collect();
        // One that was split or merged goes back to what was found there.
        let kept: Vec<Note> = changed(&o.voice.notes, &o.notes).into_iter().filter(|n| !gone.contains(n)).collect();
        o.notes = merged(&o.voice.notes, &kept);
    }
    o.store(e);
    Ok(json!({"notes": picked.len()}))
}

fn to_midi(e: &mut Engine, p: &Value) -> Result<Value> {
    let o = Open::new(e, TO_MIDI, p)?;
    let s = e.session();
    let given = p.get("track").and_then(Value::as_u64).map(TrackId);
    if let Some(t) = given
        && !s.track(t).is_some_and(|t| t.kind.is_midi())
    {
        return Err(bad(TO_MIDI, "`track` must be a MIDI or instrument track"));
    }
    let base = s.tempo.samples_to_ticks(o.clip.start, s.sample_rate);
    let tick = |src: f64| s.tempo.samples_to_ticks(o.layout.time(src).round() as Samples, s.sample_rate) - base;
    let hop = o.voice.track.hop.max(1) as f64;
    let notes: Vec<soundcraft_midi::Note> = o
        .notes
        .iter()
        .filter(|n| o.shown(n))
        .map(|n| {
            let (start, end) = (tick(n.from.max(o.layout.from)).max(0), tick(n.to.min(o.layout.to)));
            let levels = o.voice.track.level.get((n.from / hop) as usize..(n.to / hop) as usize).unwrap_or(&[]);
            let level = f64::from(levels.iter().copied().fold(0.0, f32::max)) * 10f64.powf(n.gain_db / 20.0);
            // From -40 dB up to -6 dB over the velocities from 20 on.
            let velocity = (127.0 + (20.0 * level.max(1e-4).log10() + 6.0) * 107.0 / 34.0).clamp(20.0, 127.0) as u8;
            let pitch = n.pitch.round().clamp(0.0, 127.0) as u8;
            soundcraft_midi::Note { pitch, velocity, release_velocity: 64, channel: 0, start, length: (end - start).max(1) }
        })
        .collect();
    if notes.is_empty() {
        return Err(bad(TO_MIDI, "no notes were found in this region"));
    }
    let count = notes.len();
    let s = e.session_mut();
    let track = given.unwrap_or_else(|| s.add_track(TrackKind::Instrument, ChannelFormat::Stereo, Some(&o.clip.name)));
    let id = s.new_clip_id();
    crate::edit::place_clip(s, track, Clip::midi(id, &o.clip.name, o.clip.start, o.clip.length, Sequence { notes, ..Default::default() }));
    s.edit.selected_clips = vec![ClipId(id.0)];
    Ok(json!({"track": track.0, "clip": id.0, "notes": count}))
}
