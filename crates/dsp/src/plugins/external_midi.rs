//! External MIDI: an "instrument" that makes no sound and sends what it is given to a MIDI output, with MIDI clock
//! if asked. The audio thread only puts timed messages into a fixed queue; a thread of the host sends them.
//!
//! Each message carries the time it is due, taken from the audio clock: when its block was processed, its offset in
//! the block, the output latency the host reports, and the offset set for the port. An offline render sends nothing.

use crate::params::{Params, choice, lin, toggle};
use crate::{Category, ParamInfo, Plugin, PluginInfo, Transport, Unit};
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};

pub const ID: &str = "external_midi";
/// Clock pulses to a quarter note.
const CLOCKS: f64 = 24.0;

const CHANNELS: &[&str] = &["1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "15", "16"];

static PARAMS: [ParamInfo; 4] = [
    // A number made from the port's name: the controls of midi.external_set choose it, not a knob.
    ParamInfo { automatable: false, ..lin("port", "Output Port", 0.0, 16_777_215.0, 0.0, Unit::None) },
    choice("channel", "Channel", CHANNELS, 0),
    toggle("clock", "Send Clock", false),
    lin("offset", "Port Delay", -200.0, 200.0, 0.0, Unit::Ms),
];

pub static INFO: PluginInfo = PluginInfo {
    id: ID,
    name: "External MIDI",
    short_name: "Ext MIDI",
    category: Category::Instrument,
    params: &PARAMS,
    is_instrument: true,
    audiosuite: false,
};

/// The number a port goes by in the `port` parameter: made from its name, never 0 (no port).
pub fn port_key(name: &str) -> u32 {
    let hash = name.bytes().fold(0x811C_9DC5_u32, |h, b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193));
    ((hash ^ (hash >> 24)) & 0x00FF_FFFF).max(1)
}

/// A message to send.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Outgoing {
    /// When, in microseconds on [`now_us`]'s clock.
    pub at: u64,
    /// The port's [`port_key`].
    pub port: u32,
    pub bytes: [u8; 3],
    pub len: u8,
}

/// Microseconds since the first use, on the clock messages are stamped with.
#[cfg(not(target_arch = "wasm32"))]
pub fn now_us() -> u64 {
    static EPOCH: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    u64::try_from(EPOCH.get_or_init(std::time::Instant::now).elapsed().as_micros()).unwrap_or(u64::MAX)
}

/// There are no MIDI outputs on the web, and no clock in std.
#[cfg(target_arch = "wasm32")]
pub fn now_us() -> u64 {
    0
}

const ROOM: usize = 4096;

/// A bounded queue of many writers (audio threads) and one reader, without locks. A slot's turn is kept as the
/// difference to its index, so that the queue can be a static made of zeroes.
struct Queue {
    turn: [AtomicUsize; ROOM],
    at: [AtomicU64; ROOM],
    word: [AtomicU64; ROOM],
    head: AtomicUsize,
    tail: AtomicUsize,
}

impl Queue {
    const fn new() -> Self {
        Queue {
            turn: [const { AtomicUsize::new(0) }; ROOM],
            at: [const { AtomicU64::new(0) }; ROOM],
            word: [const { AtomicU64::new(0) }; ROOM],
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
        }
    }

    /// False when full: the message is dropped.
    fn push(&self, m: Outgoing) -> bool {
        let mut pos = self.head.load(Ordering::Relaxed);
        loop {
            let i = pos % ROOM;
            let (Some(turn), Some(at), Some(word)) = (self.turn.get(i), self.at.get(i), self.word.get(i)) else { return false };
            let ready = turn.load(Ordering::Acquire).wrapping_add(i);
            if ready == pos {
                match self.head.compare_exchange_weak(pos, pos.wrapping_add(1), Ordering::Relaxed, Ordering::Relaxed) {
                    Ok(_) => {
                        at.store(m.at, Ordering::Relaxed);
                        let [a, b, c] = m.bytes;
                        let packed = u64::from(m.port) << 32 | u64::from(m.len) << 24 | u64::from(a) << 16 | u64::from(b) << 8 | u64::from(c);
                        word.store(packed, Ordering::Relaxed);
                        turn.store(pos.wrapping_add(1).wrapping_sub(i), Ordering::Release);
                        return true;
                    }
                    Err(now) => pos = now,
                }
            } else if ready < pos {
                return false;
            } else {
                pos = self.head.load(Ordering::Relaxed);
            }
        }
    }

    fn pop(&self) -> Option<Outgoing> {
        let pos = self.tail.load(Ordering::Relaxed);
        let i = pos % ROOM;
        let turn = self.turn.get(i)?;
        if turn.load(Ordering::Acquire).wrapping_add(i) != pos.wrapping_add(1) {
            return None;
        }
        let at = self.at.get(i)?.load(Ordering::Relaxed);
        let w = self.word.get(i)?.load(Ordering::Relaxed);
        turn.store(pos.wrapping_add(ROOM).wrapping_sub(i), Ordering::Release);
        self.tail.store(pos.wrapping_add(1), Ordering::Relaxed);
        let byte = |shift: u32| (w >> shift) as u8;
        Some(Outgoing { at, port: (w >> 32) as u32, len: byte(24), bytes: [byte(16), byte(8), byte(0)] })
    }
}

static QUEUE: Queue = Queue::new();
/// The output latency of the audio device, in microseconds.
static LATENCY_US: AtomicU32 = AtomicU32::new(0);
/// Counts the calls of [`panic`].
static PANICS: AtomicU32 = AtomicU32::new(0);

/// The sender's: the oldest message not yet taken. One thread calls this.
pub fn next() -> Option<Outgoing> {
    QUEUE.pop()
}

/// The host says how far behind the audio is heard, so that the messages can wait as long.
pub fn set_latency(seconds: f64) {
    LATENCY_US.store((seconds.clamp(0.0, 1.0) * 1e6) as u32, Ordering::Relaxed);
}

/// Asks the sender to silence every channel of every port.
pub fn panic() {
    PANICS.fetch_add(1, Ordering::Release);
}

pub fn panics() -> u32 {
    PANICS.load(Ordering::Acquire)
}

pub struct ExternalMidi {
    params: Params,
    sample_rate: f64,
    offline: bool,
    /// The track is muted: no new note is struck.
    muted: bool,
    /// Keys struck and not let go.
    held: [bool; 128],
    transport: Transport,
    /// Where the next block should start when the transport just goes on.
    expected: Option<f64>,
}

impl Default for ExternalMidi {
    fn default() -> Self {
        ExternalMidi {
            params: Params::new(&PARAMS),
            sample_rate: 48_000.0,
            offline: false,
            muted: false,
            held: [false; 128],
            transport: Transport::default(),
            expected: None,
        }
    }
}

impl ExternalMidi {
    fn send(&self, offset: usize, bytes: [u8; 3], len: u8) {
        let port = self.params.v(0) as u32;
        if self.offline || port == 0 {
            return;
        }
        let into = offset as f64 / self.sample_rate * 1e6 + f64::from(LATENCY_US.load(Ordering::Relaxed)) + f64::from(self.params.v(3)) * 1e3;
        let at = (now_us() as f64 + into).max(0.0) as u64;
        QUEUE.push(Outgoing { at, port, bytes, len });
    }

    /// A channel message, on the channel chosen here.
    fn channel(&self, offset: usize, [status, a, b]: [u8; 3]) {
        let len = if matches!(status & 0xF0, 0xC0 | 0xD0) { 2 } else { 3 };
        self.send(offset, [status & 0xF0 | (self.params.v(1) as u8 & 15), a, b], len);
    }

    fn clock(&self) -> bool {
        self.params.on(2)
    }

    /// Start, or the song position and Continue.
    fn start(&self, quarters: f64) {
        if quarters < 1.0 / CLOCKS {
            self.send(0, [0xFA, 0, 0], 1);
        } else {
            // The song position counts sixteenths.
            let sixteenths = (quarters * 4.0).clamp(0.0, 16_383.0) as u16;
            self.send(0, [0xF2, (sixteenths & 0x7F) as u8, (sixteenths >> 7) as u8], 3);
            self.send(0, [0xFB, 0, 0], 1);
        }
    }
}

impl Drop for ExternalMidi {
    /// A track taken away with keys down does not leave them sounding.
    fn drop(&mut self) {
        if self.held.contains(&true) {
            self.all_notes_off();
        }
    }
}

impl Plugin for ExternalMidi {
    fn info(&self) -> &'static PluginInfo {
        &INFO
    }

    fn prepare(&mut self, sample_rate: f32, _max_block: usize, _channels: usize) {
        self.sample_rate = f64::from(sample_rate).max(1.0);
        // The clock's start is not left to the audio thread.
        now_us();
    }

    fn set_offline(&mut self, offline: bool) {
        self.offline = offline;
    }

    fn reset(&mut self) {}

    fn set_param(&mut self, id: &str, value: f32) -> bool {
        self.params.set(id, value).is_some()
    }

    fn param(&self, id: &str) -> Option<f32> {
        self.params.get(id)
    }

    fn set_transport(&mut self, transport: &Transport) {
        let was = std::mem::replace(&mut self.transport, *transport);
        if was.playing && !transport.playing {
            self.all_notes_off();
            if self.clock() {
                self.send(0, [0xFC, 0, 0], 1);
            }
            self.expected = None;
        }
        if !transport.playing || !self.clock() {
            return;
        }
        let jumped = self.expected.is_some_and(|q| (transport.quarters - q).abs() > 0.05);
        if jumped {
            self.send(0, [0xFC, 0, 0], 1);
        }
        if !was.playing || jumped {
            self.start(transport.quarters);
        }
    }

    fn process(&mut self, io: &mut [Vec<f32>], frames: usize) {
        for channel in io.iter_mut() {
            channel.iter_mut().take(frames).for_each(|x| *x = 0.0);
        }
        let t = self.transport;
        if !t.playing || !t.tempo.is_finite() || t.tempo <= 0.0 {
            return;
        }
        let quarters_per_sample = t.tempo / 60.0 / self.sample_rate;
        let end = t.quarters + frames as f64 * quarters_per_sample;
        self.expected = Some(end);
        if !self.clock() {
            return;
        }
        let mut pulse = (t.quarters * CLOCKS - 1e-6).ceil().max(0.0);
        // At most one pulse a sample, whatever the tempo says.
        for _ in 0..frames {
            let at = pulse / CLOCKS;
            if at >= end - 1e-9 {
                break;
            }
            let offset = ((at - t.quarters) / quarters_per_sample).max(0.0) as usize;
            self.send(offset, [0xF8, 0, 0], 1);
            pulse += 1.0;
        }
    }

    fn set_muted(&mut self, muted: bool) {
        if muted && !self.muted {
            self.all_notes_off();
        }
        self.muted = muted;
    }

    fn note_on(&mut self, offset: usize, note: u8, velocity: u8) {
        if let Some(h) = self.held.get_mut(usize::from(note)).filter(|_| !self.muted) {
            *h = true;
            self.channel(offset, [0x90, note, velocity.max(1)]);
        }
    }

    fn note_off(&mut self, offset: usize, note: u8) {
        if let Some(h) = self.held.get_mut(usize::from(note)) {
            *h = false;
            self.channel(offset, [0x80, note, 0]);
        }
    }

    fn midi(&mut self, offset: usize, msg: [u8; 3]) {
        if (0x80..0xF0).contains(&msg[0]) {
            self.channel(offset, msg);
        }
    }

    fn all_notes_off(&mut self) {
        let mut held = std::mem::replace(&mut self.held, [false; 128]);
        for (note, on) in (0u8..).zip(held.iter_mut()) {
            if *on {
                self.channel(0, [0x80, note, 0]);
            }
        }
        // The pedal, then All Notes Off.
        self.channel(0, [0xB0, 64, 0]);
        self.channel(0, [0xB0, 123, 0]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The queue is one for the process, so a test takes only its own port's messages.
    fn sent(port: u32) -> Vec<Vec<u8>> {
        std::iter::from_fn(next).filter(|m| m.port == port).map(|m| m.bytes.get(..usize::from(m.len)).unwrap_or_default().to_vec()).collect()
    }

    #[test]
    fn notes_clock_and_transport_reach_the_queue_on_the_chosen_channel() {
        let port = port_key("test port");
        let mut p = ExternalMidi::default();
        p.prepare(48_000.0, 512, 2);
        for (id, v) in [("port", port as f32), ("channel", 2.0), ("clock", 1.0)] {
            assert!(p.set_param(id, v));
        }
        let mut io = vec![vec![1.0; 512]; 2];
        let playing = Transport { playing: true, tempo: 120.0, quarters: 4.0, ..Transport::default() };
        p.set_transport(&playing);
        p.note_on(10, 60, 100);
        p.process(&mut io, 512);
        assert!(io[0].iter().all(|x| *x == 0.0), "it makes no sound");
        p.set_transport(&Transport { playing: false, ..playing });
        let got = sent(port);
        assert_eq!(got[0], [0xF2, 16, 0], "the position, then Continue");
        assert_eq!(got[1], [0xFB]);
        assert!(got.contains(&vec![0x92, 60, 100]) && got.contains(&vec![0x82, 60, 0]) && got.contains(&vec![0xF8]));
        assert!(got.contains(&vec![0xB2, 123, 0]) && got.contains(&vec![0xFC]));

        p.set_muted(true);
        sent(port);
        p.note_on(0, 61, 100);
        assert!(sent(port).is_empty(), "a muted track strikes nothing");
        p.set_muted(false);

        p.set_offline(true);
        p.note_on(0, 60, 100);
        assert!(sent(port).is_empty(), "a bounce sends nothing");
    }
}
