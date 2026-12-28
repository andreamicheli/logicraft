//! Tune: the notes in a recording of one voice, and changing them one by one.
//!
//! [`notes`] cuts the pitch into notes. A [`Note`] says what it was sung as and what it should be; [`Shape`] turns a
//! list of them into the curves that [`crate::warp::shape`] lays the voice's periods along.

use crate::pitch_track::{PitchTrack, midi};
use crate::warp::{Shaping, WarpMap, shape};
use serde::{Deserialize, Serialize};

/// A note of a recording and what becomes of it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Note {
    /// Where it is in the source, in samples.
    pub from: f64,
    pub to: f64,
    /// The pitch it was sung at, in MIDI notes with fractions.
    pub sung: f64,
    /// The pitch it gets.
    pub pitch: f64,
    /// How much of the slow glide at its start and at its end stays: 1 all of it, 0 none, -1 turned upside down.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub drift_in: f64,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub drift_out: f64,
    /// How much of its vibrato stays.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub vibrato: f64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub gain_db: f64,
    /// Semitones the formants move by.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub formant: f64,
}

fn one() -> f64 {
    1.0
}

fn is_one(v: &f64) -> bool {
    *v == 1.0
}

fn is_zero(v: &f64) -> bool {
    *v == 0.0
}

impl Note {
    pub fn new(from: f64, to: f64, sung: f64) -> Note {
        Note { from, to, sung, pitch: sung, drift_in: 1.0, drift_out: 1.0, vibrato: 1.0, gain_db: 0.0, formant: 0.0 }
    }

    /// Whether it sounds as it was sung.
    pub fn plain(&self) -> bool {
        *self == Note::new(self.from, self.to, self.sung)
    }

    /// Whether every number in it can be used.
    pub fn sound(&self) -> bool {
        let all = [self.from, self.to, self.sung, self.pitch, self.drift_in, self.drift_out, self.vibrato, self.gain_db, self.formant];
        all.iter().all(|v| v.is_finite()) && self.to > self.from
    }

    /// The pitch as sung and as it becomes, at each step of `track` inside the note: position and two MIDI pitches.
    pub fn curve(&self, track: &PitchTrack) -> Vec<(f64, f64, f64)> {
        let hop = track.hop.max(1) as f64;
        let (a, b) = ((self.from / hop).ceil().max(0.0) as usize, (self.to / hop).ceil().max(0.0) as usize);
        let hz = track.hz.get(a..b.min(track.hz.len()).max(a)).unwrap_or(&[]);
        // Where there is no pitch, the note's own.
        let off: Vec<f64> = hz.iter().map(|h| if *h > 0.0 { (midi(f64::from(*h)) - self.sung).clamp(-3.0, 3.0) } else { 0.0 }).collect();
        let slow = slow(&off, (DRIFT_SECONDS / HOP_SECONDS) as usize);
        let last = off.len().saturating_sub(1).max(1) as f64;
        off.iter()
            .zip(&slow)
            .enumerate()
            .map(|(i, (off, slow))| {
                let u = i as f64 / last;
                let keep = self.drift_in + (self.drift_out - self.drift_in) * u;
                ((a + i) as f64 * hop, self.sung + off, self.pitch + slow * keep + (off - slow) * self.vibrato)
            })
            .collect()
    }
}

/// The tracker's step, and how long a stretch the drift is taken from.
const HOP_SECONDS: f64 = 0.005;
const DRIFT_SECONDS: f64 = 0.36;

/// The slow part of `x`: at each value the straight line that fits those around it best, near ones more (as in LOESS).
/// A window of two turns of a vibrato takes no part of it.
fn slow(x: &[f64], width: usize) -> Vec<f64> {
    let half = (width / 2).max(1) as i64;
    let weights: Vec<f64> = (0..=half).map(|d| 0.5 + 0.5 * (std::f64::consts::PI * d as f64 / (half + 1) as f64).cos()).collect();
    (0..x.len() as i64)
        .map(|i| {
            let (from, to) = ((i - half).max(0), (i + half + 1).min(x.len() as i64));
            let (mut w0, mut w1, mut w2, mut y0, mut y1) = (0.0, 0.0, 0.0, 0.0, 0.0);
            for k in from..to {
                let (d, y) = ((k - i) as f64, x.get(k as usize).copied().unwrap_or(0.0));
                let w = weights.get((k - i).unsigned_abs() as usize).copied().unwrap_or(0.0);
                w0 += w;
                w1 += w * d;
                w2 += w * d * d;
                y0 += w * y;
                y1 += w * d * y;
            }
            let det = w0 * w2 - w1 * w1;
            if det > 1e-9 { (y0 * w2 - y1 * w1) / det } else { y0 / w0 }
        })
        .collect()
}

/// What a frame costs for each semitone it is off the note, at most; and what a new note costs. A step of a semitone
/// that lasts 60 ms is a note of its own, a vibrato of a semitone either way is not.
const OFF: f64 = 3.0;
const NEW_NOTE: f64 = 12.0;
/// The shortest note.
const SHORTEST: usize = 11;

/// The notes of the voice `track` follows, in order. `attacks` (samples, ascending) tell notes of one pitch apart.
pub fn notes(track: &PitchTrack, attacks: &[usize]) -> Vec<Note> {
    let hop = track.hop.max(1);
    let pitch: Vec<Option<f64>> = track.hz.iter().map(|h| (*h > 0.0).then(|| midi(f64::from(*h)))).collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < pitch.len() {
        let Some(Some(_)) = pitch.get(i) else {
            i += 1;
            continue;
        };
        let end = (i..pitch.len()).find(|k| pitch.get(*k).is_none_or(Option::is_none)).unwrap_or(pitch.len());
        let run: Vec<f64> = pitch.get(i..end).unwrap_or(&[]).iter().flatten().copied().collect();
        let mut cuts = steps(&run);
        cuts.extend(attacks.iter().map(|a| a / hop).filter(|a| *a > i + SHORTEST && a + SHORTEST < end).map(|a| a - i));
        cuts.sort_unstable();
        segments(&run, &cuts, &mut out, i, hop);
        i = end;
    }
    out
}

/// Turns the parts of `run` between `cuts` into notes. Parts too short to be one go to the note before them.
fn segments(run: &[f64], cuts: &[usize], out: &mut Vec<Note>, first: usize, hop: usize) {
    let mut from = 0;
    let begun = out.len();
    for to in cuts.iter().copied().chain([run.len()]) {
        if to < from + SHORTEST {
            if to == run.len()
                && out.len() > begun
                && let Some(n) = out.last_mut()
            {
                n.to = ((first + to) * hop) as f64;
            }
            continue;
        }
        let part = run.get(from..to).unwrap_or(&[]);
        out.push(Note::new(((first + from) * hop) as f64, ((first + to) * hop) as f64, centre(part)));
        from = to;
    }
}

/// The pitch of a note: the mean of its middle, without what is far off.
fn centre(x: &[f64]) -> f64 {
    let edge = x.len() / 7;
    let middle = x.get(edge..x.len() - edge).unwrap_or(x);
    let mut sorted = middle.to_vec();
    sorted.sort_by(f64::total_cmp);
    let median = sorted.get(sorted.len() / 2).copied().unwrap_or(0.0);
    let near: Vec<f64> = middle.iter().copied().filter(|v| (v - median).abs() < 1.5).collect();
    near.iter().sum::<f64>() / near.len().max(1) as f64
}

/// Where `run` steps to another pitch: the cheapest path through levels half a semitone apart.
fn steps(run: &[f64]) -> Vec<usize> {
    let low = run.iter().copied().fold(f64::INFINITY, f64::min).floor();
    let high = run.iter().copied().fold(f64::NEG_INFINITY, f64::max).ceil();
    let levels = (((high - low) * 2.0) as usize + 1).clamp(1, 256);
    let mut cost = vec![0.0f64; levels];
    // For each frame and level, the level before it.
    let mut came: Vec<u8> = Vec::with_capacity(run.len() * levels);
    for v in run {
        let (best, least) = cost.iter().copied().enumerate().min_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or((0, 0.0));
        for (l, c) in cost.iter_mut().enumerate() {
            let moved = least + NEW_NOTE < *c;
            came.push(if moved { best as u8 } else { l as u8 });
            *c = c.min(least + NEW_NOTE) + (v - low - l as f64 * 0.5).abs().min(OFF);
        }
    }
    let mut level = cost.iter().enumerate().min_by(|a, b| a.1.total_cmp(b.1)).map_or(0, |(l, _)| l);
    let mut cuts = Vec::new();
    for i in (1..run.len()).rev() {
        let from = came.get(i * levels + level).copied().map_or(level, usize::from);
        // Half a semitone is as well one note that is off.
        if from != level {
            cuts.push(i);
        }
        level = from;
    }
    cuts.reverse();
    let mean = |a: usize, b: usize| centre(run.get(a..b).unwrap_or(&[]));
    let mut kept: Vec<usize> = Vec::new();
    for (k, cut) in cuts.iter().enumerate() {
        let next = cuts.get(k + 1).copied().unwrap_or(run.len());
        if (mean(kept.last().copied().unwrap_or(0), *cut) - mean(*cut, next)).abs() > 0.6 {
            kept.push(*cut);
        }
    }
    kept
}

/// The curves a list of notes asks for, one value for each step of the pitch track.
pub struct Shape {
    hop: f64,
    /// Semitones.
    pitch: Vec<f32>,
    formant: Vec<f32>,
    gain_db: Vec<f32>,
}

impl Shape {
    pub fn new(track: &PitchTrack, notes: &[Note]) -> Shape {
        let n = track.hz.len();
        let (mut pitch, mut formant, mut gain_db) = (vec![0.0f32; n], vec![0.0f32; n], vec![0.0f32; n]);
        let hop = track.hop.max(1) as f64;
        for note in notes.iter().filter(|x| !x.plain() && x.sound()) {
            for (at, was, now) in note.curve(track) {
                let i = (at / hop).round() as usize;
                if let (Some(p), Some(f), Some(g)) = (pitch.get_mut(i), formant.get_mut(i), gain_db.get_mut(i)) {
                    *p = (now - was).clamp(-24.0, 24.0) as f32;
                    *f = note.formant.clamp(-12.0, 12.0) as f32;
                    *g = note.gain_db.clamp(-60.0, 24.0) as f32;
                }
            }
        }
        // Notes give way to each other over 15 ms.
        Shape { hop, pitch: eased(&pitch), formant: eased(&formant), gain_db: eased(&gain_db) }
    }

    fn at(&self, curve: &[f32], at: f64) -> f64 {
        let x = (at / self.hop).max(0.0);
        let i = x.floor() as usize;
        let get = |i: usize| f64::from(curve.get(i).copied().unwrap_or(0.0));
        get(i) + (get(i + 1) - get(i)) * x.fract()
    }

    /// `out_len` samples of `ch`, whose pitch is `track`, along `map` with these curves. Allocates; not for the audio
    /// thread.
    pub fn render(&self, ch: &[Vec<f32>], track: &PitchTrack, map: &WarpMap, sample_rate: f32, out_len: usize) -> Vec<Vec<f32>> {
        let ratio = |semitones: f64| if semitones == 0.0 { 1.0 } else { 2f64.powf(semitones / 12.0) };
        let s = Shaping {
            track,
            map,
            pitch: &|at| ratio(self.at(&self.pitch, at)),
            formant: &|at| ratio(self.at(&self.formant, at)),
            gain: &|at| {
                let db = self.at(&self.gain_db, at);
                if db == 0.0 { 1.0 } else { 10f64.powf(db / 20.0) as f32 }
            },
        };
        shape(ch, &s, sample_rate, out_len)
    }
}

fn eased(x: &[f32]) -> Vec<f32> {
    let get = |i: usize, d: isize| i.checked_add_signed(d).and_then(|i| x.get(i)).copied().unwrap_or(0.0);
    (0..x.len()).map(|i| (get(i, -1) + get(i, 0) + get(i, 1)) / 3.0).collect()
}
