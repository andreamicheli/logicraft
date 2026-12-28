//! The tempo map between samples and ticks, with fractions on both sides.

use soundcraft_model::{Clip, GRID_CELL_KEY, Session};
use soundcraft_time::TICKS_PER_QUARTER;

/// [`soundcraft_time::TempoMap`] gives whole samples for whole ticks. A stretch needs the exact place.
#[derive(Debug, Clone)]
pub struct Clock {
    /// Tick, sample and samples per tick from there on, for each tempo.
    parts: Vec<(f64, f64, f64)>,
}

impl Clock {
    pub fn new(s: &Session) -> Clock {
        let mut parts: Vec<(f64, f64, f64)> = Vec::with_capacity(s.tempo.tempos().len());
        for t in s.tempo.tempos() {
            let per_tick = s.sample_rate.as_f64() * 60.0 / (t.bpm * TICKS_PER_QUARTER as f64);
            let (tick, sample) = match parts.last() {
                Some((tick, sample, per)) => (t.tick as f64, sample + (t.tick as f64 - tick) * per),
                None => (0.0, 0.0),
            };
            parts.push((tick, sample, per_tick));
        }
        if parts.is_empty() {
            parts.push((0.0, 0.0, s.sample_rate.as_f64() / (2.0 * TICKS_PER_QUARTER as f64)));
        }
        Clock { parts }
    }

    /// The clock `c` runs by. A cell of the Clip Grid is on no place of the timeline: the tempo at the start is its own.
    pub fn of(s: &Session, c: &Clip) -> Clock {
        let all = Clock::new(s);
        if c.extensions.contains_key(GRID_CELL_KEY) { all.start() } else { all }
    }

    /// The tempo at the start all along.
    pub(super) fn start(&self) -> Clock {
        Clock { parts: self.parts.iter().take(1).copied().collect() }
    }

    pub fn sample_at(&self, tick: f64) -> f64 {
        let i = self.parts.partition_point(|p| p.0 <= tick).saturating_sub(1);
        self.parts.get(i).map_or(0.0, |(t, s, per)| s + (tick - t) * per)
    }

    pub fn tick_at(&self, sample: f64) -> f64 {
        let i = self.parts.partition_point(|p| p.1 <= sample).saturating_sub(1);
        self.parts.get(i).map_or(0.0, |(t, s, per)| t + (sample - s) / per)
    }

    /// Tick and sample of every tempo change after the start.
    pub fn changes(&self) -> impl Iterator<Item = (f64, f64)> + '_ {
        self.parts.iter().skip(1).map(|p| (p.0, p.1))
    }
}
