//! The psychoacoustic model: how much noise each scalefactor band can hide.
//!
//! Built from the published ideas behind model 2 of ISO/IEC 11172-3 Annex D: a windowed Fourier
//! transform, a tonality estimate from how well each bin is predicted by the two transforms before
//! it, spreading over the critical-band scale (Schroeder's function), and a rule against pre-echo
//! that lets a threshold rise only slowly. Short blocks get a transform per window and no tonality.

use std::sync::Arc;

use rustfft::num_complex::Complex;
use rustfft::{Fft, FftPlanner};

use crate::tables::{bark, threshold_in_quiet_db};

/// Transform lengths for long and short windows.
const LONG: usize = 1024;
const SHORT: usize = 256;
/// Input samples that are needed before the middle of a long window.
pub(crate) const LONG_HALF: usize = LONG / 2;
pub(crate) const SHORT_HALF: usize = SHORT / 2;
/// Width of a partition in Bark.
const PARTITION_BARK: f64 = 0.33;
/// How far below a tone and below a noise the noise they mask lies, dB.
const TONE_MASKS_NOISE_DB: f32 = 20.0;
const NOISE_MASKS_NOISE_DB: f32 = 7.5;
/// The same for the windows of short blocks, whose tonality is not known.
const SHORT_MASK_DB: f32 = 13.0;
/// The least the rule against pre-echo leaves of a threshold. Block switching does most of that work,
/// and a threshold near nothing would take the bits from everything else in the frame.
const LEAST_HELD: f32 = 0.3;
/// Level of a full-scale sine for the threshold in quiet, dB SPL.
const FULL_SCALE_SPL: f64 = 96.0;

/// The energy the threshold in quiet stands for at `hz`; a full-scale sine has 1.
pub(crate) fn quiet_energy(hz: f64) -> f32 {
    10f64.powf((threshold_in_quiet_db(hz).min(110.0) - FULL_SCALE_SPL) / 10.0) as f32
}

/// A transform length with its partitions, and the scalefactor bands its thresholds are for.
struct Resolution {
    fft: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    /// First bin of each partition, and the end of the last.
    edges: Vec<usize>,
    /// `spread[to][from]`, each row scaled so that a flat spectrum stays as it is.
    spread: Vec<Vec<f32>>,
    /// Per scalefactor band: each bin it covers and how much of it.
    bands: Vec<Vec<(usize, f32)>>,
    scratch: Vec<Complex<f32>>,
    buffer: Vec<Complex<f32>>,
}

impl Resolution {
    /// `lines` is the number of frequency lines `bands` has its boundaries in.
    fn new(planner: &mut FftPlanner<f32>, n: usize, rate: f64, bands: &[u16], lines: f64) -> Resolution {
        let fft = planner.plan_fft_forward(n);
        let hann = |i: usize| 0.5 - 0.5 * (std::f64::consts::TAU * (i as f64 + 0.5) / n as f64).cos();
        let power: f64 = (0..n).map(|i| hann(i) * hann(i)).sum();
        // A sine of amplitude 1 then has the energy 1 over the bins up to half the sample rate.
        let scale = (4.0 / (n as f64 * power)).sqrt();
        let hz = rate / n as f64;
        let mut edges = vec![0];
        let mut from = 0.0;
        for bin in 1..n / 2 {
            let z = bark(bin as f64 * hz);
            if z - from >= PARTITION_BARK {
                edges.push(bin);
                from = z;
            }
        }
        edges.push(n / 2);
        let centres: Vec<f64> = edges.windows(2).map(|w| bark((w[0] + w[1] - 1) as f64 / 2.0 * hz)).collect();
        let spread = centres
            .iter()
            .map(|to| {
                let row: Vec<f64> = centres
                    .iter()
                    .map(|by| {
                        let dz = to - by + 0.474;
                        10f64.powf((15.81 + 7.5 * dz - 17.5 * (1.0 + dz * dz).sqrt()) / 10.0)
                    })
                    .collect();
                let sum: f64 = row.iter().sum();
                row.iter().map(|v| (v / sum) as f32).collect()
            })
            .collect();
        let per_line = (n / 2) as f64 / lines;
        let bands = bands
            .windows(2)
            .map(|w| {
                let (a, b) = (f64::from(w[0]) * per_line, f64::from(w[1]) * per_line);
                (a as usize..(b.ceil() as usize).min(n / 2)).map(|bin| (bin, (b.min(bin as f64 + 1.0) - a.max(bin as f64)) as f32)).collect()
            })
            .collect();
        Resolution {
            window: (0..n).map(|i| (hann(i) * scale) as f32).collect(),
            scratch: vec![Complex::default(); fft.get_inplace_scratch_len()],
            buffer: vec![Complex::default(); n],
            fft,
            edges,
            spread,
            bands,
        }
    }

    /// The spectra of two real signals, from one complex transform.
    fn transform(&mut self, a: &[f32], b: &[f32], out: &mut [Vec<Complex<f32>>; 2]) {
        for (((z, w), a), b) in self.buffer.iter_mut().zip(&self.window).zip(a).zip(b) {
            *z = Complex::new(a * w, b * w);
        }
        self.fft.process_with_scratch(&mut self.buffer, &mut self.scratch);
        let n = self.buffer.len();
        let [one, two] = out;
        for (k, (p, q)) in one.iter_mut().zip(two.iter_mut()).enumerate() {
            let (z, m) = (self.buffer[k], self.buffer[(n - k) % n].conj());
            *p = (z + m) * 0.5;
            let d = (z - m) * 0.5;
            *q = Complex::new(d.im, -d.re);
        }
    }

    /// The noise energy that each band can take. `masking` gives the threshold of
    /// a partition from its number, spread energy and spread unpredictable energy.
    fn hidden(&self, energy: &[f32], unpredictable: Option<&[f32]>, mut masking: impl FnMut(usize, f32, f32) -> f32, out: &mut [f32]) {
        let mut per_bin = [0f32; LONG / 2];
        let sums = |v: &[f32]| -> Vec<f32> { self.edges.windows(2).map(|w| v[w[0]..w[1]].iter().sum()).collect() };
        let e = sums(energy);
        let c = unpredictable.map(sums);
        for (p, (row, w)) in self.spread.iter().zip(self.edges.windows(2)).enumerate() {
            let over = |v: &[f32]| row.iter().zip(v).map(|(s, v)| s * v).sum::<f32>();
            let spread = over(&e);
            let threshold = masking(p, spread, c.as_deref().map_or(spread, over));
            per_bin[w[0]..w[1]].fill(threshold / (w[1] - w[0]) as f32);
        }
        for (r, bins) in out.iter_mut().zip(&self.bands) {
            *r = bins.iter().map(|(bin, part)| per_bin[*bin] * part).sum();
        }
    }
}

/// What the model remembers of one channel's long windows.
struct Memory {
    /// Unit phasors and magnitudes of the last two transforms.
    before: [(Vec<Complex<f32>>, Vec<f32>); 2],
    /// Thresholds of the last two granules, per partition.
    thresholds: [Vec<f32>; 2],
}

pub(crate) struct Model {
    long: Resolution,
    short: Resolution,
    memory: [Memory; 2],
    spectra: [Vec<Complex<f32>>; 2],
}

impl Model {
    pub fn new(rate: u32, long_bands: &[u16], short_bands: &[u16]) -> Model {
        let mut planner = FftPlanner::new();
        let long = Resolution::new(&mut planner, LONG, f64::from(rate), long_bands, 576.0);
        let short = Resolution::new(&mut planner, SHORT, f64::from(rate), short_bands, 192.0);
        let bins = || (vec![Complex::default(); LONG / 2], vec![0f32; LONG / 2]);
        let memory = || Memory { before: [bins(), bins()], thresholds: [vec![0.0; long.spread.len()], vec![0.0; long.spread.len()]] };
        Model { memory: [memory(), memory()], spectra: [vec![Complex::default(); LONG / 2], vec![Complex::default(); LONG / 2]], long, short }
    }

    /// The noise energies that the 22 long bands of both channels hide, from the 1024
    /// samples around the middle of the granule's window. Call it for every granule, as it
    /// predicts each from the two before.
    pub fn long(&mut self, a: &[f32], b: &[f32], out: &mut [[f32; 39]; 2]) {
        self.long.transform(a, b, &mut self.spectra);
        for ((spectrum, memory), out) in self.spectra.iter().zip(&mut self.memory).zip(out) {
            let mut energy = [0f32; LONG / 2];
            let mut chaos = [0f32; LONG / 2];
            let [(u1, r1), (u2, r2)] = &mut memory.before;
            for (k, x) in spectrum.iter().enumerate() {
                let e = x.norm_sqr();
                let r = e.sqrt();
                let unit = if r > 1e-15 { x / r } else { Complex::new(1.0, 0.0) };
                // The steady continuation of the last two transforms.
                let guess = u1[k] * u1[k] * u2[k].conj() * (2.0 * r1[k] - r2[k]);
                let miss = (x - guess).norm() / (r + (2.0 * r1[k] - r2[k]).abs() + 1e-15);
                energy[k] = e;
                chaos[k] = e * miss.min(1.0);
                // The oldest is not needed any more: the new one takes its place.
                u2[k] = unit;
                r2[k] = r;
            }
            memory.before.swap(0, 1);
            let [last, older] = &mut memory.thresholds;
            let masking = |p: usize, energy: f32, chaos: f32| {
                let tonality = (-0.299 - 0.43 * (chaos / (energy + 1e-20)).max(1e-6).ln()).clamp(0.0, 1.0);
                let db = tonality * TONE_MASKS_NOISE_DB + (1.0 - tonality) * NOISE_MASKS_NOISE_DB;
                let threshold = energy * 10f32.powf(-0.1 * db);
                let held = threshold.min(2.0 * last[p]).min(16.0 * older[p]).max(threshold * LEAST_HELD);
                older[p] = threshold;
                held
            };
            self.long.hidden(&energy, Some(&chaos), masking, out);
            memory.thresholds.swap(0, 1);
        }
    }

    /// The same for the 13 bands of one short window, as `out[3 * band + window]`.
    pub fn short(&mut self, a: &[f32], b: &[f32], window: usize, out: &mut [[f32; 39]; 2]) {
        let mut spectra = [vec![Complex::default(); SHORT / 2], vec![Complex::default(); SHORT / 2]];
        self.short.transform(a, b, &mut spectra);
        let drop = 10f32.powf(-0.1 * SHORT_MASK_DB);
        for (spectrum, out) in spectra.iter().zip(out) {
            let mut energy = [0f32; SHORT / 2];
            for (e, x) in energy.iter_mut().zip(spectrum) {
                *e = x.norm_sqr();
            }
            let mut hidden = [0f32; 13];
            self.short.hidden(&energy, None, |_, energy, _| energy * drop, &mut hidden);
            for (band, r) in hidden.iter().enumerate() {
                out[3 * band + window] = *r;
            }
        }
    }
}
