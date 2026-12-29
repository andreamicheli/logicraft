//! Bounces and stems as MP3 files, instead of or beside the file in another format. The encoder
//! runs on a thread of its own, so the caller only renders.

use super::{Bounce, Out, bounce_layout, bounce_targets_media, preflight_bounce_destination};
use crate::{Engine, EngineError, Result};
use soundcraft_dsp::offline::StreamResampler;
use soundcraft_model::ChannelFormat;
pub use soundcraft_mp3::{BITRATES as MP3_BITRATES, Rate as Mp3Rate, Tags as Mp3Tags, WORST_QUALITY as WORST_MP3_QUALITY};
use soundcraft_mp3::{Config, FileWriter};
use soundcraft_time::SampleRate;
use std::path::{Path, PathBuf};

/// The extension of an MP3 file, and the name of the format.
pub const MP3_EXTENSION: &str = "mp3";
/// The extensions a bounce can write.
pub const BOUNCE_EXTENSIONS: &[&str] = &extensions();

const fn extensions() -> [&'static str; craft_audio::ENCODE_EXTENSIONS.len() + 1] {
    let mut all = [MP3_EXTENSION; craft_audio::ENCODE_EXTENSIONS.len() + 1];
    let mut i = 0;
    while i < craft_audio::ENCODE_EXTENSIONS.len() {
        all[i] = craft_audio::ENCODE_EXTENSIONS[i];
        i += 1;
    }
    all
}

/// Whether `name`, an extension or a format's name, means MP3.
pub fn is_mp3(name: &str) -> bool {
    name.trim_start_matches('.').eq_ignore_ascii_case(MP3_EXTENSION)
}

/// The sample rate an MP3 of audio at `rate` gets: the same if an MP3 can have it, else 44.1 or 48 kHz.
pub fn mp3_sample_rate(rate: SampleRate) -> SampleRate {
    SampleRate::new(soundcraft_mp3::nearest_sample_rate(rate.hz())).unwrap_or(rate)
}

/// How an MP3 is encoded, and what it says about itself.
#[derive(Debug, Clone, PartialEq)]
pub struct Mp3Options {
    pub rate: Mp3Rate,
    pub joint_stereo: bool,
    pub tags: Mp3Tags,
}

impl Default for Mp3Options {
    /// 320 kbit/s, joint stereo.
    fn default() -> Self {
        Self { rate: Mp3Rate::Constant(320), joint_stereo: true, tags: Mp3Tags::default() }
    }
}

/// MP3s for a stems bounce: instead of the other files, or beside each of them.
#[derive(Debug, Clone)]
pub struct StemMp3 {
    pub options: Mp3Options,
    pub beside: bool,
}

/// What to do to each block on its way into the file.
struct Job {
    file: FileWriter<Out>,
    fold: Option<ChannelFormat>,
    conversion: Option<StreamResampler>,
}

impl Job {
    fn write(&mut self, block: &[Vec<f32>]) -> std::io::Result<()> {
        let folded = self.fold.map(|from| soundcraft_mix::fold_down_stereo(from, block));
        // As in a file with an integer bit depth, nothing is louder than full scale.
        let mut block = folded.unwrap_or_else(|| block.to_vec());
        block.iter_mut().flatten().for_each(|v| *v = v.clamp(-1.0, 1.0));
        if let Some(conversion) = &mut self.conversion {
            block = conversion.push(&block);
        }
        self.put(&block)
    }

    fn put(&mut self, block: &[Vec<f32>]) -> std::io::Result<()> {
        self.file.write(block, block.first().map_or(0, Vec::len))
    }

    fn finish(mut self) -> std::io::Result<Out> {
        if let Some(rest) = self.conversion.as_mut().map(StreamResampler::finish) {
            self.put(&rest)?;
        }
        self.file.finish()
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod worker {
    use super::{Job, Out};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
    use std::thread::JoinHandle;

    /// Blocks that wait for the encoder before a host that must not wait renders no more.
    const QUEUE: usize = 64;

    #[derive(Default)]
    struct State {
        waiting: AtomicUsize,
        cancelled: AtomicBool,
    }

    /// Encodes on a thread. Dropped before [`Worker::finish`], it stops and removes its file.
    pub(super) struct Worker {
        blocks: Option<SyncSender<Vec<Vec<f32>>>>,
        state: Arc<State>,
        thread: Option<JoinHandle<std::io::Result<Out>>>,
    }

    fn encode(mut job: Job, blocks: &Receiver<Vec<Vec<f32>>>, state: &State) -> std::io::Result<Out> {
        for block in blocks {
            if state.cancelled.load(Ordering::Relaxed) {
                break;
            }
            job.write(&block)?;
            state.waiting.fetch_sub(1, Ordering::Relaxed);
        }
        if state.cancelled.load(Ordering::Relaxed) { Err(std::io::Error::other("cancelled")) } else { job.finish() }
    }

    impl Worker {
        pub fn start(job: Job) -> std::io::Result<Worker> {
            // Room for what one step adds after it saw that the queue isn't full.
            let (blocks, received) = sync_channel(2 * QUEUE);
            let state = Arc::new(State::default());
            let shared = Arc::clone(&state);
            let thread = std::thread::Builder::new().name("mp3-encoder".into()).spawn(move || encode(job, &received, &shared))?;
            Ok(Worker { blocks: Some(blocks), state, thread: Some(thread) })
        }

        /// Hands a block over; waits while the queue is full.
        pub fn write(&mut self, block: &[Vec<f32>]) -> std::io::Result<()> {
            self.state.waiting.fetch_add(1, Ordering::Relaxed);
            if self.blocks.as_ref().is_some_and(|b| b.send(block.to_vec()).is_ok()) {
                return Ok(());
            }
            // The thread only stops by itself after an error.
            self.join().and(Err(std::io::Error::other("the MP3 encoder stopped")))
        }

        pub fn behind(&self) -> bool {
            self.state.waiting.load(Ordering::Relaxed) >= QUEUE
        }

        /// Waits until everything is encoded.
        pub fn finish(mut self) -> std::io::Result<Out> {
            self.join()
        }

        fn join(&mut self) -> std::io::Result<Out> {
            self.blocks = None;
            let stopped = || std::io::Error::other("the MP3 encoder stopped");
            self.thread.take().ok_or_else(stopped)?.join().map_err(|_| stopped())?
        }
    }

    impl Drop for Worker {
        fn drop(&mut self) {
            self.state.cancelled.store(true, Ordering::Relaxed);
            // At most one block is encoded before the thread sees it, and then the file is gone.
            let _ = self.join();
        }
    }
}

/// The browser has no threads: encodes right away.
#[cfg(target_arch = "wasm32")]
mod worker {
    use super::{Job, Out};

    pub(super) struct Worker(Job);

    impl Worker {
        pub fn start(job: Job) -> std::io::Result<Worker> {
            Ok(Worker(job))
        }

        pub fn write(&mut self, block: &[Vec<f32>]) -> std::io::Result<()> {
            self.0.write(block)
        }

        pub fn behind(&self) -> bool {
            false
        }

        pub fn finish(self) -> std::io::Result<Out> {
            self.0.finish()
        }
    }
}

/// The MP3 a bounce writes.
pub(super) struct Mp3Output {
    /// Where it goes.
    pub path: PathBuf,
    /// Whether another file is written, too.
    pub beside: bool,
    replace: bool,
    worker: worker::Worker,
}

/// An MP3 that is encoded, but not at its place yet.
pub(super) struct StagedMp3 {
    path: PathBuf,
    replace: bool,
    out: Out,
}

impl Mp3Output {
    pub fn write(&mut self, block: &[Vec<f32>]) -> Result<()> {
        self.worker.write(block).map_err(|err| failed(&self.path, &err))
    }

    /// Whether a host that must not wait should render no more for now.
    pub fn behind(&self) -> bool {
        self.worker.behind()
    }

    /// The checks a destination has to pass right before it is written.
    pub fn check(&self, session: &soundcraft_model::Session, live: Option<&Engine>) -> Result<()> {
        if !self.beside {
            // The bounce checks its own destination.
            return Ok(());
        }
        crate::file_access::check_write(&self.path).map_err(EngineError::Io)?;
        if let Some(live) = live {
            preflight_bounce_destination(live, &self.path, self.replace)?;
        }
        if self.replace && bounce_targets_media(session, &self.path, None, true) {
            return Err(super::bounce_error("choose a destination not used by session media"));
        }
        Ok(())
    }

    /// Waits for the encoder. `replace` counts for an MP3 that is the only file.
    pub fn finish(self, replace: bool) -> Result<StagedMp3> {
        let out = self.worker.finish().map_err(|err| failed(&self.path, &err))?;
        Ok(StagedMp3 { replace: if self.beside { self.replace } else { replace }, path: self.path, out })
    }
}

impl StagedMp3 {
    /// Puts the file at its place, and says how long it is.
    pub fn complete(self) -> Result<u64> {
        crate::file_access::check_write(&self.path).map_err(EngineError::Io)?;
        self.out.complete(&self.path, self.replace)
    }
}

fn failed(path: &Path, err: &std::io::Error) -> EngineError {
    EngineError::Io(format!("{}: {err}", path.display()))
}

/// Where the MP3 beside `path` goes.
pub fn mp3_beside(path: &Path) -> PathBuf {
    path.with_extension(MP3_EXTENSION)
}

impl Bounce {
    /// Writes an MP3 in place of the file it was made for. Call before the first step.
    pub fn into_mp3(mut self, options: &Mp3Options) -> Result<Self> {
        self.enc = None;
        self.integer = true;
        self.mp3 = Some(self.mp3_output(self.destination.clone(), options, false, false)?);
        Ok(self)
    }

    /// Writes an MP3 to [`mp3_beside`] in the same pass, over an existing file only if `replace`.
    /// Call before the first step.
    pub fn with_mp3_beside(mut self, options: &Mp3Options, replace: bool) -> Result<Self> {
        let path = mp3_beside(&self.destination);
        if path == self.destination {
            return Err(super::bounce_error("the MP3 needs another name than the file it goes beside"));
        }
        self.mp3_beside = Some(path.clone());
        self.mp3 = Some(self.mp3_output(path, options, true, replace)?);
        Ok(self)
    }

    /// The MP3 written beside the bounce's own file.
    pub fn mp3_path(&self) -> Option<&Path> {
        self.mp3_beside.as_deref()
    }

    fn mp3_output(&self, path: PathBuf, options: &Mp3Options, beside: bool, replace: bool) -> Result<Mp3Output> {
        crate::file_access::check_write(&path).map_err(EngineError::Io)?;
        super::check_replaceable(&path)?;
        let (format, channels, _) = bounce_layout(&self.session, self.bus, self.fold.is_some());
        let fold = (channels > 2).then_some(format);
        let channels = channels.clamp(1, 2);
        let (from, to) = (self.sample_rate, mp3_sample_rate(self.sample_rate));
        let config = Config { joint_stereo: options.joint_stereo, ..Config::new(to.hz(), channels, options.rate) };
        let start = || {
            let file = FileWriter::new(Out::create(&path)?, config, &options.tags)?;
            let conversion = (from != to).then(|| StreamResampler::new(channels, from.hz(), to.hz()));
            worker::Worker::start(Job { file, fold, conversion })
        };
        let worker = start().map_err(|err| failed(&path, &err))?;
        Ok(Mp3Output { path, beside, replace, worker })
    }
}
