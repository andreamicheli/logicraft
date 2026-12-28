//! Writing a whole MP3 file.

use std::io::{Seek, SeekFrom, Write};

use crate::{Config, Encoder, Error, Tags};

/// Writes an MP3 file block by block: tags, the info frame, then the music. The info frame is
/// written once more at the end, when its numbers are known, so the sink has to seek.
pub struct FileWriter<W: Write + Seek> {
    encoder: Encoder,
    out: W,
    /// Where the info frame is.
    info: u64,
    failed: bool,
}

impl<W: Write + Seek> FileWriter<W> {
    /// Starts a file at the current position of `out`.
    pub fn new(mut out: W, config: Config, tags: &Tags) -> std::io::Result<Self> {
        let encoder = Encoder::new(config).map_err(invalid)?;
        out.write_all(&tags.to_id3())?;
        let info = out.stream_position()?;
        out.write_all(&encoder.info_frame())?;
        Ok(FileWriter { encoder, out, info, failed: false })
    }

    /// Appends the first `frames` samples of each channel; a channel that is shorter goes on with
    /// silence. After an error the file is incomplete and every later call fails.
    pub fn write<C: AsRef<[f32]>>(&mut self, planar: &[C], frames: usize) -> std::io::Result<()> {
        self.usable()?;
        let planar: Vec<&[f32]> = planar.iter().map(AsRef::as_ref).collect();
        let bytes = self.encoder.encode(&planar, frames).map_err(invalid)?;
        self.put(&bytes)
    }

    /// Completes the file and gives back the sink, at the end of the file.
    pub fn finish(mut self) -> std::io::Result<W> {
        self.usable()?;
        let bytes = self.encoder.finish();
        self.put(&bytes)?;
        let end = self.out.stream_position()?;
        self.out.seek(SeekFrom::Start(self.info))?;
        self.out.write_all(&self.encoder.info_frame())?;
        self.out.seek(SeekFrom::Start(end))?;
        self.out.flush()?;
        Ok(self.out)
    }

    fn usable(&self) -> std::io::Result<()> {
        if self.failed { Err(std::io::Error::other("an earlier write to this MP3 failed")) } else { Ok(()) }
    }

    fn put(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        let done = self.out.write_all(bytes);
        self.failed = done.is_err();
        done
    }
}

fn invalid(err: Error) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidInput, err)
}
