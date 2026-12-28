//! Making the audio of a warped region.

use craft_audio::AudioBuffer;
use soundcraft_dsp::tune::{Note, Shape};
use soundcraft_dsp::warp::{Algorithm, Pin, WarpMap};
use soundcraft_dsp::watch;
use soundcraft_model::SourceAudio;
use soundcraft_time::SampleRate;
use std::sync::Arc;

/// How a region is to be rendered.
#[derive(Clone)]
pub(crate) struct Job {
    pub(super) audio: Arc<SourceAudio>,
    pub(super) rate: SampleRate,
    /// The transients of the audio.
    pub(super) attacks: Vec<usize>,
    pub(super) algorithm: Algorithm,
    /// From places in the source to samples of the result.
    pub(super) map: WarpMap,
    /// Those that Tune changed: with any, the region is made a period of the voice at a time, whatever the algorithm.
    pub(super) notes: Vec<Note>,
    pub(super) len: usize,
}

impl PartialEq for Job {
    fn eq(&self, o: &Job) -> bool {
        Arc::ptr_eq(&self.audio, &o.audio)
            && (self.rate, self.algorithm, self.len) == (o.rate, o.algorithm, o.len)
            && self.map == o.map
            && self.attacks == o.attacks
            && self.notes == o.notes
    }
}

impl Job {
    /// The audio, or why there is none.
    pub(super) fn run(&self) -> Result<AudioBuffer, String> {
        let audio = &self.audio;
        let channels = audio.buffer.channels.len().max(1);
        if self.len > crate::io::render_limit(channels) {
            return Err("it would be too long".into());
        }
        if !self.notes.is_empty() {
            return self.tuned();
        }
        let (Some(first), Some(last)) = (self.map.pins().first(), self.map.pins().last()) else { return Err("it is empty".into()) };
        let (from, to) = (first.src.floor().max(0.0) as usize, last.src.ceil().max(0.0) as usize);
        let ch = soundcraft_mix::source_span(audio, from, to.saturating_sub(from))?;
        let map = WarpMap::new(self.map.pins().iter().map(|p| Pin { src: p.src - from as f64, out: p.out }));
        let attacks: Vec<usize> = self.attacks.iter().filter(|t| **t < to).filter_map(|t| t.checked_sub(from)).collect();
        let sr = self.rate;
        let channels = soundcraft_dsp::warp::render(&ch, &map, &attacks, self.algorithm, sr.as_f64() as f32, self.len);
        Ok(AudioBuffer { sample_rate: sr.hz(), channels })
    }

    fn tuned(&self) -> Result<AudioBuffer, String> {
        let (audio, rate) = (&self.audio, self.rate);
        let voice = crate::tune::voice(audio, rate)?;
        let ch = soundcraft_mix::source_span(audio, 0, soundcraft_mix::source_frames(audio))?;
        let channels = Shape::new(&voice.track, &self.notes).render(&ch, &voice.track, &self.map, rate.as_f64() as f32, self.len);
        Ok(AudioBuffer { sample_rate: rate.hz(), channels })
    }
}

/// The transients of a source as the analysis finds them.
pub(crate) fn detect(audio: &Arc<SourceAudio>, rate: SampleRate, sensitivity: f32) -> Result<Vec<usize>, String> {
    let frames = soundcraft_mix::source_frames(audio);
    // A piece at a time: a long recording is not read into memory whole. Each piece starts early enough to be judged
    // as if the audio before it were there.
    let sr = rate.as_f64();
    let (step, early) = ((sr * 60.0) as usize, (sr * 0.5) as usize);
    let starts: Vec<usize> = (0..frames).step_by(step.max(1)).collect();
    watch::expect(frames);
    let part = |at: usize| -> Result<Vec<usize>, String> {
        if !watch::on(step) {
            return Ok(Vec::new());
        }
        let from = at.saturating_sub(early);
        let ch = soundcraft_mix::source_span(audio, from, step + early + early)?;
        let hits = soundcraft_dsp::warp::attacks(&ch, sr as f32, sensitivity);
        Ok(hits.into_iter().map(|h| h + from).filter(|h| (at..at + step).contains(h)).collect())
    };
    let mut found: Vec<usize> = Vec::new();
    for hits in soundcraft_dsp::warp::in_parallel(&starts, |_, at| part(*at)) {
        found.extend(hits?);
    }
    // One right at the end or the start of a piece may be found twice.
    found.dedup_by(|b, a| b.abs_diff(*a) < (sr * 0.01) as usize);
    Ok(found)
}
