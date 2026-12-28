//! The side chain (key input) of an insert: what its detector listens to instead of the sound it processes.

use crate::{BusId, TrackId};
use serde::{Deserialize, Serialize};

/// Where a key comes from.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeySource {
    Track(TrackId),
    Bus(BusId),
    /// A hardware input by name. Silent in offline renders.
    Input(String),
}

/// Side chain settings of an insert.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct InsertKey {
    /// `None`: the plugin listens to its own input (the filters and Listen still apply to it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<KeySource>,
    /// Take a track source after its fader and mute instead of after its inserts.
    #[serde(default)]
    pub post_fader: bool,
    /// Key high-pass corner, Hz.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hpf_hz: Option<f32>,
    /// Key low-pass corner, Hz.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lpf_hz: Option<f32>,
    /// Hear the key instead of the plugin's output.
    #[serde(default)]
    pub listen: bool,
}

impl InsertKey {
    /// Nothing set: the insert behaves as one without a side chain.
    pub fn is_empty(&self) -> bool {
        self.source.is_none() && self.hpf_hz.is_none() && self.lpf_hz.is_none() && !self.listen
    }
}
