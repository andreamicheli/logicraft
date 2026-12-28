//! Side chains: an insert's detector listens to another track, a bus or an input.
//!
//! **Order.** A keyed track runs after its source. Without side chains the mixer works as before. With them the tracks
//! are put in dependency order ([`order`]): those keyed from a bus or an aux, or from a track that is, run with the
//! auxes ([`is_late`]); the others run first. A key that would feed back into its own source is silent.
//!
//! **Time.** A key arrives as late as the plugins behind it make it. Where the key is later than the sound at the
//! insert, the sound waits for it (and the track's latency grows, which delay compensation then evens out); where the
//! sound is later, the key waits. With Delay Compensation off nothing waits. A monitored input never waits.
//!
//! **Taps.** A track source is taken after its inserts, before its fader, so mute and solo leave it alone, as they do a
//! pre-fader send; [`InsertKey::post_fader`] takes it after fader and mute instead. An inactive track gives silence.
//! A source that is gone leaves the plugin listening to itself.
//!
//! Everything a block needs is made in `sync` or ahead of it ([`KeyState`], [`Tap`]); rendering allocates nothing.

use super::parts::Offered;
use super::routing::usual_order;
use super::strip::{DelayLine, PluginSlot, Strip};
use super::{BusBuf, MAX_CHANNELS, routing};
use soundcraft_dsp::biquad::{Biquad, FilterType};
use soundcraft_model::{BusId, Insert, InsertKey, KeySource, Route, Session, Track, TrackId, TrackKind};
use std::collections::{HashMap, HashSet};

/// The side chain settings of `ins` that do something.
pub fn key_of(ins: &Insert) -> Option<&InsertKey> {
    ins.sidechain.as_ref().filter(|k| !k.is_empty())
}

/// The source `ins` listens to, when it still exists.
pub fn source_of<'a>(s: &Session, ins: &'a Insert) -> Option<&'a KeySource> {
    key_of(ins).and_then(|k| k.source.as_ref()).filter(|src| source_exists(s, src))
}

/// Whether the source is still part of the session.
pub fn source_exists(s: &Session, src: &KeySource) -> bool {
    match src {
        KeySource::Track(id) => s.track(*id).is_some_and(|t| !matches!(t.kind, TrackKind::Master | TrackKind::Vca)),
        KeySource::Bus(id) => s.bus(*id).is_some(),
        KeySource::Input(name) => !name.trim().is_empty(),
    }
}

fn inserts(t: &Track) -> impl Iterator<Item = &Insert> {
    t.mixer.inserts.iter().flatten()
}

/// Whether any insert of the session listens to another signal.
pub(crate) fn has_sources(s: &Session) -> bool {
    s.tracks.iter().flat_map(inserts).any(|i| source_of(s, i).is_some())
}

/// The tracks that write bus `bus` by their output or a send.
pub(crate) fn bus_writers(s: &Session, bus: BusId) -> impl Iterator<Item = &Track> {
    let route = Route::Bus(bus);
    s.tracks.iter().filter(move |t| {
        !matches!(t.kind, TrackKind::Master | TrackKind::Vca)
            && (t.mixer.output == route || t.mixer.sends.iter().flatten().any(|x| x.target == route))
    })
}

/// Whether the sound of `from` reaches `to`, by routing into an aux or by a side chain, over any number of steps.
fn reaches(s: &Session, from: TrackId, to: TrackId) -> bool {
    let mut seen = HashSet::new();
    let mut next = vec![from];
    while let Some(id) = next.pop() {
        let Some(t) = s.track(id) else { continue };
        let written: Vec<BusId> = std::iter::once(&t.mixer.output)
            .chain(t.mixer.sends.iter().flatten().map(|x| &x.target))
            .filter_map(|r| if let Route::Bus(b) = r { Some(*b) } else { None })
            .collect();
        for u in s.tracks.iter().filter(|u| u.kind != TrackKind::Vca && u.id != id) {
            let aux_reads = routing::reads_bus(u) && matches!(&u.mixer.input, Route::Bus(b) if written.contains(b));
            let keyed = inserts(u).any(|i| match source_of(s, i) {
                Some(KeySource::Track(src)) => *src == id,
                Some(KeySource::Bus(b)) => written.contains(b),
                _ => false,
            });
            if (aux_reads || keyed) && seen.insert(u.id) {
                if u.id == to {
                    return true;
                }
                next.push(u.id);
            }
        }
    }
    false
}

/// Whether keying an insert of `target` from `source` would make the sound feed back into itself.
pub fn would_loop(s: &Session, target: TrackId, source: &KeySource) -> bool {
    match source {
        KeySource::Track(src) => *src == target || reaches(s, target, *src),
        KeySource::Bus(bus) => bus_writers(s, *bus).any(|w| w.id == target || reaches(s, target, w.id)),
        KeySource::Input(_) => false,
    }
}

/// The tracks `t` must run after.
fn needs(s: &Session, t: &Track) -> Vec<TrackId> {
    let mut out = Vec::new();
    if routing::reads_bus(t)
        && let Route::Bus(b) = &t.mixer.input
    {
        out.extend(bus_writers(s, *b).map(|w| w.id));
    }
    for i in inserts(t) {
        match source_of(s, i) {
            Some(KeySource::Track(src)) => out.push(*src),
            Some(KeySource::Bus(b)) => out.extend(bus_writers(s, *b).map(|w| w.id)),
            _ => {}
        }
    }
    out.retain(|id| *id != t.id);
    out
}

/// Whether `t` runs with the auxes: it is one, or its key comes from a bus or from a track that runs there.
pub(crate) fn is_late(s: &Session, t: &Track) -> bool {
    fn late(s: &Session, t: &Track, depth: u8) -> bool {
        if matches!(t.kind, TrackKind::Aux | TrackKind::Folder) {
            return true;
        }
        if t.kind == TrackKind::Master {
            return false;
        }
        inserts(t).any(|i| match key_of(i).and_then(|k| k.source.as_ref()) {
            Some(KeySource::Bus(b)) => s.bus(*b).is_some(),
            Some(KeySource::Track(id)) => *id != t.id && (depth == 0 || s.track(*id).is_some_and(|u| late(s, u, depth - 1))),
            _ => false,
        })
    }
    late(s, t, 16)
}

/// Every track (masters and VCAs last) in an order in which each comes after what it listens to or reads: the early
/// ones, then those that run with the auxes. In a loop, the order of the tracks in it is the usual one.
pub(crate) fn order(s: &Session) -> Vec<usize> {
    let base = usual_order(s);
    let at: HashMap<TrackId, usize> = s.tracks.iter().enumerate().map(|(i, t)| (t.id, i)).collect();
    let runs = |i: usize| s.tracks.get(i).is_some_and(|t| !matches!(t.kind, TrackKind::Master | TrackKind::Vca));
    let deps: Vec<Vec<usize>> =
        s.tracks.iter().map(|t| needs(s, t).iter().filter_map(|id| at.get(id).copied()).filter(|&j| runs(j)).collect()).collect();
    // Depth first, without recursion: a track goes out once everything before it has.
    let mut state = vec![0u8; s.tracks.len()];
    let mut out = Vec::with_capacity(base.len());
    let mut stack: Vec<(usize, usize)> = Vec::new();
    for &root in base.iter().filter(|&&i| runs(i)) {
        if state.get(root) != Some(&0) {
            continue;
        }
        stack.push((root, 0));
        if let Some(x) = state.get_mut(root) {
            *x = 1;
        }
        while let Some(&(i, next)) = stack.last() {
            if let Some(&j) = deps.get(i).and_then(|d| d.get(next)) {
                if let Some(top) = stack.last_mut() {
                    top.1 += 1;
                }
                if state.get(j) == Some(&0) {
                    if let Some(x) = state.get_mut(j) {
                        *x = 1;
                    }
                    stack.push((j, 0));
                }
            } else {
                stack.pop();
                out.push(i);
            }
        }
    }
    let late = |i: &usize| s.tracks.get(*i).is_some_and(|t| is_late(s, t));
    let (mut early, behind): (Vec<usize>, Vec<usize>) = out.into_iter().partition(|i| !late(i));
    early.extend(behind);
    early.extend(base.into_iter().filter(|&i| !runs(i)));
    early
}

/// What one keyed insert keeps: its key, the delays that line key and sound up, and the key filters.
pub(crate) struct KeyState {
    /// The key of this block, as many channels as the strip.
    pub(crate) buf: Vec<Vec<f32>>,
    /// A step's worth of `buf`, for a plugin run in steps under automation.
    pub(crate) steps: Vec<Vec<f32>>,
    /// Holds the key back where the sound is later than it.
    delay: DelayLine,
    /// Holds the sound back where the key is later than it.
    pub(crate) wait: DelayLine,
    /// Lines Listen up with the latency the plugin reports.
    listen: DelayLine,
    hpf: [Biquad; MAX_CHANNELS],
    lpf: [Biquad; MAX_CHANNELS],
    /// The filter corners `hpf` and `lpf` are set to.
    set: (Option<u32>, Option<u32>),
}

impl KeyState {
    pub(crate) fn new(ch: usize, max_block: usize) -> Box<Self> {
        let mut s = Box::new(KeyState {
            buf: vec![vec![0.0; max_block]; ch],
            steps: super::param_steps::room(ch),
            delay: DelayLine::default(),
            wait: DelayLine::default(),
            listen: DelayLine::default(),
            hpf: [Biquad::default(); MAX_CHANNELS],
            lpf: [Biquad::default(); MAX_CHANNELS],
            set: (None, None),
        });
        s.delay.reserve(ch);
        s.wait.reserve(ch);
        s.listen.reserve(ch);
        s
    }

    pub(crate) fn fits(&self, ch: usize, max_block: usize) -> bool {
        self.buf.len() == ch && self.buf.first().map_or(0, Vec::len) == max_block
    }

    /// Forgets what it holds of the sound.
    pub(crate) fn reset(&mut self) {
        self.delay.clear();
        self.wait.clear();
        self.listen.clear();
        self.hpf.iter_mut().for_each(Biquad::reset);
        self.lpf.iter_mut().for_each(Biquad::reset);
    }

    /// Fills the key from `source` (silent when `None`), mapped to the strip's channels.
    pub(crate) fn fill(&mut self, source: Option<&[Vec<f32>]>, frames: usize) {
        let ch = self.buf.len();
        for (c, dst) in self.buf.iter_mut().enumerate() {
            let Some(dst) = dst.get_mut(..frames) else { continue };
            let Some(source) = source.filter(|s| !s.is_empty()) else {
                dst.fill(0.0);
                continue;
            };
            let n = source.len();
            if ch == 1 && n >= 2 {
                let (l, r) = (source.first(), source.get(1));
                for (i, x) in dst.iter_mut().enumerate() {
                    *x = 0.5 * (l.and_then(|v| v.get(i)).copied().unwrap_or(0.0) + r.and_then(|v| v.get(i)).copied().unwrap_or(0.0));
                }
            } else {
                let from = source.get(c % n);
                for (i, x) in dst.iter_mut().enumerate() {
                    *x = from.and_then(|v| v.get(i)).copied().unwrap_or(0.0);
                }
            }
        }
    }

    /// Holds the key back by `samples`, then filters it.
    pub(crate) fn shape(&mut self, cfg: &InsertKey, samples: usize, sample_rate: f32, frames: usize) {
        self.delay.set(samples, self.buf.len());
        self.delay.process(&mut self.buf, frames);
        let corner = |hz: Option<f32>| hz.filter(|v| v.is_finite()).map(|v| v.clamp(10.0, 22_000.0));
        let (hpf, lpf) = (corner(cfg.hpf_hz), corner(cfg.lpf_hz));
        let want = (hpf.map(f32::to_bits), lpf.map(f32::to_bits));
        if want != self.set {
            self.set = want;
            let q = std::f32::consts::FRAC_1_SQRT_2;
            for (f, hz, kind) in [(&mut self.hpf, hpf, FilterType::HighPass), (&mut self.lpf, lpf, FilterType::LowPass)] {
                if let Some(hz) = hz {
                    f.iter_mut().for_each(|b| b.set(kind, hz, q, 0.0, sample_rate));
                }
            }
        }
        for (c, dst) in self.buf.iter_mut().enumerate() {
            let Some(dst) = dst.get_mut(..frames) else { continue };
            for (f, on) in [(self.hpf.get_mut(c), hpf), (self.lpf.get_mut(c), lpf)] {
                if let (Some(f), true) = (f, on.is_some()) {
                    f.process_block(dst);
                }
            }
        }
    }

    /// Puts the key, held back by the plugin's `latency`, in place of the sound.
    pub(crate) fn listen(&mut self, out: &mut [Vec<f32>], latency: usize, frames: usize) {
        for (o, k) in out.iter_mut().zip(&self.buf) {
            if let (Some(o), Some(k)) = (o.get_mut(..frames), k.get(..frames)) {
                o.copy_from_slice(k);
            }
        }
        self.listen.set(latency, out.len());
        self.listen.process(out, frames);
    }
}

/// A source track's sound, copied out for those keyed from it.
pub(crate) struct Tap {
    pub(crate) pre: Vec<Vec<f32>>,
    pub(crate) post: Vec<Vec<f32>>,
    /// Channels of the last copy.
    pub(crate) channels: usize,
    /// How late its sound is.
    pub(crate) age: usize,
    /// The block that wrote it ([`Keys::block`]): an older copy is silence.
    stamp: u64,
}

impl Tap {
    pub(crate) fn new(max_block: usize) -> Self {
        let room = || (0..MAX_CHANNELS).map(|_| vec![0.0; max_block]).collect();
        Tap { pre: room(), post: room(), channels: 0, age: 0, stamp: 0 }
    }
}

/// The engine's taps and what a keyed insert hears from them in this block.
#[derive(Default)]
pub(crate) struct Keys {
    pub(crate) taps: HashMap<TrackId, Tap>,
    /// Counts the blocks, to tell this block's copies from older ones.
    pub(crate) block: u64,
    /// The age of the sound on a bus, and on one an aux returns onto.
    pub(crate) bus_age: usize,
    pub(crate) returned_age: usize,
}

impl Keys {
    /// Copies the pre-fader sound of a source track, when it is one.
    pub(crate) fn publish(&mut self, id: TrackId, sound: &[Vec<f32>], age: usize, post_fader: bool, frames: usize) {
        let Some(tap) = self.taps.get_mut(&id) else { return };
        let into = if post_fader { &mut tap.post } else { &mut tap.pre };
        for (d, s) in into.iter_mut().zip(sound) {
            if let (Some(d), Some(s)) = (d.get_mut(..frames), s.get(..frames)) {
                d.copy_from_slice(s);
            }
        }
        tap.channels = sound.len().min(MAX_CHANNELS);
        tap.age = age;
        tap.stamp = self.block;
    }

    /// Notes how late a source will be, before it has played, for the latencies worked out ahead.
    pub(crate) fn expect(&mut self, id: TrackId, age: usize) {
        if let Some(tap) = self.taps.get_mut(&id) {
            tap.age = age;
        }
    }
}

/// Where the block of a keyed strip gets its keys from.
#[derive(Clone, Copy)]
pub(crate) struct Feeds<'a> {
    pub(crate) keys: &'a Keys,
    pub(crate) busses: &'a HashMap<BusId, BusBuf>,
    pub(crate) input: &'a [Vec<f32>],
    /// Which buses an aux returns onto.
    pub(crate) returned: &'a [BusId],
}

impl<'a> Feeds<'a> {
    /// How late the sound of `source` is.
    pub(crate) fn age(&self, source: &KeySource) -> usize {
        match source {
            KeySource::Track(id) => self.keys.taps.get(id).map_or(0, |t| t.age),
            KeySource::Bus(b) if self.returned.contains(b) => self.keys.returned_age,
            KeySource::Bus(_) => self.keys.bus_age,
            KeySource::Input(_) => 0,
        }
    }

    /// The sound of `source` in this block; `None` when there is none.
    pub(crate) fn sound(&self, source: &KeySource, post_fader: bool) -> Option<&'a [Vec<f32>]> {
        match source {
            KeySource::Track(id) => {
                let tap = self.keys.taps.get(id).filter(|t| t.stamp == self.keys.block)?;
                let sound = if post_fader { &tap.post } else { &tap.pre };
                sound.get(..tap.channels)
            }
            KeySource::Bus(b) => self.busses.get(b).map(|b| b.buf.as_slice()),
            KeySource::Input(name) => {
                let first = routing::input_channel(name)?;
                let wide = if name.contains('-') { 2 } else { 1 };
                self.input.get(first..first.saturating_add(wide).min(self.input.len())).filter(|x| !x.is_empty())
            }
        }
    }
}

/// How much later the sound at insert `ins` of a strip must be for its key to reach it: the wait it needs.
pub(crate) fn wait_for(feeds: &Feeds<'_>, s: &Session, ins: &Insert, slot: &PluginSlot, sound_age: usize) -> usize {
    match source_of(s, ins) {
        Some(src) if slot.plugin.accepts_key() => feeds.age(src).saturating_sub(sound_age),
        _ => 0,
    }
}

/// Sizes the strip's key states to its keyed inserts; true when any had to be made here.
pub(crate) fn fit(strip: &mut Strip, t: &Track, ch: usize, max_block: usize, mut offered: impl FnMut(usize) -> Option<Box<KeyState>>) -> bool {
    let mut made = t.mixer.inserts.len() > strip.keys.capacity();
    strip.keys.resize_with(t.mixer.inserts.len(), || None);
    for (i, (state, ins)) in strip.keys.iter_mut().zip(&t.mixer.inserts).enumerate() {
        if ins.as_ref().and_then(key_of).is_none() {
            continue;
        }
        if state.as_ref().is_some_and(|k| k.fits(ch, max_block)) {
            continue;
        }
        *state = Some(offered(i).filter(|k| k.fits(ch, max_block)).unwrap_or_else(|| {
            made = true;
            KeyState::new(ch, max_block)
        }));
    }
    made
}

/// The buses `of` tracks take a key from or, as auxes, read.
pub(crate) fn key_buses(s: &Session, of: impl Fn(&Track) -> bool) -> HashSet<BusId> {
    let mut out = HashSet::new();
    for t in s.tracks.iter().filter(|t| of(t)) {
        if routing::reads_bus(t)
            && let Route::Bus(b) = &t.mixer.input
        {
            out.insert(*b);
        }
        out.extend(inserts(t).filter_map(|i| if let Some(KeySource::Bus(b)) = source_of(s, i) { Some(*b) } else { None }));
    }
    out
}

/// The tracks that must keep playing for the keys of `heard` to sound as in the whole mix: the sources, what writes a
/// key bus, and what they in turn listen to.
pub fn key_sources(s: &Session, heard: impl Fn(&Track) -> bool) -> HashSet<TrackId> {
    let mut out = HashSet::new();
    let mut next: Vec<TrackId> = s.tracks.iter().filter(|t| heard(t)).map(|t| t.id).collect();
    while let Some(id) = next.pop() {
        let Some(t) = s.track(id) else { continue };
        for i in inserts(t) {
            let sources: Vec<TrackId> = match source_of(s, i) {
                Some(KeySource::Track(src)) => vec![*src],
                Some(KeySource::Bus(b)) => bus_writers(s, *b).map(|w| w.id).collect(),
                _ => Vec::new(),
            };
            for src in sources {
                if out.insert(src) {
                    next.push(src);
                }
            }
        }
        // An aux behind a source brings the tracks that feed it.
        if out.contains(&id)
            && routing::reads_bus(t)
            && let Route::Bus(b) = &t.mixer.input
        {
            for w in bus_writers(s, *b) {
                if out.insert(w.id) {
                    next.push(w.id);
                }
            }
        }
    }
    out
}

/// Where a keyed insert runs: what [`run_insert`] needs beside the plugin.
pub(crate) struct InsertRun<'a> {
    pub(crate) session: &'a Session,
    pub(crate) feeds: Option<Feeds<'a>>,
    pub(crate) sample_rate: f32,
    /// The sound here is a monitored input, which never waits.
    pub(crate) monitored: bool,
}

impl InsertRun<'_> {
    /// How long the sound must wait at this insert for its key, and nothing for one without a key.
    pub(crate) fn wait(&self, ins: &Insert, slot: &PluginSlot, sound_age: usize) -> usize {
        match &self.feeds {
            Some(feeds) if self.session.edit.delay_compensation && !self.monitored => wait_for(feeds, self.session, ins, slot, sound_age),
            _ => 0,
        }
    }

    /// Readies `state` for the block: the sound in `buf` waits `wait` samples, and the key lines up with it at
    /// `sound_age` plus that. Returns the key to hand the plugin, if the insert has one.
    pub(crate) fn key<'k>(
        &self,
        ins: &Insert,
        slot: &PluginSlot,
        state: &'k mut Option<Box<KeyState>>,
        buf: &mut [Vec<f32>],
        (wait, sound_age, frames): (usize, usize, usize),
    ) -> Option<&'k mut KeyState> {
        let cfg = key_of(ins).filter(|_| slot.plugin.accepts_key())?;
        let state = state.as_deref_mut().filter(|k| k.buf.len() == buf.len())?;
        state.wait.set(wait, buf.len());
        state.wait.process(buf, frames);
        let source = source_of(self.session, ins);
        match (source, &self.feeds) {
            (Some(src), Some(feeds)) => {
                state.fill(feeds.sound(src, cfg.post_fader), frames);
                let late = if self.session.edit.delay_compensation { (sound_age + wait).saturating_sub(feeds.age(src)) } else { 0 };
                state.shape(cfg, late, self.sample_rate, frames);
            }
            (Some(_), None) => {
                state.fill(None, frames);
                state.shape(cfg, 0, self.sample_rate, frames);
            }
            // No source: the plugin's own input, through the key filters.
            (None, _) => {
                state.fill(Some(buf), frames);
                state.shape(cfg, 0, self.sample_rate, frames);
            }
        }
        Some(state)
    }
}

/// Fits the strips' side chains to the session and makes the taps of the tracks they listen to. Allocates.
pub(crate) fn sync(s: &Session, strips: &mut std::collections::HashMap<TrackId, Strip>, keys: &mut Keys, offered: &mut Offered, mb: usize) {
    for strip in strips.values_mut() {
        strip.tapped = false;
    }
    for t in &s.tracks {
        let Some(strip) = strips.get_mut(&t.id) else { continue };
        let ch = strip.buf.len();
        if fit(strip, t, ch, mb, |i| offered.key(t.id, i)) {
            offered.made_here();
        }
    }
    for ins in s.tracks.iter().flat_map(|t| t.mixer.inserts.iter().flatten()) {
        let Some(KeySource::Track(src)) = source_of(s, ins) else { continue };
        let Some(source) = strips.get_mut(src) else { continue };
        source.tapped = true;
        if !keys.taps.contains_key(src) {
            let tap = offered.tap(*src).unwrap_or_else(|| {
                offered.made_here();
                Tap::new(mb)
            });
            keys.taps.insert(*src, tap);
        }
    }
}
