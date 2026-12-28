//! Framing, block switching, stereo coding, the bit reservoir and the rate control.

use std::collections::VecDeque;

use crate::bits::BitWriter;
use crate::filterbank::{Analysis, Block, GRANULE};
use crate::psy::{LONG_HALF, Model, SHORT_HALF, quiet_energy};
use crate::quantize::{Coded, Edges, Granule, MAX_BITS, edges};
use crate::tables::{BITRATES, LONG_BANDS, RATES, SHORT_BANDS};
use crate::{Config, Error, Rate, Result};

/// Samples per channel in a frame.
pub(crate) const FRAME: usize = 2 * GRANULE;
/// Samples by which a decoder's output lags the input: 481 of the two polyphase filters and 576
/// of the overlapping transforms.
pub(crate) const DELAY: usize = 1057;
/// Samples the analysis filter lags its input, about the middle of its window: input sample `n`
/// peaks at time `n + LAG` of the subbands.
const LAG: usize = 240;
/// Input kept before the current frame, for the model's transforms.
const BACK: usize = 1024;
/// Input after the current frame that the search for attacks looks at.
const AHEAD: usize = GRANULE - LAG;
/// The largest Layer III frame, bytes: 320 kbit/s at 32 kHz. Whatever plays such a file can hold
/// this much, so a frame with the reservoir before it is never made larger.
const MAX_HELD: usize = 1440;
/// The farthest back `main_data_begin` can point, bytes.
const MAX_BACK: usize = 511;
/// Samples whose energy is compared to find an attack: two subband slots.
const PIECE: usize = 64;
const PIECES: usize = GRANULE / PIECE;
/// An attack is this many times stronger than the average before it.
const ATTACK: f32 = 9.0;
/// Range of the noise offset, dB.
const FINEST: f32 = -48.0;
const COARSEST: f32 = 60.0;
/// At this offset every band is zero: nothing that is clamped to a few times full scale is louder.
const HOPELESS: f32 = 200.0;

/// The noise offset of each VBR quality, dB.
const VBR_OFFSETS: [f32; 10] = [-12.0, -9.5, -7.0, -5.0, -3.0, -1.0, 1.0, 3.0, 5.0, 7.0];

/// One frame waiting for its main data: header and side information, and the room behind them.
type Pending = (Vec<u8>, usize);

pub(crate) struct Core {
    channels: usize,
    rate: Rate,
    rate_index: usize,
    joint: bool,
    edges: Edges,
    /// Noise energy nobody hears, per band, for long and for short blocks.
    quiet: [Vec<f32>; 2],
    /// Gain of each line, for the low-pass, and its frequency.
    lowpass: Vec<f32>,
    pub cutoff_hz: f64,
    model: Model,
    analysis: Vec<Analysis>,
    /// Input per channel; `BACK` samples of it are before the current frame.
    input: Vec<Vec<f32>>,
    /// Energies of the pieces of the granule before the one looked at next.
    pieces: Vec<[f32; PIECES]>,
    /// Which halves of the granules around the current one hold an attack: before slot 12, and
    /// from slot 6 on.
    attacks: VecDeque<[bool; 2]>,
    last_block: Block,
    pending: VecDeque<Pending>,
    /// Main data from the first pending frame on, and the room in all pending frames.
    main: Vec<u8>,
    room: usize,
    padding: u64,
    /// The noise offset the constant bit rate has been settling at.
    offset: f32,
    pub frames: u64,
}

impl Core {
    pub fn new(cfg: &Config) -> Result<Core> {
        let rate_index = RATES.iter().position(|r| *r == cfg.sample_rate).ok_or(Error::SampleRate(cfg.sample_rate))?;
        if !(1..=2).contains(&cfg.channels) {
            return Err(Error::Channels(cfg.channels));
        }
        let cutoff_hz = match cfg.rate {
            Rate::Constant(kbps) if !BITRATES.contains(&kbps) => return Err(Error::Bitrate(kbps)),
            Rate::Variable(q) if usize::from(q) >= VBR_OFFSETS.len() => return Err(Error::Quality(q)),
            Rate::Constant(kbps) => constant_cutoff(kbps, cfg.channels),
            Rate::Variable(q) => (20_500.0 - 450.0 * f64::from(q)).min(20_000.0),
        }
        .min(f64::from(cfg.sample_rate) / 2.0);
        let line_hz = f64::from(cfg.sample_rate) / 2.0 / GRANULE as f64;
        let (long, short) = (&LONG_BANDS[rate_index], &SHORT_BANDS[rate_index]);
        let quiet = |bands: &[u16], hz: f64, repeat: usize| -> Vec<f32> {
            let of = |w: &[u16]| (w[0]..w[1]).map(|l| quiet_energy((f64::from(l) + 0.5) * hz)).fold(f32::MAX, f32::min);
            bands.windows(2).flat_map(|w| std::iter::repeat_n(of(w), repeat)).collect()
        };
        let end = cutoff_hz / line_hz;
        Ok(Core {
            channels: cfg.channels,
            rate: cfg.rate,
            rate_index,
            joint: cfg.joint_stereo && cfg.channels == 2,
            edges: edges(long, short),
            quiet: [quiet(long, line_hz, 1), quiet(short, 3.0 * line_hz, 3)],
            lowpass: (0..GRANULE).map(|l| ((end - l as f64) / 8.0).clamp(0.0, 1.0) as f32).collect(),
            cutoff_hz,
            model: Model::new(cfg.sample_rate, long, short),
            analysis: (0..cfg.channels).map(|_| Analysis::new()).collect(),
            input: vec![vec![0.0; BACK]; cfg.channels],
            pieces: vec![[0.0; PIECES]; cfg.channels],
            attacks: VecDeque::from([[false; 2]]),
            last_block: Block::Long,
            pending: VecDeque::new(),
            main: Vec::new(),
            room: 0,
            padding: 0,
            offset: 0.0,
            frames: 0,
        })
    }

    /// Takes in samples; a value that is not finite counts as silence.
    pub fn push(&mut self, planar: &[&[f32]], frames: usize) {
        for (buffer, samples) in self.input.iter_mut().zip(planar) {
            let end = buffer.len() + frames;
            buffer.extend(samples.iter().take(frames).map(|v| if v.is_finite() { v.clamp(-4.0, 4.0) } else { 0.0 }));
            buffer.resize(end, 0.0);
        }
    }

    /// Encodes the frames whose input, and what comes after it, is there.
    pub fn drain(&mut self, out: &mut Vec<Vec<u8>>) {
        let mut at = 0;
        while self.input[0].len() >= at + BACK + FRAME + AHEAD {
            self.frame(at + BACK);
            self.emit(out, false);
            at += FRAME;
        }
        if at > 0 {
            self.input.iter_mut().for_each(|i| drop(i.drain(..at)));
        }
    }

    /// Encodes until `frames` are done, with silence after the input, and gives back all of them.
    pub fn finish(&mut self, frames: u64, out: &mut Vec<Vec<u8>>) {
        while self.frames < frames {
            for i in &mut self.input {
                i.resize(BACK + FRAME + AHEAD, 0.0);
            }
            self.drain(out);
        }
        self.main.resize(self.room, 0);
        self.emit(out, true);
    }

    /// Looks for attacks in the next granule: `from` is where it starts in the input.
    fn find_attacks(&mut self, from: usize) {
        let mut found = [false; 2];
        for (input, before) in self.input.iter().zip(&mut self.pieces) {
            // A granule of the subbands starts `LAG` samples earlier in the input.
            let start = from - LAG;
            let now: [f32; PIECES] = std::array::from_fn(|p| {
                let piece = input.get(start + p * PIECE - 1..).unwrap_or(&[]);
                piece.windows(2).take(PIECE).map(|w| (w[1] - w[0]) * (w[1] - w[0])).sum()
            });
            for (p, energy) in now.iter().enumerate() {
                let average = (before[p..].iter().chain(&now[..p]).sum::<f32>()) / PIECES as f32;
                if *energy > ATTACK * average + 1e-6 {
                    found[0] |= p < 6;
                    found[1] |= p >= 3;
                }
            }
            *before = now;
        }
        self.attacks.push_back(found);
    }

    /// The window of the next granule, whose input starts at `from`: short ones around attacks,
    /// and the sloped ones that have to be next to them.
    fn next_block(&mut self, from: usize) -> Block {
        while self.attacks.len() < 3 {
            self.find_attacks(from + (self.attacks.len() - 1) * GRANULE);
        }
        let short = |g: usize| self.attacks[g][0] || g > 0 && self.attacks[g - 1][1];
        let next_short = self.attacks[2][0] || self.attacks[1][1];
        let block = match (self.last_block, short(1), next_short) {
            (_, true, _) | (Block::Start, ..) => Block::Short,
            (Block::Short, false, true) => Block::Short,
            (Block::Short, false, false) => Block::Stop,
            (_, false, true) => Block::Start,
            (_, false, false) => Block::Long,
        };
        self.attacks.pop_front();
        self.last_block = block;
        block
    }

    /// Encodes the frame whose input starts at `from`.
    fn frame(&mut self, from: usize) {
        // Granules in the order they are written: both channels of one, then of the other.
        let mut plain: Vec<Granule> = Vec::with_capacity(4);
        let mut mid_side: Vec<Granule> = Vec::with_capacity(4);
        for start in [from, from + GRANULE] {
            let block = self.next_block(start);
            let hidden = self.hidden(start, block);
            let mut lines = [[0f32; GRANULE]; 2];
            for ((analysis, input), xr) in self.analysis.iter_mut().zip(&self.input).zip(&mut lines) {
                analysis.granule(&input[start..start + GRANULE], block, xr);
                xr.iter_mut().zip(&self.lowpass).for_each(|(x, g)| *x *= g);
            }
            let quiet = &self.quiet[usize::from(block == Block::Short)];
            for (xr, hidden) in lines.iter().zip(&hidden).take(self.channels) {
                let mut g = Granule::new(block, xr, &self.edges);
                g.allow(hidden.iter().zip(quiet).map(|(h, q)| h.max(*q)), &self.edges);
                plain.push(g);
            }
            if self.joint {
                let [left, right] = &lines;
                let half = std::f32::consts::FRAC_1_SQRT_2;
                let (l, r) = (&plain[plain.len() - 2], &plain[plain.len() - 1]);
                // Noise in either of the two ends up in both ears: neither may hear it.
                let allowed: Vec<f32> = l.allowed().iter().zip(r.allowed()).map(|(l, r)| l.min(*r)).collect();
                for sign in [half, -half] {
                    let xr: [f32; GRANULE] = std::array::from_fn(|i| left[i] * half + right[i] * sign);
                    let mut g = Granule::new(block, &xr, &self.edges);
                    g.allow(allowed.iter().copied(), &self.edges);
                    mid_side.push(g);
                }
            }
        }
        let entropy = |granules: &[Granule]| -> f32 {
            let of = |g: &Granule| Granule::entropy(g.energy(), g.allowed(), &self.edges[usize::from(g.block == Block::Short)]);
            granules.iter().map(of).sum()
        };
        let use_mid_side = self.joint && entropy(&mid_side) < entropy(&plain);
        let mut granules = if use_mid_side { mid_side } else { plain };
        self.write(&mut granules, use_mid_side);
        self.frames += 1;
    }

    /// The noise energy that the sound hides in each band, for both channels.
    fn hidden(&mut self, start: usize, block: Block) -> [[f32; 39]; 2] {
        let [a, b] = [&self.input[0], &self.input[self.channels - 1]];
        let mut out = [[0f32; 39]; 2];
        // The granule's window is centred on the start of its new samples.
        let centre = start - LAG;
        let long = centre - LONG_HALF..centre + LONG_HALF;
        self.model.long(&a[long.clone()], &b[long], &mut out);
        if block == Block::Short {
            for w in 0..3 {
                let centre = centre + 192 * w - 192;
                let short = centre - SHORT_HALF..centre + SHORT_HALF;
                self.model.short(&a[short.clone()], &b[short], w, &mut out);
            }
        }
        out
    }

    fn side_info_len(&self) -> usize {
        side_info_len(self.channels)
    }

    /// Quantizes the granules to the bits the rate control gives them and queues the frame.
    fn write(&mut self, granules: &mut [Granule], mid_side: bool) {
        let head = 4 + self.side_info_len();
        // Bytes left over in the frames before this one.
        let held = self.room - self.main.len();
        let (index, pad, coded) = match self.rate {
            Rate::Constant(kbps) => {
                let index = BITRATES.iter().position(|b| *b == kbps).unwrap_or(0);
                let pad = self.pad(index);
                let own = frame_len(index, self.rate_index, pad) - head;
                let keep = reservoir(index, self.rate_index);
                (index, pad, self.constant(granules, 8 * own, 8 * held, 8 * keep))
            }
            Rate::Variable(q) => {
                let largest = BITRATES.len() - 1;
                let most = 8 * (frame_len(largest, self.rate_index, false) - head + held);
                let offset = VBR_OFFSETS[usize::from(q)];
                let mut coded = code(granules, &self.edges, offset);
                if bits(&coded) > most {
                    coded = fit(granules, &self.edges, offset, most).1;
                }
                let need = bits(&coded).div_ceil(8);
                let index = (0..largest).find(|i| frame_len(*i, self.rate_index, false) - head + held >= need);
                (index.unwrap_or(largest), false, coded)
            }
        };
        let len = frame_len(index, self.rate_index, pad);
        let mut main = BitWriter::default();
        for (c, g) in coded.iter().zip(granules.iter()) {
            c.write_main_data(g, &mut main, &self.edges);
        }
        let mut main = main.finish();
        // Leave no more behind than the next frame can point back to.
        let own = len - head;
        let next = if matches!(self.rate, Rate::Constant(_)) { index } else { BITRATES.len() - 1 };
        let least = (held + own).saturating_sub(reservoir(next, self.rate_index));
        if main.len() < least {
            main.resize(least, 0);
        }
        self.pending.push_back((self.head(index, pad, mid_side, held, &coded), own));
        self.room += own;
        self.main.extend_from_slice(&main);
    }

    /// The granules coded at a constant bit rate: a frame of `own` bits, with `held` bits left
    /// from before and `keep` the most that can be left for later.
    fn constant(&mut self, granules: &mut [Granule], own: usize, held: usize, keep: usize) -> Vec<Coded> {
        let most = own + held;
        let least = most.saturating_sub(keep);
        // The same offset as before gives the same quality as before: keep it as long as the
        // reservoir evens it out.
        let mut coded = code(granules, &self.edges, self.offset);
        let used = bits(&coded);
        let mut offset = self.offset;
        if used > most {
            (offset, coded) = fit(granules, &self.edges, self.offset, most);
        } else if used < least {
            (offset, coded) = fit(granules, &self.edges, self.offset, least.midpoint(most));
        }
        // Lean towards a reservoir that is half full.
        let left = most.saturating_sub(bits(&coded)) as f32;
        let lean = if keep > 0 { (0.5 - left / keep as f32) * 1.2 } else { 0.0 };
        self.offset = (self.offset + 0.35 * (offset - self.offset) + lean).clamp(FINEST, COARSEST);
        coded
    }

    /// Whether the next frame needs a padding byte for the bit rate to come out right.
    fn pad(&mut self, index: usize) -> bool {
        let rate = u64::from(RATES[self.rate_index]);
        self.padding += 144_000 * u64::from(BITRATES[index]) % rate;
        let pad = self.padding >= rate;
        if pad {
            self.padding -= rate;
        }
        pad
    }

    fn head(&self, index: usize, pad: bool, mid_side: bool, held: usize, coded: &[Coded]) -> Vec<u8> {
        let mut w = BitWriter::default();
        header(&mut w, index, self.rate_index, pad, self.channels, self.joint.then_some(mid_side));
        w.put(held as u32, 9);
        w.put(0, if self.channels == 1 { 5 } else { 3 });
        w.put(0, 4 * self.channels as u32); // scfsi: every granule has its own scalefactors
        coded.iter().for_each(|c| c.write_side_info(&mut w));
        w.finish()
    }

    /// Hands out the frames whose room is filled.
    fn emit(&mut self, out: &mut Vec<Vec<u8>>, all: bool) {
        let mut at = 0;
        while let Some((_, own)) = self.pending.front() {
            let own = *own;
            if self.main.len() < at + own && !all {
                break;
            }
            if let Some((mut frame, _)) = self.pending.pop_front() {
                frame.extend_from_slice(&self.main[at..at + own]);
                out.push(frame);
                at += own;
            }
        }
        self.main.drain(..at);
        self.room -= at;
    }
}

/// Codes all granules with the noise `offset` dB from what they hide.
fn code(granules: &mut [Granule], edges: &Edges, offset: f32) -> Vec<Coded> {
    granules.iter_mut().map(|g| code_one(g, edges, offset)).collect()
}

/// Codes one granule at `offset`, or at the first coarser one that its length field can hold.
fn code_one(g: &mut Granule, edges: &Edges, offset: f32) -> Coded {
    let mut offset = offset;
    loop {
        let coded = g.quantize(offset, edges, true);
        if coded.bits() <= MAX_BITS || offset > HOPELESS {
            return coded;
        }
        offset += 1.0;
    }
}

fn bits(coded: &[Coded]) -> usize {
    coded.iter().map(Coded::bits).sum()
}

/// The finest coding that takes at most `most` bits, and its offset; `guess` is near it.
fn fit(granules: &mut [Granule], edges: &Edges, guess: f32, most: usize) -> (f32, Vec<Coded>) {
    let mut fits = |offset: f32| {
        let of = granules.iter_mut().map(|g| g.quantize(offset, edges, false).bits().min(MAX_BITS));
        of.sum::<usize>() <= most
    };
    let (mut fine, mut coarse, mut step) = (guess, guess, 1.0);
    if fits(guess) {
        while fine > FINEST && fits(fine) {
            coarse = fine;
            fine -= step;
            step *= 2.0;
        }
    } else {
        while coarse < HOPELESS && !fits(coarse) {
            fine = coarse;
            coarse += step;
            step *= 2.0;
        }
    }
    while coarse - fine > 0.1 {
        let middle = 0.5 * (fine + coarse);
        if fits(middle) { coarse = middle } else { fine = middle }
    }
    loop {
        let coded = code(granules, edges, coarse);
        if bits(&coded) <= most || coarse > HOPELESS {
            return (coarse, coded);
        }
        coarse += 0.25;
    }
}

pub(crate) fn side_info_len(channels: usize) -> usize {
    if channels == 1 { 17 } else { 32 }
}

/// Bytes of a frame.
pub(crate) fn frame_len(index: usize, rate_index: usize, pad: bool) -> usize {
    (144_000 * BITRATES[index] / RATES[rate_index]) as usize + usize::from(pad)
}

/// The most main data that can wait from before a frame of this bit rate, bytes.
fn reservoir(index: usize, rate_index: usize) -> usize {
    MAX_HELD.saturating_sub(frame_len(index, rate_index, true)).min(MAX_BACK)
}

/// A frame header (§2.4.1.3). `joint` says whether a joint stereo frame is coded as mid and side.
pub(crate) fn header(w: &mut BitWriter, index: usize, rate_index: usize, pad: bool, channels: usize, joint: Option<bool>) {
    w.put(0xFFF, 12); // syncword, with the MPEG-1 bit
    w.put(1, 1);
    w.put(0b01, 2); // Layer III
    w.put(1, 1); // no CRC
    w.put(index as u32 + 1, 4);
    w.put(rate_index as u32, 2);
    w.put(u32::from(pad), 1);
    w.put(0, 1);
    w.put(if channels == 1 { 3 } else { u32::from(joint.is_some()) }, 2);
    w.put(if joint == Some(true) { 2 } else { 0 }, 2);
    w.put(0b01, 2); // no copyright, original
    w.put(0, 2); // no emphasis
}

/// The low-pass for a constant bit rate: what the bits can carry well. Stereo counts as 1.6
/// channels, as the two mostly share.
fn constant_cutoff(kbps: u32, channels: usize) -> f64 {
    let per_channel = f64::from(kbps) / if channels == 1 { 1.0 } else { 1.6 };
    const STEPS: [(f64, f64); 11] = [
        (140.0, 20_000.0),
        (120.0, 19_000.0),
        (100.0, 18_000.0),
        (80.0, 16_500.0),
        (64.0, 15_000.0),
        (56.0, 13_500.0),
        (48.0, 12_000.0),
        (40.0, 10_500.0),
        (32.0, 9_000.0),
        (24.0, 7_000.0),
        (0.0, 5_500.0),
    ];
    STEPS.iter().find(|s| per_channel >= s.0).map_or(5_500.0, |s| s.1)
}
