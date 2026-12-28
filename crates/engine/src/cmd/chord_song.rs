//! The chord track following the song's structure: time put in, taken out, or a section put in again moves the chords
//! as it moves tempo, keys and markers. Chords are kept in ticks, so each call says which map its ticks come from.

use super::chords::{list, save};
use crate::Result;
use soundcraft_model::Session;
use soundcraft_model::chords::ChordEvent;
use soundcraft_time::{Range, Samples};

/// The ticks `r` spans in the session's tempo map.
fn ticks(s: &Session, r: Range) -> (i64, i64) {
    (s.tempo.samples_to_ticks(r.start, s.sample_rate), s.tempo.samples_to_ticks(r.end, s.sample_rate))
}

fn next_id(events: &[ChordEvent]) -> u64 {
    events.iter().map(|c| c.id).max().unwrap_or(0).saturating_add(1)
}

/// Makes room for `len` ticks at `at`; a chord sounding across `at` is split around the room.
fn open(events: &mut Vec<ChordEvent>, at: i64, len: i64) {
    let mut id = next_id(events);
    let mut rest = Vec::new();
    for c in events.iter_mut() {
        let end = c.at.saturating_add(c.len);
        if c.at >= at {
            c.at = c.at.saturating_add(len);
        } else if end > at {
            c.len = at - c.at;
            rest.push(ChordEvent { id, at: at.saturating_add(len), len: end - at, symbol: c.symbol.clone() });
            id = id.saturating_add(1);
        }
    }
    events.append(&mut rest);
}

/// Time `r` has been put into the song. Call with the tempo map already moved.
pub(super) fn inserted(s: &mut Session, r: Range) -> Result<()> {
    let mut events = list(s);
    if events.is_empty() {
        return Ok(());
    }
    let (at, end) = ticks(s, r);
    open(&mut events, at, end.saturating_sub(at));
    save(s, events)
}

/// Time `r` is being cut out of the song. Call before the tempo map moves.
pub(super) fn removed(s: &mut Session, r: Range) -> Result<()> {
    let mut events = list(s);
    if events.is_empty() {
        return Ok(());
    }
    let (from, to) = ticks(s, r);
    let back = |at: i64| if at >= to { at - (to - from) } else { at.min(from) };
    for c in &mut events {
        let end = back(c.at.saturating_add(c.len));
        c.at = back(c.at);
        c.len = end - c.at;
    }
    events.retain(|c| c.len > 0);
    save(s, events)
}

/// The chords under `r` of `from`, again at `at`, into the room [`inserted`] made there.
pub(super) fn carry(s: &mut Session, from: &Session, r: Range, at: Samples) -> Result<()> {
    let (first, last) = ticks(from, r);
    let to = s.tempo.samples_to_ticks(at, s.sample_rate);
    let mut events = list(s);
    let mut id = next_id(&events);
    for c in list(from) {
        let (start, end) = (c.at.max(first), c.at.saturating_add(c.len).min(last));
        if start < end {
            events.push(ChordEvent { id, at: to.saturating_add(start - first), len: end - start, symbol: c.symbol });
            id = id.saturating_add(1);
        }
    }
    if events.is_empty() {
        return Ok(());
    }
    save(s, events)
}
