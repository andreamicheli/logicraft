//! The MIDI outputs: a thread that sends what External MIDI instruments queued, each message when it is due.

use soundcraft_dsp::plugins::external_midi::{self, Outgoing};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

/// Where messages go. A test stands in for the ports.
pub trait MidiSink: Send {
    /// Sends `bytes` to the port with this [`external_midi::port_key`]; a port that is not there gets nothing.
    fn send(&mut self, port: u32, bytes: &[u8]);
    /// Lets go of everything on every channel of every port used so far.
    fn silence(&mut self);
}

/// The messages that release a channel: the pedal up, All Notes Off and All Sound Off.
const RELEASE: [[u8; 2]; 3] = [[64, 0], [123, 0], [120, 0]];

/// The most messages that wait for their time; a session can ask for more than a port takes.
const MOST_WAITING: usize = 16_384;

/// Holds the queued messages until they are due.
#[derive(Default)]
struct Dispatcher {
    /// In the order of their times, and of queueing within one time.
    waiting: Vec<Outgoing>,
}

impl Dispatcher {
    fn take(&mut self, m: Outgoing) {
        if self.waiting.len() < MOST_WAITING {
            let at = self.waiting.partition_point(|w| w.at <= m.at);
            self.waiting.insert(at, m);
        }
    }

    /// Sends what is due at `now`; returns when the next one is.
    fn send_due(&mut self, now: u64, sink: &mut dyn MidiSink) -> Option<u64> {
        let due = self.waiting.partition_point(|w| w.at <= now);
        for m in self.waiting.drain(..due) {
            if let Some(bytes) = m.bytes.get(..usize::from(m.len)) {
                sink.send(m.port, bytes);
            }
        }
        self.waiting.first().map(|m| m.at)
    }
}

/// The running sender. Dropping it releases all notes and stops the thread.
pub struct MidiSender {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl MidiSender {
    /// Starts sending to `sink`; `None` when the system gives no thread. There is one queue, so run one sender.
    pub fn start(mut sink: Box<dyn MidiSink>) -> Option<MidiSender> {
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        let run = move || {
            let mut dispatcher = Dispatcher::default();
            let mut panics = external_midi::panics();
            while !stopped.load(Ordering::Relaxed) {
                while let Some(m) = external_midi::next() {
                    dispatcher.take(m);
                }
                if external_midi::panics() != panics {
                    panics = external_midi::panics();
                    // What still waited to sound is not sent after the silence.
                    dispatcher.waiting.clear();
                    sink.silence();
                }
                let now = external_midi::now_us();
                let next = dispatcher.send_due(now, sink.as_mut());
                // Looks for new messages every millisecond, and sooner for one due before that.
                let nap = next.map_or(1000, |at| at.saturating_sub(now).min(1000));
                std::thread::sleep(Duration::from_micros(nap.max(50)));
            }
            sink.silence();
        };
        let thread = std::thread::Builder::new().name("midi-out".into()).spawn(run).ok()?;
        Some(MidiSender { stop, thread: Some(thread) })
    }
}

impl Drop for MidiSender {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            // A sender that panicked has nothing left to release.
            let _ = t.join();
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
mod ports {
    use super::{MidiSink, RELEASE, external_midi};
    use std::collections::HashMap;
    use std::time::Instant;

    const CLIENT: &str = "SoundCraft";

    /// The names of the MIDI outputs of the system.
    pub fn output_port_names() -> Vec<String> {
        let Ok(out) = midir::MidiOutput::new(CLIENT) else { return Vec::new() };
        out.ports().iter().filter_map(|p| out.port_name(p).ok()).collect()
    }

    /// The system's outputs, each opened when first sent to.
    #[derive(Default)]
    pub struct SystemSink {
        open: HashMap<u32, midir::MidiOutputConnection>,
        /// Ports that were not found, and when: they are looked for again after a moment.
        missed: HashMap<u32, Instant>,
    }

    impl SystemSink {
        fn connect(key: u32) -> Option<midir::MidiOutputConnection> {
            let out = midir::MidiOutput::new(CLIENT).ok()?;
            let port = out.ports().into_iter().find(|p| out.port_name(p).is_ok_and(|n| external_midi::port_key(&n) == key))?;
            out.connect(&port, "SoundCraft out").ok()
        }
    }

    impl MidiSink for SystemSink {
        fn send(&mut self, port: u32, bytes: &[u8]) {
            if !self.open.contains_key(&port) {
                if self.missed.get(&port).is_some_and(|t| t.elapsed().as_secs() < 2) {
                    return;
                }
                match Self::connect(port) {
                    Some(c) => {
                        self.open.insert(port, c);
                    }
                    None => {
                        self.missed.insert(port, Instant::now());
                        return;
                    }
                }
            }
            // A port that went away is opened anew by a later message.
            if self.open.get_mut(&port).is_some_and(|c| c.send(bytes).is_err()) {
                self.open.remove(&port);
            }
        }

        fn silence(&mut self) {
            for c in self.open.values_mut() {
                for channel in 0..16u8 {
                    for [controller, value] in RELEASE {
                        // Nothing to do about a port that no longer takes anything.
                        let _ = c.send(&[0xB0 | channel, controller, value]);
                    }
                }
            }
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
mod ports {
    use super::MidiSink;

    pub fn output_port_names() -> Vec<String> {
        Vec::new()
    }

    /// There are no MIDI outputs here.
    #[derive(Default)]
    pub struct SystemSink;

    impl MidiSink for SystemSink {
        fn send(&mut self, _port: u32, _bytes: &[u8]) {}
        fn silence(&mut self) {}
    }
}

pub use ports::{SystemSink, output_port_names};

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Fake(Vec<Vec<u8>>);

    impl MidiSink for Fake {
        fn send(&mut self, _port: u32, bytes: &[u8]) {
            self.0.push(bytes.to_vec());
        }
        fn silence(&mut self) {}
    }

    #[test]
    fn messages_go_out_in_the_order_of_their_times_and_not_before() {
        let m = |at, note| Outgoing { at, port: 1, bytes: [0x90, note, 1], len: 3 };
        let (mut d, mut sink) = (Dispatcher::default(), Fake::default());
        for x in [m(300, 3), m(100, 1), m(100, 2)] {
            d.take(x);
        }
        assert_eq!(d.send_due(50, &mut sink), Some(100));
        assert!(sink.0.is_empty());
        assert_eq!(d.send_due(200, &mut sink), Some(300));
        assert_eq!(sink.0, [[0x90, 1, 1], [0x90, 2, 1]]);
    }
}
