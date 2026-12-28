//! The attacks to hang time on: what the transient detector finds, without what only looks like one.

use crate::offline::{detect_transients, log_bands};
use crate::util::sane_sr;
use rustfft::{FftPlanner, num_complex::Complex};

/// How much of the log spectrum has to be new after an attack, summed over the bands (24 an octave).
const NEW: f32 = 6.0;
/// How many times as loud 10 ms after an attack are as the 10 ms before, when that alone tells.
const LOUDER: f32 = 6.0;

/// Where notes and hits begin in `ch`, ascending. [`detect_transients`] looks through a window shorter than a period of
/// a low note, so the note's own swing can look like hits, and so can a fast decay. Here each place it finds must also
/// begin something: a clear jump in level, or partials that the 43 ms before didn't have.
pub fn attacks(ch: &[Vec<f32>], sample_rate: f32, sensitivity: f32) -> Vec<usize> {
    let sr = sane_sr(sample_rate);
    let n = ((sr * 0.043) as usize).clamp(64, 16_384).next_power_of_two();
    let bands = log_bands(n, sr);
    let fft = FftPlanner::<f32>::new().plan_fft_forward(n);
    let window: Vec<f32> = (0..n).map(|i| (std::f32::consts::PI * (i as f32 + 0.5) / n as f32).sin().powi(2)).collect();
    let gain = 1.0e4 / (n as f32 / 4.0);
    let mut buf = vec![Complex::new(0.0f32, 0.0); n];
    let mut spectrum = |from: i64| -> Vec<f32> {
        let mut power = vec![0.0f32; n / 2 + 1];
        for c in ch {
            for (i, (b, w)) in buf.iter_mut().zip(&window).enumerate() {
                *b = Complex::new(sample(c, from + i as i64) * w, 0.0);
            }
            fft.process(&mut buf);
            power.iter_mut().zip(&buf).for_each(|(p, b)| *p += b.norm_sqr() / ch.len() as f32);
        }
        bands.iter().map(|band| (1.0 + gain * band.iter().map(|&(k, w)| power.get(k).map_or(0.0, |p| p.sqrt()) * w).sum::<f32>()).log10()).collect()
    };
    let near = (sr * 0.01) as i64;
    let energy = |from: i64| ch.iter().flat_map(|c| (from..from + near).map(|i| sample(c, i).powi(2))).sum::<f32>();
    let strict = 2f32.powf((0.5 - if sensitivity.is_finite() { sensitivity.clamp(0.0, 1.0) } else { 0.5 }) * 2.0);
    let mut found: Vec<usize> = Vec::new();
    // From the end, so that what is new in the 43 ms after a place isn't the next attack.
    for at in detect_transients(ch, sample_rate, sensitivity).into_iter().rev() {
        let from = at as i64;
        if energy(from) > LOUDER * strict * energy(from - near) + 1.0e-7 {
            found.push(at);
            continue;
        }
        if found.last().is_some_and(|next| next - at < n * 9 / 10) {
            continue;
        }
        let (before, after) = (spectrum(from - n as i64), spectrum(from));
        let new: f32 = after
            .iter()
            .enumerate()
            .map(|(b, v)| {
                let was = before.get(b.saturating_sub(1)..(b + 2).min(before.len())).unwrap_or(&[]);
                (v - was.iter().copied().fold(0.0, f32::max)).max(0.0)
            })
            .sum();
        if new > NEW * strict {
            found.push(at);
        }
    }
    found.reverse();
    found
}

fn sample(x: &[f32], i: i64) -> f32 {
    let v = usize::try_from(i).ok().and_then(|i| x.get(i)).copied().unwrap_or(0.0);
    if v.is_finite() { v } else { 0.0 }
}
