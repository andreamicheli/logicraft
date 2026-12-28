//! Muting single notes.
//!
//! The mark is the unused top bit of the release velocity (a MIDI data byte has seven bits), so it travels with the
//! note through every edit, copy and session file. A session from before the mark has none set. A build that does not
//! know it plays the note, with the release velocity limited to 127.

use crate::Note;

const MUTED: u8 = 0x80;

/// Whether the note is muted: it stays in its region and does not play.
pub const fn is_muted(n: &Note) -> bool {
    n.release_velocity & MUTED != 0
}

/// The same note, muted or not.
#[must_use]
pub const fn with_mute(n: Note, muted: bool) -> Note {
    Note { release_velocity: release_velocity(&n) | if muted { MUTED } else { 0 }, ..n }
}

/// The note-off velocity, 0 to 127, without the mark.
pub const fn release_velocity(n: &Note) -> u8 {
    n.release_velocity & !MUTED
}
