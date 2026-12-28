//! What goes between the control thread and the player of the grid. Everything here is made of atomics: the audio
//! thread never waits, and never allocates.

use super::Quantize;
use soundcraft_model::{ClipId, TrackId};
use soundcraft_time::Samples;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

/// Asks that can wait for the audio thread.
const ASKS: usize = 512;
/// Events that can wait for the control thread: about a minute of a busy grid.
const EVENTS: usize = 4096;
/// Tracks whose state is told.
const TRACKS: usize = 1024;

/// Something asked of the player.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GridAsk {
    /// Start a cell in place of what the track plays.
    Launch {
        track: TrackId,
        cell: ClipId,
        quantize: Quantize,
    },
    /// Go on at once with a cell as if it had begun at a tick of the timeline.
    Join {
        track: TrackId,
        cell: ClipId,
        began: i64,
    },
    /// Stop the cell of a track. The track stays with its cells.
    Stop {
        track: TrackId,
        quantize: Quantize,
    },
    /// The track plays its regions again, or its cells.
    Regions {
        track: TrackId,
        quantize: Quantize,
    },
    Cells {
        track: TrackId,
        quantize: Quantize,
    },
    /// The cell starts when the transport does; with none, what waited for that doesn't.
    Queue {
        track: TrackId,
        cell: Option<ClipId>,
    },
    /// What waits on the track is forgotten.
    Cancel {
        track: TrackId,
    },
}

impl GridAsk {
    pub(super) fn track(self) -> TrackId {
        match self {
            Self::Launch { track, .. }
            | Self::Join { track, .. }
            | Self::Stop { track, .. }
            | Self::Regions { track, .. }
            | Self::Cells { track, .. }
            | Self::Queue { track, .. }
            | Self::Cancel { track } => track,
        }
    }

    fn words(self) -> [i64; WORDS] {
        let q = |q: Quantize| match q {
            Quantize::Off => (0, 0),
            Quantize::Note(n) => (1, n),
            Quantize::Bars(n) => (2, n),
            Quantize::Global => (3, 0),
            Quantize::CellEnd => (4, 0),
        };
        let (kind, cell, (unit, n)) = match self {
            Self::Launch { cell, quantize, .. } => (0, cell.0 as i64, q(quantize)),
            Self::Stop { quantize, .. } => (1, 0, q(quantize)),
            Self::Regions { quantize, .. } => (2, 0, q(quantize)),
            Self::Cells { quantize, .. } => (3, 0, q(quantize)),
            Self::Cancel { .. } => (4, 0, (0, 0)),
            Self::Join { cell, began, .. } => (5, cell.0 as i64, (0, began)),
            Self::Queue { cell, .. } => (6, cell.map_or(0, |c| c.0 as i64), (i64::from(cell.is_some()), 0)),
        };
        [kind, self.track().0 as i64, cell, unit, n]
    }

    fn of([kind, track, cell, unit, n]: [i64; WORDS]) -> GridAsk {
        let track = TrackId(track as u64);
        let quantize = match unit {
            0 => Quantize::Off,
            1 => Quantize::Note(n),
            2 => Quantize::Bars(n),
            4 => Quantize::CellEnd,
            _ => Quantize::Global,
        };
        match kind {
            0 => Self::Launch { track, cell: ClipId(cell as u64), quantize },
            1 => Self::Stop { track, quantize },
            2 => Self::Regions { track, quantize },
            3 => Self::Cells { track, quantize },
            5 => Self::Join { track, cell: ClipId(cell as u64), began: n },
            6 => Self::Queue { track, cell: (unit != 0).then_some(ClipId(cell as u64)) },
            _ => Self::Cancel { track },
        }
    }
}

/// Something the player did, at a sample of the timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GridEvent {
    pub track: TrackId,
    pub at: Samples,
    pub kind: GridEventKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GridEventKind {
    /// A cell plays from `into` ticks after its start on.
    Start { cell: ClipId, into: i64 },
    /// The cell stops, and the track is silent.
    Stop,
    /// The cell stops, and the track plays its regions again.
    Regions,
}

const WORDS: usize = 5;

/// A queue with one reader and one writer at a time.
struct Ring<const N: usize> {
    slots: Box<[[AtomicI64; WORDS]]>,
    read: AtomicUsize,
    written: AtomicUsize,
}

impl<const N: usize> Ring<N> {
    fn new() -> Self {
        let slots = (0..N).map(|_| std::array::from_fn(|_| AtomicI64::new(0))).collect();
        Ring { slots, read: AtomicUsize::new(0), written: AtomicUsize::new(0) }
    }

    fn push(&self, words: [i64; WORDS]) -> bool {
        let at = self.written.load(Ordering::Relaxed);
        if at.wrapping_sub(self.read.load(Ordering::Acquire)) >= N {
            return false;
        }
        let Some(slot) = self.slots.get(at % N) else { return false };
        slot.iter().zip(words).for_each(|(s, w)| s.store(w, Ordering::Relaxed));
        self.written.store(at.wrapping_add(1), Ordering::Release);
        true
    }

    fn peek(&self) -> Option<[i64; WORDS]> {
        let at = self.read.load(Ordering::Relaxed);
        if at == self.written.load(Ordering::Acquire) {
            return None;
        }
        self.slots.get(at % N).map(|slot| std::array::from_fn(|i| slot.get(i).map_or(0, |w| w.load(Ordering::Relaxed))))
    }

    fn skip(&self) {
        self.read.store(self.read.load(Ordering::Relaxed).wrapping_add(1), Ordering::Release);
    }
}

/// How a track stands in the grid, as the player last said.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TrackState {
    /// It plays its cells and not its regions.
    pub cells: bool,
    pub playing: Option<ClipId>,
    /// How far into the cell it is, in ticks from the cell's start.
    pub into: i64,
    /// The cell that starts next.
    pub queued: Option<ClipId>,
    /// The cell that starts with the transport.
    pub held: Option<ClipId>,
    /// The cell stops next, for silence or for the regions.
    pub stopping: bool,
    /// The regions come back next, or the cells.
    pub switching: bool,
}

#[derive(Default)]
struct Told {
    track: AtomicU64,
    flags: AtomicU64,
    playing: AtomicU64,
    into: AtomicI64,
    queued: AtomicU64,
    held: AtomicU64,
}

const CELLS: u64 = 1;
const PLAYING: u64 = 2;
const QUEUED: u64 = 4;
const STOPPING: u64 = 8;
const SWITCHING: u64 = 16;
const HELD: u64 = 32;

/// The line between the engine and the player: asks one way, what plays and what happened the other.
pub struct GridFeed {
    asks: Ring<ASKS>,
    /// Asks come from one thread at a time.
    asking: Mutex<()>,
    events: Ring<EVENTS>,
    reading: Mutex<()>,
    lost: AtomicBool,
    told: Box<[Told]>,
    tracks: AtomicUsize,
    attached: AtomicBool,
}

impl Default for GridFeed {
    fn default() -> Self {
        GridFeed {
            asks: Ring::new(),
            asking: Mutex::new(()),
            events: Ring::new(),
            reading: Mutex::new(()),
            lost: AtomicBool::new(false),
            told: (0..TRACKS).map(|_| Told::default()).collect(),
            tracks: AtomicUsize::new(0),
            attached: AtomicBool::new(false),
        }
    }
}

impl std::fmt::Debug for GridFeed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GridFeed").field("attached", &self.attached()).finish_non_exhaustive()
    }
}

impl GridFeed {
    /// Whether a player reads this.
    pub fn attached(&self) -> bool {
        self.attached.load(Ordering::Acquire)
    }

    pub fn attach(&self, on: bool) {
        self.attached.store(on, Ordering::Release);
    }

    /// Asks the player for something. False when it doesn't get to it: too many asks wait.
    pub fn ask(&self, ask: GridAsk) -> bool {
        let _one = self.asking.lock().unwrap_or_else(PoisonError::into_inner);
        self.asks.push(ask.words())
    }

    /// The next thing the player did. Not for the audio thread.
    pub fn event(&self) -> Option<GridEvent> {
        let _one = self.reading.lock().unwrap_or_else(PoisonError::into_inner);
        let [kind, track, at, cell, into] = self.events.peek()?;
        self.events.skip();
        let kind = match kind {
            0 => GridEventKind::Start { cell: ClipId(cell as u64), into },
            1 => GridEventKind::Stop,
            _ => GridEventKind::Regions,
        };
        Some(GridEvent { track: TrackId(track as u64), at, kind })
    }

    /// Whether events were dropped since the last call, as nobody took them.
    pub fn take_lost(&self) -> bool {
        self.lost.swap(false, Ordering::AcqRel)
    }

    /// How a track stands. `None` for one the player doesn't play.
    pub fn track(&self, id: TrackId) -> Option<TrackState> {
        let tracks = self.tracks.load(Ordering::Acquire).min(self.told.len());
        let told = self.told.get(..tracks)?.iter().find(|t| t.track.load(Ordering::Relaxed) == id.0)?;
        let flags = told.flags.load(Ordering::Relaxed);
        let has = |flag| flags & flag != 0;
        Some(TrackState {
            cells: has(CELLS),
            playing: has(PLAYING).then(|| ClipId(told.playing.load(Ordering::Relaxed))),
            into: told.into.load(Ordering::Relaxed),
            queued: has(QUEUED).then(|| ClipId(told.queued.load(Ordering::Relaxed))),
            held: has(HELD).then(|| ClipId(told.held.load(Ordering::Relaxed))),
            stopping: has(STOPPING),
            switching: has(SWITCHING),
        })
    }

    pub(super) fn next_ask(&self) -> Option<GridAsk> {
        self.asks.peek().map(GridAsk::of)
    }

    pub(super) fn taken(&self) {
        self.asks.skip();
    }

    pub(super) fn say(&self, e: GridEvent) {
        let (kind, cell, into) = match e.kind {
            GridEventKind::Start { cell, into } => (0, cell.0 as i64, into),
            GridEventKind::Stop => (1, 0, 0),
            GridEventKind::Regions => (2, 0, 0),
        };
        if !self.events.push([kind, e.track.0 as i64, e.at, cell, into]) {
            self.lost.store(true, Ordering::Release);
        }
    }

    pub(super) fn tell(&self, nth: usize, id: TrackId, t: TrackState) {
        let Some(told) = self.told.get(nth) else { return };
        let flag = |on: bool, flag| if on { flag } else { 0 };
        told.track.store(id.0, Ordering::Relaxed);
        told.playing.store(t.playing.map_or(0, |c| c.0), Ordering::Relaxed);
        told.into.store(t.into, Ordering::Relaxed);
        told.queued.store(t.queued.map_or(0, |c| c.0), Ordering::Relaxed);
        told.held.store(t.held.map_or(0, |c| c.0), Ordering::Relaxed);
        let flags = flag(t.cells, CELLS)
            | flag(t.playing.is_some(), PLAYING)
            | flag(t.queued.is_some(), QUEUED)
            | flag(t.held.is_some(), HELD)
            | flag(t.stopping, STOPPING)
            | flag(t.switching, SWITCHING);
        told.flags.store(flags, Ordering::Relaxed);
    }

    pub(super) fn tell_tracks(&self, n: usize) {
        self.tracks.store(n.min(self.told.len()), Ordering::Release);
    }
}
