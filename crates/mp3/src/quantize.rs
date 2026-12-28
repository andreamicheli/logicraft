//! Quantizing a granule so that the noise in every band is a given distance from what the band
//! can hide.
//!
//! The standard's example (Annex C.1.5.4) nests two loops that amplify one band after another.
//! Here each band's coarsest step that keeps its noise under the target is found directly, and
//! the global gain, scalefactors and subblock gains are then chosen to give every band a step at
//! most that coarse. One number, the offset of the noise from the masking threshold, decides both
//! the quality and the bits, so the rate control only has to search for it.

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
#[derive(Clone)]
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
            // (largest / step)^(3/4) has to stay codable, with room for `preflag` to make the step
            // up to 12 gains finer than asked for.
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
            let roots: f32 = self.size34[usize::from(w[0])..usize::from(w[1])].iter().map(|v| v.powf(2.0 / 3.0)).sum();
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
        let gains = if self.block == Block::Short { short_gains(&wanted) } else { long_gains(&wanted) };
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

/// Rounds a distance of gains up to whole scalefactor units.
fn units(distance: i32, unit: i32) -> i32 {
    (distance.max(0) + unit - 1) / unit
}

/// The cheapest `scalefac_compress` for scalefactors up to `low` and `high`, whose groups have
/// these many values.
fn compress(low: u8, high: u8, counts: (usize, usize)) -> (usize, usize) {
    let fits = |max: u8, bits: u32| u32::from(max) < 1 << bits;
    SLEN.iter()
        .enumerate()
        .filter(|(_, s)| fits(low, s.0) && fits(high, s.1))
        .map(|(i, s)| (i, counts.0 * s.0 as usize + counts.1 * s.1 as usize))
        .min_by_key(|c| c.1)
        .unwrap_or((15, counts.0 * 4 + counts.1 * 3))
}

/// What a scalefactor of band `b` can be at most, with `split` bands in the lower group.
fn limit(b: usize, split: usize, last: usize) -> i32 {
    match b {
        b if b < split => 15,
        b if b < last => 7,
        _ => 0,
    }
}

fn long_gains(wanted: &[Option<i32>; 39]) -> Gains {
    let bands = || wanted[..22].iter().enumerate().filter_map(|(b, g)| g.map(|g| (b, g)));
    let Some(top) = bands().map(|(_, g)| g).max() else { return Gains::new(UNITY, false, false) };
    let mut best: Option<Gains> = None;
    for (coarse, preflag) in [(false, false), (false, true), (true, false), (true, true)] {
        let unit = if coarse { 4 } else { 2 };
        let pre = |b: usize| if preflag { i32::from(PRETAB[b]) } else { 0 };
        // Every band has to reach its gain from the global one.
        let global = bands().map(|(b, g)| g + unit * (limit(b, 11, 21) + pre(b))).fold(top, i32::min).clamp(0, 255);
        let mut g = Gains::new(global, coarse, preflag);
        for (b, w) in bands() {
            let sf = (units(global - w, unit) - pre(b)).max(0);
            g.scalefac[b] = sf as u8;
            g.effective[b] = Some(global - unit * (sf + pre(b)));
        }
        let max = |r: std::ops::Range<usize>| g.scalefac[r].iter().copied().max().unwrap_or(0);
        (g.compress, g.bits) = compress(max(0..11), max(11..21), (11, 10));
        // A coarser global gain wastes less on the other bands; then finer units, then fewer bits.
        if best.as_ref().is_none_or(|o| (g.global, !g.coarse, o.bits) > (o.global, !o.coarse, g.bits)) {
            best = Some(g);
        }
    }
    best.unwrap_or(Gains::new(UNITY, false, false))
}

fn short_gains(wanted: &[Option<i32>; 39]) -> Gains {
    let bands = |w: usize| wanted.iter().enumerate().skip(w).step_by(3).filter_map(|(b, g)| g.map(|g| (b, g)));
    if (0..3).all(|w| bands(w).next().is_none()) {
        return Gains::new(UNITY, false, false);
    }
    let mut best: Option<Gains> = None;
    for coarse in [false, true] {
        let unit = if coarse { 4 } else { 2 };
        // The gain each window can start from.
        let tops: [Option<i32>; 3] = std::array::from_fn(|w| {
            let top = bands(w).map(|(_, g)| g).max()?;
            Some(bands(w).map(|(b, g)| g + unit * limit(b, 18, 36)).fold(top, i32::min))
        });
        // Subblock gains go down from the global gain in steps of 8, at most 7 of them.
        let highest = tops.iter().flatten().copied().max().unwrap_or(UNITY);
        let global = tops.iter().flatten().map(|t| t + 56).fold(highest, i32::min).clamp(0, 255);
        let mut g = Gains::new(global, coarse, false);
        for w in 0..3 {
            let Some(top) = tops[w] else { continue };
            g.subblock[w] = units(global - top, 8).min(7);
            let start = global - 8 * g.subblock[w];
            for (b, want) in bands(w) {
                let sf = units(start - want, unit).min(limit(b, 18, 36));
                g.scalefac[b] = sf as u8;
                g.effective[b] = Some(start - unit * sf);
            }
        }
        let max = |r: std::ops::Range<usize>| g.scalefac[r].iter().copied().max().unwrap_or(0);
        (g.compress, g.bits) = compress(max(0..18), max(18..36), (18, 18));
        if best.as_ref().is_none_or(|o| g.global > o.global) {
            best = Some(g);
        }
    }
    best.unwrap_or(Gains::new(UNITY, false, false))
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
