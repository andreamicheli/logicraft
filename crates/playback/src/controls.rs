//! Controller messages heard on the MIDI inputs, kept for the UI thread, which maps them to knobs. Those that are
//! assigned to something go nowhere else: not to an instrument, and not into a take.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

/// The most messages that wait; the oldest goes first.
const MAX: usize = 256;

/// A controller (0xB0) message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ControlHit {
    /// 1..16.
    pub channel: u8,
    pub cc: u8,
    pub value: u8,
}

type Wake = Arc<dyn Fn() + Send + Sync>;

#[derive(Default)]
pub(crate) struct Controls {
    /// A bit for each channel and controller that is assigned.
    wanted: [AtomicU64; 32],
    /// Every controller is wanted: the app waits for one to be assigned.
    all: AtomicBool,
    held: Mutex<(VecDeque<ControlHit>, Option<Wake>)>,
}

impl Controls {
    /// UI thread: which controllers (channel 1 to 16, and number) are assigned from now on.
    pub(crate) fn want(&self, assigned: &[(u8, u8)], all: bool) {
        let mut words = [0u64; 32];
        for (channel, cc) in assigned {
            let at = usize::from(channel.saturating_sub(1) & 15) * 2 + usize::from((cc >> 6) & 1);
            if let Some(word) = words.get_mut(at) {
                *word |= 1 << (cc & 63);
            }
        }
        for (word, now) in self.wanted.iter().zip(words) {
            word.store(now, Ordering::Release);
        }
        self.all.store(all, Ordering::Release);
    }

    /// A device thread: keeps a controller message for the UI. Returns whether it is assigned, so that nothing else
    /// gets it.
    pub(crate) fn take(&self, status: u8, cc: u8, value: u8) -> bool {
        if status & 0xF0 != 0xB0 {
            return false;
        }
        let wake = {
            let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
            if held.0.len() >= MAX {
                held.0.pop_front();
            }
            held.0.push_back(ControlHit { channel: (status & 0x0F) + 1, cc, value });
            held.1.clone()
        };
        if let Some(wake) = wake {
            wake();
        }
        let at = usize::from(status & 15) * 2 + usize::from((cc >> 6) & 1);
        self.all.load(Ordering::Acquire) || self.wanted.get(at).is_some_and(|w| w.load(Ordering::Acquire) & (1 << (cc & 63)) != 0)
    }

    pub(crate) fn on_wake(&self, wake: Wake) {
        self.held.lock().unwrap_or_else(PoisonError::into_inner).1 = Some(wake);
    }

    pub(crate) fn next(&self) -> Option<ControlHit> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner).0.pop_front()
    }
}

#[cfg(test)]
mod tests {
    use crate::midi::MidiFeed;

    #[test]
    fn an_assigned_controller_does_not_reach_the_tracks() {
        let feed = MidiFeed::default();
        let heard = || std::iter::from_fn(|| feed.next()).map(|(_, e)| e.data1).collect::<Vec<_>>();
        feed.want_controls(&[(2, 70)], false);
        feed.receive(0, &[0xB1, 70, 1]);
        feed.receive(0, &[0xB0, 70, 2]);
        feed.receive(0, &[0xB1, 71, 3]);
        assert_eq!(heard(), [70, 71], "only channel 2's controller 70 is taken");
        assert_eq!(std::iter::from_fn(|| feed.next_control()).count(), 3, "the app hears all of them");
    }
}
