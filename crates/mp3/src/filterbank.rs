//! The hybrid analysis filterbank: the polyphase filter of ISO/IEC 11172-3 Annex C.1.3 (32
//! subbands), then in every subband an MDCT over two granules with one of four windows
//! (§2.4.3.4.10.3), and the encoder's side of the alias-reduction butterflies.

use std::f64::consts::PI;
use std::sync::OnceLock;

use crate::tables::{alias_coefficients, analysis_window};

/// Frequency lines, and samples, per granule.
pub(crate) const GRANULE: usize = 576;
const SUBBANDS: usize = 32;
/// Subband samples per granule in each subband.
pub(crate) const SLOTS: usize = 18;

/// How the MDCT of a granule is windowed (`block_type`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Block {
    /// One long window (0).
    #[default]
    Long,
    /// Long, with a short slope at its end (1).
    Start,
    /// Three short windows (2).
    Short,
    /// Long, with a short slope at its beginning (3).
    Stop,
}

impl Block {
    /// The `block_type` field.
    pub fn code(self) -> u32 {
        match self {
            Block::Long => 0,
            Block::Start => 1,
            Block::Short => 2,
            Block::Stop => 3,
        }
    }
}

struct Kernels {
    window: [f32; 512],
    /// The cosine matrix after folding the 64 windowed sums to 32.
    matrix: [[f32; 32]; SUBBANDS],
    /// Windowed MDCT kernels of the long, start and stop windows. Scaled by 2/18, they are the
    /// exact inverse of a decoder's transform.
    long: [[[f32; 36]; 18]; 3],
    /// The windowed short MDCT kernel, scaled by 2/6.
    short: [[f32; 12]; 6],
    alias: [(f32, f32); 8],
}

fn kernels() -> &'static Kernels {
    static KERNELS: OnceLock<Kernels> = OnceLock::new();
    KERNELS.get_or_init(|| {
        let sine = |i: usize, half: f64| (PI / (2.0 * half) * (i as f64 + 0.5)).sin();
        let window = |kind: usize, i: usize| match (kind, i) {
            (1, 18..24) | (2, 12..18) => 1.0,
            (1, 24..30) => sine(i - 18, 6.0),
            (1, 30..) | (2, ..6) => 0.0,
            (2, 6..12) => sine(i - 6, 6.0),
            _ => sine(i, 18.0),
        };
        Kernels {
            window: analysis_window(),
            matrix: std::array::from_fn(|i| std::array::from_fn(|j| ((2 * i + 1) as f64 * j as f64 * PI / 64.0).cos() as f32)),
            long: std::array::from_fn(|kind| {
                std::array::from_fn(|k| {
                    std::array::from_fn(|i| (window(kind, i) * (PI / 72.0 * ((2 * i + 19) * (2 * k + 1)) as f64).cos() / 9.0) as f32)
                })
            }),
            short: std::array::from_fn(|k| {
                std::array::from_fn(|i| (sine(i, 6.0) * (PI / 24.0 * ((2 * i + 7) * (2 * k + 1)) as f64).cos() / 3.0) as f32)
            }),
            alias: alias_coefficients(),
        }
    })
}

/// The dot product, summed in lanes so that it vectorizes.
fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut lanes = [0f32; 4];
    let (a4, a_rest) = a.as_chunks::<4>();
    let (b4, b_rest) = b.as_chunks::<4>();
    for (x, y) in a4.iter().zip(b4) {
        for k in 0..4 {
            lanes[k] += x[k] * y[k];
        }
    }
    lanes.iter().sum::<f32>() + a_rest.iter().zip(b_rest).map(|(x, y)| x * y).sum::<f32>()
}

/// The filterbank of one channel.
pub(crate) struct Analysis {
    /// The last 480 samples of the input before the current granule, and that granule.
    history: Vec<f32>,
    previous: Box<[[f32; SLOTS]; SUBBANDS]>,
    current: Box<[[f32; SLOTS]; SUBBANDS]>,
}

impl Analysis {
    pub fn new() -> Self {
        Analysis { history: vec![0.0; 480 + GRANULE], previous: Box::new([[0.0; SLOTS]; SUBBANDS]), current: Box::new([[0.0; SLOTS]; SUBBANDS]) }
    }

    /// Splits the next 576 samples into subbands.
    fn split(&mut self, pcm: &[f32]) {
        let k = kernels();
        self.history.copy_within(GRANULE.., 0);
        for (h, x) in self.history[480..].iter_mut().zip(pcm) {
            *h = *x;
        }
        for slot in 0..SLOTS {
            // The newest of the 512 samples is at the end, the window's first coefficient on it.
            let x = &self.history[slot * 32..slot * 32 + 512];
            let mut y = [0f32; 64];
            for (block, c) in x.as_chunks::<64>().0.iter().rev().zip(k.window.as_chunks::<64>().0) {
                for ((y, c), x) in y.iter_mut().zip(c).zip(block.iter().rev()) {
                    *y += c * x;
                }
            }
            // cos((2i + 1)(k - 16)pi/64) is even around k = 16 and odd around k = 48.
            let folded: [f32; 32] = std::array::from_fn(|j| match j {
                0 => y[16],
                1..=16 => y[16 + j] + y[16 - j],
                _ => y[16 + j] - y[80 - j],
            });
            for (sb, row) in k.matrix.iter().enumerate() {
                let v = dot(row, &folded);
                // Frequency inversion: odd time slots of the odd subbands (§2.4.3.4.10.5).
                self.current[sb][slot] = if sb & slot & 1 == 1 { -v } else { v };
            }
        }
    }

    /// Transforms the next 576 samples together with the 576 before them. The lines of a short
    /// block come out as `xr[3 * line + window]`.
    pub fn granule(&mut self, pcm: &[f32], block: Block, xr: &mut [f32; GRANULE]) {
        std::mem::swap(&mut self.previous, &mut self.current);
        self.split(pcm);
        let k = kernels();
        let mut z = [0f32; 36];
        for (sb, lines) in xr.as_chunks_mut::<SLOTS>().0.iter_mut().enumerate() {
            z[..SLOTS].copy_from_slice(&self.previous[sb]);
            z[SLOTS..].copy_from_slice(&self.current[sb]);
            let kernel = match block {
                Block::Long => &k.long[0],
                Block::Start => &k.long[1],
                Block::Stop => &k.long[2],
                Block::Short => {
                    for w in 0..3 {
                        for (line, row) in k.short.iter().enumerate() {
                            lines[3 * line + w] = dot(row, &z[6 + 6 * w..18 + 6 * w]);
                        }
                    }
                    continue;
                }
            };
            for (line, row) in lines.iter_mut().zip(kernel) {
                *line = dot(row, &z);
            }
        }
        if block != Block::Short {
            for sb in 1..SUBBANDS {
                for (i, (cs, ca)) in k.alias.iter().enumerate() {
                    let (up, down) = (18 * sb - 1 - i, 18 * sb + i);
                    let (a, b) = (xr[up], xr[down]);
                    xr[up] = a * cs + b * ca;
                    xr[down] = b * cs - a * ca;
                }
            }
        }
    }
}
