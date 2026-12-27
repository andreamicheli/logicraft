//! One voice, a period at a time: pitch-synchronous overlap-add. Each period is a grain with the voice's own resonances
//! in it. Laying grains closer or further apart changes the pitch and leaves the vowels as they are; using some twice, or
//! not at all, changes the time; playing the grains themselves faster shifts the formants.

use super::sinc::Reader;
use super::{Pin, WarpMap, at, within};
use crate::pitch_track::PitchTrack;
use crate::util::sane_sr;
use std::ops::Range;

/// What [`shape`] does to a voice. The functions take a position in the source.
pub struct Shaping<'a> {
    /// The voice's pitch, from the source's first sample on.
    pub track: &'a PitchTrack,
    pub map: &'a WarpMap,
    /// By how much the pitch changes, as a ratio.
    pub pitch: &'a (dyn Fn(f64) -> f64 + Sync),
    /// By how much the formants shift, as a ratio.
    pub formant: &'a (dyn Fn(f64) -> f64 + Sync),
    pub gain: &'a (dyn Fn(f64) -> f32 + Sync),
}

/// The middle of a grain.
#[derive(Clone, Copy, Debug)]
struct Mark {
    at: f64,
    voiced: bool,
}

/// `out_len` samples of `ch` as `s` says, from the map's output position 0 on.
pub fn shape(ch: &[Vec<f32>], s: &Shaping<'_>, sample_rate: f32, out_len: usize) -> Vec<Vec<f32>> {
    let len = ch.iter().map(Vec::len).max().unwrap_or(0) as i64;
    let margin = margin(sample_rate);
    let span = (s.map.src_at(0.0) as i64 - margin).max(0)..(s.map.src_at(out_len as f64) as i64 + margin).min(len);
    crate::watch::expect(usize::try_from(span.end - span.start).unwrap_or(0) + out_len);
    let marks = marks(ch, &span, s.track, sample_rate);
    lay(ch, &marks, s, out_len, at)
}

/// The source `src` of `ch` along `map`, which counts from its start, from `lead` samples before it on, at its own pitch.
pub(super) fn stretch(
    ch: &[Vec<f32>],
    src: Range<i64>,
    map: &WarpMap,
    track: &PitchTrack,
    sample_rate: f32,
    total: usize,
    lead: i64,
) -> Vec<Vec<f32>> {
    let map = WarpMap::new(map.pins().iter().map(|p| Pin { src: p.src + src.start as f64, out: p.out + lead as f64 }));
    let marks = marks(ch, &((src.start - margin(sample_rate)).max(0)..src.end), track, sample_rate);
    let s = Shaping { track, map: &map, pitch: &|_| 1.0, formant: &|_| 1.0, gain: &|_| 1.0 };
    lay(ch, &marks, &s, total, |x, i| within(x, i, &src))
}

/// Samples around what is wanted that grains may start or end in.
fn margin(sample_rate: f32) -> i64 {
    (sane_sr(sample_rate) * 0.05) as i64
}

/// Lays the grains at `marks`, whose audio `read` gives.
fn lay(ch: &[Vec<f32>], marks: &[Mark], s: &Shaping<'_>, out_len: usize, read: impl Fn(&[f32], i64) -> f32) -> Vec<Vec<f32>> {
    let mut out: Vec<Vec<f32>> = ch.iter().map(|_| vec![0.0; out_len]).collect();
    let reader = Reader::new();
    let ratio = |v: f64| if v.is_finite() { v.clamp(0.2, 5.0) } else { 1.0 };
    let Some(first) = marks.first() else { return out };
    let mut to = s.map.out_at(first.at);
    let mut i = 0usize;
    let mut used: Option<usize> = None;
    while to < out_len as f64 + 2048.0 {
        // The mark nearest to what plays at `to`.
        let want = s.map.src_at(to);
        while marks.get(i + 1).is_some_and(|n| (n.at - want).abs() <= marks.get(i).map_or(f64::INFINITY, |m| (m.at - want).abs())) {
            i += 1;
        }
        let Some(m) = marks.get(i).copied() else { break };
        let after = marks.get(i + 1).map_or(m.at + 64.0, |n| n.at);
        let before = i.checked_sub(1).and_then(|p| marks.get(p)).map_or(m.at - (after - m.at), |p| p.at);
        // A voice comes in on time, whatever was left over of the breath before it.
        if m.voiced && used.is_some_and(|u| marks.get(u).is_some_and(|u| !u.voiced)) {
            to = to.max(s.map.out_at(m.at));
        }
        // Where the voice goes on at its own pitch and speed, its periods drift back to where they were: from there on
        // the result is the source.
        let own = s.map.out_at(m.at);
        let as_is = (s.pitch)(m.at) == 1.0 && (s.map.stretch_at(m.at) - 1.0).abs() < 1e-9;
        if as_is && used != Some(i) {
            let most = if m.voiced { (after - m.at) * 0.03 } else { f64::INFINITY };
            to += (own - to).clamp(-most, most);
        }
        let (pitch, formant) = if m.voiced { (ratio((s.pitch)(m.at)), ratio((s.formant)(m.at))) } else { (1.0, ratio((s.formant)(m.at))) };
        let again = !m.voiced && used == Some(i);
        // Grains closer together are more of them: the level stays with half the difference in power.
        let gain = (s.gain)(m.at) * (1.0 / pitch.sqrt()) as f32;
        let (left, right) = ((m.at - before) / formant, (after - m.at) / formant);
        if gain != 0.0 {
            let (n0, n1) = ((to - left).ceil().max(0.0) as usize, (to + right).floor().min(out_len as f64 - 1.0));
            for (x, o) in ch.iter().zip(&mut out) {
                if n1 < 0.0 {
                    break;
                }
                for (n, o) in o.iter_mut().enumerate().take(n1 as usize + 1).skip(n0) {
                    let d = n as f64 - to;
                    let w = 0.5 + 0.5 * (std::f64::consts::PI * d / if d < 0.0 { left } else { right }).cos();
                    // Noise used twice in a row would ring: the second time it runs backwards.
                    let t = if again { m.at - d * formant } else { m.at + d * formant };
                    let v = if t.fract() == 0.0 { read(x, t as i64) } else { reader.read(t, |i| read(x, i)) };
                    *o += v * w as f32 * gain;
                }
            }
        }
        used = Some(i);
        let step = if m.voiced { (after - m.at) / pitch } else { after - m.at };
        to += step.max(8.0);
        if !crate::watch::on(step.max(8.0) as usize) {
            break;
        }
        if i + 1 >= marks.len() && s.map.src_at(to) > after + 4.0 * (after - m.at) {
            break;
        }
    }
    out
}

/// Where the grains of the source's `span` are: one for each period of the voice, all at the same place in it, and one
/// every 4 ms where there is no pitch.
fn marks(ch: &[Vec<f32>], span: &Range<i64>, track: &PitchTrack, sample_rate: f32) -> Vec<Mark> {
    let from = span.start;
    let n = usize::try_from(span.end - from).unwrap_or(0);
    let mut mono = vec![0.0f32; n];
    for c in ch {
        for (i, m) in mono.iter_mut().enumerate() {
            *m += at(c, from + i as i64);
        }
    }
    let plain = f64::from(sane_sr(sample_rate)) * 0.004;
    let rate = f64::from(sane_sr(sample_rate));
    let period = |t: f64| track.at(t + from as f64).map(|hz| rate / hz);
    let mut out: Vec<Mark> = Vec::new();
    let mut t = 0.0f64;
    while t < n as f64 {
        let last = out.last().copied();
        let (next, voiced) = match (last, period(t)) {
            (Some(l), Some(p)) if l.voiced => (follow(&mono, l.at, p), true),
            (_, Some(p)) => {
                let on = onset(&mono, t, p);
                // The gap to the first one is noise like the rest before it.
                (if last.is_none_or(|l| on - l.at > 1.0) { on } else { on + p }, true)
            }
            (_, None) => (t, false),
        };
        out.push(Mark { at: next, voiced });
        if !crate::watch::on(last.map_or(0.0, |l| next - l.at).max(0.0) as usize) {
            break;
        }
        t = next + period(next).filter(|_| voiced).unwrap_or(plain);
        // The voice ended: from its last period on in even steps.
        if voiced && period(t).is_none() {
            t = next + plain.max(period(next).unwrap_or(plain));
        }
    }
    out.iter().map(|m| Mark { at: m.at + from as f64, ..*m }).collect()
}

/// The strongest sample in the period from `t` on: where the voice's first grain goes.
fn onset(x: &[f32], t: f64, period: f64) -> f64 {
    let from = t.max(0.0) as usize;
    let span = x.get(from..(from + period.ceil() as usize).min(x.len())).unwrap_or(&[]);
    span.iter().enumerate().max_by(|a, b| a.1.abs().total_cmp(&b.1.abs())).map_or(t, |(i, _)| (from + i) as f64)
}

/// The place one period after `last` that looks most like it, between samples.
fn follow(x: &[f32], last: f64, period: f64) -> f64 {
    let half = (period * 0.75).ceil() as i64;
    let (a, want) = (last.round() as i64, (last + period).round() as i64);
    let reach = ((period * 0.12).ceil() as i64).max(2);
    let get = |i: i64| usize::try_from(i).ok().and_then(|i| x.get(i)).copied().unwrap_or(0.0);
    let score = |b: i64| {
        let (mut xy, mut yy) = (0.0f64, 1e-12f64);
        for i in -half..=half {
            let (p, q) = (f64::from(get(a + i)), f64::from(get(b + i)));
            xy += p * q;
            yy += q * q;
        }
        xy / yy.sqrt()
    };
    let scores: Vec<f64> = (want - reach - 1..=want + reach + 1).map(score).collect();
    let inner = scores.get(1..scores.len().saturating_sub(1)).unwrap_or(&[]);
    let Some((k, _)) = inner.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)) else { return last + period };
    let get = |i: usize| scores.get(i).copied().unwrap_or(0.0);
    let (l, m, r) = (get(k), get(k + 1), get(k + 2));
    let bend = l - 2.0 * m + r;
    let shift = if bend < -1e-12 { (0.5 * (l - r) / bend).clamp(-0.5, 0.5) } else { 0.0 };
    let best = (want - reach + k as i64) as f64 + shift + (last - a as f64);
    // Audio that is silent or changes fast has no best place: keep the time.
    if m > 0.0 && k > 0 && k + 1 < inner.len() { best } else { last + period }
}
