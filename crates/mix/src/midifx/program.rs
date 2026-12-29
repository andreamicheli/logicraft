//! What the clips of a track play after its chain, worked out ahead of playing.

use super::chain::{Chain, Ev};
use super::play::StripFx;
use super::{ChainConfig, MIDI_FX_KEY};
use crate::region::{Rtp, Shape};
use crate::{ClipContent, Session, Track, TrackId, TrackKind};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

/// The most strikes and releases kept for a track. Playing at the shortest rate for this long takes hours.
const MAX_EVENTS: usize = 2_000_000;

/// The notes sounding are kept at every this many events, so a jump doesn't go through all that came before.
const MARK_EVERY: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Event {
    /// From the session's start.
    pub(crate) tick: i64,
    pub(crate) ev: Ev,
}

/// The notes the clips of a track play after its chain, in time order.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Program {
    events: Vec<Event>,
    /// What sounds before each [`MARK_EVERY`]th event.
    marks: Vec<Vec<Ev>>,
}

/// Follows which pitches sound, with their velocities.
struct Sounding([u8; 128]);

impl Sounding {
    fn hear(&mut self, ev: Ev) {
        if let Some(v) = self.0.get_mut(usize::from(ev.pitch)) {
            *v = ev.velocity;
        }
    }

    fn notes(&self) -> impl Iterator<Item = Ev> + '_ {
        (0..128u8).zip(self.0).filter(|(_, velocity)| *velocity > 0).map(|(pitch, velocity)| Ev { pitch, velocity })
    }
}

impl Program {
    fn of(s: &Session, t: &Track, cfg: &ChainConfig) -> Program {
        let sr = s.sample_rate;
        let rtp = Rtp::of(s, t.id);
        // (tick, whether it is a strike, note): in that order, releases go before the strikes of the same tick.
        let mut notes: Vec<(i64, bool, u8, u8)> = Vec::new();
        let mut end = i64::MIN;
        for clip in t.clips().iter().filter(|c| !c.muted) {
            let ClipContent::Midi { sequence } = &clip.content else { continue };
            let (base, clip_end) = (s.tempo.samples_to_ticks(clip.start, sr), s.tempo.samples_to_ticks(clip.end(), sr));
            end = end.max(clip_end);
            let shape = Shape::new(s, clip, rtp);
            for n in sequence.notes.iter().filter(|n| !soundcraft_midi::is_muted(n)) {
                let n = shape.note(n);
                let on = base.saturating_add(n.start);
                if on < clip_end {
                    notes.push((on, true, n.pitch, n.velocity));
                    notes.push((on.saturating_add(n.length).min(clip_end), false, n.pitch, 0));
                }
            }
        }
        notes.sort_unstable();
        let mut chain = Chain::new(cfg);
        let mut out = Vec::new();
        for (tick, _, pitch, velocity) in notes {
            chain.advance(tick, &mut |tick, ev| push(&mut out, tick, ev));
            chain.input(tick, Ev { pitch, velocity }, &mut |ev| push(&mut out, tick, ev));
            if out.len() >= MAX_EVENTS {
                log::warn!("{}: the MIDI effects make more notes than are played; the rest is left out", t.name);
                end = tick;
                break;
            }
        }
        // A latch goes on to the end of the last clip.
        while out.len() < MAX_EVENTS && chain.next_step() < end {
            let until = chain.next_step().saturating_add(1);
            chain.advance(until, &mut |tick, ev| push(&mut out, tick, ev));
        }
        chain.finish(&mut |tick, ev| push(&mut out, tick, ev));
        Program::with_marks(out)
    }

    fn with_marks(events: Vec<Event>) -> Program {
        let mut sounding = Sounding([0; 128]);
        let mut marks = Vec::with_capacity(events.len() / MARK_EVERY + 1);
        for chunk in events.chunks(MARK_EVERY) {
            marks.push(sounding.notes().collect());
            chunk.iter().for_each(|e| sounding.hear(e.ev));
        }
        Program { events, marks }
    }

    /// The events from `tick` on.
    pub(crate) fn from(&self, tick: i64) -> &[Event] {
        self.events.get(self.place(tick)..).unwrap_or(&[])
    }

    fn place(&self, tick: i64) -> usize {
        self.events.partition_point(|e| e.tick < tick)
    }

    /// What sounds just before the events of `tick`. By pitch, 0: silent.
    pub(crate) fn sounding(&self, tick: i64) -> [u8; 128] {
        let at = self.place(tick);
        let mark = at / MARK_EVERY;
        let mut sounding = Sounding([0; 128]);
        self.marks.get(mark).into_iter().flatten().for_each(|ev| sounding.hear(*ev));
        self.events.get(mark * MARK_EVERY..at).into_iter().flatten().for_each(|e| sounding.hear(e.ev));
        sounding.0
    }
}

fn push(out: &mut Vec<Event>, tick: i64, ev: Ev) {
    out.push(Event { tick, ev });
}

fn plays_midi(t: &Track) -> bool {
    matches!(t.kind, TrackKind::Instrument | TrackKind::Midi) && t.extensions.contains_key(MIDI_FX_KEY)
}

/// The chain `t` plays through, if any.
fn chain_of(t: &Track) -> Option<ChainConfig> {
    if plays_midi(t) { ChainConfig::of(&t.extensions) } else { None }
}

/// The chain of `t` and a number that changes with anything that goes into its [`Program`].
pub(crate) fn fingerprint(s: &Session, t: &Track) -> Option<(ChainConfig, u64)> {
    let cfg = chain_of(t)?;
    let mut h = DefaultHasher::new();
    cfg.hash(&mut h);
    s.sample_rate.as_f64().to_bits().hash(&mut h);
    for e in s.tempo.tempos() {
        (e.tick, e.bpm.to_bits()).hash(&mut h);
    }
    for m in s.tempo.meters() {
        (m.tick, m.numerator, m.denominator).hash(&mut h);
    }
    let rtp = Rtp::of(s, t.id);
    (rtp.velocity, rtp.transpose, rtp.duration.to_bits(), rtp.delay).hash(&mut h);
    for clip in t.clips().iter().filter(|c| !c.muted) {
        let ClipContent::Midi { sequence } = &clip.content else { continue };
        (clip.start, clip.length, sequence.notes.len()).hash(&mut h);
        let r = crate::RegionParams::of(&clip.extensions);
        (r.grid, r.swing, r.strength, r.transpose, r.velocity, r.dynamics, r.gate, r.delay).hash(&mut h);
        for n in &sequence.notes {
            (n.start, n.length, n.pitch, n.velocity, soundcraft_midi::is_muted(n)).hash(&mut h);
        }
    }
    Some((cfg, h.finish()))
}

/// What the strip of `t` plays its chain with. Allocates.
pub(crate) fn make(s: &Session, t: &Track, (cfg, key): (ChainConfig, u64)) -> Box<StripFx> {
    StripFx::new(key, cfg, Arc::new(Program::of(s, t, &cfg)))
}

/// The chains of one session, made ahead for the audio thread ([`crate::MixEngine::swap_midi`]). Afterwards it holds
/// what they replaced.
#[derive(Default)]
pub struct MidiPlan {
    pub(crate) tracks: Vec<(TrackId, Option<Box<StripFx>>)>,
}

/// Makes a [`MidiPlan`] for each session sent to playback, and keeps what stays the same from one to the next.
#[derive(Default)]
pub struct MidiPlans {
    programs: HashMap<TrackId, (u64, Arc<Program>)>,
}

impl MidiPlans {
    pub fn plan(&mut self, s: &Session) -> MidiPlan {
        let mut tracks = Vec::new();
        let mut programs = HashMap::new();
        for t in &s.tracks {
            let Some((cfg, key)) = fingerprint(s, t) else { continue };
            let program = match self.programs.remove(&t.id) {
                Some((had, program)) if had == key => program,
                _ => Arc::new(Program::of(s, t, &cfg)),
            };
            tracks.push((t.id, Some(StripFx::new(key, cfg, Arc::clone(&program)))));
            programs.insert(t.id, (key, program));
        }
        self.programs = programs;
        // Room for those the audio thread takes away.
        tracks.reserve_exact(s.tracks.len());
        MidiPlan { tracks }
    }
}
