//! Controller messages heard on the MIDI inputs, kept for the UI thread, which maps them to knobs.

use std::collections::VecDeque;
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
    held: Mutex<(VecDeque<ControlHit>, Option<Wake>)>,
}

impl Controls {
    pub(crate) fn hear(&self, status: u8, cc: u8, value: u8) {
        if status & 0xF0 != 0xB0 {
            return;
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
    }

    pub(crate) fn on_wake(&self, wake: Wake) {
        self.held.lock().unwrap_or_else(PoisonError::into_inner).1 = Some(wake);
    }

    pub(crate) fn next(&self) -> Option<ControlHit> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner).0.pop_front()
    }
}
