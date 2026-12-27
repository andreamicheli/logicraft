//! Making the audio of a warped region.

use super::transients;
use craft_audio::AudioBuffer;
use soundcraft_dsp::tune::{Note, Shape};
use soundcraft_dsp::warp::{Algorithm, Pin, WarpMap};
use soundcraft_model::{Session, SourceAudio, SourceId};
use std::sync::Arc;

/// How a region is to be rendered.
pub(super) struct Job {
    pub(super) source: SourceId,
    pub(super) algorithm: Algorithm,
    /// From places in the source to samples of the result.
    pub(super) map: WarpMap,
    /// Those that Tune changed: with any, the region is made a period of the voice at a time, whatever the algorithm.
    pub(super) notes: Vec<Note>,
    pub(super) len: usize,
}

impl Job {
    /// The audio, or why there is none.
    pub(super) fn run(&self, s: &Session) -> Result<AudioBuffer, String> {
        let audio = s.pool.get(self.source).ok_or("its audio file is missing")?;
        let channels = audio.buffer.channels.len().max(1);
        if self.len > crate::io::render_limit(channels) {
            return Err("it would be too long".into());
        }
        if !self.notes.is_empty() {
            return self.tuned(s, audio);
        }
        let (Some(first), Some(last)) = (self.map.pins().first(), self.map.pins().last()) else { return Err("it is empty".into()) };
        let (from, to) = (first.src.floor().max(0.0) as usize, last.src.ceil().max(0.0) as usize);
        let ch = soundcraft_mix::source_span(audio, from, to.saturating_sub(from))?;
        let map = WarpMap::new(self.map.pins().iter().map(|p| Pin { src: p.src - from as f64, out: p.out }));
        let attacks: Vec<usize> =
            transients(s, self.source.0).unwrap_or_default().into_iter().filter(|t| *t < to).filter_map(|t| t.checked_sub(from)).collect();
        let sr = s.sample_rate;
        let channels = soundcraft_dsp::warp::render(&ch, &map, &attacks, self.algorithm, sr.as_f64() as f32, self.len);
        Ok(AudioBuffer { sample_rate: sr.hz(), channels })
    }

    fn tuned(&self, s: &Session, audio: &Arc<SourceAudio>) -> Result<AudioBuffer, String> {
        let voice = crate::tune::voice(audio, s.sample_rate)?;
        let ch = soundcraft_mix::source_span(audio, 0, soundcraft_mix::source_frames(audio))?;
        let rate = s.sample_rate;
        let channels = Shape::new(&voice.track, &self.notes).render(&ch, &voice.track, &self.map, rate.as_f64() as f32, self.len);
        Ok(AudioBuffer { sample_rate: rate.hz(), channels })
    }
}

/// The transients of a source as the analysis finds them. `None` when its audio is missing.
pub(crate) fn detect(s: &Session, source: SourceId, sensitivity: f32) -> Option<Vec<usize>> {
    let audio: &Arc<SourceAudio> = s.pool.get(source)?;
    let frames = soundcraft_mix::source_frames(audio);
    // A piece at a time: a long recording is not read into memory whole. Each piece starts early enough to be judged
    // as if the audio before it were there.
    let sr = s.sample_rate.as_f64();
    let (step, early) = ((sr * 60.0) as usize, (sr * 0.5) as usize);
    let mut found: Vec<usize> = Vec::new();
    let mut at = 0;
    while at < frames {
        let from = at.saturating_sub(early);
        let ch = soundcraft_mix::source_span(audio, from, step + early + early).ok()?;
        let hits = soundcraft_dsp::warp::attacks(&ch, sr as f32, sensitivity);
        found.extend(hits.into_iter().map(|h| h + from).filter(|h| (at..at + step).contains(h)));
        at += step;
    }
    // One right at the end or the start of a piece may be found twice.
    found.dedup_by(|b, a| b.abs_diff(*a) < (sr * 0.01) as usize);
    Some(found)
}
