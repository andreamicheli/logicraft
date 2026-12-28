//! The Sampler's zones and slices, kept in a track's extension data under [`SAMPLER_KEY`].
//! Its other settings are ordinary instrument parameters.

use std::hash::{Hash, Hasher};

use craft_scraft_format::{Extensions, SourceId, Track};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Where a track keeps its [`SamplerProgram`].
pub const SAMPLER_KEY: &str = "sampler.program";
pub const MAX_ZONES: usize = 256;
pub const MAX_SLICES: usize = 128;

/// How a zone loops.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SamplerLoop {
    #[default]
    Off,
    Forward,
    PingPong,
}

/// One zone of the key map: which keys and velocities play which audio, and how. Positions are
/// fractions of the audio, 0 to 1.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SamplerZone {
    /// Unique among the track's zones.
    pub id: u64,
    pub source: SourceId,
    pub name: String,
    pub root: u8,
    pub key_low: u8,
    pub key_high: u8,
    pub vel_low: u8,
    pub vel_high: u8,
    /// Semitones, cents included.
    pub tune: f32,
    pub gain_db: f32,
    /// -1 left to 1 right.
    pub pan: f32,
    pub start: f32,
    pub end: f32,
    pub loop_mode: SamplerLoop,
    pub loop_start: f32,
    pub loop_end: f32,
    pub crossfade_ms: f32,
    pub one_shot: bool,
    pub reverse: bool,
    /// Zones of one group (not 0) cut each other off.
    pub choke: u8,
}

impl Default for SamplerZone {
    fn default() -> Self {
        Self {
            id: 0,
            source: SourceId(0),
            name: String::new(),
            root: 60,
            key_low: 0,
            key_high: 127,
            vel_low: 1,
            vel_high: 127,
            tune: 0.0,
            gain_db: 0.0,
            pan: 0.0,
            start: 0.0,
            end: 1.0,
            loop_mode: SamplerLoop::Off,
            loop_start: 0.0,
            loop_end: 1.0,
            crossfade_ms: 0.0,
            one_shot: false,
            reverse: false,
            choke: 0,
        }
    }
}

fn within(x: f32, lo: f32, hi: f32, or: f32) -> f32 {
    if x.is_finite() { x.clamp(lo, hi) } else { or }
}

impl SamplerZone {
    /// Every value in its range and each pair in order.
    pub fn sanitize(&mut self) {
        self.root = self.root.min(127);
        (self.key_low, self.key_high) = (self.key_low.min(self.key_high).min(127), self.key_high.max(self.key_low).min(127));
        let (lo, hi) = (self.vel_low.min(self.vel_high), self.vel_low.max(self.vel_high));
        (self.vel_low, self.vel_high) = (lo.clamp(1, 127), hi.clamp(1, 127));
        self.tune = within(self.tune, -48.0, 48.0, 0.0);
        self.gain_db = within(self.gain_db, -48.0, 24.0, 0.0);
        self.pan = within(self.pan, -1.0, 1.0, 0.0);
        let (a, b) = (within(self.start, 0.0, 1.0, 0.0), within(self.end, 0.0, 1.0, 1.0));
        (self.start, self.end) = (a.min(b), a.max(b));
        let (a, b) = (within(self.loop_start, 0.0, 1.0, 0.0), within(self.loop_end, 0.0, 1.0, 1.0));
        (self.loop_start, self.loop_end) = (a.min(b), a.max(b));
        self.crossfade_ms = within(self.crossfade_ms, 0.0, 500.0, 0.0);
        self.choke = self.choke.min(16);
        if let Some((at, _)) = self.name.char_indices().nth(128) {
            self.name.truncate(at);
        }
    }
}

/// The main sample stretched to the session tempo. The insert's `sample` is then the stretched audio.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SamplerFollow {
    /// The audio as it was loaded.
    pub source: SourceId,
    /// Its own tempo.
    pub bpm: f64,
    /// How to stretch it, by the ids of Warp's algorithms.
    pub algorithm: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub made: Option<SamplerStretched>,
}

/// The stretched audio, and what it was made with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SamplerStretched {
    pub source: SourceId,
    pub ratio: f64,
    pub algorithm: String,
}

/// A Sampler's zones, and where the slices of its sample start.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SamplerProgram {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub zones: Vec<SamplerZone>,
    /// Ascending fractions of the sample's length.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub slices: Vec<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub follow: Option<SamplerFollow>,
}

impl SamplerProgram {
    pub fn is_empty(&self) -> bool {
        self.zones.is_empty() && self.slices.is_empty() && self.follow.is_none()
    }

    pub fn sanitize(&mut self) {
        self.zones.truncate(MAX_ZONES);
        self.zones.iter_mut().for_each(SamplerZone::sanitize);
        self.slices.retain(|x| x.is_finite() && (0.0..1.0).contains(x));
        self.slices.sort_by(f32::total_cmp);
        self.slices.dedup();
        self.slices.truncate(MAX_SLICES);
    }

    /// The program kept in `extensions`; empty when there is none or it can't be read.
    pub fn of(extensions: &Extensions) -> Self {
        let mut p = extensions.get(SAMPLER_KEY).and_then(|v| Self::deserialize(v).ok()).unwrap_or_default();
        p.sanitize();
        p
    }

    /// The value to keep it as; `None` when there is nothing to keep.
    pub fn to_value(&self) -> Option<Value> {
        (!self.is_empty()).then(|| serde_json::to_value(self).ok()).flatten()
    }
}

/// The audio a track's zones play, then the audio its stretched sample is made from. Reads the extension data as it is, without allocating.
pub fn sampler_sources(t: &Track) -> impl Iterator<Item = SourceId> + '_ {
    let program = t.extensions.get(SAMPLER_KEY);
    let zones = program.and_then(|v| v.get("zones")).and_then(Value::as_array);
    let follow = program.and_then(|v| v.get("follow"));
    zones.into_iter().flatten().chain(follow).filter_map(|z| z.get("source").and_then(Value::as_u64).map(SourceId))
}

/// Gives each zone the source `to` says; a zone it gives none goes. So does the stretching of the sample.
pub fn remap_sampler_sources(t: &mut Track, to: impl Fn(SourceId) -> Option<SourceId>) {
    if let Some(follow) = SamplerProgram::of(&t.extensions).follow {
        let made = follow.made.and_then(|m| Some(SamplerStretched { source: to(m.source)?, ..m }));
        let follow = to(follow.source).map(|source| SamplerFollow { source, made, ..follow });
        if let Some(v) = t.extensions.get_mut(SAMPLER_KEY).and_then(Value::as_object_mut) {
            match follow.and_then(|f| serde_json::to_value(f).ok()) {
                Some(f) => v.insert("follow".into(), f),
                None => v.remove("follow"),
            };
        }
    }
    let Some(zones) = t.extensions.get_mut(SAMPLER_KEY).and_then(|v| v.get_mut("zones")).and_then(Value::as_array_mut) else { return };
    zones.retain_mut(|z| {
        let new = z.get("source").and_then(Value::as_u64).and_then(|id| to(SourceId(id)));
        match (new, z.as_object_mut()) {
            (Some(new), Some(zone)) => {
                zone.insert("source".into(), new.0.into());
                true
            }
            _ => false,
        }
    });
}

fn hash_value(v: &Value, h: &mut impl Hasher) {
    std::mem::discriminant(v).hash(h);
    match v {
        Value::Null => {}
        Value::Bool(b) => b.hash(h),
        Value::Number(n) => n.as_f64().map(f64::to_bits).hash(h),
        Value::String(s) => s.hash(h),
        Value::Array(a) => {
            a.len().hash(h);
            a.iter().for_each(|x| hash_value(x, h));
        }
        Value::Object(o) => {
            o.len().hash(h);
            for (k, x) in o {
                k.hash(h);
                hash_value(x, h);
            }
        }
    }
}

/// Feeds a track's program into `h`, without allocating.
pub fn hash_sampler(t: &Track, h: &mut impl Hasher) {
    if let Some(v) = t.extensions.get(SAMPLER_KEY) {
        hash_value(v, h);
    }
}
