//! Tune: the notes of a recording of one voice, as a region has them. Notes that were changed are kept with the region's
//! Warp data ([`crate::warp::WarpClip::notes`]); the others are found in the audio each time.

use crate::warp::{self, Layout, WarpClip};
use soundcraft_dsp::pitch_track::PitchTrack;
use soundcraft_dsp::tune::{Note, notes};
use soundcraft_model::{Clip, Session, SourceAudio, SourceId, Track};
use soundcraft_time::SampleRate;
use std::sync::{Arc, Mutex, PoisonError, Weak};

/// The pitch of a recording and the notes in it.
pub struct Voice {
    pub track: PitchTrack,
    pub notes: Vec<Note>,
}

/// Longer recordings than this aren't analysed: the pitch is followed from the first sample to the last.
const LONGEST_SECONDS: f64 = 600.0;

/// Analysing a song takes seconds and every edit needs it: the last few are kept while their audio is there.
static KNOWN: Mutex<Vec<(Weak<SourceAudio>, u32, Arc<Voice>)>> = Mutex::new(Vec::new());
const KEPT: usize = 8;

fn known(audio: &Arc<SourceAudio>, rate: SampleRate) -> Option<Arc<Voice>> {
    let mut list = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    list.retain(|(a, ..)| a.strong_count() > 0);
    list.iter().find(|(a, hz, _)| *hz == rate.hz() && a.as_ptr() == Arc::as_ptr(audio)).map(|(.., v)| Arc::clone(v))
}

/// The voice in `audio`, or why it can't be had.
pub(crate) fn voice(audio: &Arc<SourceAudio>, rate: SampleRate) -> Result<Arc<Voice>, String> {
    if let Some(v) = known(audio, rate) {
        return Ok(v);
    }
    let frames = soundcraft_mix::source_frames(audio);
    if frames as f64 > LONGEST_SECONDS * rate.as_f64() {
        return Err("Tune works on recordings of up to ten minutes; consolidate the region first".into());
    }
    let ch = soundcraft_mix::source_span(audio, 0, frames)?;
    let sr = rate.as_f64() as f32;
    let mono: Vec<f32> = (0..frames).map(|i| ch.iter().filter_map(|c| c.get(i)).sum::<f32>() / ch.len().max(1) as f32).collect();
    let track = soundcraft_dsp::pitch_track::track(&mono, sr);
    let attacks = soundcraft_dsp::warp::attacks(&ch, sr, 0.5);
    if soundcraft_dsp::watch::stopped() {
        return Err("it was stopped".into());
    }
    let v = Arc::new(Voice { notes: notes(&track, &attacks), track });
    let mut list = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    if list.len() >= KEPT {
        list.remove(0);
    }
    list.push((Arc::downgrade(audio), rate.hz(), Arc::clone(&v)));
    Ok(v)
}

/// The voice in a source of `s`.
pub fn voice_of(s: &Session, source: u64) -> Result<Arc<Voice>, String> {
    voice(s.pool.get(SourceId(source)).ok_or("its audio file is missing")?, s.sample_rate)
}

/// The notes of a source when `changed` are changed: those, and the found ones they don't take the place of.
pub fn merged(found: &[Note], changed: &[Note]) -> Vec<Note> {
    let replaced = |n: &Note| {
        let middle = (n.from + n.to) * 0.5;
        changed.iter().any(|c| c.from <= middle && middle < c.to)
    };
    let mut all: Vec<Note> = found.iter().copied().filter(|n| !replaced(n)).chain(changed.iter().copied()).collect();
    all.sort_by(|a, b| a.from.total_cmp(&b.from));
    all
}

/// The notes to keep with the region when its notes are `all`: those that are not as they were found.
pub fn changed(found: &[Note], all: &[Note]) -> Vec<Note> {
    all.iter().copied().filter(|n| !found.contains(n)).collect()
}

/// The notes of a region, and where they play.
pub struct Tuned {
    /// Whether Warp is on for the region and its track, without which changed notes aren't heard.
    pub on: bool,
    pub data: WarpClip,
    pub layout: Layout,
    pub voice: Arc<Voice>,
    /// All notes of its source, in order.
    pub notes: Vec<Note>,
}

impl Tuned {
    /// `c`, which `t` has, with its notes, or why it has none. Listens to the source first when nothing has yet, which
    /// can take seconds ([`Self::heard`]).
    pub fn of(s: &Session, t: &Track, c: &Clip) -> Result<Tuned, String> {
        if !c.is_audio() {
            return Err(format!("“{}” is not an audio region", c.name));
        }
        if warp::in_folder(c) {
            return Err(warp::why_not_in_folder(c));
        }
        let data = WarpClip::of_or_new(s, c).ok_or_else(|| format!("“{}” can't be tuned: its speed was changed or its audio is missing", c.name))?;
        let voice = voice_of(s, data.source)?;
        let on = warp::algorithm_of(t, c).is_some() && !data.off;
        Ok(Tuned { on, layout: Layout::new(s, c, &data), notes: merged(&voice.notes, &data.notes), data, voice })
    }

    /// Whether the notes of `c` are known, so [`Self::of`] takes no time.
    pub fn heard(s: &Session, c: &Clip) -> bool {
        let source = WarpClip::of(s, c).map(|w| SourceId(w.source)).or_else(|| c.source());
        source.and_then(|id| s.pool.get(id)).is_some_and(|a| known(a, s.sample_rate).is_some())
    }

    /// Whether `n` plays in the region.
    pub fn shown(&self, n: &Note) -> bool {
        n.to > self.layout.from && n.from < self.layout.to
    }
}
