//! What was played on the MIDI inputs while nothing recorded, kept so that it can still become a
//! clip ([`super::midi::MidiFeed::last_performance`]).
//!
//! The audio thread writes every event outside a record pass into a ring that is allocated once
//! and written over from its oldest entry on: it never waits, allocates or fills up. The UI
//! thread reads it only when a performance is captured, by copying it and leaving out what was
//! written over meanwhile.
//!
//! Events come in runs. A run is what was played while the transport stood still, stamped with the
//! time it arrived, or while it played without a jump, stamped with the timeline position the
//! player heard.

use super::midi::{RecordedMidi, pack, unpack};
use soundcraft_mix::LiveMidi;
use soundcraft_time::{Range, Samples};
use std::collections::HashSet;
use std::sync::atomic::{AtomicI64, AtomicU8, AtomicU32, AtomicUsize, Ordering, fence};

/// Entries kept: half an hour of dense playing, less with a controller that sends all the time.
const KEPT: usize = 16_384;
/// A run says again what it is after this many entries, for when its start is written over.
const REPEAT: usize = KEPT / 4;
/// With the transport stopped, a silence this long (microseconds, no key down) comes between two
/// performances.
const PAUSE: i64 = 10_000_000;

/// The `status` of an entry that says what the entries after it are: `data1` is the kind of run,
/// and `at` where its loop starts when `data2` is not 0.
const START: u8 = 0xFD;
/// Where the loop of the run ends, after its `START`.
const LOOP_END: u8 = 0xFC;
/// The run ended here.
const END: u8 = 0xFB;

/// No run: nothing was written since the last one ended.
const NONE: u8 = 0;
/// The transport stands still.
const STOPPED: u8 = 1;
/// The transport plays.
const PLAYING: u8 = 2;

/// The last thing played outside a record pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Performance {
    /// Whether the transport played. Events are then at the timeline positions the player heard,
    /// else at the time they arrived, in microseconds from an arbitrary start.
    pub playing: bool,
    /// The loop the transport played, if it did.
    pub looped: Option<Range>,
    /// What was played, in that order; at least one of them is a note-on.
    pub events: Vec<RecordedMidi>,
    /// Where it ended, counted as the events are. `None` while the transport still plays.
    pub end: Option<i64>,
    /// How far the buffer was read.
    pub read: usize,
}

pub(crate) struct Rolling {
    stamps: Vec<AtomicI64>,
    events: Vec<AtomicU32>,
    /// Entries written so far, counting the one being written.
    claimed: AtomicUsize,
    /// Entries written so far.
    written: AtomicUsize,
    /// Events before this one were captured or thrown away (UI thread).
    cleared: AtomicUsize,
    /// The run being written, the entries since it last said what it is, and its last position
    /// (audio thread only).
    run: AtomicU8,
    since: AtomicUsize,
    last: AtomicI64,
}

impl Default for Rolling {
    fn default() -> Self {
        Rolling {
            stamps: (0..KEPT).map(|_| AtomicI64::new(0)).collect(),
            events: (0..KEPT).map(|_| AtomicU32::new(0)).collect(),
            claimed: AtomicUsize::new(0),
            written: AtomicUsize::new(0),
            cleared: AtomicUsize::new(0),
            run: AtomicU8::new(NONE),
            since: AtomicUsize::new(0),
            last: AtomicI64::new(i64::MIN),
        }
    }
}

impl Rolling {
    fn push(&self, stamp: i64, event: u32) {
        let w = self.written.load(Ordering::Relaxed);
        let (Some(s), Some(e)) = (self.stamps.get(w % KEPT), self.events.get(w % KEPT)) else { return };
        // Said before the entry is touched: a reader that copied any of the new entry sees it.
        self.claimed.store(w.wrapping_add(1), Ordering::Relaxed);
        fence(Ordering::Release);
        s.store(stamp, Ordering::Relaxed);
        e.store(event, Ordering::Relaxed);
        self.written.store(w.wrapping_add(1), Ordering::Release);
    }

    fn mark(&self, at: i64, status: u8, data1: u8, data2: u8) {
        self.push(at, pack(&LiveMidi { offset: 0, port: 0, status, data1, data2 }));
    }

    fn write(&self, run: u8, at: i64, looped: Option<Range>, e: &LiveMidi) {
        let same = self.run.load(Ordering::Relaxed) == run;
        if !same || self.since.load(Ordering::Relaxed) >= REPEAT {
            self.mark(looped.map_or(0, |l| l.start), START, run, u8::from(looped.is_some()));
            if let Some(l) = looped {
                self.mark(l.end, LOOP_END, 0, 0);
            }
            self.run.store(run, Ordering::Relaxed);
            self.since.store(0, Ordering::Relaxed);
        }
        // A callback that ran late places its events early: they stay in the order they were
        // played in. A loop that went round takes them back by more than that.
        let last = if same { self.last.load(Ordering::Relaxed) } else { i64::MIN };
        let went_round = looped.is_some_and(|l| last.saturating_sub(at) > l.len() / 2);
        let at = if went_round { at } else { at.max(last) };
        self.last.store(at, Ordering::Relaxed);
        self.since.fetch_add(1, Ordering::Relaxed);
        self.push(at, pack(e));
    }

    /// Audio thread: `e` arrived at the time `stamp` while the transport stood still.
    pub(crate) fn stopped(&self, stamp: i64, e: &LiveMidi) {
        self.write(STOPPED, stamp, None, e);
    }

    /// Audio thread: `e` was played at the timeline position `at`, with the transport playing.
    pub(crate) fn playing(&self, at: Samples, looped: Option<Range>, e: &LiveMidi) {
        self.write(PLAYING, at, looped, e);
    }

    /// Audio thread: the transport starts, stops, jumps or records from here on, at the time
    /// `now`, with the player hearing the position `heard`.
    pub(crate) fn end_run(&self, now: i64, heard: Samples) {
        match self.run.swap(NONE, Ordering::Relaxed) {
            NONE => {}
            STOPPED => self.mark(now, END, 0, 0),
            _ => self.mark(heard, END, 0, 0),
        }
    }

    /// UI thread: forget what was read into `p`.
    pub(crate) fn clear(&self, p: &Performance) {
        self.cleared.store(p.read, Ordering::Relaxed);
    }

    /// The entries still there, each with its number.
    fn entries(&self) -> (Vec<(usize, i64, LiveMidi)>, usize) {
        let written = self.written.load(Ordering::Acquire);
        let mut out: Vec<_> = (written.saturating_sub(KEPT)..written)
            .filter_map(|i| {
                let (s, e) = (self.stamps.get(i % KEPT)?, self.events.get(i % KEPT)?);
                Some((i, s.load(Ordering::Relaxed), unpack(e.load(Ordering::Relaxed))))
            })
            .collect();
        fence(Ordering::Acquire);
        // Written over while they were copied.
        let claimed = self.claimed.load(Ordering::Relaxed);
        out.retain(|(i, ..)| claimed <= i.saturating_add(KEPT));
        (out, written)
    }

    /// UI thread: the last run, or part of one between two pauses, that has a note. `now` is the
    /// time on the clock of the stamps.
    pub(crate) fn last_performance(&self, now: i64) -> Option<Performance> {
        let (entries, read) = self.entries();
        let cleared = self.cleared.load(Ordering::Relaxed);
        let empty = |playing| Performance { playing, looped: None, events: Vec::new(), end: None, read };
        let mut found: Option<Performance> = None;
        let mut current: Option<Performance> = None;
        // The keys down in the current run.
        let mut down: HashSet<(u8, u8, u8)> = HashSet::new();
        let has_note = |p: &Performance| p.events.iter().any(|e| (0x90..0xA0).contains(&e.status) && e.data2 > 0);
        for (i, at, e) in entries {
            match e.status {
                START => {
                    let playing = e.data1 == PLAYING;
                    if current.is_none() {
                        down.clear();
                        current = Some(empty(playing));
                    }
                    if let Some(p) = current.as_mut().filter(|_| e.data2 != 0) {
                        p.looped = Some(Range::new(at, at));
                    }
                }
                LOOP_END => {
                    if let Some(l) = current.as_mut().and_then(|p| p.looped.as_mut()) {
                        l.end = at.max(l.start);
                    }
                }
                END => {
                    if let Some(p) = current.take().filter(has_note) {
                        found = Some(Performance { end: Some(at), ..p });
                    }
                }
                _ if i < cleared => {}
                _ => {
                    let Some(p) = current.as_mut() else { continue };
                    let paused = !p.playing && down.is_empty() && p.events.last().is_some_and(|l| at.saturating_sub(l.at) >= PAUSE);
                    if paused {
                        let next = empty(false);
                        let end = p.events.last().map(|l| l.at);
                        let before = std::mem::replace(p, next);
                        if has_note(&before) {
                            found = Some(Performance { end, ..before });
                        }
                    }
                    let key = (e.port, e.status & 0x0F, e.data1);
                    match e.status & 0xF0 {
                        0x90 if e.data2 > 0 => {
                            down.insert(key);
                        }
                        // The release of a key pressed before this performance.
                        0x80 | 0x90 if !down.remove(&key) => continue,
                        _ if e.status == RecordedMidi::LOST => down.retain(|k| e.port != u8::MAX && k.0 != e.port),
                        _ => {}
                    }
                    p.events.push(RecordedMidi { at, port: e.port, status: e.status, data1: e.data1, data2: e.data2 });
                }
            }
        }
        let going = current.filter(has_note).map(|p| Performance { end: (!p.playing).then_some(now), ..p });
        going.or(found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(pitch: u8, velocity: u8) -> LiveMidi {
        LiveMidi { offset: 0, port: 0, status: 0x90, data1: pitch, data2: velocity }
    }

    fn pitches(p: &Performance) -> Vec<u8> {
        p.events.iter().filter(|e| e.data2 > 0).map(|e| e.data1).collect()
    }

    #[test]
    fn a_long_session_keeps_its_newest_notes_and_still_knows_the_transport_played() {
        let r = Rolling::default();
        let played = KEPT as i64 * 3;
        for i in 0..played {
            r.playing(i, None, &note(60, if i % 2 == 0 { 100 } else { 0 }));
        }
        let p = r.last_performance(0).unwrap();
        assert!(p.playing);
        assert_eq!(p.events.last().map(|e| e.at), Some(played - 1));
        assert!(p.events.len() > KEPT / 2 && p.events.len() < KEPT, "{}", p.events.len());
    }

    #[test]
    fn the_last_performance_starts_after_a_pause_or_a_transport_change() {
        let r = Rolling::default();
        r.stopped(0, &note(60, 100));
        // A key held through the pause keeps it one performance.
        r.stopped(PAUSE * 2, &note(62, 100));
        r.stopped(PAUSE * 2 + 1, &note(60, 0));
        r.stopped(PAUSE * 2 + 2, &note(62, 0));
        assert_eq!(pitches(&r.last_performance(PAUSE * 2 + 3).unwrap()), [60, 62]);
        r.stopped(PAUSE * 4, &note(64, 100));
        assert_eq!(pitches(&r.last_performance(PAUSE * 4).unwrap()), [64]);
        // Play: the key still down ends there, and its release after it is no performance.
        r.end_run(PAUSE * 4 + 5, 0);
        r.playing(1_000, None, &note(64, 0));
        let p = r.last_performance(PAUSE * 5).unwrap();
        assert_eq!((pitches(&p), p.playing, p.end), (vec![64], false, Some(PAUSE * 4 + 5)));
        // Once captured it is gone, and what comes next in the same run is found.
        r.clear(&p);
        assert_eq!(r.last_performance(PAUSE * 5), None);
        r.playing(2_000, None, &note(65, 100));
        let p = r.last_performance(PAUSE * 5).unwrap();
        assert_eq!((pitches(&p), p.playing, p.end), (vec![65], true, None));
    }
}
