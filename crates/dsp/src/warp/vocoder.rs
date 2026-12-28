//! Stretching in the frequency domain: a phase vocoder whose partials keep their shape (identity phase locking).
//!
//! Each output frame is the source's frame there, with every spectral peak and the bins around it turned by one angle:
//! the one that makes the peak go on from the frame before. That angle needs no estimate of the frequency. The source's
//! own frame one hop earlier tells how far the peak turns in a hop. Where the source is not stretched, the angle is zero.
//! All channels turn by the same angle, so the stereo image stays.

use super::{WarpMap, within};
use crate::util::sane_sr;
use rustfft::{FftPlanner, num_complex::Complex};
use std::ops::Range;

type Bins = Vec<Complex<f32>>;

pub(super) fn stretch(ch: &[Vec<f32>], src: Range<i64>, map: &WarpMap, sample_rate: f32, total: usize, lead: i64) -> Vec<Vec<f32>> {
    let n = ((f64::from(sane_sr(sample_rate)) * 0.07) as usize).clamp(256, 32_768).next_power_of_two();
    let hop = n / 4;
    let half = (n / 2) as i64;
    let mut planner = FftPlanner::<f32>::new();
    let (forward, back) = (planner.plan_fft_forward(n), planner.plan_fft_inverse(n));
    let window: Vec<f32> = (0..n).map(|i| (std::f32::consts::PI * (i as f32 + 0.5) / n as f32).sin().powi(2)).collect();
    // What four squared windows a quarter apart add up to, and the transform's own gain.
    let scale = 1.0 / (1.5 * n as f32);
    let spectrum = |x: &[f32], centre: i64, into: &mut Bins| {
        for (i, (b, w)) in into.iter_mut().zip(&window).enumerate() {
            *b = Complex::new(within(x, src.start + centre - half + i as i64, &src) * w, 0.0);
        }
        forward.process(into);
    };
    let blank = || ch.iter().map(|_| vec![Complex::new(0.0f32, 0.0); n]).collect::<Vec<Bins>>();
    let (mut now, mut before, mut made) = (blank(), blank(), blank());
    let mut out: Vec<Vec<f32>> = ch.iter().map(|_| vec![0.0; total]).collect();
    let mut size = vec![0.0f32; n / 2 + 1];
    let mut turns: Vec<(usize, Complex<f32>)> = Vec::new();
    let mut buf = vec![Complex::new(0.0f32, 0.0); n];
    let mut last: Option<i64> = None;
    let mut centre = -half;
    while centre - half < total as i64 && crate::watch::on(hop) {
        let from = map.src_at((centre - lead) as f64).round() as i64;
        for (x, b) in ch.iter().zip(&mut now) {
            spectrum(x, from, b);
        }
        let goes_on = last.is_none_or(|l| l + hop as i64 == from);
        turns.clear();
        if !(goes_on && turned(&before, &made)) {
            for (x, b) in ch.iter().zip(&mut before) {
                spectrum(x, from - hop as i64, b);
            }
            for (k, s) in size.iter_mut().enumerate() {
                *s = now.iter().filter_map(|b| b.get(k)).map(Complex::norm_sqr).sum();
            }
            angles(&size, &before, &made, &mut turns);
        }
        for (b, m) in now.iter().zip(&mut made) {
            m.clone_from(b);
            turn(m, &turns, n);
        }
        for (m, o) in made.iter().zip(&mut out) {
            buf.clone_from(m);
            back.process(&mut buf);
            for (i, (b, w)) in buf.iter().zip(&window).enumerate() {
                if let Some(o) = usize::try_from(centre - half + i as i64).ok().and_then(|n| o.get_mut(n)) {
                    *o += b.re * w * scale;
                }
            }
        }
        std::mem::swap(&mut before, &mut now);
        last = Some(from);
        centre += hop as i64;
    }
    out
}

/// Whether the frame before was played as the source has it, so that one that goes on from it needs no turning.
fn turned(source: &[Bins], made: &[Bins]) -> bool {
    source == made || made.iter().flatten().all(|c| c.re == 0.0 && c.im == 0.0)
}

/// The angle for each peak of `size`, as a unit number, with the first bin it holds for.
fn angles(size: &[f32], before: &[Bins], made: &[Bins], turns: &mut Vec<(usize, Complex<f32>)>) {
    let get = |k: usize| size.get(k).copied().unwrap_or(0.0);
    let is_peak = |k: usize| {
        let v = get(k);
        v > 0.0 && (1..=2).all(|d| v >= get(k + d) && k.checked_sub(d).is_none_or(|l| v > get(l)))
    };
    let mut peak: Option<usize> = None;
    for k in (0..size.len()).filter(|k| is_peak(*k)) {
        // Neighbours part at the lowest bin between them.
        let from = peak.map_or(0, |p| (p..k).min_by(|a, b| get(*a).total_cmp(&get(*b))).unwrap_or(k));
        let sum: Complex<f32> = made.iter().zip(before).filter_map(|(m, b)| Some(m.get(k)? * b.get(k)?.conj())).sum();
        let len = sum.norm();
        turns.push((from, if len > 1e-20 { sum / len } else { Complex::new(1.0, 0.0) }));
        peak = Some(k);
    }
}

/// Turns the bins of a real signal's spectrum, both halves of it.
fn turn(bins: &mut Bins, turns: &[(usize, Complex<f32>)], n: usize) {
    if turns.is_empty() {
        return;
    }
    let mut next = turns.iter().peekable();
    let mut by = Complex::new(1.0, 0.0);
    for k in 0..=n / 2 {
        while let Some((_, z)) = next.next_if(|(from, _)| *from <= k) {
            by = *z;
        }
        let Some(b) = bins.get_mut(k) else { continue };
        *b *= by;
        if k == 0 || k == n / 2 {
            b.im = 0.0;
        } else {
            let mirror = b.conj();
            if let Some(m) = bins.get_mut(n - k) {
                *m = mirror;
            }
        }
    }
}
