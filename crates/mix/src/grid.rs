//! The Clip Grid: cells that loop beside the timeline, started and stopped on the beat.
//!
//! A cell is a clip on a playlist its track does not play, with a [`Cell`] in its extensions, so its audio, its notes
//! and undo work as for any clip. The document says what a cell is; which cells play is transport state:
//! [`GridAsk`]s go in through a [`GridFeed`], and the player ([`play`]) says there what it does.

use serde_json::{Value, json};
use soundcraft_model::{Clip, ClipId, Extensions, Session, Track, TrackKind};
use soundcraft_time::{Samples, TICKS_PER_QUARTER};

mod feed;
mod next;
pub(crate) mod play;

pub use next::{AFTER_BARS, Then};

pub use feed::{GridAsk, GridEvent, GridEventKind, GridFeed, TrackState};

/// The key of a cell's settings in its clip's [`Extensions`].
pub use soundcraft_model::GRID_CELL_KEY as CELL_KEY;
/// The key of the grid's own settings in the session's [`Extensions`].
pub const GRID_KEY: &str = "grid";

/// The shortest and the longest cell, in ticks.
pub const CELL_LENGTH: std::ops::RangeInclusive<i64> = TICKS_PER_QUARTER / 8..=TICKS_PER_QUARTER * 4096;

/// Where a start or stop waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Quantize {
    Off,
    /// A note value, in ticks.
    Note(i64),
    /// So many bars.
    Bars(i64),
    /// The end of the round that plays on the track, or a bar where nothing does.
    CellEnd,
    /// What the session says.
    #[default]
    Global,
}

impl Quantize {
    /// Every value with its id, but [`Quantize::Global`].
    pub const ALL: [(&'static str, Quantize); 10] = [
        ("off", Quantize::Off),
        ("1/16", Quantize::Note(TICKS_PER_QUARTER / 4)),
        ("1/8", Quantize::Note(TICKS_PER_QUARTER / 2)),
        ("1/4", Quantize::Note(TICKS_PER_QUARTER)),
        ("1/2", Quantize::Note(TICKS_PER_QUARTER * 2)),
        ("1 bar", Quantize::Bars(1)),
        ("2 bars", Quantize::Bars(2)),
        ("4 bars", Quantize::Bars(4)),
        ("8 bars", Quantize::Bars(8)),
        ("cell_end", Quantize::CellEnd),
    ];

    pub fn from_id(id: &str) -> Option<Quantize> {
        if id == "global" { Some(Quantize::Global) } else { Self::ALL.iter().find(|(name, _)| *name == id).map(|(_, q)| *q) }
    }

    pub fn id(self) -> &'static str {
        Self::ALL.iter().find(|(_, q)| *q == self).map_or("global", |(name, _)| name)
    }

    /// This as a line that is known ahead: what plays on a track doesn't matter to it.
    pub fn ahead(self, s: &Session) -> Quantize {
        match if self == Quantize::Global { global_quantize(s) } else { self } {
            Quantize::CellEnd => Quantize::Bars(1),
            line => line,
        }
    }

    /// The first line at or after `tick` of the timeline.
    pub fn next(self, s: &Session, tick: i64) -> i64 {
        let own = if self == Quantize::Global { global_quantize(s) } else { self };
        own.line(s, tick, 0)
    }

    /// The first line at or after `tick` of the timeline. The bars of the grid count on over a jump of the timeline, so
    /// they are `bars` ahead of the timeline's.
    fn line(self, s: &Session, tick: i64, bars: i64) -> i64 {
        match self {
            Quantize::Off | Quantize::Global => tick,
            Quantize::Note(step) => {
                // Counted from the bar, for meters the step doesn't fit into.
                let bar = s.tempo.bar_beat_at_tick(tick).bar;
                let (start, next) = (s.tempo.bar_start_tick(bar), s.tempo.bar_start_tick(bar.saturating_add(1)));
                let into = tick.saturating_sub(start);
                start.saturating_add(into.saturating_add(step - 1).div_euclid(step).saturating_mul(step)).min(next)
            }
            Quantize::CellEnd => Quantize::Bars(1).line(s, tick, bars),
            Quantize::Bars(n) => {
                let mut bar = s.tempo.bar_beat_at_tick(tick).bar;
                if s.tempo.bar_start_tick(bar) < tick {
                    bar = bar.saturating_add(1);
                }
                // Bar 1 is on every line.
                let past = bar.saturating_sub(1).saturating_add(bars).rem_euclid(n.max(1));
                s.tempo.bar_start_tick(if past == 0 { bar } else { bar.saturating_add(n - past) })
            }
        }
    }
}

/// What pressing a cell does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PlayMode {
    /// Starts it, and stops it when it plays.
    #[default]
    StartStop,
    /// Plays it while it is held.
    Momentary,
    /// Starts it, from the start when it plays.
    Retrigger,
}

impl PlayMode {
    pub const ALL: [(&'static str, PlayMode); 3] =
        [("start_stop", PlayMode::StartStop), ("momentary", PlayMode::Momentary), ("retrigger", PlayMode::Retrigger)];

    pub fn from_id(id: &str) -> Option<PlayMode> {
        Self::ALL.iter().find(|(name, _)| *name == id).map(|(_, m)| *m)
    }

    pub fn id(self) -> &'static str {
        Self::ALL.iter().find(|(_, m)| *m == self).map_or("", |(name, _)| name)
    }
}

/// Where in it a cell starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PlayFrom {
    #[default]
    Start,
    /// Where it stopped last.
    StopPosition,
    /// As far in as the cell it takes over from.
    PlayingPosition,
    /// Where it would be had it played since the start of the song.
    PlayheadPosition,
}

impl PlayFrom {
    pub const ALL: [(&'static str, PlayFrom); 4] = [
        ("start", PlayFrom::Start),
        ("stop_position", PlayFrom::StopPosition),
        ("playing_position", PlayFrom::PlayingPosition),
        ("playhead_position", PlayFrom::PlayheadPosition),
    ];

    pub fn from_id(id: &str) -> Option<PlayFrom> {
        Self::ALL.iter().find(|(name, _)| *name == id).map(|(_, m)| *m)
    }

    pub fn id(self) -> &'static str {
        Self::ALL.iter().find(|(_, m)| *m == self).map_or("", |(name, _)| name)
    }
}

/// What the grid adds to a clip. It plays `length` ticks of the clip from `start` on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    /// The id of the scene it is in.
    pub scene: u64,
    pub looped: bool,
    pub length: i64,
    pub start: i64,
    pub quantize: Quantize,
    pub mode: PlayMode,
    pub from: PlayFrom,
    /// Whether its audio is fitted to the tempo again whenever that changes. `None`: as the regions of its track are.
    pub follow: Option<bool>,
    /// What the track plays after `after` bars of it.
    pub then: Then,
    pub after: i64,
}

impl Cell {
    pub fn new(scene: u64, length: i64) -> Cell {
        let length = length.clamp(*CELL_LENGTH.start(), *CELL_LENGTH.end());
        Cell {
            scene,
            looped: true,
            length,
            start: 0,
            quantize: Quantize::Global,
            mode: PlayMode::StartStop,
            from: PlayFrom::Start,
            follow: None,
            then: Then::Nothing,
            after: 4,
        }
    }

    /// The settings in `x`, `None` when its clip is no cell. What can't be used counts as its default. Does not allocate.
    pub fn of(x: &Extensions) -> Option<Cell> {
        let v = x.get(CELL_KEY)?;
        let whole = |key: &str| v.get(key).and_then(Value::as_i64);
        let word = |key: &str| v.get(key).and_then(Value::as_str);
        let mut cell = Cell::new(v.get("scene").and_then(Value::as_u64)?, whole("length").unwrap_or(TICKS_PER_QUARTER * 4));
        cell.looped = v.get("loop").and_then(Value::as_bool).unwrap_or(true);
        cell.start = whole("start").unwrap_or(0).clamp(0, *CELL_LENGTH.end());
        cell.quantize = word("quantize").and_then(Quantize::from_id).unwrap_or_default();
        cell.mode = word("mode").and_then(PlayMode::from_id).unwrap_or_default();
        cell.follow = v.get("follow_tempo").and_then(Value::as_bool);
        cell.then = word("then").and_then(Then::from_id).unwrap_or_default();
        cell.after = whole("after").unwrap_or(cell.after).clamp(*AFTER_BARS.start(), *AFTER_BARS.end());
        cell.from = word("from").and_then(PlayFrom::from_id).unwrap_or_default();
        Some(cell)
    }

    pub fn to_value(self) -> Value {
        let mut v = json!({
            "scene": self.scene,
            "loop": self.looped,
            "length": self.length,
            "start": self.start,
            "quantize": self.quantize.id(),
            "mode": self.mode.id(),
            "from": self.from.id(),
        });
        if self.then != Then::Nothing {
            (v["then"], v["after"]) = (self.then.id().into(), self.after.into());
        }
        if let Some(follow) = self.follow {
            v["follow_tempo"] = follow.into();
        }
        v
    }
}

/// Whether tracks of this kind have cells.
pub fn has_cells(kind: TrackKind) -> bool {
    matches!(kind, TrackKind::Audio | TrackKind::Instrument | TrackKind::Midi)
}

/// The playlist of `t` that holds its cells.
pub fn cell_playlist(t: &Track) -> Option<usize> {
    t.playlists.iter().enumerate().find(|(i, p)| *i != t.active_playlist && p.holds_cells()).map(|(i, _)| i)
}

/// The cells of `t`.
pub fn cells(t: &Track) -> impl Iterator<Item = (&Clip, Cell)> {
    let clips = cell_playlist(t).and_then(|i| t.playlists.get(i)).map_or(&[][..], |p| p.clips.as_slice());
    clips.iter().filter_map(|c| Cell::of(&c.extensions).map(|cell| (c, cell)))
}

pub fn find_cell(t: &Track, id: ClipId) -> Option<(&Clip, Cell)> {
    cells(t).find(|(c, _)| c.id == id)
}

/// The quantize of the cells that have none of their own.
pub fn global_quantize(s: &Session) -> Quantize {
    let set = s.extensions.get(GRID_KEY).and_then(|g| g.get("quantize")).and_then(Value::as_str).and_then(Quantize::from_id);
    set.filter(|q| *q != Quantize::Global).unwrap_or(Quantize::Bars(1))
}

/// How many samples `ticks` last from `at` on, a tick of the timeline.
fn ticks_long(s: &Session, at: i64, ticks: i64) -> Samples {
    let sample = |t| s.tempo.tick_to_samples(t, s.sample_rate);
    sample(at.saturating_add(ticks)).saturating_sub(sample(at))
}

#[cfg(test)]
mod tests;
