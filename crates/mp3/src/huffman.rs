//! Huffman coding of a granule's quantized lines (ISO/IEC 11172-3 §2.4.2.7 and §2.4.3.4.6): pairs
//! in up to three regions with a table each, then quadruples of magnitudes up to 1, then zeros.

use std::sync::OnceLock;

use crate::bits::BitWriter;
use crate::filterbank::GRANULE;
use crate::huffman_tables::{LINBITS, QUAD_A_CODES, QUAD_A_LENS, QUAD_B_CODES, pair_table};

/// The tables priced side by side: one lane each. The last two are the escape families (16 to 23
/// and 24 to 31), priced without their `linbits`.
const LANES: [usize; 15] = [1, 2, 3, 5, 6, 7, 8, 9, 10, 11, 12, 13, 15, 16, 24];
/// Lane that counts the values that need `linbits`.
const ESCAPES: usize = 15;
/// Price of a pair a table cannot code. Tables are only used where every pair fits, so this just
/// has to keep the 16-bit sums of a whole granule in range.
const NONE: u16 = 40;

/// Bits of the pair `(x, y)`, signs included, at `16 * min(x, 15) + min(y, 15)` for every lane.
fn prices() -> &'static [[u16; 16]; 256] {
    static PRICES: OnceLock<Box<[[u16; 16]; 256]>> = OnceLock::new();
    PRICES.get_or_init(|| {
        let mut out = Box::new([[0u16; 16]; 256]);
        for (i, lanes) in out.iter_mut().enumerate() {
            let (x, y) = (i / 16, i % 16);
            let signs = u16::from(x > 0) + u16::from(y > 0);
            for (lane, &t) in lanes.iter_mut().zip(&LANES) {
                *lane = match pair_table(t) {
                    Some(t) if x < t.size && y < t.size => u16::from(t.lens[x * t.size + y]) + signs,
                    _ => NONE,
                };
            }
            lanes[ESCAPES] = u16::from(x == 15) + u16::from(y == 15);
        }
        out
    })
}

/// How a granule's lines are coded, as its side information says it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Coding {
    /// Pairs before the quadruples.
    pub big_values: usize,
    /// Quadruples.
    pub quads: usize,
    pub tables: [usize; 3],
    /// Bands in the first and in the second region.
    pub regions: [usize; 2],
    /// Whether the quadruples use table B.
    pub quad_b: bool,
    pub bits: usize,
}

/// Where the regions may end.
#[derive(Clone, Copy)]
pub(crate) enum Regions {
    /// Anywhere the side information can say, chosen for the fewest bits.
    Best,
    /// After these many bands: a cheap estimate that is never below [`Regions::Best`].
    At([usize; 2]),
    /// The first region ends after this many bands and the second takes the rest, as in granules
    /// with window switching.
    Switched(usize),
}

/// Running totals of [`prices`] over the bands.
struct Totals {
    sums: [[u16; 16]; 40],
    max: [u16; 39],
    bands: usize,
}

impl Totals {
    fn new(ix: &[u16; GRANULE], edges: &[u16], end: usize) -> Totals {
        let mut t = Totals { sums: [[0; 16]; 40], max: [0; 39], bands: 0 };
        let prices = prices();
        let mut sum = [0u16; 16];
        for (b, w) in edges.windows(2).enumerate() {
            let (from, to) = (usize::from(w[0]), usize::from(w[1]).min(end));
            if from >= end {
                break;
            }
            let mut max = 0;
            for &[x, y] in ix[from..to].as_chunks::<2>().0 {
                max = max.max(x).max(y);
                let price = &prices[usize::from(x.min(15) * 16 + y.min(15))];
                for (s, p) in sum.iter_mut().zip(price) {
                    *s = s.wrapping_add(*p);
                }
            }
            t.max[b] = max;
            t.sums[b + 1] = sum;
            t.bands = b + 1;
        }
        t
    }

    /// The cheapest table for bands `from..to`, and its bits.
    fn best(&self, from: usize, to: usize) -> (usize, usize) {
        let max = self.max[from..to].iter().copied().max().unwrap_or(0);
        if max == 0 {
            return (0, 0);
        }
        let bits: [u16; 16] = std::array::from_fn(|i| self.sums[to][i].wrapping_sub(self.sums[from][i]));
        // The first lane whose table holds `max`; the later ones all do.
        let first = match max {
            1 => 0,
            2 => 1,
            3 => 3,
            4..=5 => 5,
            6..=7 => 8,
            8..=15 => 11,
            _ => 13,
        };
        let need = if max >= 15 { u16::BITS - (max - 15).leading_zeros() } else { 0 };
        let mut best = (0, usize::MAX);
        for lane in first..LANES.len() {
            let mut table = LANES[lane];
            let mut cost = usize::from(bits[lane]);
            if table >= 16 {
                let Some(t) = (table..table + 8).find(|&t| LINBITS[t] >= need) else { continue };
                table = t;
                cost += usize::from(bits[ESCAPES]) * LINBITS[t] as usize;
            }
            if cost < best.1 {
                best = (table, cost);
            }
        }
        best
    }

    fn split(&self, r0: usize, r1: usize) -> (usize, [usize; 3]) {
        let a = r0.min(self.bands);
        let b = (r0 + r1).min(self.bands);
        let parts = [self.best(0, a), self.best(a, b), self.best(b, self.bands)];
        (parts.iter().map(|p| p.1).sum(), parts.map(|p| p.0))
    }
}

/// Picks regions and tables for `ix`, whose bands have the boundaries `edges`.
pub(crate) fn code(ix: &[u16; GRANULE], edges: &[u16], regions: Regions) -> Coding {
    let Some(last) = ix.iter().rposition(|&v| v != 0) else {
        return Coding { regions: if let Regions::Switched(n) = regions { [n, 0] } else { [1, 1] }, ..Coding::default() };
    };
    let end = (last + 2) & !1;
    let mut big = end;
    while big >= 4 && ix[big - 4..big].iter().all(|&v| v <= 1) {
        big -= 4;
    }
    let (mut a, mut signs) = (0, 0);
    for q in ix[big..end].as_chunks::<4>().0 {
        a += usize::from(QUAD_A_LENS[quad(q)]);
        signs += usize::from(q.iter().sum::<u16>());
    }
    let quads = (end - big) / 4;
    let quad_bits = a.min(4 * quads) + signs;
    let totals = Totals::new(ix, edges, big);
    let (split, (bits, tables)) = match regions {
        Regions::At([r0, r1]) => ([r0, r1], totals.split(r0, r1)),
        Regions::Switched(r0) => ([r0, 0], totals.split(r0, totals.bands)),
        Regions::Best => {
            let mut best = ([1, 1], (usize::MAX, [0; 3]));
            for r0 in 1..=16 {
                for r1 in 1..=8 {
                    // The boundaries must be band edges a decoder knows (22 bands).
                    if r0 + r1 > 22 {
                        break;
                    }
                    let s = totals.split(r0, r1);
                    if s.0 < best.1.0 {
                        best = ([r0, r1], s);
                    }
                    if r0 + r1 >= totals.bands {
                        break;
                    }
                }
                if r0 >= totals.bands {
                    break;
                }
            }
            best
        }
    };
    Coding { big_values: big / 2, quads, tables, regions: split, quad_b: 4 * quads < a, bits: bits + quad_bits }
}

fn quad(q: &[u16; 4]) -> usize {
    usize::from(q[0] * 8 + q[1] * 4 + q[2] * 2 + q[3]) & 15
}

/// Writes the lines as `c` describes.
pub(crate) fn write(w: &mut BitWriter, ix: &[u16; GRANULE], negative: &[bool; GRANULE], edges: &[u16], c: &Coding, switched: bool) {
    let edge = |n: usize| edges.get(n).map_or(GRANULE, |&e| usize::from(e));
    let ends = [edge(c.regions[0]), if switched { GRANULE } else { edge(c.regions[0] + c.regions[1]) }];
    let big = 2 * c.big_values;
    for i in (0..big).step_by(2) {
        let select = c.tables[usize::from(i >= ends[0]) + usize::from(i >= ends[1])];
        let Some(t) = pair_table(select) else { continue };
        let linbits = LINBITS[select];
        let (x, y) = (ix[i], ix[i + 1]);
        let k = usize::from(x.min(15)) * t.size + usize::from(y.min(15));
        w.put(u32::from(t.codes[k]), u32::from(t.lens[k]));
        for (v, neg) in [(x, negative[i]), (y, negative[i + 1])] {
            if linbits > 0 && v >= 15 {
                w.put(u32::from(v - 15), linbits);
            }
            if v != 0 {
                w.put(u32::from(neg), 1);
            }
        }
    }
    for (n, q) in ix[big..big + 4 * c.quads].as_chunks::<4>().0.iter().enumerate() {
        let k = quad(q);
        if c.quad_b {
            w.put(u32::from(QUAD_B_CODES[k]), 4);
        } else {
            w.put(u32::from(QUAD_A_CODES[k]), u32::from(QUAD_A_LENS[k]));
        }
        for (v, neg) in q.iter().zip(&negative[big + 4 * n..]) {
            if *v != 0 {
                w.put(u32::from(*neg), 1);
            }
        }
    }
}
