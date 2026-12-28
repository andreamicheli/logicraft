//! Stretching by overlap-add of frames that go on from one another (WSOLA).

use super::{WarpMap, within};
use crate::offline::best_start;
use crate::util::sane_sr;
use std::ops::Range;

/// The source `src` of `ch` along `map`, from `lead` samples before it on. The start is the source as it is for as long
/// as the map leaves it so.
pub(super) fn stretch(ch: &[Vec<f32>], src: Range<i64>, map: &WarpMap, sample_rate: f32, total: usize, lead: i64) -> Vec<Vec<f32>> {
    let sr = sane_sr(sample_rate);
    let hop = ((sr * 0.014) as usize).max(32);
    let frame = 2 * hop;
    let tol = ((sr * 0.009) as i64).max(8);
    // The samples a frame may read, from `base` on, so that places in them are never negative.
    let base = src.start - lead - 2 * frame as i64 - tol;
    let reach = usize::try_from(src.end - base).unwrap_or(0) + 3 * frame + 2 * tol as usize;
    let own: Vec<Vec<f32>> = ch.iter().map(|c| (0..reach).map(|i| within(c, base + i as i64, &src)).collect()).collect();
    let guide: Vec<f32> = (0..reach).map(|i| own.iter().map(|c| c.get(i).copied().unwrap_or(0.0)).sum()).collect();
    let g = |i: i64| usize::try_from(i).ok().and_then(|i| guide.get(i)).copied().unwrap_or(0.0);
    let window: Vec<f32> = (0..frame).map(|i| (std::f32::consts::PI * (i as f32 + 0.5) / frame as f32).sin().powi(2)).collect();
    let mut out: Vec<Vec<f32>> = ch.iter().map(|_| vec![0.0; total]).collect();
    // Frames start a hop early, so that every sample is under two of them, whose windows add up to 1.
    let mut at = -(hop as i64);
    let mut last: Option<i64> = None;
    while at < total as i64 && crate::watch::on(hop) {
        let centre = map.src_at((at - lead + hop as i64) as f64);
        let nominal = (centre.round() as i64 - hop as i64 + src.start - base).max(0);
        let from = match last.map(|l| l + hop as i64) {
            Some(natural) if (natural - nominal).abs() > 1 => best_start(&g, nominal, natural, tol, hop),
            Some(natural) => natural,
            None => nominal,
        };
        for (o, x) in out.iter_mut().zip(&own) {
            for (i, w) in window.iter().enumerate() {
                let (Ok(n), Some(v)) = (usize::try_from(at + i as i64), usize::try_from(from).ok().and_then(|f| x.get(f + i))) else { continue };
                if let Some(o) = o.get_mut(n) {
                    *o += v * w;
                }
            }
        }
        last = Some(from);
        at += hop as i64;
    }
    out
}
