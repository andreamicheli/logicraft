//! Recording into an empty cell of the Clip Grid. The host records an ordinary pass over the tracks area; when it is over,
//! the stretch of it between two lines of the grid becomes the cell and the track gets back what the pass covered.

use crate::edit::{TimeCtx, split_clip};
use crate::grid::{cell, cell_in, tick_at};
use crate::{Engine, grid};
use soundcraft_mix::{Cell, GridAsk, Quantize, has_cells};
use soundcraft_model::{Clip, ClipId, TrackId};
use soundcraft_time::{Samples, TICKS_PER_QUARTER};

/// Lines a take of any length crosses at most.
const LINES: usize = 100_000;

/// A cell that is being recorded, or about to be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CellTake {
    pub track: TrackId,
    pub scene: u64,
    /// How long, in bars; without them until it is ended.
    bars: Option<i64>,
    quantize: Quantize,
    /// It was ended: the next line is its last.
    ending: bool,
    /// The ticks the cell is from and to, once they are known.
    pub from: Option<i64>,
    pub to: Option<i64>,
}

impl CellTake {
    pub(crate) fn new(track: TrackId, scene: u64, bars: Option<i64>, quantize: Quantize) -> Self {
        CellTake { track, scene, bars, quantize, ending: false, from: None, to: None }
    }

    /// The first line after `from` that is at `tick` or later.
    fn line(&self, s: &soundcraft_model::Session, from: i64, tick: i64) -> i64 {
        let tick = tick.max(from.saturating_add(1));
        let line = self.quantize.next(s, tick);
        if line > tick || self.quantize != Quantize::Off {
            return line;
        }
        // Without lines, in sixteenths from its start.
        let step = TICKS_PER_QUARTER / 4;
        from.saturating_add(tick.saturating_sub(from).saturating_add(step - 1).div_euclid(step).saturating_mul(step))
    }
}

impl Engine {
    pub fn cell_take(&self) -> Option<&CellTake> {
        self.grid.cell.as_ref()
    }

    /// Asks for `take`, or says what is in the way of it.
    pub(crate) fn begin_cell_take(&mut self, take: CellTake) -> Result<(), String> {
        let s = self.session();
        let Some(track) = s.track(take.track).filter(|t| has_cells(t.kind)) else { return Err("the track has no cells".into()) };
        let other = s.tracks.iter().find(|t| t.id != track.id && t.mixer.record_arm && !t.inactive);
        if !self.grid_feed().attached() {
            Err("nothing records here: it needs the app's audio engine".into())
        } else if cell_in(track, take.scene).is_some() {
            Err("the cell isn't empty".into())
        } else if !track.mixer.record_arm || track.inactive {
            Err(format!("{} isn't record-enabled: click its R button first", track.name))
        } else if let Some(other) = other {
            Err(format!("only one track records into a cell: turn off the R button of {}", other.name))
        } else if s.edit.record_mode == "destructive" {
            Err("turn off Destructive Record first".into())
        } else if self.transport.recording {
            Err("a recording is under way".into())
        } else {
            self.grid.cell = Some(take);
            Ok(())
        }
    }

    /// Ends the take there is at the next line.
    pub(crate) fn end_cell_take(&mut self) -> bool {
        if let Some(take) = &mut self.grid.cell {
            take.ending = true;
        }
        self.grid.cell.is_some()
    }

    pub fn drop_cell_take(&mut self) {
        self.grid.cell = None;
    }

    /// The pass has begun at the sample `at`. The cell begins there when `at_once`, else at the next line. What the
    /// track plays from the grid ends then.
    pub fn cell_take_begun(&mut self, at: Samples, at_once: bool) {
        let doc = self.session_arc();
        let Some(take) = &mut self.grid.cell else { return };
        let here = tick_at(&doc, at);
        let from = if at_once { here } else { take.quantize.next(&doc, here) };
        take.from = Some(from);
        take.to = take.bars.map(|bars| {
            let first = doc.tempo.bar_beat_at_tick(from);
            let into = from.saturating_sub(doc.tempo.bar_start_tick(first.bar));
            doc.tempo.bar_start_tick(first.bar.saturating_add(bars)).saturating_add(into)
        });
        let (track, quantize) = (take.track, if at_once { Quantize::Off } else { take.quantize });
        self.grid.feed.ask(GridAsk::Cells { track, quantize });
        self.grid.feed.ask(GridAsk::Stop { track, quantize });
    }

    /// The sample the cell ends at, once that is known. The host calls this in every frame with where the pass is.
    pub fn cell_take_end(&mut self, at: Samples) -> Option<Samples> {
        let doc = self.session_arc();
        let take = self.grid.cell.as_mut()?;
        let from = take.from?;
        if take.ending {
            let end = take.line(&doc, from, tick_at(&doc, at));
            take.to = Some(take.to.map_or(end, |to| to.min(end)));
            take.ending = false;
        }
        take.to.map(|to| doc.tempo.tick_to_samples(to, doc.sample_rate))
    }

    /// The pass has ended at the sample `at`, and its take is on the track: moves it into the cell, as part of the step
    /// that placed it. A pass that ends early leaves the lines it reached. `None` when nothing was recorded.
    pub fn finish_cell_take(&mut self, at: Samples) -> Option<ClipId> {
        let take = self.grid.cell.take()?;
        let from = take.from?;
        let doc = self.session_arc();
        let before = std::sync::Arc::clone(&self.undo.last()?.doc);
        let reached = tick_at(&doc, at);
        let to = take.to.unwrap_or_else(|| {
            let mut to = take.line(&doc, from, from);
            for _ in 0..LINES {
                match take.line(&doc, to, to) {
                    next if next <= reached => to = next,
                    _ => break,
                }
            }
            to
        });
        let sample = |tick| doc.tempo.tick_to_samples(tick, doc.sample_rate);
        let (start, end) = (sample(from), sample(to));
        let old = before.track(take.track)?;
        let known = |id: ClipId| old.playlists.iter().any(|p| p.clips.iter().any(|c| c.id == id));
        let made = doc.track(take.track)?.clips().iter().find(|c| !known(c.id) && c.start < end && c.end() > start);
        let mut clip: Clip = made?.clone();
        if clip.start < start {
            clip = split_clip(&clip, start, clip.id, TimeCtx::of(&doc))?.1;
        }
        if clip.end() > end {
            clip = split_clip(&clip, end, clip.id, TimeCtx::of(&doc))?.0;
        }
        let s = self.session_mut();
        if let Some(track) = s.track_mut(take.track) {
            (track.playlists, track.active_playlist) = (old.playlists.clone(), old.active_playlist);
        }
        let id = grid::put(s, take.track, clip, Cell::new(take.scene, to.saturating_sub(from).max(1)));
        if let Some(step) = self.undo.last_mut().filter(|step| step.label == "Record") {
            step.label = "Record into Cell".into();
        }
        // It goes on where the recording left off.
        if self.transport.playing
            && let Some((track, clip, _)) = cell(self.session(), id)
        {
            soundcraft_mix::prime_clip(self.session(), clip);
            self.grid.feed.ask(GridAsk::Join { track, cell: id, began: from });
        }
        Some(id)
    }
}
