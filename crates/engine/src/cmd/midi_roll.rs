//! What the piano roll does to a chosen set of notes and to a controller lane: quantize, scale quantize, glue, cut at
//! equal intervals, and write the controller values under a drag. Each call is one undo step.

use super::event::{ClipPlace, quantize_in_clip};
use super::midi::{note_map, pressure_follows, seq_mut, sort_tracked};
use super::{CommandSpec, always, bad, clip_id};
use crate::{Engine, Result, cmd, note_quantize};
use serde_json::{Value, json};
use soundcraft_midi::ops::QuantizeOptions;
use soundcraft_midi::{CtrlEvent, CtrlKind, Note, Sequence};
use soundcraft_model::{ClipContent, ClipId};
use std::collections::BTreeSet;

/// Most pieces one cut may make, so a short interval on a very long note cannot exhaust memory.
const MAX_PIECES: usize = 10_000;
/// Most controller points one call may write.
const MAX_POINTS: usize = 100_000;

/// The scales `midi.notes_scale` takes: id and the semitones above the root.
pub const SCALES: [(&str, &[u8]); 11] = [
    ("major", &[0, 2, 4, 5, 7, 9, 11]),
    ("minor", &[0, 2, 3, 5, 7, 8, 10]),
    ("harmonic_minor", &[0, 2, 3, 5, 7, 8, 11]),
    ("melodic_minor", &[0, 2, 3, 5, 7, 9, 11]),
    ("dorian", &[0, 2, 3, 5, 7, 9, 10]),
    ("phrygian", &[0, 1, 3, 5, 7, 8, 10]),
    ("lydian", &[0, 2, 4, 6, 7, 9, 11]),
    ("mixolydian", &[0, 2, 4, 5, 7, 9, 10]),
    ("major_pentatonic", &[0, 2, 4, 7, 9]),
    ("minor_pentatonic", &[0, 3, 5, 7, 10]),
    ("blues", &[0, 3, 5, 6, 7, 10]),
];

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "midi.notes_quantize",
            "Quantize Selected Notes",
            [],
            None,
            "{clip, indices: [n], grid?: 1/16 | ticks | off, strength?: 100, swing?: 0} — starts from where the notes were before Quantize moved them, and `off` puts them back there → {indices, note_map}",
            always,
            quantize
        ),
        cmd!(
            "midi.notes_scale",
            "Scale Quantize Notes",
            [],
            None,
            "{clip, indices: [n], root: 0-11 (0 = C), scale: \"major\"|\"minor\"|\"harmonic_minor\"|\"melodic_minor\"|\"dorian\"|\"phrygian\"|\"lydian\"|\"mixolydian\"|\"major_pentatonic\"|\"minor_pentatonic\"|\"blues\"} → {changed, indices, note_map}",
            always,
            scale
        ),
        cmd!(
            "midi.notes_glue",
            "Glue Notes",
            [],
            None,
            "{clip, indices: [n]} — notes of one pitch and channel become one, gaps included → {joined, indices}",
            always,
            glue
        ),
        cmd!(
            "midi.notes_split_every",
            "Split Notes Repeatedly",
            [],
            None,
            "{clip, indices: [n], every_ticks} → {split, indices}",
            always,
            split_every
        ),
        cmd!(
            "midi.ctrl_set",
            "Write Controller Values",
            [],
            None,
            "{clip, kind: \"sustain\"|\"modulation\"|\"volume\"|\"pan\"|\"expression\"|\"pitch_bend\"|\"channel_pressure\"|\"cc:N\", from_ticks, to_ticks, points: [[tick, value]], channel?: 0-15} — replaces that controller's events from from_ticks to to_ticks, both included",
            always,
            ctrl_set
        ),
    ]
}

fn indices(p: &Value, cmd: &str) -> Result<BTreeSet<usize>> {
    p.get("indices")
        .and_then(Value::as_array)
        .and_then(|a| a.iter().map(|x| x.as_u64().and_then(|x| usize::try_from(x).ok())).collect())
        .ok_or_else(|| bad(cmd, "`indices` must be a list of note numbers"))
}

/// The clip's sequence, copied to work on: a call that changes nothing must not add an undo step.
fn copy_of(e: &Engine, id: ClipId, cmd: &str) -> Result<Sequence> {
    match e.session().find_clip(id).map(|(_, c)| &c.content) {
        Some(ClipContent::Midi { sequence }) => Ok(sequence.clone()),
        Some(_) => Err(bad(cmd, "not a MIDI clip")),
        None => Err(bad(cmd, "no such clip")),
    }
}

fn store(e: &mut Engine, id: ClipId, seq: Sequence, cmd: &str) -> Result<bool> {
    if copy_of(e, id, cmd)? == seq {
        return Ok(false);
    }
    *seq_mut(e, id, cmd)? = seq;
    Ok(true)
}

fn check(seq: &Sequence, idx: &BTreeSet<usize>, cmd: &str) -> Result<()> {
    match idx.last() {
        Some(&i) if i >= seq.notes.len() => Err(bad(cmd, "index out of range")),
        _ => Ok(()),
    }
}

/// Write `seq` back in note order and say where the marked notes went.
fn finish(e: &mut Engine, id: ClipId, mut seq: Sequence, idx: &BTreeSet<usize>, cmd: &str) -> Result<(Value, bool)> {
    let new_of = sort_tracked(&mut seq);
    let mut now: Vec<usize> = idx.iter().filter_map(|&i| new_of.get(i).copied()).collect();
    now.sort_unstable();
    let changed = store(e, id, seq, cmd)?;
    Ok((json!({"indices": now, "note_map": [note_map(id, new_of.into_iter().map(Some))]}), changed))
}

fn quantize(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "midi.notes_quantize";
    let id = clip_id(p, CMD)?;
    let idx = indices(p, CMD)?;
    let mut seq = copy_of(e, id, CMD)?;
    check(&seq, &idx, CMD)?;
    let percent = |key: &str, default: f64| (p.get(key).and_then(Value::as_f64).unwrap_or(default) / 100.0).clamp(0.0, 1.0);
    let opts = QuantizeOptions {
        grid_ticks: super::event::grid_ticks(p),
        strength: percent("strength", 100.0) as _,
        swing: percent("swing", 0.0) as _,
        ..QuantizeOptions::default()
    };
    let s = e.session();
    let Some(place) = ClipPlace::of(s, id) else { return Err(bad(CMD, "no such clip")) };
    let before = seq.notes.clone();
    let mut moved = s.find_clip(id).map(|(_, c)| note_quantize::read(c)).unwrap_or_default();
    let was = moved.clone();
    let mut chosen: Vec<Note> = Vec::with_capacity(idx.len());
    for &i in &idx {
        let by = moved.remove(&i).unwrap_or(0);
        chosen.extend(before.get(i).map(|n| Note { start: n.start.saturating_sub(by).max(0), ..*n }));
    }
    let played: Vec<i64> = chosen.iter().map(|n| n.start).collect();
    if p.get("grid").and_then(Value::as_str) != Some("off") {
        quantize_in_clip(&mut chosen, place, &s.tempo, s.sample_rate, &opts);
    }
    for ((&i, n), played) in idx.iter().zip(chosen).zip(played) {
        if let Some(to) = seq.notes.get_mut(i) {
            *to = n;
            moved.insert(i, n.start.saturating_sub(played));
        }
    }
    moved.retain(|_, by| *by != 0);
    pressure_follows(&mut seq.ctrls, &before, &seq.notes, false);
    let new_of = sort_tracked(&mut seq);
    let to = |i: usize| new_of.get(i).copied();
    let mut now: Vec<usize> = idx.iter().filter_map(|&i| to(i)).collect();
    now.sort_unstable();
    if store(e, id, seq, CMD)? || moved != was {
        let moved = moved.iter().filter_map(|(i, by)| Some((to(*i)?, *by))).collect();
        if let Some(c) = e.session_mut().find_clip_mut(id) {
            note_quantize::write(c, &moved);
        }
    }
    Ok(json!({"indices": now, "note_map": [note_map(id, new_of.into_iter().map(Some))]}))
}

/// The pitch of `scale` over `root` nearest `pitch`; of two as near, the lower.
fn nearest_in(pitch: u8, root: u8, scale: &[u8]) -> u8 {
    let fits = |p: i32| (0..=127).contains(&p) && scale.iter().any(|&s| (i32::from(root) + i32::from(s)).rem_euclid(12) == p.rem_euclid(12));
    (0..12).flat_map(|d| [i32::from(pitch) - d, i32::from(pitch) + d]).find(|&p| fits(p)).and_then(|p| u8::try_from(p).ok()).unwrap_or(pitch)
}

fn scale(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "midi.notes_scale";
    let id = clip_id(p, CMD)?;
    let idx = indices(p, CMD)?;
    let root = p.get("root").and_then(Value::as_u64).filter(|r| *r < 12).ok_or_else(|| bad(CMD, "`root` must be 0-11 (0 = C)"))? as u8;
    let name = p.get("scale").and_then(Value::as_str).unwrap_or_default();
    let Some((_, steps)) = SCALES.iter().find(|s| s.0 == name) else {
        return Err(bad(CMD, format!("`scale` must be one of {}", SCALES.map(|s| s.0).join(", "))));
    };
    let mut seq = copy_of(e, id, CMD)?;
    check(&seq, &idx, CMD)?;
    let before: Vec<Note> = seq.notes.clone();
    let mut changed = 0;
    for &i in &idx {
        if let Some(n) = seq.notes.get_mut(i) {
            let to = nearest_in(n.pitch, root, steps);
            changed += usize::from(to != n.pitch);
            n.pitch = to;
        }
    }
    pressure_follows(&mut seq.ctrls, &before, &seq.notes, false);
    let (mut reply, _) = finish(e, id, seq, &idx, CMD)?;
    reply["changed"] = json!(changed);
    Ok(reply)
}

/// Put `pieces` in place of the notes at `idx` and say where the pieces are.
fn replace(e: &mut Engine, id: ClipId, mut seq: Sequence, idx: &BTreeSet<usize>, pieces: Vec<Note>, cmd: &str) -> Result<Vec<usize>> {
    let kept = seq.notes.iter().enumerate().filter(|(i, _)| !idx.contains(i)).map(|(_, n)| (*n, false));
    let mut all: Vec<(Note, bool)> = kept.chain(pieces.into_iter().map(|n| (n, true))).collect();
    all.sort_by_key(|(n, _)| (n.start, n.pitch));
    let at = all.iter().enumerate().filter(|(_, n)| n.1).map(|(i, _)| i).collect();
    seq.notes = all.into_iter().map(|n| n.0).collect();
    seq.ctrls.sort_by_key(|c| c.tick);
    store(e, id, seq, cmd)?;
    Ok(at)
}

fn glue(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "midi.notes_glue";
    let id = clip_id(p, CMD)?;
    let idx = indices(p, CMD)?;
    let seq = copy_of(e, id, CMD)?;
    check(&seq, &idx, CMD)?;
    let mut chosen: Vec<Note> = idx.iter().filter_map(|&i| seq.notes.get(i).copied()).collect();
    chosen.sort_by_key(|n| (n.channel, n.pitch, n.start));
    let before = chosen.len();
    let mut joined: Vec<Note> = Vec::with_capacity(before);
    for n in chosen {
        match joined.last_mut() {
            Some(last) if (last.channel, last.pitch) == (n.channel, n.pitch) => {
                if n.end() > last.end() {
                    last.length = n.end().saturating_sub(last.start);
                    *last = soundcraft_midi::with_mute(Note { release_velocity: n.release_velocity, ..*last }, soundcraft_midi::is_muted(last));
                }
            }
            _ => joined.push(n),
        }
    }
    let removed = before - joined.len();
    if removed == 0 {
        return Ok(json!({"joined": 0, "indices": idx}));
    }
    let at = replace(e, id, seq, &idx, joined, CMD)?;
    Ok(json!({"joined": removed, "indices": at}))
}

fn split_every(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "midi.notes_split_every";
    let id = clip_id(p, CMD)?;
    let idx = indices(p, CMD)?;
    let every =
        p.get("every_ticks").and_then(Value::as_i64).filter(|g| *g > 0).ok_or_else(|| bad(CMD, "`every_ticks` must be a positive whole number"))?;
    let seq = copy_of(e, id, CMD)?;
    check(&seq, &idx, CMD)?;
    let mut pieces = Vec::new();
    let mut split = 0;
    for n in idx.iter().filter_map(|&i| seq.notes.get(i)) {
        let mut from = n.start;
        while n.end().saturating_sub(from) > every {
            if pieces.len() >= MAX_PIECES {
                return Err(bad(CMD, "too many pieces: use a longer interval or fewer notes"));
            }
            pieces.push(Note { start: from, length: every, ..*n });
            from = from.saturating_add(every);
        }
        split += usize::from(from != n.start);
        pieces.push(Note { start: from, length: n.end().saturating_sub(from), ..*n });
    }
    if split == 0 {
        return Ok(json!({"split": 0, "indices": idx}));
    }
    let at = replace(e, id, seq, &idx, pieces, CMD)?;
    Ok(json!({"split": split, "indices": at}))
}

/// The controller `midi.ctrl_set` names, and the values it takes.
pub fn ctrl_kind(name: &str) -> Option<(CtrlKind, std::ops::RangeInclusive<i32>)> {
    let kind = match name {
        "sustain" => CtrlKind::Cc(64),
        "modulation" => CtrlKind::Cc(1),
        "volume" => CtrlKind::Cc(7),
        "pan" => CtrlKind::Cc(10),
        "expression" => CtrlKind::Cc(11),
        "pitch_bend" => return Some((CtrlKind::PitchBend, -8192..=8191)),
        "channel_pressure" => CtrlKind::ChannelPressure,
        _ => CtrlKind::Cc(name.strip_prefix("cc:")?.parse().ok().filter(|n| *n < 128)?),
    };
    Some((kind, 0..=127))
}

fn ctrl_set(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "midi.ctrl_set";
    let id = clip_id(p, CMD)?;
    let (kind, range) = p.get("kind").and_then(Value::as_str).and_then(ctrl_kind).ok_or_else(|| bad(CMD, "unknown `kind`"))?;
    let tick =
        |key: &str| p.get(key).and_then(Value::as_i64).filter(|t| *t >= 0).ok_or_else(|| bad(CMD, format!("`{key}` must be a tick, 0 or more")));
    let (from, to) = (tick("from_ticks")?, tick("to_ticks")?);
    if to < from {
        return Err(bad(CMD, "`to_ticks` is before `from_ticks`"));
    }
    let channel = match p.get("channel") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_u64().filter(|c| *c < 16).ok_or_else(|| bad(CMD, "`channel` must be 0-15"))? as u8),
    };
    let given = p.get("points").and_then(Value::as_array).ok_or_else(|| bad(CMD, "`points` must be a list of [tick, value]"))?;
    if given.len() > MAX_POINTS {
        return Err(bad(CMD, "too many points"));
    }
    let mut seq = copy_of(e, id, CMD)?;
    // New events go on the channel the clip plays.
    let on = channel.unwrap_or_else(|| seq.notes.first().map_or(0, |n| n.channel));
    let mut points = Vec::with_capacity(given.len());
    for point in given {
        let pair = point.as_array().filter(|a| a.len() == 2);
        let at = pair.and_then(|a| a.first()).and_then(Value::as_i64).filter(|t| (from..=to).contains(t));
        let value = pair.and_then(|a| a.get(1)).and_then(Value::as_i64);
        let (Some(at), Some(value)) = (at, value) else { return Err(bad(CMD, "each point is [tick, value] with the tick in the range")) };
        let value = value.clamp(i64::from(*range.start()), i64::from(*range.end())) as i32;
        points.push(CtrlEvent { tick: at, channel: on, kind, value });
    }
    seq.ctrls.retain(|c| !(c.kind == kind && channel.is_none_or(|ch| ch == c.channel) && (from..=to).contains(&c.tick)));
    seq.ctrls.extend(points);
    seq.ctrls.sort_by_key(|c| c.tick);
    let events = seq.ctrls.iter().filter(|c| c.kind == kind).count();
    store(e, id, seq, CMD)?;
    Ok(json!({"events": events}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clip_with(notes: &[(u8, i64, i64)]) -> (Engine, u64) {
        let mut e = Engine::default();
        let t = e.execute("track.new", &json!({"kind": "instrument"})).unwrap()["tracks"][0].as_u64().unwrap();
        let clip = e.execute("midi.new_clip", &json!({"track": t, "start": 0, "length": 192_000})).unwrap()["clip"].as_u64().unwrap();
        for (pitch, start, length) in notes {
            e.execute("midi.note_add", &json!({"clip": clip, "pitch": pitch, "start_ticks": start, "length_ticks": length})).unwrap();
        }
        (e, clip)
    }

    fn notes(e: &mut Engine, clip: u64) -> Vec<(u8, i64, i64)> {
        let sequence = copy_of(e, ClipId(clip), "test").unwrap();
        sequence.notes.iter().map(|n| (n.pitch, n.start, n.length)).collect()
    }

    #[test]
    fn only_the_named_notes_are_quantized_or_moved_into_the_scale() {
        let (mut e, clip) = clip_with(&[(61, 100, 400), (63, 1000, 400)]);
        e.execute("midi.notes_quantize", &json!({"clip": clip, "indices": [1], "grid": "1/4"})).unwrap();
        assert_eq!(notes(&mut e, clip), [(61, 100, 400), (63, 960, 400)]);
        e.execute("midi.notes_scale", &json!({"clip": clip, "indices": [0], "root": 0, "scale": "major"})).unwrap();
        assert_eq!(notes(&mut e, clip), [(60, 100, 400), (63, 960, 400)]);
        e.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(notes(&mut e, clip), [(61, 100, 400), (63, 960, 400)]);
    }

    #[test]
    fn glue_bridges_gaps_and_a_repeated_split_cuts_from_the_note_start() {
        let (mut e, clip) = clip_with(&[(60, 100, 200), (60, 800, 200), (62, 100, 200)]);
        e.execute("midi.notes_glue", &json!({"clip": clip, "indices": [0, 1, 2]})).unwrap();
        assert_eq!(notes(&mut e, clip), [(60, 100, 900), (62, 100, 200)]);
        e.execute("midi.notes_split_every", &json!({"clip": clip, "indices": [0], "every_ticks": 400})).unwrap();
        assert_eq!(notes(&mut e, clip), [(60, 100, 400), (62, 100, 200), (60, 500, 400), (60, 900, 100)]);
    }

    #[test]
    fn writing_a_controller_range_replaces_only_that_controller_there() {
        let (mut e, clip) = clip_with(&[]);
        let set = |e: &mut Engine, kind: &str, from: i64, to: i64, points: Value| {
            e.execute("midi.ctrl_set", &json!({"clip": clip, "kind": kind, "from_ticks": from, "to_ticks": to, "points": points})).unwrap();
        };
        set(&mut e, "modulation", 0, 900, json!([[0, 10], [500, 20], [900, 30]]));
        set(&mut e, "sustain", 0, 900, json!([[500, 127]]));
        set(&mut e, "modulation", 400, 600, json!([[450, 999]]));
        let ctrls = copy_of(&e, ClipId(clip), "test").unwrap().ctrls;
        let of = |kind| ctrls.iter().filter(|c| c.kind == kind).map(|c| (c.tick, c.value)).collect::<Vec<_>>();
        assert_eq!(of(CtrlKind::Cc(1)), [(0, 10), (450, 127), (900, 30)]);
        assert_eq!(of(CtrlKind::Cc(64)), [(500, 127)]);
    }
}
