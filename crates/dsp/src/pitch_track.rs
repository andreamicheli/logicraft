//! The pitch of one voice over time: YIN's difference function (de Cheveigné and Kawahara, 2002) at every step, and the
//! cheapest path through its candidates (as in pYIN, Mauch and Dixon, 2014), so that a frame in doubt follows its
//! neighbours instead of jumping an octave.

use crate::util::sane_sr;
use rustfft::{FftPlanner, num_complex::Complex};

/// The lowest and highest pitch looked for, in Hz.
pub const RANGE: (f32, f32) = (55.0, 1400.0);

/// The pitch at every `hop` samples, from the first sample analysed on.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PitchTrack {
    pub hop: usize,
    /// In Hz; 0 where there is no pitch.
    pub hz: Vec<f32>,
    /// The level (RMS).
    pub level: Vec<f32>,
}

impl PitchTrack {
    /// The pitch in Hz at `at` samples, `None` where there is none.
    pub fn at(&self, at: f64) -> Option<f64> {
        let x = at / self.hop.max(1) as f64;
        let i = x.floor().max(0.0) as usize;
        let get = |i: usize| self.hz.get(i).copied().filter(|v| *v > 0.0).map(f64::from);
        match (get(i), get(i + 1)) {
            (Some(a), Some(b)) => Some(a + (b - a) * (x - i as f64).clamp(0.0, 1.0)),
            (a, b) => {
                if x - (i as f64) < 0.5 {
                    a
                } else {
                    b
                }
            }
        }
    }
}

/// MIDI pitch, 69 for 440 Hz, with fractions.
pub fn midi(hz: f64) -> f64 {
    69.0 + 12.0 * (hz / 440.0).log2()
}

/// Something a frame's pitch may be.
#[derive(Clone, Copy)]
struct Candidate {
    /// Period in samples; 0: no pitch.
    period: f32,
    cost: f32,
}

const CANDIDATES: usize = 6;
/// What a frame without pitch costs, a jump of an octave, and going from pitch to none or back.
const NO_PITCH: f32 = 0.32;
const OCTAVE: f32 = 1.2;
const CHANGE: f32 = 0.12;

/// How many frames a thread measures at a time.
const RUN: usize = 512;

/// Tracks the pitch of the mono audio `x`.
pub fn track(x: &[f32], sample_rate: f32) -> PitchTrack {
    let sr = sane_sr(sample_rate);
    let hop = ((sr * 0.005) as usize).max(16);
    let longest = (sr / RANGE.0) as usize + 2;
    let shortest = ((sr / RANGE.1) as usize).max(4);
    let w = ((sr * 0.0214) as usize).max(longest);
    let n = (w + longest).next_power_of_two();
    let mut planner = FftPlanner::<f32>::new();
    let (forward, back) = (planner.plan_fft_forward(n), planner.plan_fft_inverse(n));
    let count = x.len().div_ceil(hop);
    // The candidates of a run of frames: runs don't depend on each other.
    crate::watch::expect(x.len());
    let run = |first: usize| {
        let mut buf = vec![Complex::new(0.0f32, 0.0); n];
        let mut frame = vec![0.0f32; w + longest];
        let mut diff = vec![1.0f32; longest];
        let mut found = Vec::with_capacity(RUN);
        if !crate::watch::on(RUN * hop) {
            return found;
        }
        for i in first..count.min(first + RUN) {
            let from = (i * hop) as i64 - (frame.len() / 2) as i64;
            for (k, f) in frame.iter_mut().enumerate() {
                let v = usize::try_from(from + k as i64).ok().and_then(|p| x.get(p)).copied().unwrap_or(0.0);
                *f = if v.is_finite() { v } else { 0.0 };
            }
            let rms = (frame.iter().map(|v| v * v).sum::<f32>() / frame.len() as f32).sqrt();
            let candidates = if rms < 3.0e-4 {
                [Candidate { period: 0.0, cost: 0.0 }; CANDIDATES]
            } else {
                differences(&frame, w, &*forward, &*back, &mut buf, &mut diff);
                minima(&diff, shortest)
            };
            found.push((candidates, rms));
        }
        found
    };
    let starts: Vec<usize> = (0..count).step_by(RUN).collect();
    let (candidates, level): (Vec<_>, Vec<_>) = crate::warp::in_parallel(&starts, |_, first| run(*first)).into_iter().flatten().unzip();
    let periods = cheapest(&candidates);
    // The measurement compares a window with one a period later: its middle is earlier for a shorter period.
    let hz: Vec<f32> = (0..count)
        .map(|i| {
            let period = periods.get(i).copied().unwrap_or(0.0);
            if period <= 0.0 {
                return 0.0;
            }
            let early = (longest as f32 - period) / 2.0 / hop as f32;
            let (a, f) = (i + early as usize, early.fract());
            let near = |p: f32| p > 0.0 && (p / period).log2().abs() < 0.12;
            let get = |i: usize| periods.get(i).copied().filter(|p| near(*p));
            let period = match (get(a), get(a + 1)) {
                (Some(a), Some(b)) => a + (b - a) * f,
                (Some(a), None) => a,
                _ => period,
            };
            sr / period
        })
        .collect();
    PitchTrack { hop, hz, level }
}

/// YIN's cumulative mean normalised difference of `frame` for every lag below `diff.len()`, over a window of `w`.
fn differences(frame: &[f32], w: usize, forward: &dyn rustfft::Fft<f32>, back: &dyn rustfft::Fft<f32>, buf: &mut [Complex<f32>], diff: &mut [f32]) {
    let n = buf.len();
    for (i, b) in buf.iter_mut().enumerate() {
        let v = frame.get(i).copied().unwrap_or(0.0);
        *b = Complex::new(if i < w { v } else { 0.0 }, v);
    }
    forward.process(buf);
    // Both spectra from the one transform, then the window's times the other's conjugate.
    let mut product = vec![Complex::new(0.0f32, 0.0); n];
    for (k, p) in product.iter_mut().enumerate() {
        let (z, m) = (buf.get(k).copied().unwrap_or_default(), buf.get((n - k) % n).copied().unwrap_or_default().conj());
        let a = (z + m) * 0.5;
        let b = (z - m) * Complex::new(0.0, -0.5);
        *p = a.conj() * b;
    }
    back.process(&mut product);
    let first: f64 = frame.iter().take(w).map(|v| f64::from(v * v)).sum();
    let mut later = first;
    let mut sum = 0.0f64;
    for (lag, d) in diff.iter_mut().enumerate() {
        if lag == 0 {
            *d = 1.0;
            continue;
        }
        let sq = |i: usize| f64::from(frame.get(i).map_or(0.0, |v| v * v));
        later += sq(lag + w - 1) - sq(lag - 1);
        let r = f64::from(product.get(lag).map_or(0.0, |c| c.re)) / n as f64;
        let v = (first + later - 2.0 * r).max(0.0);
        sum += v;
        *d = if sum > 0.0 { (v * lag as f64 / sum) as f32 } else { 1.0 };
    }
}

/// The deepest minima, and no pitch as the last one.
fn minima(diff: &[f32], shortest: usize) -> [Candidate; CANDIDATES] {
    let none = Candidate { period: 0.0, cost: NO_PITCH };
    let mut best = [Candidate { period: 0.0, cost: f32::INFINITY }; CANDIDATES];
    for (i, w) in diff.windows(3).enumerate() {
        let [a, b, c] = *w else { continue };
        let lag = i + 1;
        if lag < shortest || b > a || b >= c || b > 0.6 {
            continue;
        }
        let bend = a - 2.0 * b + c;
        let shift = if bend > 1e-12 { (0.5 * (a - c) / bend).clamp(-0.5, 0.5) } else { 0.0 };
        // A period fits twice as well as once: of equals the shorter is meant.
        let octaves = (lag as f32 / shortest as f32).log2();
        let cost = (b - 0.25 * (a - c) * shift).max(0.0) + 0.015 * octaves;
        if let Some(slot) = best.iter_mut().take(CANDIDATES - 1).max_by(|x, y| x.cost.total_cmp(&y.cost)).filter(|s| cost < s.cost) {
            *slot = Candidate { period: lag as f32 + shift, cost };
        }
    }
    if let Some(l) = best.last_mut() {
        *l = none;
    }
    best
}

/// The period of every frame along the path that costs least.
fn cheapest(frames: &[[Candidate; CANDIDATES]]) -> Vec<f32> {
    let step = |a: Candidate, b: Candidate| match (a.period > 0.0, b.period > 0.0) {
        (true, true) => OCTAVE * (a.period / b.period).log2().abs(),
        (false, false) => 0.0,
        _ => CHANGE,
    };
    let mut from: Vec<[u8; CANDIDATES]> = Vec::with_capacity(frames.len());
    let mut total = [0.0f32; CANDIDATES];
    let mut last: Option<&[Candidate; CANDIDATES]> = None;
    for f in frames {
        let mut next = [f32::INFINITY; CANDIDATES];
        let mut via = [0u8; CANDIDATES];
        for ((c, n), v) in f.iter().zip(&mut next).zip(&mut via) {
            let Some(last) = last else {
                *n = c.cost;
                continue;
            };
            for (j, (p, t)) in last.iter().zip(&total).enumerate() {
                let cost = t + step(*p, *c) + c.cost;
                if cost < *n {
                    (*n, *v) = (cost, j as u8);
                }
            }
        }
        // Counted from the cheapest, so that a long recording loses no precision.
        let least = next.iter().copied().fold(f32::INFINITY, f32::min);
        total = next.map(|t| t - least);
        from.push(via);
        last = Some(f);
    }
    let mut at = total.iter().enumerate().min_by(|a, b| a.1.total_cmp(b.1)).map_or(0, |(i, _)| i);
    let mut periods = vec![0.0f32; frames.len()];
    for ((f, via), p) in frames.iter().zip(&from).zip(&mut periods).rev() {
        *p = f.get(at).map_or(0.0, |c| c.period);
        at = via.get(at).map_or(0, |v| usize::from(*v));
    }
    periods
}
