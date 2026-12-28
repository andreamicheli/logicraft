//! A frozen track: its clips, instrument and inserts are rendered to one audio source that is
//! played instead, so none of its plugins has to be loaded. The record is kept in the track's
//! extensions, so it is saved with the session and undone with the edit that made it.

use crate::{Insert, SourceId, Track};

/// The key of the freeze record in [`Track::extensions`].
pub const FREEZE_EXTENSION: &str = "soundcraft.freeze";

/// The render of a frozen track.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Freeze {
    /// The audio before the fader, from sample 0 of the timeline.
    pub source: SourceId,
    /// Its length in samples.
    pub length: i64,
}

impl Track {
    /// The render this track plays, when it is frozen and has one.
    pub fn freeze(&self) -> Option<Freeze> {
        if !self.frozen {
            return None;
        }
        let record = self.extensions.get(FREEZE_EXTENSION)?;
        Some(Freeze { source: SourceId(record.get("source")?.as_u64()?), length: record.get("length")?.as_i64().filter(|n| *n > 0)? })
    }

    /// The insert slots a mixer makes plugins for: none while the track plays its render.
    pub fn loaded_inserts(&self) -> &[Option<Insert>] {
        if self.freeze().is_some() { &[] } else { &self.mixer.inserts }
    }

    /// The instrument a mixer makes: none while the track plays its render.
    pub fn loaded_instrument(&self) -> Option<&Insert> {
        if self.freeze().is_some() { None } else { self.instrument.as_ref() }
    }
}
