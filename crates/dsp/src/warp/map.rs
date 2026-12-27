//! The time map.

/// A moment of the source and when it plays, in samples.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pin {
    pub src: f64,
    pub out: f64,
}

/// Where each moment of the source plays: straight lines between pins, and before the first and after the last at the
/// source's own speed. Both rise from pin to pin.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct WarpMap(Vec<Pin>);

impl WarpMap {
    /// The least and most a stretch between two pins may change the speed; [`WarpMap::new`] leaves out pins past that.
    pub const RATIO: (f64, f64) = (0.05, 20.0);

    /// Sorted by source position. A pin that would have time stand still, run back or go out of [`Self::RATIO`] is left
    /// out.
    pub fn new(pins: impl IntoIterator<Item = Pin>) -> WarpMap {
        Self::kept(pins, fits)
    }

    /// A map between things counted differently, such as samples and ticks: any rate will do.
    pub fn between(pins: impl IntoIterator<Item = Pin>) -> WarpMap {
        Self::kept(pins, |a, b| b.src > a.src && b.out > a.out)
    }

    fn kept(pins: impl IntoIterator<Item = Pin>, fits: impl Fn(Pin, Pin) -> bool) -> WarpMap {
        let mut all: Vec<Pin> = pins.into_iter().filter(|p| p.src.is_finite() && p.out.is_finite()).collect();
        all.sort_by(|a, b| a.src.total_cmp(&b.src));
        let mut kept: Vec<Pin> = Vec::with_capacity(all.len());
        for p in all {
            if kept.last().is_none_or(|q| fits(*q, p)) {
                kept.push(p);
            }
        }
        WarpMap(kept)
    }

    /// `len` samples as they are.
    pub(super) fn plain(len: f64) -> WarpMap {
        WarpMap(vec![Pin { src: 0.0, out: 0.0 }, Pin { src: len, out: len }])
    }

    pub fn pins(&self) -> &[Pin] {
        &self.0
    }

    /// When the source's `src` plays.
    pub fn out_at(&self, src: f64) -> f64 {
        along(&self.0, src, |p| p.src, |p| p.out)
    }

    /// What of the source plays at `out`.
    pub fn src_at(&self, out: f64) -> f64 {
        along(&self.0, out, |p| p.out, |p| p.src)
    }

    /// How long a sample of the source is where `src` is.
    pub fn stretch_at(&self, src: f64) -> f64 {
        let i = self.0.partition_point(|p| p.src <= src);
        match (i.checked_sub(1).and_then(|i| self.0.get(i)), self.0.get(i)) {
            (Some(a), Some(b)) => (b.out - a.out) / (b.src - a.src),
            _ => 1.0,
        }
    }

    /// The part of the map between two cuts, counted from the first, with `attack` samples from there at their own speed
    /// as far as there is room.
    pub(super) fn piece(&self, (s0, s1): (i64, i64), (o0, o1): (i64, i64), attack: f64) -> WarpMap {
        let (len, out) = ((s1 - s0) as f64, (o1 - o0) as f64);
        if (len - out).abs() < 0.5
            && self.0.iter().filter(|p| p.src > s0 as f64 && p.src < s1 as f64).all(|p| (p.out - o0 as f64 - p.src + s0 as f64).abs() < 0.5)
        {
            return Self::plain(len);
        }
        let inner: Vec<Pin> = self
            .0
            .iter()
            .map(|p| Pin { src: p.src - s0 as f64, out: p.out - o0 as f64 })
            .filter(|p| p.src > 1.0 && p.src < len - 1.0 && p.out > 1.0 && p.out < out - 1.0)
            .collect();
        let first = inner.first().copied().unwrap_or(Pin { src: len, out });
        let attack = attack.min(0.5 * first.src.min(first.out));
        let ends = [Pin { src: 0.0, out: 0.0 }, Pin { src: attack, out: attack }, Pin { src: len, out }];
        WarpMap::new(ends.into_iter().filter(|p| p.src > 1.0 || p.out == 0.0).chain(inner))
    }
}

fn fits(a: Pin, b: Pin) -> bool {
    let (src, out) = (b.src - a.src, b.out - a.out);
    src > 0.0 && out > 0.0 && (WarpMap::RATIO.0..=WarpMap::RATIO.1).contains(&(out / src))
}

fn along(pins: &[Pin], x: f64, from: impl Fn(&Pin) -> f64, to: impl Fn(&Pin) -> f64) -> f64 {
    let i = pins.partition_point(|p| from(p) <= x);
    match (i.checked_sub(1).and_then(|i| pins.get(i)), pins.get(i)) {
        (Some(a), Some(b)) => to(a) + (x - from(a)) * (to(b) - to(a)) / (from(b) - from(a)),
        (Some(p), None) | (None, Some(p)) => to(p) + x - from(p),
        (None, None) => x,
    }
}
