//! Choosing notes by what they are to the chosen ones, deleting the ones that only get in the way, and stretching a
//! phrase in time.

use super::midi::{note_delete, note_map, pressure_follows, seq_mut, seq_ref, sort_tracked};
use super::{CommandSpec, always, bad, clip_id};
use crate::{Engine, Result, cmd};
use serde_json::{Value, json};
use soundcraft_midi::Note;
use soundcraft_model::ClipId;
use std::collections::BTreeSet;

/// Which notes to choose, seen from the ones chosen now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    /// These and every later one.
    Following,
    /// Those of the same pitches.
    Equal,
    /// Those of the same pitches in any octave.
    Similar,
    /// The top line, or the bottom one, of the chosen notes.
    Highest,
    Lowest,
    Invert,
}

impl Pick {
    pub const ALL: [Self; 6] = [Self::Following, Self::Equal, Self::Similar, Self::Highest, Self::Lowest, Self::Invert];

    pub fn id(self) -> &'static str {
        match self {
            Self::Following => "following",
            Self::Equal => "equal",
            Self::Similar => "similar",
            Self::Highest => "highest",
            Self::Lowest => "lowest",
            Self::Invert => "invert",
        }
    }

    pub fn parse(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.id() == id)
    }

    /// The numbers of the notes it chooses from `chosen` ones. A line is taken from every note when fewer than two are
    /// chosen.
    pub fn of(self, notes: &[Note], chosen: &BTreeSet<usize>) -> Vec<usize> {
        let named = || chosen.iter().filter_map(|&i| notes.get(i));
        let which = |keep: &dyn Fn(usize, &Note) -> bool| notes.iter().enumerate().filter(|(i, n)| keep(*i, n)).map(|(i, _)| i).collect();
        match self {
            Self::Following => match named().map(|n| n.start).min() {
                Some(first) => which(&|_, n| n.start >= first),
                None => Vec::new(),
            },
            Self::Equal => {
                let pitches: BTreeSet<u8> = named().map(|n| n.pitch).collect();
                which(&|_, n| pitches.contains(&n.pitch))
            }
            Self::Similar => {
                let names: BTreeSet<u8> = named().map(|n| n.pitch % 12).collect();
                which(&|_, n| names.contains(&(n.pitch % 12)))
            }
            Self::Invert => which(&|i, _| !chosen.contains(&i)),
            Self::Highest | Self::Lowest => {
                let every = chosen.len() < 2;
                line(notes, |i| every || chosen.contains(&i), self == Self::Highest)
            }
        }
    }
}

/// Of the notes `among`, those that no other one sounds above (or below) of as they start.
fn line(notes: &[Note], among: impl Fn(usize) -> bool, top: bool) -> Vec<usize> {
    let mut order: Vec<usize> = (0..notes.len()).filter(|&i| among(i)).collect();
    order.sort_by_key(|&i| notes.get(i).map(|n| n.start));
    let height = |n: &Note| if top { i32::from(n.pitch) } else { -i32::from(n.pitch) };
    let mut out = Vec::new();
    let mut sounding: Vec<Note> = Vec::new();
    let starts = |a: &usize, b: &usize| notes.get(*a).map(|n| n.start) == notes.get(*b).map(|n| n.start);
    for together in order.chunk_by(starts) {
        let new: Vec<(usize, Note)> = together.iter().filter_map(|&i| notes.get(i).map(|n| (i, *n))).collect();
        let Some(at) = new.first().map(|n| n.1.start) else { continue };
        sounding.retain(|n| n.start.saturating_add(n.length) > at);
        sounding.extend(new.iter().map(|n| n.1));
        let edge = sounding.iter().map(height).max();
        out.extend(new.iter().filter(|(_, n)| Some(height(n)) == edge).map(|n| n.0));
    }
    out.sort_unstable();
    out
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(query
            "midi.notes_pick",
            "Pick Notes",
            [],
            None,
            "{clip, indices: [n] (the notes chosen now), what: following (these and every later one) | equal (their pitches) | similar (their pitches in any octave) | highest | lowest (the top or bottom line of these, or of every note with fewer than two) | invert} → {indices}",
            always,
            pick
        ),
        cmd!(
            "midi.notes_delete_duplicates",
            "Delete Duplicate Notes",
            [],
            None,
            "{clip, indices?: [n] (default: every note)} — of notes of one pitch and channel that start together only the longest stays → {deleted, note_map}",
            always,
            delete_duplicates
        ),
        cmd!(
            "midi.notes_delete_outside",
            "Delete Notes Outside",
            [],
            None,
            "{clip, start_ticks?: 0, end_ticks?: the region's end} — deletes the notes that start before or after that, in ticks from the region's start → {deleted, note_map}",
            always,
            delete_outside
        ),
        cmd!(
            "midi.notes_stretch",
            "Stretch Notes",
            [],
            None,
            "{clip, indices: [n], anchor_ticks, ratio: 0.01..100} — moves the notes that many times as far from the anchor and makes them as many times as long → {indices, note_map}",
            always,
            stretch
        ),
    ]
}

fn chosen(e: &Engine, p: &Value, id: ClipId, cmd: &str) -> Result<BTreeSet<usize>> {
    let list = p.get("indices").and_then(Value::as_array);
    let idx: BTreeSet<usize> = list
        .and_then(|a| a.iter().map(|x| x.as_u64().and_then(|x| usize::try_from(x).ok())).collect())
        .ok_or_else(|| bad(cmd, "`indices` must be a list of note numbers"))?;
    let notes = seq_ref(e, id, cmd)?.notes.len();
    if idx.last().is_some_and(|&i| i >= notes) { Err(bad(cmd, "index out of range")) } else { Ok(idx) }
}

fn pick(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "midi.notes_pick";
    let id = clip_id(p, CMD)?;
    let idx = chosen(e, p, id, CMD)?;
    let what = p.get("what").and_then(Value::as_str).and_then(Pick::parse);
    let what = what.ok_or_else(|| bad(CMD, format!("`what` must be one of {}", Pick::ALL.map(Pick::id).join(", "))))?;
    Ok(json!({"indices": what.of(&seq_ref(e, id, CMD)?.notes, &idx)}))
}

/// Deletes `gone`; without any, nothing changes and there is no undo step.
fn delete(e: &mut Engine, id: ClipId, gone: &[usize], cmd: &str) -> Result<Value> {
    if gone.is_empty() {
        let map = note_map(id, (0..seq_ref(e, id, cmd)?.notes.len()).map(Some));
        return Ok(json!({"deleted": 0, "note_map": [map]}));
    }
    note_delete(e, &json!({"clip": id, "indices": gone}))
}

fn delete_duplicates(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "midi.notes_delete_duplicates";
    let id = clip_id(p, CMD)?;
    let idx = p.get("indices").is_some().then(|| chosen(e, p, id, CMD)).transpose()?;
    let notes = &seq_ref(e, id, CMD)?.notes;
    let mut order: Vec<(usize, &Note)> = notes.iter().enumerate().filter(|(i, _)| idx.as_ref().is_none_or(|x| x.contains(i))).collect();
    // The longest first; of two as long the later one, which is the one a synth plays.
    order.sort_by_key(|(i, n)| (n.channel, n.pitch, n.start, std::cmp::Reverse((n.length, *i))));
    let same = |a: &(usize, &Note), b: &(usize, &Note)| (a.1.channel, a.1.pitch, a.1.start) == (b.1.channel, b.1.pitch, b.1.start);
    let gone: Vec<usize> = order.chunk_by(same).flat_map(|c| c.iter().skip(1).map(|n| n.0)).collect();
    delete(e, id, &gone, CMD)
}

fn delete_outside(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "midi.notes_delete_outside";
    let id = clip_id(p, CMD)?;
    let ticks = |key: &str| match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_i64().map(Some).ok_or_else(|| bad(CMD, format!("`{key}` must be a whole number of ticks"))),
    };
    let (from, to) = (ticks("start_ticks")?.unwrap_or(0), ticks("end_ticks")?);
    let s = e.session();
    let (_, c) = s.find_clip(id).ok_or_else(|| bad(CMD, "no such clip"))?;
    let at = |x| s.tempo.samples_to_ticks(x, s.sample_rate);
    let to = to.unwrap_or_else(|| at(c.end()) - at(c.start));
    if to < from {
        return Err(bad(CMD, "`end_ticks` must not lie before `start_ticks`"));
    }
    let gone: Vec<usize> = seq_ref(e, id, CMD)?.notes.iter().enumerate().filter(|(_, n)| n.start < from || n.start >= to).map(|(i, _)| i).collect();
    delete(e, id, &gone, CMD)
}

/// `n` stretched away from `anchor`. Notes that touched still do.
pub fn stretched(n: &Note, anchor: i64, ratio: f64) -> Note {
    let at = |tick: i64| (anchor as f64 + tick.saturating_sub(anchor) as f64 * ratio).round() as i64;
    let start = at(n.start).max(0);
    Note { start, length: at(n.start.saturating_add(n.length)).saturating_sub(start).max(1), ..*n }
}

fn stretch(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "midi.notes_stretch";
    let id = clip_id(p, CMD)?;
    let idx = chosen(e, p, id, CMD)?;
    let anchor = p.get("anchor_ticks").and_then(Value::as_i64).ok_or_else(|| bad(CMD, "`anchor_ticks` must be a whole number of ticks"))?;
    let ratio = p.get("ratio").and_then(Value::as_f64).filter(|r| (0.01..=100.0).contains(r));
    let ratio = ratio.ok_or_else(|| bad(CMD, "`ratio` must be 0.01 to 100"))?;
    let mut sequence = seq_ref(e, id, CMD)?.clone();
    let before = sequence.notes.clone();
    for (_, n) in sequence.notes.iter_mut().enumerate().filter(|(i, _)| idx.contains(i)) {
        *n = stretched(n, anchor, ratio);
    }
    if sequence.notes == before {
        return Ok(json!({"indices": idx, "note_map": [note_map(id, (0..before.len()).map(Some))]}));
    }
    pressure_follows(&mut sequence.ctrls, &before, &sequence.notes, false);
    let new_of = sort_tracked(&mut sequence);
    let mut now: Vec<usize> = idx.iter().filter_map(|&i| new_of.get(i).copied()).collect();
    now.sort_unstable();
    *seq_mut(e, id, CMD)? = sequence;
    Ok(json!({"indices": now, "note_map": [note_map(id, new_of.into_iter().map(Some))]}))
}
