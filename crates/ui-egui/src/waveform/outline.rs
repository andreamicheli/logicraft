//! A whole clip summed up in a few columns, for a thumbnail.

use super::{Columns, Runs, Timing, sample_spans};
use soundcraft_model::{Clip, SourceAudio};
use soundcraft_time::Range;

/// The (low, high) of the first channel in `count` equal parts of `range`, on the timeline `clip` is on.
pub(crate) fn outline(clip: &Clip, audio: &SourceAudio, range: Range, count: usize) -> Vec<(f32, f32)> {
    let timing = Timing::of(clip);
    let start = timing.frame(range.start as f64);
    let step = (timing.frame(range.end as f64) - start) / count.max(1) as f64;
    if !(step.is_finite() && step > 0.0) {
        return Vec::new();
    }
    let cols = Columns { count, step, overlap: 0.0 };
    let spans = if let Some(st) = soundcraft_mix::streamed(audio) {
        let (Some(ranges), Some(power)) = (st.overview().first(), st.power().first()) else { return Vec::new() };
        Runs { ranges, power, len: soundcraft_mix::OVERVIEW_FRAMES, frames: st.frames() }.spans(start, cols, false)
    } else {
        let (Some(samples), Some(peaks)) = (audio.channel(0), audio.peaks.first()) else { return Vec::new() };
        sample_spans(samples, peaks, start, cols, false)
    };
    spans.into_iter().map(Option::unwrap_or_default).collect()
}
