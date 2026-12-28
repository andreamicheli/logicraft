//! Where quantized notes were played. `midi.notes_quantize` keeps, with the region, how far it moved each note, so that
//! another value starts from what was played and Off puts the notes back. A note edited since takes that along: it goes
//! back by as much as Quantize had moved it.

use crate::edit::TimeCtx;
use serde_json::{Value, json};
use soundcraft_midi::Note;
use soundcraft_model::{Clip, ClipContent, ClipId, Session};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

/// The key in [`Clip::extensions`]: `[[note, start, moved], …]` in ticks.
const KEY: &str = "studio.note_quantize";

/// How far each note was moved, by its number.
pub(crate) type Moved = BTreeMap<usize, i64>;

fn notes(c: &Clip) -> &[Note] {
    match &c.content {
        ClipContent::Midi { sequence } => &sequence.notes,
        _ => &[],
    }
}

/// What is kept with `c`. An entry whose note is not where it was left, as an older version may leave it, says nothing.
pub(crate) fn read(c: &Clip) -> Moved {
    let entries: Vec<(usize, i64, i64)> = c.extensions.get(KEY).and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default();
    entries.into_iter().filter(|(i, start, _)| notes(c).get(*i).is_some_and(|n| n.start == *start)).map(|(i, _, by)| (i, by)).collect()
}

pub(crate) fn write(c: &mut Clip, moved: &Moved) {
    let entries: Vec<(usize, i64, i64)> =
        moved.iter().filter(|(_, by)| **by != 0).filter_map(|(i, by)| notes(c).get(*i).map(|n| (*i, n.start, *by))).collect();
    if entries.is_empty() {
        c.extensions.remove(KEY);
    } else {
        c.extensions.insert(KEY.into(), json!(entries));
    }
}

/// The region that `c` is, or was made from, before the edit.
fn parent<'a>(before: &'a Session, c: &Clip) -> Option<&'a Clip> {
    let same = |p: &&Clip| p.extensions.get(KEY) == c.extensions.get(KEY);
    before
        .all_clips()
        .find(|p| p.id == c.id)
        .or_else(|| before.all_clips().filter(same).find(|p| p.start <= c.start && c.end() <= p.end()))
        .or_else(|| before.all_clips().find(same))
}

/// Where the notes of `reply`'s regions went, by region.
fn maps(reply: &Value) -> HashMap<u64, Vec<Option<usize>>> {
    let list = reply["note_map"].as_array().into_iter().flatten();
    list.filter_map(|m| Some((m["clip"].as_u64()?, serde_json::from_value(m["new_of"].clone()).ok()?))).collect()
}

/// Keeps the entries of `doc` with their notes after an edit of `before`, in the same undo step. `reply` is what the
/// command answered.
pub(crate) fn follow(before: &Session, doc: &mut Arc<Session>, reply: &Value) {
    if !doc.all_clips().any(|c| c.extensions.contains_key(KEY)) {
        return;
    }
    let maps = maps(reply);
    let mut todo: Vec<(ClipId, Moved)> = Vec::new();
    for c in doc.all_clips().filter(|c| c.extensions.contains_key(KEY)) {
        let Some(p) = parent(before, c) else { continue };
        // A command that wrote the entries knew better.
        if p.extensions.get(KEY) != c.extensions.get(KEY) || notes(p) == notes(c) {
            continue;
        }
        let old = read(p);
        let moved = match maps.get(&c.id.0).filter(|_| p.id == c.id) {
            Some(new_of) => old.into_iter().filter_map(|(i, by)| Some((new_of.get(i).copied().flatten()?, by))).collect(),
            None => {
                let ticks = |s: &Session, at| TimeCtx::of(s).tempo.samples_to_ticks(at, s.sample_rate);
                let cut = if p.length == c.length { 0 } else { ticks(doc, c.start) - ticks(before, p.start) };
                found_again(&old, notes(p), notes(c), cut)
            }
        };
        todo.push((c.id, moved));
    }
    if todo.is_empty() {
        return;
    }
    let s = Arc::make_mut(doc);
    for (id, moved) in todo {
        if let Some(c) = crate::pattern::clip_mut(s, id) {
            write(c, &moved);
        }
    }
}

/// The entries of notes that are still there `cut` ticks earlier.
fn found_again(old: &Moved, was: &[Note], now: &[Note], cut: i64) -> Moved {
    let place = |n: &Note| (n.start, n.pitch, n.channel);
    let mut at: HashMap<(i64, u8, u8), Vec<usize>> = HashMap::new();
    for (i, n) in now.iter().enumerate().rev() {
        at.entry(place(n)).or_default().push(i);
    }
    let mut out = Moved::new();
    for (i, by) in old {
        let Some(n) = was.get(*i) else { continue };
        let there = at.get_mut(&place(&Note { start: n.start.saturating_sub(cut), ..*n })).and_then(Vec::pop);
        out.extend(there.map(|i| (i, *by)));
    }
    out
}
