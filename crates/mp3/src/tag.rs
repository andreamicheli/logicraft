//! The info frame at the start of an MP3: a silent frame whose main data holds the number of
//! frames and bytes, a table for seeking, and the samples to drop at both ends (from the published
//! "MP3 Info Tag revision 1" description).

use crate::bits::BitWriter;
use crate::encoder::{DELAY, FRAME, frame_len, header, side_info_len};
use crate::tables::{BITRATES, RATES};
use crate::{Config, Rate};

/// The delay of a decoder, which players that read the tag add to the encoder's themselves.
const DECODER_DELAY: usize = 529;
/// "Xing" or "Info", flags, frames, bytes, 100 seek points and the quality.
const HEAD: usize = 120;
const EXTENSION: usize = 36;

/// What the info frame says about the stream after it.
pub(crate) struct Info<'a> {
    /// Bytes of every frame.
    pub sizes: &'a [u16],
    /// Samples per channel that were encoded.
    pub samples: u64,
    /// CRC-16 of the frames.
    pub crc: u16,
    pub cutoff_hz: f64,
}

/// The bit rate of the info frame: the stream's, if the tag fits a frame of it.
fn bitrate_index(cfg: &Config, rate_index: usize) -> usize {
    let need = 4 + side_info_len(cfg.channels) + HEAD + EXTENSION;
    let first = match cfg.rate {
        Rate::Constant(kbps) => BITRATES.iter().position(|b| *b == kbps).unwrap_or(0),
        Rate::Variable(_) => 0,
    };
    (first..BITRATES.len()).find(|i| frame_len(*i, rate_index, false) >= need).unwrap_or(BITRATES.len() - 1)
}

fn rate_index(cfg: &Config) -> usize {
    RATES.iter().position(|r| *r == cfg.sample_rate).unwrap_or(0)
}

/// Bytes of the info frame.
pub(crate) fn len(cfg: &Config) -> usize {
    let r = rate_index(cfg);
    frame_len(bitrate_index(cfg, r), r, false)
}

/// The info frame.
pub(crate) fn frame(cfg: &Config, info: &Info) -> Vec<u8> {
    let rate_index = rate_index(cfg);
    let index = bitrate_index(cfg, rate_index);
    let len = frame_len(index, rate_index, false);
    let mut w = BitWriter::default();
    header(&mut w, index, rate_index, false, cfg.channels, (cfg.joint_stereo && cfg.channels == 2).then_some(false));
    let mut out = w.finish();
    out.resize(4 + side_info_len(cfg.channels), 0);

    let constant = matches!(cfg.rate, Rate::Constant(_));
    let frames = info.sizes.len();
    let bytes = len + info.sizes.iter().map(|s| usize::from(*s)).sum::<usize>();
    let u32s = |v: usize| u32::try_from(v).unwrap_or(u32::MAX).to_be_bytes();
    out.extend(if constant { b"Info" } else { b"Xing" });
    out.extend(15u32.to_be_bytes()); // frames, bytes, seek points and quality follow
    out.extend(u32s(frames));
    out.extend(u32s(bytes));
    out.extend(seek_points(info.sizes, len, bytes));
    let quality = match cfg.rate {
        Rate::Constant(_) => 100,
        Rate::Variable(q) => 100 - 10 * u32::from(q),
    };
    out.extend(quality.to_be_bytes());

    // The nine characters start with the name of the tag's format: players look for it before
    // they trust the delay and the padding below. The encoder is named in the ID3 tag.
    out.extend(b"LAME-scft");
    out.push(if constant { 1 } else { 4 }); // tag revision 0, and the method: constant or variable
    out.push((info.cutoff_hz / 100.0) as u8);
    out.extend([0; 8]); // no peak and no replay gain
    out.push(0);
    out.push(match cfg.rate {
        Rate::Constant(kbps) => kbps.min(255) as u8,
        Rate::Variable(_) => BITRATES[0] as u8,
    });
    let delay = DELAY - DECODER_DELAY;
    let total = frames as u64 * FRAME as u64;
    let padding = total.saturating_sub(delay as u64 + info.samples).min(4095) as u32;
    let trim = (delay as u32) << 12 | padding;
    out.extend(&trim.to_be_bytes()[1..]);
    out.extend([0; 4]); // miscellaneous, gain, preset
    out.extend(u32s(bytes));
    out.extend(info.crc.to_be_bytes());
    out.extend(crc16(0, &out).to_be_bytes());
    out.resize(len, 0);
    out
}

/// Where each hundredth of the play time starts, in 256ths of the bytes.
fn seek_points(sizes: &[u16], first: usize, bytes: usize) -> [u8; 100] {
    let mut points = [0; 100];
    let mut done = 0;
    let mut at = first;
    for (i, p) in points.iter_mut().enumerate() {
        let frame = i * sizes.len() / 100;
        at += sizes[done..frame].iter().map(|s| usize::from(*s)).sum::<usize>();
        done = frame;
        *p = (if i == 0 { 0 } else { at * 256 / bytes.max(1) }).min(255) as u8;
    }
    points
}

/// CRC-16 with the reflected polynomial 0x8005, going on from `crc`.
pub(crate) fn crc16(crc: u16, bytes: &[u8]) -> u16 {
    bytes.iter().fold(crc, |crc, byte| (0..8).fold(crc ^ u16::from(*byte), |c, _| if c & 1 == 1 { c >> 1 ^ 0xA001 } else { c >> 1 }))
}
