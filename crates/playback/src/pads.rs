//! Notes of a MIDI controller that the app acts on, such as pads that start cells of the Clip Grid. The device threads
//! put them aside here, so that no track plays or records them, and wake the UI thread, which takes them.

use crate::midi::Ring;
use soundcraft_mix::LiveMidi;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// Pads hit between two frames of the UI. More are dropped, but never a release that was waited for: see [`Pads::take`].
const WAITING: usize = 512;

/// A set of notes on each of the 16 channels.
#[derive(Default)]
struct Notes([AtomicU64; 32]);

impl Notes {
    fn slot(&self, channel: u8, note: u8) -> (&AtomicU64, u64) {
        (&self.0[usize::from(channel & 15) * 2 + usize::from((note >> 6) & 1)], 1u64 << (note & 63))
    }

    fn has(&self, channel: u8, note: u8) -> bool {
        let (word, bit) = self.slot(channel, note);
        word.load(Ordering::Acquire) & bit != 0
    }
}

/// A note of a pad.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PadHit {
    /// 1 to 16.
    pub channel: u8,
    pub note: u8,
    /// False when it is let go.
    pub down: bool,
}

pub(crate) struct Pads {
    wanted: Notes,
    /// Every note is wanted: the app waits for one to be assigned.
    all: AtomicBool,
    /// Pads held down, whose release comes here, too.
    down: Notes,
    waiting: Ring,
    wake: OnceLock<Box<dyn Fn() + Send + Sync>>,
}

impl Default for Pads {
    fn default() -> Self {
        Self { wanted: Notes::default(), all: AtomicBool::new(false), down: Notes::default(), waiting: Ring::new(WAITING), wake: OnceLock::new() }
    }
}

impl Pads {
    /// UI thread: which notes (channel 1 to 16 or any, and note) are pads from now on.
    pub(crate) fn want(&self, notes: &[(Option<u8>, u8)], all: bool) {
        let mut words = [0u64; 32];
        for (channel, note) in notes {
            for c in 0..16u8 {
                if channel.is_none_or(|own| own == c + 1) {
                    words[usize::from(c) * 2 + usize::from((note >> 6) & 1)] |= 1 << (note & 63);
                }
            }
        }
        for (word, now) in self.wanted.0.iter().zip(words) {
            word.store(now, Ordering::Release);
        }
        self.all.store(all, Ordering::Release);
    }

    pub(crate) fn on_wake(&self, wake: Box<dyn Fn() + Send + Sync>) {
        let _ = self.wake.set(wake);
    }

    /// Whether `e` is a pad's. Called by one device thread at a time. A release goes where its press went. When the UI
    /// has fallen so far behind that a press doesn't fit, half of the room is still there for releases.
    pub(crate) fn take(&self, e: &LiveMidi) -> bool {
        let (channel, note) = (e.status & 15, e.data1 & 127);
        let (word, bit) = self.down.slot(channel, note);
        let down = match e.status & 0xF0 {
            0x90 if e.data2 > 0 => true,
            0x80 | 0x90 => false,
            _ => return false,
        };
        if down {
            if !self.all.load(Ordering::Acquire) && !self.wanted.has(channel, note) {
                return false;
            }
            if self.waiting.len() < WAITING / 2 && self.waiting.push(1, crate::midi::pack(e)) {
                word.fetch_or(bit, Ordering::AcqRel);
            }
        } else {
            if word.fetch_and(!bit, Ordering::AcqRel) & bit == 0 {
                return false;
            }
            self.waiting.push(0, crate::midi::pack(e));
        }
        true
    }

    /// Lets go of every pad: a device went away, and the releases of what it held don't come.
    pub(crate) fn release(&self) {
        for (i, word) in self.down.0.iter().enumerate() {
            let held = word.swap(0, Ordering::AcqRel);
            for bit in (0..64u8).filter(|b| held & (1 << b) != 0) {
                let (channel, half) = ((i / 2) as u8, (i % 2) as u8 * 64);
                self.waiting.push(0, crate::midi::pack(&LiveMidi { offset: 0, port: 0, status: 0x80 | channel, data1: half + bit, data2: 0 }));
            }
        }
    }

    pub(crate) fn wake(&self) {
        if let Some(wake) = self.wake.get() {
            wake();
        }
    }

    /// UI thread: the next pad pressed or let go.
    pub(crate) fn next(&self) -> Option<PadHit> {
        let (down, e) = self.waiting.pop()?;
        let e = crate::midi::unpack(e);
        Some(PadHit { channel: (e.status & 15) + 1, note: e.data1, down: down == 1 })
    }
}

#[cfg(test)]
mod tests {
    use crate::midi::MidiFeed;

    #[test]
    fn pads_go_to_the_app_and_all_else_to_the_tracks() {
        let feed = MidiFeed::default();
        let heard = || std::iter::from_fn(|| feed.next()).map(|(_, e)| (e.status, e.data1)).collect::<Vec<_>>();
        let hits = || std::iter::from_fn(|| feed.next_pad()).map(|h| (h.channel, h.note, h.down)).collect::<Vec<_>>();
        // Pressed before it was a pad: its release is the track's, or the note would go on sounding.
        feed.receive(0, &[0x90, 36, 100]);
        feed.want_pads(&[(None, 36), (Some(2), 100)], false);
        feed.receive(0, &[0x80, 36, 0]);
        feed.receive(0, &[0x90, 100, 100]);
        assert_eq!(heard(), [(0x90, 36), (0x80, 36), (0x90, 100)]);
        assert!(hits().is_empty());
        // And the other way around.
        feed.receive(0, &[0x95, 36, 100]);
        feed.receive(0, &[0x91, 100, 100]);
        feed.want_pads(&[], false);
        feed.receive(0, &[0x95, 36, 0]);
        assert_eq!(hits(), [(6, 36, true), (2, 100, true), (6, 36, false)]);
        // The device is gone with a pad held.
        feed.port_lost(0);
        assert_eq!(hits(), [(2, 100, false)]);
        assert!(heard().is_empty());
    }
}
