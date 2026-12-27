//! The Sampler's per-voice filter and its LFOs.

use std::f32::consts::{PI, TAU};

use crate::util::flush;

/// Filter types, by the value of `filter_type`. Saved sessions store the index: append only.
pub(super) const FILTERS: &[&str] = &["Off", "Low-Pass 12", "Low-Pass 24", "High-Pass 12", "High-Pass 24", "Band-Pass", "Notch"];
pub(super) const LFO_SHAPES: &[&str] = &["Sine", "Triangle", "Saw Up", "Saw Down", "Square", "Random"];
/// Tempo-synced LFO periods; `Off` runs at `lfo_rate`.
pub(super) const LFO_SYNCS: &[&str] = &["Off", "4 Bars", "2 Bars", "1 Bar", "1/2", "1/4", "1/8", "1/16", "1/32", "1/4T", "1/8T", "1/16T"];
/// Quarter notes per LFO cycle for each entry of [`LFO_SYNCS`] after `Off` (4/4 bars).
const SYNC_QUARTERS: [f64; 11] = [16.0, 8.0, 4.0, 2.0, 1.0, 0.5, 0.25, 0.125, 2.0 / 3.0, 1.0 / 3.0, 1.0 / 6.0];

pub(super) fn sync_quarters(choice: usize) -> Option<f64> {
    choice.checked_sub(1).and_then(|i| SYNC_QUARTERS.get(i)).copied()
}

/// The LFO's value in -1..1 after `cycles` cycles. `Random` holds one value per cycle, the same
/// for the same cycle every time, so playback and bounce agree.
pub(super) fn lfo_value(shape: usize, cycles: f64, seed: u32) -> f32 {
    if !cycles.is_finite() {
        return 0.0;
    }
    let whole = cycles.floor();
    let x = (cycles - whole) as f32;
    match shape {
        1 => 1.0 - 4.0 * ((x + 0.25).fract() - 0.5).abs(),
        2 => 2.0 * x - 1.0,
        3 => 1.0 - 2.0 * x,
        4 => {
            if x < 0.5 {
                1.0
            } else {
                -1.0
            }
        }
        5 => {
            let mut h = (whole as i64 as u32).wrapping_mul(0x9E37_79B1) ^ seed.wrapping_mul(0x85EB_CA6B);
            h ^= h >> 15;
            h = h.wrapping_mul(0x2C1B_3C6D);
            h ^= h >> 13;
            (h >> 8) as f32 * (2.0 / 16_777_216.0) - 1.0
        }
        _ => (x * TAU).sin(),
    }
}

/// Coefficients of a TPT state-variable filter.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct FilterCoeffs {
    g: f32,
    k: f32,
}

impl FilterCoeffs {
    pub(super) fn new(cutoff_hz: f32, resonance: f32, sr: f32) -> Self {
        let top = (sr * 0.45).min(20_000.0);
        let hz = if cutoff_hz.is_finite() { cutoff_hz.clamp(20.0, top.max(20.0)) } else { top };
        Self { g: (PI * hz / sr).tan(), k: 2.0 - 1.95 * resonance.clamp(0.0, 1.0) }
    }
}

/// The state of one filter stage of one channel.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Svf {
    ic1: f32,
    ic2: f32,
}

impl Svf {
    /// One sample through the filter `kind` (an index into [`FILTERS`], not `Off`).
    #[inline]
    pub(super) fn run(&mut self, x: f32, c: FilterCoeffs, kind: usize) -> f32 {
        let a1 = 1.0 / (1.0 + c.g * (c.g + c.k));
        let a2 = c.g * a1;
        let a3 = c.g * a2;
        let v3 = x - self.ic2;
        let v1 = a1 * self.ic1 + a2 * v3;
        let v2 = self.ic2 + a2 * self.ic1 + a3 * v3;
        self.ic1 = flush(2.0 * v1 - self.ic1);
        self.ic2 = flush(2.0 * v2 - self.ic2);
        let y = match kind {
            3 | 4 => x - c.k * v1 - v2,
            5 => v1 * c.k,
            6 => x - c.k * v1,
            _ => v2,
        };
        if y.is_finite() {
            y
        } else {
            *self = Svf::default();
            0.0
        }
    }
}
