//! Playing at a changing speed, and reading between samples.

use super::WarpMap;
use crate::offline::SincTable;

/// Every sample read where the map has it, through a filter that keeps what would alias out.
pub(super) fn along(ch: &[Vec<f32>], map: &WarpMap, out_len: usize) -> Vec<Vec<f32>> {
    // One table for each speed above 1, in steps of an eighth of an octave.
    let mut tables: std::collections::BTreeMap<i32, SincTable> = std::collections::BTreeMap::new();
    let step = |stretch: f64| if stretch < 0.999 { (-stretch.log2() * 8.0).ceil() as i32 } else { 0 };
    let mut starts: Vec<f64> = map.pins().iter().map(|p| p.src).collect();
    starts.push(f64::NEG_INFINITY);
    for s in starts {
        tables.entry(step(map.stretch_at(s))).or_insert_with_key(|k| SincTable::new(0.97 * 2f64.powf(-f64::from(*k) / 8.0)));
    }
    let sample = |x: &[f32], n: usize| {
        let t = map.src_at(n as f64);
        if t.fract() == 0.0 && (map.stretch_at(t) - 1.0).abs() < 1e-9 {
            return super::at(x, t as i64);
        }
        tables.get(&step(map.stretch_at(t))).map_or(0.0, |table| table.read(x, t))
    };
    let part = |x: &[f32], from: usize| -> Vec<f32> {
        let to = if crate::watch::on(PART) { out_len.min(from + PART) } else { from };
        (from..to).map(|n| sample(x, n)).collect()
    };
    let starts: Vec<usize> = (0..out_len).step_by(PART).collect();
    ch.iter().map(|x| super::in_parallel(&starts, |_, from| part(x, *from)).concat()).collect()
}

/// How many samples a thread makes at a time.
const PART: usize = 65_536;

/// Reads between samples with a short filter: for grains, which are read at every offset.
pub(super) struct Reader {
    /// `TAPS` weights for each of `PHASES` offsets.
    weights: Vec<f32>,
}

const TAPS: usize = 16;
const PHASES: usize = 256;

impl Reader {
    pub(super) fn new() -> Reader {
        let half = TAPS as f64 / 2.0;
        let mut weights = Vec::with_capacity(TAPS * (PHASES + 1));
        for phase in 0..=PHASES {
            let f = phase as f64 / PHASES as f64;
            let row: Vec<f64> = (0..TAPS)
                .map(|k| {
                    let t = k as f64 - (half - 1.0) - f;
                    let a = std::f64::consts::PI * t;
                    let sinc = if a.abs() < 1e-9 { 1.0 } else { a.sin() / a };
                    let x = (t / half).clamp(-1.0, 1.0);
                    sinc * (0.5 + 0.5 * (std::f64::consts::PI * x).cos())
                })
                .collect();
            let sum: f64 = row.iter().sum();
            weights.extend(row.iter().map(|w| (w / sum) as f32));
        }
        Reader { weights }
    }

    /// The value at `t`, with `get` giving the samples.
    #[inline]
    pub(super) fn read(&self, t: f64, get: impl Fn(i64) -> f32) -> f32 {
        let base = t.floor();
        let phase = (t - base) * PHASES as f64;
        let i = phase as usize;
        let f = (phase - i as f64) as f32;
        let row = |i: usize| self.weights.get(i * TAPS..(i + 1) * TAPS).unwrap_or(&[]);
        let from = base as i64 - (TAPS as i64 / 2 - 1);
        row(i).iter().zip(row((i + 1).min(PHASES))).enumerate().map(|(k, (a, b))| (a + (b - a) * f) * get(from + k as i64)).sum()
    }
}
