//! What the piano roll does to notes as a group: mute, legato, several notes added at once, and one note command run on
//! several regions. Each call is one undo step.

use super::midi::{note_map, seq_mut, seq_ref, sort_tracked};
use super::{CommandSpec, always, bad, clip_id};
use crate::{Engine, Result, cmd};
use serde_json::{Value, json};
use soundcraft_midi::{Note, is_muted, with_mute};
use soundcraft_model::ClipId;
use std::collections::BTreeSet;

/// Most notes one call may add, and regions one call may edit.
const MAX_NOTES: usize = 100_000;
const MAX_CLIPS: usize = 1_000;

/// The note commands `midi.notes_each` runs on several regions.
const EACH: [&str; 16] = [
    "midi.notes_move",
    "midi.notes_set",
    "midi.notes_velocity",
    "midi.note_delete",
    "midi.notes_mute",
    "midi.notes_legato",
    "midi.notes_quantize",
    "midi.notes_scale",
    "midi.notes_split",
    "midi.notes_duplicate",
    "midi.notes_fix_overlaps",
    "midi.notes_glue",
    "midi.range_delete",
    "midi.notes_delete_duplicates",
    "midi.notes_delete_outside",
    "midi.notes_stretch",
];

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "midi.notes_mute",
            "Mute Notes",
            [],
            None,
            "{clip, indices: [n], muted?: true|false (left out: mutes them, or unmutes them when all are muted)} — a muted note stays in its region and does not play, bounce or export → {muted, changed, indices}",
            always,
            mute
        ),
        cmd!(
            "midi.notes_legato",
            "Note Legato",
            [],
            None,
            "{clip, indices: [n], force?: false} — each note lasts until the next chosen one starts (one note alone: the next note of the region); without force only gaps close, with it overlaps are cut too → {changed, indices}",
            always,
            legato
        ),
        cmd!(
            "midi.notes_add",
            "Add Several Notes",
            [],
            None,
            "{clip, notes: [{pitch, start_ticks, length_ticks, velocity?: 100, channel?: 0}], skip_taken?: false (leave out those that start inside a note of the same pitch and channel)} → {added, indices}",
            always,
            add
        ),
        cmd!(
            "midi.notes_each",
            "Edit Notes of Several Regions",
            [],
            None,
            "{command: a note command such as midi.notes_move, clips: [{clip, indices: [n], …parameters for this region alone, such as at_ticks}], params?: {…its other parameters}} — one undo step for all regions → {results: [{clip, …}]}",
            always,
            each
        ),
    ]
}

fn chosen(e: &Engine, p: &Value, id: ClipId, cmd: &str) -> Result<BTreeSet<usize>> {
    let idx: BTreeSet<usize> = p
        .get("indices")
        .and_then(Value::as_array)
        .and_then(|a| a.iter().map(|x| x.as_u64().and_then(|x| usize::try_from(x).ok())).collect())
        .ok_or_else(|| bad(cmd, "`indices` must be a list of note numbers"))?;
    let notes = seq_ref(e, id, cmd)?.notes.len();
    if idx.last().is_some_and(|&i| i >= notes) { Err(bad(cmd, "index out of range")) } else { Ok(idx) }
}

fn flag(p: &Value, key: &str, cmd: &str) -> Result<Option<bool>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_bool().map(Some).ok_or_else(|| bad(cmd, format!("`{key}` must be true or false"))),
    }
}

/// Write the changed notes, which keep their places. Nothing changed: no undo step.
fn write(e: &mut Engine, id: ClipId, to: &[(usize, Note)], cmd: &str) -> Result<()> {
    if to.is_empty() {
        return Ok(());
    }
    let seq = seq_mut(e, id, cmd)?;
    for (i, n) in to {
        if let Some(slot) = seq.notes.get_mut(*i) {
            *slot = *n;
        }
    }
    Ok(())
}

/// The map of an edit that moved no note.
fn unmoved(e: &Engine, id: ClipId, cmd: &str) -> Result<Value> {
    Ok(json!([note_map(id, (0..seq_ref(e, id, cmd)?.notes.len()).map(Some))]))
}

fn mute(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "midi.notes_mute";
    let id = clip_id(p, CMD)?;
    let idx = chosen(e, p, id, CMD)?;
    let asked = flag(p, "muted", CMD)?;
    let notes = &seq_ref(e, id, CMD)?.notes;
    let named = || idx.iter().filter_map(|&i| notes.get(i).map(|n| (i, *n)));
    let muted = asked.unwrap_or_else(|| !named().all(|(_, n)| is_muted(&n)));
    let to: Vec<(usize, Note)> = named().filter(|(_, n)| is_muted(n) != muted).map(|(i, n)| (i, with_mute(n, muted))).collect();
    write(e, id, &to, CMD)?;
    Ok(json!({"muted": muted, "changed": to.len(), "indices": idx, "note_map": unmoved(e, id, CMD)?}))
}

fn legato(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "midi.notes_legato";
    let id = clip_id(p, CMD)?;
    let idx = chosen(e, p, id, CMD)?;
    let force = flag(p, "force", CMD)?.unwrap_or(false);
    let notes = &seq_ref(e, id, CMD)?.notes;
    let alone = idx.len() == 1;
    let mut starts: Vec<i64> = notes.iter().enumerate().filter(|(i, _)| alone || idx.contains(i)).map(|(_, n)| n.start).collect();
    starts.sort_unstable();
    let mut to = Vec::new();
    for &i in &idx {
        let Some(n) = notes.get(i) else { continue };
        // The notes of a chord all last until the next chord.
        let Some(&next) = starts.get(starts.partition_point(|&s| s <= n.start)) else { continue };
        let length = next.saturating_sub(n.start).max(1);
        if length > n.length || force && length < n.length {
            to.push((i, Note { length, ..*n }));
        }
    }
    write(e, id, &to, CMD)?;
    Ok(json!({"changed": to.len(), "indices": idx, "note_map": unmoved(e, id, CMD)?}))
}

fn add(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "midi.notes_add";
    let id = clip_id(p, CMD)?;
    let skip = flag(p, "skip_taken", CMD)?.unwrap_or(false);
    let given = p.get("notes").and_then(Value::as_array).ok_or_else(|| bad(CMD, "`notes` must be a list of notes"))?;
    if given.len() > MAX_NOTES {
        return Err(bad(CMD, "too many notes"));
    }
    let mut new = Vec::with_capacity(given.len());
    for g in given {
        let within = |key: &str, default: Option<i64>, lo: i64, hi: i64| match g.get(key) {
            None | Some(Value::Null) => default.ok_or_else(|| bad(CMD, format!("a note needs `{key}`"))),
            Some(v) => {
                v.as_i64().filter(|x| (lo..=hi).contains(x)).ok_or_else(|| bad(CMD, format!("`{key}` must be a whole number from {lo} to {hi}")))
            }
        };
        new.push(Note {
            pitch: within("pitch", None, 0, 127)? as u8,
            velocity: within("velocity", Some(100), 1, 127)? as u8,
            release_velocity: 64,
            channel: within("channel", Some(0), 0, 15)? as u8,
            start: within("start_ticks", None, 0, i64::MAX / 4)?,
            length: within("length_ticks", None, 1, i64::MAX / 4)?,
        });
    }
    if skip {
        let mut held: BTreeSet<(u8, u8, i64)> = BTreeSet::new();
        let taken = seq_ref(e, id, CMD)?;
        new.retain(|n| {
            let over = |m: &Note| (m.pitch, m.channel) == (n.pitch, n.channel) && m.start <= n.start && n.start < m.end();
            !taken.notes.iter().any(over) && held.insert((n.pitch, n.channel, n.start))
        });
    } else {
        seq_ref(e, id, CMD)?;
    }
    if new.is_empty() {
        return Ok(json!({"added": 0, "indices": [], "note_map": unmoved(e, id, CMD)?}));
    }
    let seq = seq_mut(e, id, CMD)?;
    let before = seq.notes.len();
    seq.notes.extend(&new);
    let new_of = sort_tracked(seq);
    let mut at: Vec<usize> = new_of.iter().skip(before).copied().collect();
    at.sort_unstable();
    Ok(json!({"added": new.len(), "indices": at, "note_map": [note_map(id, new_of.into_iter().take(before).map(Some))]}))
}

fn each(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "midi.notes_each";
    let name = p.get("command").and_then(Value::as_str).unwrap_or_default();
    if !EACH.contains(&name) {
        return Err(bad(CMD, format!("`command` must be one of {}", EACH.join(", "))));
    }
    let run = super::find_command(name).map(|s| s.run).ok_or_else(|| bad(CMD, "unknown `command`"))?;
    let shared = match p.get("params") {
        None | Some(Value::Null) => serde_json::Map::new(),
        Some(v) => v.as_object().cloned().ok_or_else(|| bad(CMD, "`params` must be an object"))?,
    };
    let clips = p.get("clips").and_then(Value::as_array).filter(|c| !c.is_empty()).ok_or_else(|| bad(CMD, "`clips` must be a list of regions"))?;
    if clips.len() > MAX_CLIPS {
        return Err(bad(CMD, "too many regions"));
    }
    let mut seen = BTreeSet::new();
    let (mut results, mut maps) = (Vec::new(), Vec::new());
    for c in clips {
        let id = clip_id(c, CMD)?;
        if !seen.insert(id.0) {
            return Err(bad(CMD, "a region is named twice"));
        }
        let mut params = shared.clone();
        params.extend(c.as_object().into_iter().flatten().map(|(k, v)| (k.clone(), v.clone())));
        params.insert("clip".into(), json!(id));
        let mut reply = run(e, &Value::Object(params))?;
        if let Some(Value::Array(map)) = reply.as_object_mut().and_then(|r| r.remove("note_map")) {
            maps.extend(map);
        }
        reply["clip"] = json!(id);
        results.push(reply);
    }
    Ok(json!({"results": results, "note_map": maps}))
}

#[cfg(test)]
#[path = "midi_notes/tests.rs"]
mod tests;
