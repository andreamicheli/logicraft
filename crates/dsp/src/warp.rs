//! Warp: plays audio along a time map, so that chosen moments of it land at chosen times.
//!
//! A [`WarpMap`] says where moments of the source go; [`render`] makes the audio with one of the [`Algorithm`]s. Every
//! one of them keeps an attack intact and puts it exactly where the map says: the stretching happens between attacks.
//! Parts the map leaves at their own speed are copied, bit for bit.
//!
//! The methods are published ones: waveform-similarity overlap-add (Verhelst and Roelands, 1993), pitch-synchronous
//! overlap-add (Moulines and Charpentier, 1990) and the phase vocoder with identity phase locking (Laroche and Dolson,
//! 1999), with phases reset at attacks.

mod attacks;
mod map;
mod psola;
mod similarity;
mod sinc;
mod vocoder;

pub use attacks::attacks;
pub use map::{Pin, WarpMap};
pub use psola::{Shaping, shape};

use crate::offline::MAX_OFFLINE_SAMPLES;
use crate::pitch_track::PitchTrack;
use crate::util::sane_sr;
use crate::watch;
use std::ops::Range;

/// How audio is fitted to a [`WarpMap`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Algorithm {
    /// Cuts the audio at its attacks and moves the pieces; nothing is stretched.
    Slicing,
    /// Keeps the attacks and stretches what rings between them.
    Rhythmic,
    /// One voice at a time: stretches by whole periods.
    Monophonic,
    /// Chords and full mixes.
    #[default]
    Polyphonic,
    /// Plays faster or slower; the pitch goes along.
    Speed,
}

impl Algorithm {
    pub const ALL: [Algorithm; 5] = [Self::Slicing, Self::Rhythmic, Self::Monophonic, Self::Polyphonic, Self::Speed];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Slicing => "slicing",
            Self::Rhythmic => "rhythmic",
            Self::Monophonic => "monophonic",
            Self::Polyphonic => "polyphonic",
            Self::Speed => "speed",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Slicing => "Slicing",
            Self::Rhythmic => "Rhythmic",
            Self::Monophonic => "Monophonic",
            Self::Polyphonic => "Polyphonic",
            Self::Speed => "Speed",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.id() == id)
    }

    /// Seconds after an attack that play at their own speed.
    fn attack(self) -> f64 {
        match self {
            Self::Slicing | Self::Speed => 0.0,
            Self::Rhythmic => 0.045,
            Self::Monophonic => 0.015,
            Self::Polyphonic => 0.03,
        }
    }
}

/// Seconds over which one piece gives way to the next, before the attack that starts the next.
const CROSSFADE: f64 = 0.003;

/// A piece of the result, from one attack to the next.
struct Piece {
    /// Samples of the source, and of the result.
    src: Range<i64>,
    out: Range<i64>,
    /// Between them, counted from the start of the piece.
    map: WarpMap,
}

impl Piece {
    /// Whether it plays the source as it is.
    fn plain(&self) -> bool {
        let same = |p: &Pin| (p.src - p.out).abs() < 0.5;
        self.src.end - self.src.start == self.out.end - self.out.start && self.map.pins().iter().all(same)
    }
}

/// The audio of `ch` along `map`: `out_len` samples of it, from `map`'s output position 0 on. `attacks` are positions
/// in the source, ascending. Source positions outside of `ch` are silent. Allocates; not for the audio thread.
pub fn render(ch: &[Vec<f32>], map: &WarpMap, attacks: &[usize], algorithm: Algorithm, sample_rate: f32, out_len: usize) -> Vec<Vec<f32>> {
    let out_len = out_len.min(MAX_OFFLINE_SAMPLES);
    let sr = f64::from(sane_sr(sample_rate));
    if ch.is_empty() || out_len == 0 {
        return ch.iter().map(|_| vec![0.0; out_len]).collect();
    }
    // One voice is gone through twice: once for its periods.
    watch::expect(match algorithm {
        Algorithm::Speed => out_len * ch.len(),
        Algorithm::Monophonic => 2 * out_len,
        _ => out_len,
    });
    if algorithm == Algorithm::Speed {
        return sinc::along(ch, map, out_len);
    }
    let track = (algorithm == Algorithm::Monophonic).then(|| mono_track(ch, sample_rate));
    // A voice that holds through an attack is not cut there: its grains are short enough to keep it. The tracker looks 20 ms
    // ahead, so it is asked about a moment before that.
    let held = |a: usize| track.as_ref().is_some_and(|t| t.at((a as f64 - 0.025 * sr).max(0.0)).is_some());
    let attacks: Vec<usize> = attacks.iter().copied().filter(|a| !held(*a)).collect();
    let pieces = pieces(map, &attacks, algorithm, sr, out_len as i64);
    let mut out: Vec<Vec<f32>> = ch.iter().map(|_| vec![0.0; out_len]).collect();
    let fade = (sr * CROSSFADE) as i64;
    let made = in_parallel(&pieces, |i, piece| {
        // Each piece but the first starts early, under the end of the one before it.
        let lead = pieces.get(i.wrapping_sub(1)).map_or(0, |p| fade.min((p.out.end - p.out.start) / 2));
        (lead, make(ch, piece, algorithm, track.as_ref(), sample_rate, lead))
    });
    for (piece, (lead, audio)) in pieces.iter().zip(made) {
        for (o, a) in out.iter_mut().zip(&audio) {
            join(o, a, piece.out.start - lead, lead);
        }
    }
    out
}

/// The pitch of all channels together.
fn mono_track(ch: &[Vec<f32>], sample_rate: f32) -> PitchTrack {
    let len = ch.iter().map(Vec::len).max().unwrap_or(0);
    let mono: Vec<f32> = (0..len).map(|i| ch.iter().filter_map(|c| c.get(i)).sum()).collect();
    crate::pitch_track::track(&mono, sample_rate)
}

/// Runs `f` on every item, on several threads where there are any.
pub fn in_parallel<T: Sync, R: Send>(items: &[T], f: impl Fn(usize, &T) -> R + Sync) -> Vec<R> {
    let threads = if cfg!(target_arch = "wasm32") { 1 } else { std::thread::available_parallelism().map_or(1, usize::from).min(8) };
    if threads < 2 || items.len() < 2 {
        return items.iter().enumerate().map(|(i, x)| f(i, x)).collect();
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let watch = watch::here();
    let work = || {
        let mut done = Vec::new();
        loop {
            let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let Some(x) = items.get(i) else { break done };
            done.push((i, f(i, x)));
        }
    };
    let mut done: Vec<(usize, R)> = std::thread::scope(|s| {
        let others: Vec<_> = (1..threads.min(items.len())).map(|_| s.spawn(|| watch::within(watch.clone(), work))).collect();
        let mut done = work();
        for t in others {
            match t.join() {
                Ok(more) => done.extend(more),
                Err(panic) => std::panic::resume_unwind(panic),
            }
        }
        done
    });
    done.sort_by_key(|(i, _)| *i);
    done.into_iter().map(|(_, r)| r).collect()
}

/// Puts `x` into `out` at `at`, over what is there; its first `lead` samples fade in while that fades out.
fn join(out: &mut [f32], x: &[f32], at: i64, lead: i64) {
    for (i, v) in x.iter().enumerate() {
        let Some(o) = usize::try_from(at + i as i64).ok().and_then(|n| out.get_mut(n)) else { continue };
        if (i as i64) < lead {
            let w = ramp((i as f32 + 1.0) / (lead as f32 + 1.0));
            *o = *o * (1.0 - w) + v * w;
        } else {
            *o = *v;
        }
    }
}

/// A smooth way from 0 to 1.
fn ramp(x: f32) -> f32 {
    0.5 - 0.5 * (std::f32::consts::PI * x).cos()
}

/// The pieces between the attacks. Neighbours that play the source as it is, one going on from the other, are one.
fn pieces(map: &WarpMap, attacks: &[usize], algorithm: Algorithm, sr: f64, out_len: i64) -> Vec<Piece> {
    let first = map.src_at(0.0).round() as i64;
    let last = map.src_at(out_len as f64).round() as i64;
    let closest = (sr * 0.006) as i64;
    let mut cuts = vec![(first, 0i64)];
    let inside = attacks.iter().map(|a| *a as i64).filter(|a| *a > first && *a < last);
    // Slicing cuts at the pins as well: nothing else could move what is between them.
    let pins = map.pins().iter().map(|p| p.src.round() as i64).filter(|a| algorithm == Algorithm::Slicing && *a > first && *a < last);
    let mut at: Vec<i64> = inside.chain(pins).collect();
    at.sort_unstable();
    for a in at {
        let out = map.out_at(a as f64).round() as i64;
        let (src0, out0) = cuts.last().copied().unwrap_or((first, 0));
        if a - src0 >= closest && out - out0 >= closest && out_len - out >= closest.min(out_len / 2) {
            cuts.push((a, out));
        }
    }
    cuts.push((last.max(first + 1), out_len));
    let mut pieces: Vec<Piece> = Vec::new();
    for w in cuts.windows(2) {
        let [(s0, o0), (s1, o1)] = *w else { continue };
        let piece = Piece { src: s0..s1, out: o0..o1, map: map.piece((s0, s1), (o0, o1), sr * algorithm.attack()) };
        match pieces.last_mut() {
            Some(p) if p.plain() && piece.plain() && p.src.end == piece.src.start => {
                p.src.end = piece.src.end;
                p.out.end = piece.out.end;
                p.map = WarpMap::plain((p.src.end - p.src.start) as f64);
            }
            _ => pieces.push(piece),
        }
    }
    pieces
}

/// The audio of `piece`, with `lead` samples of what is before it in the source.
fn make(ch: &[Vec<f32>], piece: &Piece, algorithm: Algorithm, track: Option<&PitchTrack>, sample_rate: f32, lead: i64) -> Vec<Vec<f32>> {
    let len = (piece.out.end - piece.out.start).max(0);
    let total = usize::try_from(len + lead).unwrap_or(0);
    if piece.plain() || algorithm == Algorithm::Slicing {
        watch::on(total);
        return slice(ch, piece, total, lead, sample_rate);
    }
    match (algorithm, track) {
        (Algorithm::Monophonic, Some(track)) => psola::stretch(ch, piece.src.clone(), &piece.map, track, sample_rate, total, lead),
        (Algorithm::Rhythmic, _) => similarity::stretch(ch, piece.src.clone(), &piece.map, sample_rate, total, lead),
        _ => {
            let mut out = vocoder::stretch(ch, piece.src.clone(), &piece.map, sample_rate, total, lead);
            keep_attack(ch, piece, sample_rate, lead, &mut out);
            out
        }
    }
}

/// Puts the attack back as the source has it. Frames of the vocoder reach further than the attack lasts, and those that
/// are turned smear it to both sides. Where the attack ends the two run in step.
fn keep_attack(ch: &[Vec<f32>], piece: &Piece, sample_rate: f32, lead: i64, out: &mut [Vec<f32>]) {
    let kept = piece.map.pins().get(1).filter(|p| (p.src - p.out).abs() < 1e-6).map_or(0.0, |p| p.out) as i64 + lead;
    let fade = ((sane_sr(sample_rate) * 0.006) as i64).min(kept).max(1);
    for (x, o) in ch.iter().zip(out) {
        for (i, o) in o.iter_mut().enumerate().take(usize::try_from(kept).unwrap_or(0)) {
            let i = i as i64;
            let w = ramp(((kept - i) as f32 / fade as f32).min(1.0));
            *o += (at(x, piece.src.start - lead + i) - *o) * w;
        }
    }
}

/// The source from `lead` before the piece on. Where the piece is longer than its source it ends in silence.
fn slice(ch: &[Vec<f32>], piece: &Piece, total: usize, lead: i64, sample_rate: f32) -> Vec<Vec<f32>> {
    let from = piece.src.start - lead;
    let own = usize::try_from(piece.src.end - from).unwrap_or(0);
    let fade = ((sane_sr(sample_rate) * 0.005) as usize).min(own / 2);
    ch.iter()
        .map(|c| {
            (0..total)
                .map(|i| {
                    let g = if own >= total || piece.plain() {
                        1.0
                    } else if i >= own {
                        0.0
                    } else {
                        ramp(((own - i) as f32 / fade.max(1) as f32).min(1.0))
                    };
                    at(c, from + i as i64) * g
                })
                .collect()
        })
        .collect()
}

/// Sample `i`, silence outside.
#[inline]
fn at(x: &[f32], i: i64) -> f32 {
    usize::try_from(i).ok().and_then(|i| x.get(i)).copied().unwrap_or(0.0)
}

/// Sample `i` for a stretch of the piece `src`: past its end the audio turns back, so the next attack is not heard early.
#[inline]
fn within(x: &[f32], i: i64, src: &Range<i64>) -> f32 {
    if i < src.end {
        return at(x, i);
    }
    let len = (src.end - src.start).max(1);
    let past = (i - src.end) % (2 * len);
    at(x, if past < len { src.end - 1 - past } else { src.start + past - len })
}
