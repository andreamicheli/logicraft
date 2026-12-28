//! Region parameters: settings of a MIDI clip that change how its notes play and leave the notes as they are.
//! They live in the clip's extension data under [`REGION_PARAMS_KEY`]. Playback and bounces read them through
//! [`Shape`], and so does whatever writes them into the notes, so all three agree.

use super::clips::Key;
use super::{Clip, Session, TrackId, delayed_tick, rtp_delay};
use serde::{Deserialize, Serialize};
use soundcraft_midi::{Note, ops::QuantizeOptions};
use soundcraft_model::Extensions;
use soundcraft_model::chords::{self, Follow, Tonality};

/// Where a clip keeps its [`RegionParams`].
pub const REGION_PARAMS_KEY: &str = "region.params";

/// The velocity that `dynamics` leaves alone; the others move away from it or towards it.
const DYNAMICS_PIVOT: i64 = 64;

/// What a clip's region parameters say. The values a command takes are checked there; a session file may hold
/// others, so reading them brings them into range.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RegionParams {
    /// Quantize grid in ticks; 0: off.
    pub grid: i64,
    /// How late every second grid line is, 0..=100: at 100 a third of a grid step, a triplet feel.
    pub swing: i64,
    /// How far notes move towards the grid, 0..=100.
    pub strength: i64,
    /// Semitones.
    pub transpose: i64,
    /// Added to every velocity.
    pub velocity: i64,
    /// Percent of the distance each velocity keeps from the middle (64).
    pub dynamics: i64,
    /// Percent of each note's length.
    pub gate: i64,
    /// Ticks.
    pub delay: i64,
    /// How the notes follow the chord track: an index into [`Follow::NAMES`].
    pub follow: i64,
}

impl Default for RegionParams {
    fn default() -> Self {
        RegionParams { grid: 0, swing: 0, strength: 100, transpose: 0, velocity: 0, dynamics: 100, gate: 100, delay: 0, follow: 0 }
    }
}

impl RegionParams {
    /// Name, lowest and highest value of each parameter.
    pub const RANGES: [(&'static str, i64, i64); 9] = [
        ("grid", 0, 4 * 4 * super::TICKS_PER_QUARTER),
        ("swing", 0, 100),
        ("strength", 0, 100),
        ("transpose", -96, 96),
        ("velocity", -127, 127),
        ("dynamics", 0, 400),
        ("gate", 1, 1000),
        ("delay", -9600, 9600),
        ("follow", 0, 3),
    ];

    /// Those of a clip with the extension data `x`. Allocates nothing: the audio thread reads them in every block.
    pub fn of(x: &Extensions) -> RegionParams {
        let mut p = RegionParams::default();
        let Some(stored) = x.get(REGION_PARAMS_KEY) else { return p };
        for (name, min, max) in Self::RANGES {
            let n = stored.get(name).and_then(|v| v.as_i64().or_else(|| v.as_f64().filter(|f| f.is_finite()).map(|f| f as i64)));
            if let (Some(n), Some(slot)) = (n, p.slot(name)) {
                *slot = n.clamp(min, max);
            }
        }
        p
    }

    /// The parameter called `name`.
    pub fn slot(&mut self, name: &str) -> Option<&mut i64> {
        Some(match name {
            "grid" => &mut self.grid,
            "swing" => &mut self.swing,
            "strength" => &mut self.strength,
            "transpose" => &mut self.transpose,
            "velocity" => &mut self.velocity,
            "dynamics" => &mut self.dynamics,
            "gate" => &mut self.gate,
            "delay" => &mut self.delay,
            "follow" => &mut self.follow,
            _ => return None,
        })
    }
}

/// MIDI Real-Time Properties of a track: they come after the region parameters of its clips.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Rtp {
    pub(crate) velocity: i64,
    pub(crate) transpose: i64,
    pub(crate) duration: f64,
    pub(crate) delay: i64,
}

impl Rtp {
    pub(crate) const NONE: Rtp = Rtp { velocity: 0, transpose: 0, duration: 1.0, delay: 0 };

    pub(crate) fn of(s: &Session, track: TrackId) -> Rtp {
        if s.edit.values.is_empty() {
            return Rtp::NONE;
        }
        let v = |name: &str, d: f64| Key::new(format_args!("rtp.{}.{name}", track.0)).map_or(d, |k| s.edit.value(k.as_str(), d));
        Rtp {
            velocity: v("velocity", 0.0).clamp(-127.0, 127.0) as i64,
            transpose: v("transpose", 0.0).clamp(-127.0, 127.0) as i64,
            duration: v("duration", 100.0).clamp(1.0, 1000.0) / 100.0,
            delay: rtp_delay(s, track),
        }
    }
}

/// How one clip's notes and controllers play: its region parameters, then the track's real-time properties.
pub struct Shape<'a> {
    s: &'a Session,
    clip: &'a Clip,
    region: RegionParams,
    rtp: Rtp,
    /// Tick the clip starts at.
    base: i64,
    /// Added to a note's start to find where on the chord track it sounds.
    heard: i64,
    /// Ticks from where the quantize grid counts to the start of the clip.
    into_bar: i64,
}

impl<'a> Shape<'a> {
    /// With the region parameters only: what writing them into the notes does.
    pub fn region_only(s: &'a Session, clip: &'a Clip) -> Self {
        Self::new(s, clip, Rtp::NONE)
    }

    pub(crate) fn new(s: &'a Session, clip: &'a Clip, rtp: Rtp) -> Self {
        let region = RegionParams::of(&clip.extensions);
        let base = s.tempo.samples_to_ticks(clip.start, s.sample_rate);
        let into_bar = if region.grid > 0 { into_bar(s, base, region.grid) } else { 0 };
        Shape { s, clip, region, rtp, base, heard: base, into_bar }
    }

    /// For a clip that plays elsewhere than where it lies (a cell of the Clip Grid): its note at clip tick 0 sounds at
    /// `tick` of the session.
    pub(crate) fn heard_at(self, tick: i64) -> Self {
        Shape { heard: tick, ..self }
    }

    /// The note as it plays, its start still counted from the start of the clip.
    pub fn note(&self, n: &Note) -> Note {
        let (r, rtp) = (&self.region, &self.rtp);
        let mut n = *n;
        n.start = self.quantized(&n);
        if r.dynamics != 100 || r.velocity != 0 {
            let v = i64::from(n.velocity) - DYNAMICS_PIVOT;
            n.velocity = (DYNAMICS_PIVOT + v * r.dynamics / 100 + r.velocity).clamp(1, 127) as u8;
        }
        n.velocity = (i64::from(n.velocity) + rtp.velocity).clamp(1, 127) as u8;
        n.pitch = self.pitch(n.pitch, n.start);
        if r.gate != 100 {
            n.length = (n.length.saturating_mul(r.gate) / 100).max(1);
        }
        n.length = ((n.length as f64 * rtp.duration) as i64).max(1);
        n.start = self.tick(n.start);
        n
    }

    /// Where a controller event at `tick` plays. Controllers are delayed with the notes, but not quantized.
    pub fn tick(&self, tick: i64) -> i64 {
        delayed_tick(delayed_tick(tick, self.region.delay), self.rtp.delay)
    }

    /// The key a note or a poly aftertouch message on `key` plays.
    pub fn key(&self, key: u8) -> u8 {
        let k = (i64::from(key) + self.region.transpose).clamp(0, 127);
        (k + self.rtp.transpose).clamp(0, 127) as u8
    }

    /// The key a note on `key` starting at clip tick `start` plays: transposed, then fitted to the chord track, then the
    /// track's transposition.
    fn pitch(&self, key: u8, start: i64) -> u8 {
        let follow = Follow::from_index(self.region.follow);
        if follow == Follow::Off {
            return self.key(key);
        }
        let tick = self.heard.saturating_add(start);
        let mut k = (i64::from(key) + self.region.transpose).clamp(0, 127) as u8;
        if let Some(chord) = chords::chord_at(&self.s.extensions, tick) {
            k = follow.apply(k, &chord, tonality_at(self.s, tick));
        }
        (i64::from(k) + self.rtp.transpose).clamp(0, 127) as u8
    }

    /// The start of `n` on the grid. As with the Quantize command, a note the grid would take out of the clip stays
    /// where it is.
    fn quantized(&self, n: &Note) -> i64 {
        if self.region.grid <= 0 || n.start < 0 {
            return n.start;
        }
        let opts = QuantizeOptions {
            grid_ticks: self.region.grid,
            strength: self.region.strength as f32 / 100.0,
            swing: self.region.swing as f32 / 100.0,
            ..QuantizeOptions::default()
        };
        let mut one = [Note { start: n.start.saturating_add(self.into_bar), ..*n }];
        soundcraft_midi::ops::quantize(&mut one, &opts);
        let start = one.first().map_or(n.start, |n| n.start).saturating_sub(self.into_bar);
        let plays = self.s.tempo.tick_to_samples(self.base.saturating_add(start), self.s.sample_rate) < self.clip.end();
        if start >= 0 && plays { start } else { n.start }
    }
}

/// The key signature in force at `tick`; C major without one that can be read.
pub fn tonality_at(s: &Session, tick: i64) -> Tonality {
    let at = s.tempo.tick_to_samples(tick, s.sample_rate);
    let signature = s.key_signatures.iter().rev().find(|(from, _)| *from <= at).or_else(|| s.key_signatures.first());
    signature.and_then(|(_, key)| Tonality::parse(key)).unwrap_or_default()
}

/// Ticks from the line a quantize grid counts from to `start`, where a clip starts: the start of its bar, or the next
/// bar when the clip starts less than half a grid step ahead of it.
pub fn into_bar(s: &Session, start: i64, grid: i64) -> i64 {
    let bar = s.tempo.bar_beat_at_tick(start).bar;
    let next = s.tempo.bar_start_tick(bar.saturating_add(1));
    let (into, to_next) = (start.saturating_sub(s.tempo.bar_start_tick(bar)), next.saturating_sub(start));
    // Counted from the next bar the clip starts before 0, where notes can't be: two steps on, the grid is the same.
    if to_next < into.min(grid / 2) { grid.saturating_mul(2).saturating_sub(to_next) } else { into }
}
