//! Quantizing a granule so that the noise in every band is a given distance from what the band
//! can hide.
//!
//! The standard's example (Annex C.1.5.4) nests two loops that amplify one band after another.
//! Here each band's coarsest step that keeps its noise under the target is found directly, and
//! the global gain, scalefactors and subblock gains are then chosen to give every band a step at
//! most that coarse. One number, the offset of the noise from the masking threshold, decides both
//! the quality and the bits, so the rate control only has to search for it.

use std::sync::OnceLock;

use crate::bits::BitWriter;
use crate::filterbank::{Block, GRANULE};
use crate::huffman::{self, Coding, Regions};
use crate::tables::{MAX_QUANT, PRETAB, SLEN, pow43};

/// The rounding of the power-law quantizer (Annex C.1.5.4.4.1): 0.5 would be right for a uniform one.
const ROUNDING: f32 = 0.4054;
/// Steps are 2^((gain - 210) / 4), as the decoder computes them from `global_gain`.
const UNITY: i32 = 210;
/// The most bits `part2_3_length` can say.
pub(crate) const MAX_BITS: usize = 4095;
/// Gains whose noise is remembered per band, around the first one tried.
const CACHED: usize = 64;

/// How many gains finer than its finest a band may end up, because of the bands around it, before
/// its largest value is too large to code.
const ROOM: i32 = 12;

/// Boundaries of the bands of a granule: 22 long ones, or 13 times three windows.
pub(crate) type Edges = [Vec<u16>; 2];

pub(crate) fn edges(long: &[u16; 23], short: &[u16; 14]) -> Edges {
    let mut windows = vec![0];
    for w in short.windows(2) {
        for k in 1..=3 {
            windows.push(3 * w[0] + k * (w[1] - w[0]));
        }
    }
    [long.to_vec(), windows]
}

/// One granule of one channel, ready to be quantized.
pub(crate) struct Granule {
    pub block: Block,
    /// Magnitudes in the order they are coded, and their signs.
    size: [f32; GRANULE],
    /// Magnitudes to the power of 3/4.
    size34: [f32; GRANULE],
    negative: [bool; GRANULE],
    bands: usize,
    energy: [f32; 39],
    /// Noise energy each band hides.
    allowed: [f32; 39],
    /// Finest gain that keeps the band's largest value codable.
    finest: [i32; 39],
    /// Gain where the search for a band's step starts at offset 0.
    first: [f32; 39],
    noise: Box<[[f32; CACHED]; 39]>,
    /// The region split of the last count, near enough for the next.
    regions: [usize; 2],
}

/// Everything the side information and the main data say about a granule's gains.
struct Gains {
    global: i32,
    coarse: bool,
    preflag: bool,
    subblock: [i32; 3],
    scalefac: [u8; 39],
    compress: usize,
    /// The gain each band ends up with; `None` codes it as zeros.
    effective: [Option<i32>; 39],
    /// Bits of the scalefactors.
    bits: usize,
}

impl Gains {
    /// Every band zero.
    fn new(global: i32, coarse: bool, preflag: bool) -> Gains {
        Gains { global, coarse, preflag, subblock: [0; 3], scalefac: [0; 39], compress: 0, effective: [None; 39], bits: 0 }
    }
}

/// A quantized granule.
pub(crate) struct Coded {
    block: Block,
    gains: Gains,
    coding: Coding,
    ix: [u16; GRANULE],
}

impl Coded {
    /// `part2_3_length`.
    pub fn bits(&self) -> usize {
        self.gains.bits + self.coding.bits
    }
}

impl Granule {
    /// The granule with the lines `xr`; [`Granule::allow`] has to follow.
    pub fn new(block: Block, xr: &[f32; GRANULE], edges: &Edges) -> Granule {
        let short = block == Block::Short;
        let edges = &edges[usize::from(short)];
        let mut g = Granule {
            block,
            size: [0.0; GRANULE],
            size34: [0.0; GRANULE],
            negative: [false; GRANULE],
            bands: edges.len() - 1,
            energy: [0.0; 39],
            allowed: [0.0; 39],
            finest: [0; 39],
            first: [0.0; 39],
            noise: Box::new([[f32::NAN; CACHED]; 39]),
            regions: [8, 6],
        };
        for (i, v) in g.order(xr, edges).into_iter().enumerate() {
            g.size[i] = v.abs();
            g.negative[i] = v.is_sign_negative();
            g.size34[i] = (g.size[i] * g.size[i].sqrt()).sqrt();
        }
        for (b, w) in edges.windows(2).enumerate() {
            let band = &g.size[usize::from(w[0])..usize::from(w[1])];
            g.energy[b] = band.iter().map(|v| v * v).sum();
            let largest = band.iter().copied().fold(0.0, f32::max);
            // (largest / step)^(3/4) has to stay codable, with [`ROOM`] below.
            g.finest[b] = UNITY + (4.0 * (largest.max(1e-12) / 20_000.0).log2()).ceil() as i32;
        }
        g
    }

    /// The lines in coding order: for a short block, window after window within each band.
    fn order(&self, xr: &[f32; GRANULE], edges: &[u16]) -> [f32; GRANULE] {
        if self.block != Block::Short {
            return *xr;
        }
        let mut out = [0f32; GRANULE];
        for band in edges.windows(4).step_by(3) {
            let (from, width) = (usize::from(band[0]), usize::from(band[1] - band[0]));
            for w in 0..3 {
                for i in 0..width {
                    out[from + w * width + i] = xr[from + 3 * i + w];
                }
            }
        }
        out
    }

    pub fn energy(&self) -> &[f32] {
        &self.energy[..self.bands]
    }

    pub fn allowed(&self) -> &[f32] {
        &self.allowed[..self.bands]
    }

    /// Sets the noise energy each band hides.
    pub fn allow(&mut self, allowed: impl IntoIterator<Item = f32>, edges: &Edges) {
        let edges = &edges[usize::from(self.block == Block::Short)];
        for ((b, w), a) in edges.windows(2).enumerate().zip(allowed) {
            self.allowed[b] = a;
            // A step d at magnitude x makes an error of about 4/3 x^(1/4) d^(3/4) at most, spread
            // evenly: solve the sum of their squares / 12 for the gain of d.
            let roots: f32 = self.size[usize::from(w[0])..usize::from(w[1])].iter().map(|v| v.sqrt()).sum();
            self.first[b] = UNITY as f32 + 8.0 / 3.0 * (a / (0.148 * roots + 1e-20)).max(1e-30).log2();
        }
    }

    /// Bits this granule would take for a perfect coder, in proportion: the perceptual entropy.
    pub fn entropy(energy: &[f32], allowed: &[f32], edges: &[u16]) -> f32 {
        let widths = edges.windows(2).map(|w| f32::from(w[1] - w[0]));
        energy.iter().zip(allowed).zip(widths).map(|((e, a), w)| w * (1.0 + (e / a.max(1e-20)).sqrt()).log2()).sum()
    }

    /// Noise energy of band `b` at `gain`.
    fn noise(&mut self, b: usize, gain: i32, edges: &[u16]) -> f32 {
        let slot = usize::try_from(gain - self.first[b] as i32 + CACHED as i32 / 2).ok().filter(|s| *s < CACHED);
        if let Some(known) = slot.map(|s| self.noise[b][s]).filter(|n| !n.is_nan()) {
            return known;
        }
        let range = usize::from(edges[b])..usize::from(edges[b + 1]);
        let (step, inverse) = steps(gain);
        let table = pow43();
        let noise = self.size[range.clone()]
            .iter()
            .zip(&self.size34[range])
            .map(|(x, x34)| {
                let q = table[((x34 * inverse + ROUNDING) as usize).min(MAX_QUANT)];
                let e = x - q * step;
                e * e
            })
            .sum();
        if let Some(s) = slot {
            self.noise[b][s] = noise;
        }
        noise
    }

    /// The coarsest gain of band `b` with noise up to `target`, or `None` when the band can be zero.
    fn coarsest(&mut self, b: usize, target: f32, start: f32, edges: &[u16]) -> Option<i32> {
        if self.energy[b] <= target {
            return None;
        }
        let finest = self.finest[b];
        let mut gain = (start.clamp(-1000.0, 1000.0) as i32).clamp(finest, 255);
        if self.noise(b, gain, edges) <= target {
            while gain < 255 && self.noise(b, gain + 1, edges) <= target {
                gain += 1;
            }
        } else {
            while gain > finest && self.noise(b, gain, edges) > target {
                gain -= 1;
            }
        }
        Some(gain)
    }

    /// Quantizes with the noise `offset` dB above what the bands hide.
    pub fn quantize(&mut self, offset: f32, edges: &Edges, best: bool) -> Coded {
        let edges = &edges[usize::from(self.block == Block::Short)];
        let factor = 10f32.powf(0.1 * offset);
        // The noise grows with the step to the power of 3/2.
        let shift = offset * 0.1 * std::f32::consts::LOG2_10 * 8.0 / 3.0;
        let mut wanted = [None; 39];
        for b in 0..self.bands {
            wanted[b] = self.coarsest(b, self.allowed[b] * factor, self.first[b] + shift, edges);
        }
        let gains = Search::new(&wanted, &self.finest, edges, self.block == Block::Short).gains();
        let mut ix = [0u16; GRANULE];
        for (w, gain) in edges.windows(2).zip(&gains.effective) {
            let Some(gain) = gain else { continue };
            let range = usize::from(w[0])..usize::from(w[1]);
            let (_, inverse) = steps(*gain);
            for (q, x) in ix[range.clone()].iter_mut().zip(&self.size34[range]) {
                *q = ((x * inverse + ROUNDING) as usize).min(MAX_QUANT) as u16;
            }
        }
        let regions = match self.block {
            Block::Short => Regions::Switched(9),
            Block::Start | Block::Stop => Regions::Switched(8),
            Block::Long if best => Regions::Best,
            Block::Long => Regions::At(self.regions),
        };
        let coding = huffman::code(&ix, edges, regions);
        if best && self.block == Block::Long {
            self.regions = coding.regions;
        }
        Coded { block: self.block, gains, coding, ix }
    }
}

/// The step of a gain, and its power of -3/4.
fn steps(gain: i32) -> (f32, f32) {
    let e = (gain - UNITY) as f32 * 0.25;
    (e.exp2(), (-0.75 * e).exp2())
}

/// Bits and index of the cheapest `scalefac_compress` for the largest scalefactors of the lower and
/// the upper bands, for long and for short blocks.
fn compressions() -> &'static [[[(u16, u8); 8]; 16]; 2] {
    static TABLE: OnceLock<[[[(u16, u8); 8]; 16]; 2]> = OnceLock::new();
    TABLE.get_or_init(|| {
        [(11, 10), (18, 18)].map(|(low, high)| {
            std::array::from_fn(|most_low| {
                std::array::from_fn(|most_high| {
                    let fits = SLEN.iter().zip(0u8..).filter(|((l, h), _)| most_low < 1 << l && most_high < 1 << h);
                    fits.map(|((l, h), i)| (low * *l as u16 + high * *h as u16, i)).min().unwrap_or((low * 4 + high * 3, 15))
                })
            })
        })
    })
}

/// How many bits a gain one finer is taken to cost per line. Less than it does at high rates: the
/// finer line is not wasted altogether.
const BITS_PER_GAIN: f32 = 0.05;
/// How much worse than a gain one finer a gain one coarser is: it adds noise.
const COARSER: f32 = 3.0;
/// How far below the coarsest band's gain the global gain is tried.
const GLOBALS: i32 = 24;
/// Stands for the gain of a band that is zero: coarser than any.
const ANY: i32 = 1 << 20;

/// The search for the gains of one granule.
struct Search {
    bands: usize,
    /// Bands before this one have the larger scalefactors.
    split: usize,
    short: bool,
    /// The gain each band should have at most, or [`ANY`].
    wanted: [i32; 39],
    /// The gain below which a band's largest value is too large to code.
    floor: [i32; 39],
    /// Lines of each band, 0 for a band that is zero.
    lines: [f32; 39],
}

/// One way to code the gains.
#[derive(Clone, Copy)]
struct Choice {
    global: i32,
    coarse: bool,
    preflag: bool,
    subblock: [i32; 3],
}

impl Choice {
    fn unit(&self) -> i32 {
        if self.coarse { 4 } else { 2 }
    }
}

impl Search {
    fn new(wanted: &[Option<i32>; 39], finest: &[i32; 39], edges: &[u16], short: bool) -> Search {
        let split = if short { 18 } else { 11 };
        let mut s = Search { bands: edges.len() - 1, split, short, wanted: [ANY; 39], floor: [i32::MIN; 39], lines: [0.0; 39] };
        for (b, w) in edges.windows(2).enumerate() {
            if let Some(gain) = wanted[b] {
                s.wanted[b] = gain;
                s.floor[b] = finest[b] - ROOM;
                s.lines[b] = f32::from(w[1] - w[0]);
            }
        }
        s
    }

    /// The largest scalefactor band `b` can have.
    fn limit(&self, b: usize) -> i32 {
        match b {
            b if b < self.split => 15,
            b if b < if self.short { 36 } else { 21 } => 7,
            _ => 0,
        }
    }

    /// The scalefactor of band `b`, and the gain it ends up with.
    #[inline]
    fn band(&self, c: &Choice, b: usize) -> (i32, i32) {
        let start = c.global - if self.short { 8 * c.subblock[b % 3] } else { 0 };
        let pre = if c.preflag { i32::from(PRETAB[b]) } else { 0 };
        let shift = 1 + i32::from(c.coarse);
        // To the nearest unit.
        let sf = (((start - self.wanted[b]).max(0) + shift) >> shift) - pre;
        let sf = sf.clamp(0, self.limit(b));
        (sf, start - ((sf + pre) << shift))
    }

    /// What a choice costs besides the lines at their wanted gains, in bits: the scalefactors, and
    /// the lines of bands that end up with another gain.
    fn cost(&self, c: &Choice) -> f32 {
        let mut most = [0; 2];
        let mut lines = 0.0;
        for b in 0..self.bands {
            if self.lines[b] == 0.0 {
                continue;
            }
            let (sf, gain) = self.band(c, b);
            if gain < self.floor[b] {
                return f32::INFINITY;
            }
            let finer = (self.wanted[b] - gain) as f32;
            lines += self.lines[b] * finer.max(-COARSER * finer);
            let part = usize::from(b >= self.split);
            most[part] = sf.max(most[part]);
        }
        f32::from(self.compression(most).0) + BITS_PER_GAIN * lines
    }

    fn compression(&self, most: [i32; 2]) -> (u16, u8) {
        compressions()[usize::from(self.short)][most[0] as usize & 15][most[1] as usize & 7]
    }

    /// The gain the bands `of` have to start from at least for all of them to be codable.
    fn lowest(&self, of: impl Iterator<Item = usize>) -> i32 {
        of.map(|b| self.floor[b]).fold(0, i32::max)
    }

    /// The coarsest gain that the bands `of` can start from and still all get their own.
    fn highest(&self, of: impl Iterator<Item = usize>, unit: i32, preflag: bool) -> Option<i32> {
        let of = of.filter(|b| self.wanted[*b] != ANY).map(|b| {
            let pre = if preflag { i32::from(PRETAB[b]) } else { 0 };
            (self.wanted[b], self.wanted[b] + unit * (self.limit(b) + pre))
        });
        let (top, reach) = of.fold((i32::MIN, i32::MAX), |(top, reach), (w, r)| (top.max(w), reach.min(r)));
        (top > i32::MIN).then_some(top.min(reach))
    }

    fn gains(&self) -> Gains {
        let mut best: Option<(f32, Choice)> = None;
        let mut offer = |c: Choice| {
            let cost = self.cost(&c);
            if cost.is_finite() && best.is_none_or(|b| cost < b.0) {
                best = Some((cost, c));
            }
        };
        for (coarse, preflag) in [(false, false), (true, false), (false, true), (true, true)] {
            let mut c = Choice { global: 0, coarse, preflag, subblock: [0; 3] };
            if !self.short {
                let Some(highest) = self.highest(0..22, c.unit(), preflag) else { break };
                let lowest = self.lowest(0..22);
                let highest = highest.max(lowest);
                for down in 0..=GLOBALS.min(highest - lowest) {
                    offer(Choice { global: (highest - down).clamp(0, 255), ..c });
                }
            } else if !preflag {
                // Each window starts from the global gain less its subblock gain: 8 at a time, and
                // at most 7 times.
                let tops: [Option<i32>; 3] = std::array::from_fn(|w| self.highest((w..39).step_by(3), c.unit(), false));
                let floors: [i32; 3] = std::array::from_fn(|w| self.lowest((w..39).step_by(3)));
                let Some(top) = tops.iter().flatten().max() else { break };
                let lowest = floors.into_iter().fold(0, i32::max);
                let highest = tops.iter().flatten().map(|t| t + 56).fold(*top, i32::min).max(lowest);
                for down in 0..=GLOBALS.min(highest - lowest) {
                    c.global = (highest - down).clamp(0, 255);
                    // Rounded up, if the window stays codable: one that starts too coarse has no
                    // way back in its last band.
                    c.subblock = std::array::from_fn(|w| {
                        let up = tops[w].map_or(0, |t| ((c.global - t).max(0) + 7) / 8);
                        up.min((c.global - floors[w]) / 8).clamp(0, 7)
                    });
                    offer(c);
                }
            }
        }
        let mut out = Gains::new(UNITY, false, false);
        if let Some((_, c)) = best {
            (out.global, out.coarse, out.preflag, out.subblock) = (c.global, c.coarse, c.preflag, c.subblock);
            let mut most = [0; 2];
            for b in (0..self.bands).filter(|b| self.wanted[*b] != ANY) {
                let (sf, gain) = self.band(&c, b);
                out.scalefac[b] = sf as u8;
                out.effective[b] = Some(gain);
                let part = usize::from(b >= self.split);
                most[part] = sf.max(most[part]);
            }
            let (bits, compress) = self.compression(most);
            (out.bits, out.compress) = (usize::from(bits), usize::from(compress));
        }
        out
    }
}

impl Coded {
    /// The granule's part of the side information.
    pub fn write_side_info(&self, w: &mut BitWriter) {
        let (g, c) = (&self.gains, &self.coding);
        w.put(self.bits() as u32, 12);
        w.put(c.big_values as u32, 9);
        w.put(g.global as u32, 8);
        w.put(g.compress as u32, 4);
        if self.block == Block::Long {
            w.put(0, 1);
            c.tables.iter().for_each(|t| w.put(*t as u32, 5));
            w.put(c.regions[0].saturating_sub(1) as u32, 4);
            w.put(c.regions[1].saturating_sub(1) as u32, 3);
        } else {
            w.put(1, 1);
            w.put(self.block.code(), 2);
            w.put(0, 1); // mixed_block_flag
            c.tables[..2].iter().for_each(|t| w.put(*t as u32, 5));
            g.subblock.iter().for_each(|s| w.put(*s as u32, 3));
        }
        w.put(u32::from(g.preflag), 1);
        w.put(u32::from(g.coarse), 1);
        w.put(u32::from(c.quad_b), 1);
    }

    /// The main data of the granule this was quantized from: scalefactors, then the lines.
    pub fn write_main_data(&self, of: &Granule, w: &mut BitWriter, edges: &Edges) {
        let short = self.block == Block::Short;
        let (low, high) = SLEN[self.gains.compress];
        let (split, last) = if short { (18, 36) } else { (11, 21) };
        for (b, sf) in self.gains.scalefac[..last].iter().enumerate() {
            w.put(u32::from(*sf), if b < split { low } else { high });
        }
        huffman::write(w, &self.ix, &of.negative, &edges[usize::from(short)], &self.coding, self.block != Block::Long);
    }
}
