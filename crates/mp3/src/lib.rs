//! An MP3 encoder: MPEG-1 Audio Layer III at 32, 44.1 and 48 kHz, mono and stereo, at a constant
//! bit rate or a constant quality, with the info frame players need to play it without gaps and
//! ID3 tags. The README says where it comes from.
//!
//! ```
//! use soundcraft_mp3::{Config, FileWriter, Rate, Tags};
//! use std::io::Cursor;
//!
//! let tone: Vec<f32> = (0..44_100).map(|i| (i as f32 * 0.06).sin() * 0.5).collect();
//! let tags = Tags { title: "Tone".into(), ..Tags::default() };
//! let mut file = FileWriter::new(Cursor::new(Vec::new()), Config::new(44_100, 1, Rate::Constant(128)), &tags)?;
//! for block in tone.chunks(1000) {
//!     file.write(&[block], block.len())?;
//! }
//! let mp3 = file.finish()?.into_inner();
//! assert_eq!(&mp3[..3], b"ID3");
//! # Ok::<(), std::io::Error>(())
//! ```

mod bits;
mod encoder;
mod file;
mod filterbank;
mod huffman;
mod huffman_tables;
mod id3;
mod psy;
mod quantize;
mod tables;
mod tag;

pub use file::FileWriter;
pub use id3::Tags;

use encoder::{Core, DELAY, FRAME};

/// The constant bit rates, kbit/s.
pub const BITRATES: [u32; 14] = tables::BITRATES;
/// The sample rates, Hz.
pub const SAMPLE_RATES: [u32; 3] = tables::RATES;
/// The worst quality [`Rate::Variable`] takes; 0 is the best.
pub const WORST_QUALITY: u8 = 9;

/// Settings the encoder cannot write.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error("an MP3 cannot have a sample rate of {0} Hz (32000, 44100 or 48000)")]
    SampleRate(u32),
    #[error("an MP3 cannot have a bit rate of {0} kbit/s")]
    Bitrate(u32),
    #[error("MP3 quality {0} is out of range (0, the best, to 9)")]
    Quality(u8),
    #[error("an MP3 has one or two channels, not {0}")]
    Channels(usize),
}

pub type Result<T> = std::result::Result<T, Error>;

/// How the bits are spent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rate {
    /// The same bit rate throughout, one of [`BITRATES`] in kbit/s.
    Constant(u32),
    /// The same quality throughout with as many bits as that takes, from 0 (the best) to
    /// [`WORST_QUALITY`].
    Variable(u8),
}

/// What to encode, and how.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    /// One of [`SAMPLE_RATES`].
    pub sample_rate: u32,
    /// 1 or 2.
    pub channels: usize,
    pub rate: Rate,
    /// Lets each stereo frame code the sum and the difference of its channels when that is cheaper.
    pub joint_stereo: bool,
}

impl Config {
    /// Joint stereo, if there are two channels.
    pub fn new(sample_rate: u32, channels: usize, rate: Rate) -> Config {
        Config { sample_rate, channels, rate, joint_stereo: true }
    }
}

/// The sample rate to convert audio at `rate` to: the same if an MP3 can have it, else the one of
/// 44.1 and 48 kHz it is a simple ratio of, or 48 kHz.
pub fn nearest_sample_rate(rate: u32) -> u32 {
    match rate {
        r if SAMPLE_RATES.contains(&r) => r,
        r if r > 0 && (r % 44_100 == 0 || 44_100 % r == 0) => 44_100,
        _ => 48_000,
    }
}

/// Turns samples into MP3 frames.
///
/// A file starts with [`Encoder::info_frame`], as it is at the end; see [`FileWriter`].
pub struct Encoder {
    config: Config,
    core: Core,
    samples: u64,
    sizes: Vec<u16>,
    crc: u16,
    finished: bool,
}

impl Encoder {
    pub fn new(config: Config) -> Result<Encoder> {
        Ok(Encoder { config, core: Core::new(&config)?, samples: 0, sizes: Vec::new(), crc: 0, finished: false })
    }

    /// Encodes the first `frames` samples of each channel (full scale is ±1; a channel that is
    /// shorter goes on with silence) and returns the MP3 frames that are complete.
    pub fn encode(&mut self, planar: &[&[f32]], frames: usize) -> Result<Vec<u8>> {
        if planar.len() != self.config.channels {
            return Err(Error::Channels(planar.len()));
        }
        if self.finished {
            return Ok(Vec::new());
        }
        self.samples += frames as u64;
        self.core.push(planar, frames);
        let mut out = Vec::new();
        self.core.drain(&mut out);
        Ok(self.count(&out))
    }

    /// Encodes what is left and returns the last MP3 frames. Later calls return nothing.
    pub fn finish(&mut self) -> Vec<u8> {
        if std::mem::replace(&mut self.finished, true) {
            return Vec::new();
        }
        let frames = (self.samples + DELAY as u64).div_ceil(FRAME as u64);
        let mut out = Vec::new();
        self.core.finish(frames, &mut out);
        self.count(&out)
    }

    fn count(&mut self, frames: &[Vec<u8>]) -> Vec<u8> {
        for f in frames {
            self.sizes.push(f.len() as u16);
            self.crc = tag::crc16(self.crc, f);
        }
        frames.concat()
    }

    /// The frame that goes before all others. It has the same length at any time, and the right
    /// numbers after [`Encoder::finish`].
    pub fn info_frame(&self) -> Vec<u8> {
        tag::frame(&self.config, &tag::Info { sizes: &self.sizes, samples: self.samples, crc: self.crc, cutoff_hz: self.core.cutoff_hz })
    }
}
