//! What a Sampler plays besides its one sample: key and velocity zones with their own audio, and
//! the slice points of the sample. The host builds it off the audio thread and hands it over with
//! the sample ([`crate::SampleSource::program`]).

use std::sync::Arc;

use crate::SampleSource;

/// How a zone or the sample loops.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LoopMode {
    #[default]
    Off,
    Forward,
    PingPong,
}

/// One zone of the key map. Positions are fractions of the zone's audio, 0 to 1.
#[derive(Clone)]
pub struct ProgramZone {
    pub sample: Arc<dyn SampleSource>,
    pub root: u8,
    pub keys: (u8, u8),
    pub vels: (u8, u8),
    /// Semitones, cents included.
    pub tune: f32,
    /// Linear gain.
    pub gain: f32,
    /// -1 left to 1 right.
    pub pan: f32,
    pub start: f32,
    pub end: f32,
    pub loop_mode: LoopMode,
    pub loop_start: f32,
    pub loop_end: f32,
    pub crossfade_ms: f32,
    pub one_shot: bool,
    pub reverse: bool,
    /// Zones of one group (not 0) cut each other off.
    pub choke: u8,
}

/// Zones and slices.
#[derive(Clone, Default)]
pub struct SampleProgram {
    pub zones: Vec<ProgramZone>,
    /// Where each slice of the sample starts, ascending, as fractions of its length.
    pub slices: Vec<f32>,
}
