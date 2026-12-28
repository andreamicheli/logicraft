//! Warp: audio regions whose time follows the song's bars, with markers that say where moments of the audio go.
//!
//! A region on a track with Warp on keeps under [`KEY`] what it plays: the source file, the tempo that file had when it
//! came in, and the markers. [`follow`] runs after every edit, in the same undo step. Where that data calls for another
//! timing than the file has, the region plays a rendered file; where it doesn't, the source itself. Either way the
//! region is an ordinary audio clip to everything that draws, streams, plays and bounces it.
//!
//! Positions in the source are in samples of the file. Local ticks count from the source's first sample.

mod clock;
mod follow;
mod render;
mod samplers;
mod stock;

pub use clock::Clock;
pub(crate) use follow::follow;
pub(crate) use samplers::{RATIOS, follow_samplers};
pub(crate) use stock::{Made, Stock, Task};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use soundcraft_dsp::tune::Note;
use soundcraft_dsp::warp::{Algorithm, Pin, WarpMap};
use soundcraft_mix::RegionParams;
use soundcraft_model::{Clip, ClipContent, Session, SourceId, Track};
use soundcraft_time::Samples;

/// On a clip: its [`WarpClip`].
pub const KEY: &str = "warp.region";
/// On a track with Warp on: `{algorithm}`.
pub const TRACK_KEY: &str = "warp.track";
/// On the session: the transients of each warped source, by its number.
pub const TRANSIENTS_KEY: &str = "warp.transients";

/// A place in the source and the local tick it plays at.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Marker {
    pub src: f64,
    pub tick: f64,
}

/// What a warped region remembers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WarpClip {
    pub source: u64,
    /// The length of the source, to know it again.
    pub frames: u64,
    /// The region plays as recorded, on a track with Warp on too.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub off: bool,
    /// The bars as they ran along the file when it came in: straight lines from point to point, from its start to its end.
    pub base: Vec<Marker>,
    /// Placed by hand.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub markers: Vec<Marker>,
    /// Where the region began and ended when a marker was last placed: they hold.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ends: Vec<Marker>,
    /// How many times longer the region was made than it came in ([`crate::arrange::stretch`]). `base` and the markers
    /// have it in them.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub stretched: f64,
    /// The notes that Tune changed ([`crate::tune`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<Note>,
    /// The part of the source the region shows, for as long as it is where this says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<Place>,
    /// The file the region plays in place of the source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub render: Option<Rendered>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub offset: Samples,
    pub length: Samples,
    /// First and last place in the source.
    pub from: f64,
    pub to: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rendered {
    pub source: u64,
    pub algorithm: Algorithm,
    /// Stands for the transients it was made with.
    pub attacks: u64,
    /// Stands for the notes Tune changed in it; 0: none.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub notes: u64,
    /// Places in the source and the sample of the rendered file they play at.
    pub map: Vec<(f64, f64)>,
}

const fn one() -> f64 {
    1.0
}

fn is_one(v: &f64) -> bool {
    *v == 1.0
}

fn is_zero(v: &u64) -> bool {
    *v == 0
}

impl WarpClip {
    pub fn read(c: &Clip) -> Option<WarpClip> {
        if !c.is_audio() {
            return None;
        }
        let w = WarpClip::deserialize(c.extensions.get(KEY)?).ok()?;
        let sound = |m: &[Marker]| m.iter().all(|m| m.src.is_finite() && m.tick.is_finite());
        (w.base.len() >= 2
            && sound(&w.base)
            && sound(&w.markers)
            && sound(&w.ends)
            && w.notes.iter().all(Note::sound)
            && w.stretched.is_finite()
            && w.stretched > 0.0)
            .then_some(w)
    }

    pub fn write(&self, c: &mut Clip) {
        if let Ok(v) = serde_json::to_value(self) {
            c.extensions.insert(KEY.into(), v);
        }
    }

    /// What clip `c` of `s` remembers, unless its audio was replaced since or the source is gone, or it [`in_folder`].
    pub fn of(s: &Session, c: &Clip) -> Option<WarpClip> {
        if in_folder(c) {
            return None;
        }
        let w = Self::read(c)?;
        let ClipContent::Audio { source, .. } = c.content else { return None };
        let own = source.0 == w.source || w.render.as_ref().is_some_and(|r| r.source == source.0);
        (own && s.source(SourceId(w.source)).is_some_and(|src| src.frames == w.frames)).then_some(w)
    }

    /// What `c` remembers, or what it would when Warp comes on for it.
    pub fn of_or_new(s: &Session, c: &Clip) -> Option<WarpClip> {
        Self::of(s, c).or_else(|| Self::new(s, c, &Clock::of(s, c)))
    }

    /// The same for a region whose whole file has `ticks` at its own tempo.
    pub(crate) fn even(s: &Session, c: &Clip, ticks: f64) -> Option<WarpClip> {
        let mut w = Self::new(s, c, &Clock::new(s))?;
        w.base = vec![Marker { src: 0.0, tick: 0.0 }, Marker { src: w.frames as f64, tick: ticks }];
        Some(w)
    }

    /// A region that plays `c`'s source as it is, along the bars of `clock`.
    pub(crate) fn new(s: &Session, c: &Clip, clock: &Clock) -> Option<WarpClip> {
        let ClipContent::Audio { source, offset } = c.content else { return None };
        let frames = s.source(source)?.frames;
        if in_folder(c) || frames < 2 || (c.stretch - 1.0).abs() > 1e-9 {
            return None;
        }
        // Where the file's first sample is, and the song's ticks from there.
        let zero = c.start.saturating_sub(offset) as f64;
        let from = clock.tick_at(zero);
        let end = frames as f64;
        let point = |src: f64| Marker { src, tick: clock.tick_at(zero + src) - from };
        let turns = clock.changes().map(|(_, at)| at - zero).filter(|src| *src > 0.0 && *src < end);
        let base = std::iter::once(0.0).chain(turns).chain(std::iter::once(end)).map(point).collect();
        Some(WarpClip {
            source: source.0,
            frames,
            off: false,
            base,
            markers: Vec::new(),
            ends: Vec::new(),
            stretched: 1.0,
            notes: Vec::new(),
            place: None,
            render: None,
        })
    }

    /// The local tick of each place in the source.
    pub fn ticks(&self) -> Ticks {
        let base = WarpMap::between(self.base.iter().map(|m| Pin { src: m.src, out: m.tick }));
        let mut pins: Vec<Pin> = self.markers.iter().map(|m| Pin { src: base.out_at(m.src), out: m.tick }).collect();
        pins.extend(self.ends.iter().map(|m| Pin { src: base.out_at(m.src), out: m.tick }));
        Ticks { base, warp: WarpMap::new(pins) }
    }

    /// Has what is at `src` play at the time `to`, or as near to it as the audio on both sides allows; gives that time.
    /// `l` is how the region lies now. With `neighbours`, the transients of the source, those next to it get markers
    /// where they are.
    pub fn place_marker(&mut self, l: &Layout, src: f64, to: f64, neighbours: Option<&[usize]>) -> Result<f64, String> {
        self.hold_ends(l);
        let near = |a: f64, b: f64| (a - b).abs() < 1.0;
        self.markers.retain(|m| !near(m.src, src));
        if let Some(transients) = neighbours {
            let inside = transients.iter().map(|t| *t as f64).filter(|t| *t > l.from + 1.0 && *t < l.to - 1.0 && !near(*t, src));
            let (before, after): (Vec<f64>, Vec<f64>) = inside.partition(|t| *t < src);
            for t in before.last().into_iter().chain(after.first()) {
                if !self.markers.iter().any(|m| near(m.src, *t)) {
                    self.markers.push(Marker { src: *t, tick: l.quantized_tick(*t) });
                }
            }
        }
        let held = || self.markers.iter().chain(&self.ends);
        let before = held().filter(|m| m.src < src).max_by(|a, b| a.src.total_cmp(&b.src)).copied();
        let after = held().filter(|m| m.src > src).min_by(|a, b| a.src.total_cmp(&b.src)).copied();
        let base = &l.ticks.base;
        let length = |a: f64, b: f64| base.out_at(b) - base.out_at(a);
        let (mut lo, mut hi) = (f64::NEG_INFINITY, f64::INFINITY);
        if let Some(b) = before {
            let len = length(b.src, src);
            (lo, hi) = (b.tick + len * STRETCH.0, b.tick + len * STRETCH.1);
        }
        if let Some(a) = after {
            let len = length(src, a.src);
            (lo, hi) = (lo.max(a.tick - len * STRETCH.1), hi.min(a.tick - len * STRETCH.0));
        }
        if lo > hi {
            return Err("there is no room for a marker there".into());
        }
        let tick = l.local(to).clamp(lo, hi);
        self.markers.push(Marker { src, tick });
        self.markers.sort_by(|a, b| a.src.total_cmp(&b.src));
        Ok(l.clock.sample_at(tick + l.zero))
    }

    /// Has all of it play `ratio` times as long as it does.
    pub fn stretch(&mut self, ratio: f64) {
        self.stretched *= ratio;
        self.base.iter_mut().chain(&mut self.markers).chain(&mut self.ends).for_each(|m| m.tick *= ratio);
    }

    pub fn remove_marker(&mut self, l: &Layout, src: f64) {
        self.markers.retain(|m| m.src != src);
        if self.markers.is_empty() {
            self.ends.clear();
        } else {
            self.hold_ends(l);
        }
    }

    /// The region begins and ends with what it does now, whatever happens to the markers.
    fn hold_ends(&mut self, l: &Layout) {
        self.ends = [l.from, l.to].map(|src| Marker { src, tick: l.ticks.of(src) }).to_vec();
    }

    fn plays_render(&self, c: &Clip) -> bool {
        self.render.as_ref().is_some_and(|r| c.source() == Some(SourceId(r.source)))
    }

    /// The part of the source that clip `c` shows.
    pub fn shown(&self, c: &Clip) -> (f64, f64) {
        let ClipContent::Audio { source, offset } = c.content else { return (0.0, 0.0) };
        let end = offset.saturating_add(c.length);
        let rendered = self.render.as_ref().filter(|r| r.source == source.0).map(|r| r.map());
        let at = |x: Samples| rendered.as_ref().map_or(x as f64, |m| m.src_at(x as f64));
        let known = self.place.as_ref();
        let from = known.filter(|p| p.offset == offset).map_or_else(|| at(offset), |p| p.from);
        let to = known.filter(|p| p.offset.saturating_add(p.length) == end).map_or_else(|| at(end), |p| p.to);
        (from, to.max(from + 1.0))
    }
}

impl Rendered {
    pub fn map(&self) -> WarpMap {
        WarpMap::new(self.map.iter().map(|(src, out)| Pin { src: *src, out: *out }))
    }
}

/// The two steps from a place in the source to its local tick: the bars the file came in with, then the markers.
pub struct Ticks {
    base: WarpMap,
    warp: WarpMap,
}

impl Ticks {
    pub fn of(&self, src: f64) -> f64 {
        self.warp.out_at(self.base.out_at(src))
    }

    pub fn src(&self, tick: f64) -> f64 {
        self.base.src_at(self.warp.src_at(tick))
    }

    /// The places where the speed may change.
    fn turns(&self) -> impl Iterator<Item = f64> + '_ {
        self.base.pins().iter().map(|p| p.src).chain(self.warp.pins().iter().map(|p| self.base.src_at(p.src)))
    }
}

/// Whether `c` is a part of a take folder. Its place is that of the takes, which play at the speed they were recorded
/// with, so Warp and Tune leave it alone until the folder is flattened.
pub fn in_folder(c: &Clip) -> bool {
    c.extensions.contains_key(crate::takes::PART_KEY)
}

pub(crate) fn why_not_in_folder(c: &Clip) -> String {
    format!("“{}” is part of a take folder; flatten the folder to use Warp or Tune on it", c.name)
}

/// The files a clip needs: the one it plays and, when that was rendered, the one it was rendered from.
pub fn sources(c: &Clip) -> impl Iterator<Item = SourceId> + use<> {
    let original = WarpClip::read(c).map(|w| SourceId(w.source));
    c.source().into_iter().chain(original.filter(|o| c.source() != Some(*o)))
}

/// Gives the files that a clip's data names the numbers they have in another session.
pub(crate) fn renumber(c: &mut Clip, new: impl Fn(SourceId) -> Option<SourceId>) {
    let Some(mut w) = WarpClip::read(c) else { return };
    let Some(source) = new(SourceId(w.source)) else {
        c.extensions.remove(KEY);
        return;
    };
    w.source = source.0;
    w.render = w.render.and_then(|r| Some(Rendered { source: new(SourceId(r.source))?.0, ..r }));
    w.write(c);
}

/// Has `c` play the file `new` in place of `old`: the same audio, changed, from sample `cut` of `old` on.
pub(crate) fn exchange(c: &mut Clip, old: SourceId, new: SourceId, frames: u64, cut: i64) {
    if let ClipContent::Audio { source, offset } = &mut c.content
        && *source == old
    {
        *source = new;
        *offset -= cut;
    }
    let Some(mut w) = WarpClip::read(c).filter(|w| w.source == old.0) else { return };
    (w.source, w.frames) = (new.0, frames);
    let cut = cut as f64;
    w.base.iter_mut().chain(&mut w.markers).chain(&mut w.ends).for_each(|m| m.src -= cut);
    for n in &mut w.notes {
        (n.from, n.to) = (n.from - cut, n.to - cut);
    }
    if let Some(p) = &mut w.place {
        (p.from, p.to) = (p.from - cut, p.to - cut);
        p.offset -= if w.render.is_none() { cut as Samples } else { 0 };
    }
    if let Some(r) = &mut w.render {
        r.map.iter_mut().for_each(|m| m.0 -= cut);
        // No transients stand for this: it is rendered anew.
        r.attacks = u64::MAX;
    }
    w.write(c);
}

/// The algorithm of a track with Warp on.
pub fn algorithm(t: &Track) -> Option<Algorithm> {
    let v = t.extensions.get(TRACK_KEY)?;
    Some(v.get("algorithm").and_then(Value::as_str).and_then(Algorithm::from_id).unwrap_or_default())
}

/// The algorithm `c`, which `t` has, is warped with. A cell of the Clip Grid can follow the tempo on a track without Warp,
/// and not follow it on one with it.
pub fn algorithm_of(t: &Track, c: &Clip) -> Option<Algorithm> {
    match soundcraft_mix::Cell::of(&c.extensions).and_then(|cell| cell.follow) {
        Some(true) => Some(algorithm(t).unwrap_or_default()),
        Some(false) => None,
        None => algorithm(t),
    }
}

/// Has a region made from warped audio keep the sound it has on `t`, where nothing would warp it.
pub(crate) fn settle_on(t: &Track, c: &mut Clip) {
    if algorithm_of(t, c).is_none() {
        c.extensions.remove(KEY);
    }
}

/// The transients kept for a source, ascending; `None` when it was never looked at.
pub fn transients(s: &Session, source: u64) -> Option<Vec<usize>> {
    let list = s.extensions.get(TRANSIENTS_KEY)?.get(source.to_string())?.as_array()?;
    Some(list.iter().filter_map(Value::as_u64).filter_map(|v| usize::try_from(v).ok()).collect())
}

/// Keeps `list` for a source, sorted; `None` forgets it.
pub fn set_transients(s: &mut Session, source: u64, list: Option<Vec<usize>>) {
    let mut all = s.extensions.get(TRANSIENTS_KEY).and_then(Value::as_object).cloned().unwrap_or_default();
    match list {
        Some(mut list) => {
            list.sort_unstable();
            list.dedup();
            all.insert(source.to_string(), list.into());
        }
        None => {
            all.remove(&source.to_string());
        }
    }
    if all.is_empty() {
        s.extensions.remove(TRANSIENTS_KEY);
    } else {
        s.extensions.insert(TRANSIENTS_KEY.into(), Value::Object(all));
    }
}

/// A region with Warp on: what it remembers, how it lies, and the transients of its source.
pub struct Warped {
    pub algorithm: Algorithm,
    pub data: WarpClip,
    pub layout: Layout,
    pub transients: Vec<usize>,
}

impl Warped {
    /// `None` when Warp is off for the clip or its track, or it can't be warped.
    pub fn of(s: &Session, t: &Track, c: &Clip) -> Option<Warped> {
        let algorithm = algorithm_of(t, c)?;
        let data = WarpClip::of(s, c).filter(|w| !w.off)?;
        let transients = transients(s, data.source).unwrap_or_default();
        Some(Warped { algorithm, layout: Layout::new(s, c, &data), data, transients })
    }
}

/// How a warped region lies on the timeline: what its data asks for, whether or not it was rendered yet.
pub struct Layout {
    clock: Clock,
    /// The song's tick at local tick 0.
    zero: f64,
    ticks: Ticks,
    /// From the song's ticks to the ticks after quantizing.
    grid: WarpMap,
    /// The part of the source that is shown.
    pub from: f64,
    pub to: f64,
}

impl Layout {
    pub fn new(s: &Session, c: &Clip, w: &WarpClip) -> Layout {
        let (from, to) = w.shown(c);
        let clock = Clock::of(s, c);
        let end = w.plays_render(c).then(|| clock.tick_at(c.end() as f64));
        Self::with(s, c, w, clock, (from, to), end)
    }

    /// `end`: the song's tick a quantized region ends at, where that is settled already.
    fn with(s: &Session, c: &Clip, w: &WarpClip, clock: Clock, (from, to): (f64, f64), end: Option<f64>) -> Layout {
        let ticks = w.ticks();
        let zero = clock.tick_at(c.start as f64) - ticks.of(from);
        let mut l = Layout { clock, zero, ticks, grid: WarpMap::default(), from, to };
        let params = RegionParams::of(&c.extensions);
        if params.grid > 0 {
            l.grid = l.quantized(s, w, &params, end);
        }
        l
    }

    /// Where a place in the source plays, in samples of the timeline.
    pub fn time(&self, src: f64) -> f64 {
        self.clock.sample_at(self.grid.out_at(self.tick(src)))
    }

    /// The place in the source that plays at `at`.
    pub fn src(&self, at: f64) -> f64 {
        self.ticks.src(self.grid.src_at(self.clock.tick_at(at)) - self.zero)
    }

    /// The local tick of a time, before quantizing.
    pub fn local(&self, at: f64) -> f64 {
        self.clock.tick_at(at) - self.zero
    }

    /// The local tick a place in the source plays at.
    fn quantized_tick(&self, src: f64) -> f64 {
        self.grid.out_at(self.tick(src)) - self.zero
    }

    /// The song's tick of a place in the source, before quantizing.
    fn tick(&self, src: f64) -> f64 {
        self.zero + self.ticks.of(src)
    }

    /// Moves the transients to the grid that the region's parameters ask for. Markers and the region's ends hold; of
    /// several transients that go to one line the closest does, and one that would be squeezed or stretched beyond a
    /// quarter or four times stays.
    fn quantized(&self, s: &Session, w: &WarpClip, params: &RegionParams, end: Option<f64>) -> WarpMap {
        let Some(transients) = transients(s, w.source) else { return WarpMap::default() };
        let held = |src: f64| Pin { src: self.tick(src), out: self.tick(src) };
        let to = held(self.to);
        // A part of a quantized region ends where it did as that part, on the grid or off it.
        let to = Pin { out: end.filter(|e| *e > self.tick(self.from)).unwrap_or(to.out), ..to };
        let markers = w.markers.iter().map(|m| m.src).filter(|m| *m > self.from && *m < self.to);
        let mut pins: Vec<Pin> = std::iter::once(self.from).chain(markers).map(held).chain(std::iter::once(to)).collect();
        pins.sort_by(|a, b| a.src.total_cmp(&b.src));
        let base = self.tick(self.from).round() as i64;
        let into_bar = soundcraft_mix::into_bar(s, base, params.grid);
        let options = soundcraft_midi::ops::QuantizeOptions {
            grid_ticks: params.grid,
            strength: params.strength as f32 / 100.0,
            swing: params.swing as f32 / 100.0,
            ..Default::default()
        };
        let mut moved: Vec<Pin> = transients
            .into_iter()
            .map(|t| t as f64)
            .filter(|t| *t > self.from && *t < self.to)
            .map(|t| {
                let at = self.tick(t);
                let mut one = [soundcraft_midi::Note {
                    start: at.round() as i64 - base + into_bar,
                    length: 1,
                    pitch: 60,
                    velocity: 100,
                    channel: 0,
                    release_velocity: 0,
                }];
                let was = one.first().map_or(0, |n| n.start);
                soundcraft_midi::ops::quantize(&mut one, &options);
                // On the line itself, not within half a tick of it, when it goes all the way.
                let by = one.first().map_or(0, |n| n.start) - was;
                let out = if params.strength >= 100 { (was + by - into_bar + base) as f64 } else { at + by as f64 };
                Pin { src: at, out }
            })
            .collect();
        moved.sort_by(|a, b| (a.out - a.src).abs().total_cmp(&(b.out - b.src).abs()));
        for p in moved {
            let i = pins.partition_point(|q| q.src < p.src);
            let fits = |a: &Pin, b: &Pin| b.src > a.src && (0.25..=4.0).contains(&((b.out - a.out) / (b.src - a.src)));
            let (before, after) = (i.checked_sub(1).and_then(|i| pins.get(i)), pins.get(i));
            if before.is_none_or(|b| fits(b, &p)) && after.is_none_or(|a| fits(&p, a)) {
                pins.insert(i, p);
            }
        }
        WarpMap::new(pins)
    }

    /// The transients that quantizing moves, as markers at the places it gives them.
    pub fn quantized_markers(&self) -> Vec<Marker> {
        let pins = self.grid.pins();
        let inner = pins.get(1..pins.len().saturating_sub(1)).unwrap_or(&[]);
        inner.iter().map(|p| Marker { src: self.ticks.src(p.src - self.zero), tick: p.out - self.zero }).collect()
    }

    /// Where the speed changes: places in the source, from the start of what is shown to its end, and their times. The
    /// audio plays evenly between two of them.
    pub fn turns(&self) -> Vec<(f64, f64)> {
        self.map(self.from, self.to, 0.0).pins().iter().map(|p| (p.src, p.out)).collect()
    }

    /// The map from the source to samples from `at` on the timeline, for the part `from..=to` of the source.
    fn map(&self, from: f64, to: f64, at: f64) -> WarpMap {
        let mut turns: Vec<f64> = vec![from, to];
        turns.extend(self.ticks.turns());
        turns.extend(self.grid.pins().iter().map(|p| self.ticks.src(p.src - self.zero)));
        turns.extend(self.clock.changes().map(|(_, sample)| self.src(sample)));
        turns.retain(|t| (from..=to).contains(t));
        turns.sort_by(f64::total_cmp);
        turns.dedup_by(|a, b| (*a - *b).abs() < 1e-3);
        WarpMap::new(turns.into_iter().map(|src| Pin { src, out: self.time(src) - at }))
    }

    /// Whether the source plays as it is.
    fn plain(&self, map: &WarpMap) -> bool {
        let Some(first) = map.pins().first() else { return true };
        map.pins().iter().all(|p| ((p.out - first.out) - (p.src - first.src)).abs() < SAME)
    }
}

/// How much shorter and longer than in the source audio next to a marker may play.
const STRETCH: (f64, f64) = (0.1, 8.0);

/// Maps closer to each other than this many samples sound the same: regions start and end on whole samples.
const SAME: f64 = 0.75;
