//! Bounce in place (regions or tracks to a new audio file in the session) and the export of the
//! selection as a loop for the loop library.

#[cfg(not(target_arch = "wasm32"))]
use std::path::Path;
use std::path::PathBuf;

#[cfg(not(target_arch = "wasm32"))]
use soundcraft_model::ChannelFormat;
use soundcraft_model::{AutoParam, ClipId, Mixer};

use super::import::{RenderFolder, add_rendered};
use super::{AudioBuffer, Clip, Engine, EngineError, Range, Result, Samples, Session, TrackId, TrackKind};

/// What happens to what was bounced from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceAfter {
    Leave,
    Mute,
    Delete,
}

/// How a bounce in place is made.
#[derive(Debug, Clone, Copy)]
pub(crate) struct How {
    /// With the track's inserts in the sound.
    pub effects: bool,
    pub tail: Samples,
    /// Onto the source's own audio track, in its regions' place.
    pub same_track: bool,
    pub after: SourceAfter,
}

fn refuse(cmd: &str, why: impl Into<String>) -> EngineError {
    EngineError::BadParams(cmd.into(), why.into())
}

/// A copy of the session in which track `t` plays only `clips`, and without its inserts when
/// `effects` is off.
fn alone(s: &Session, t: TrackId, clips: &[ClipId], effects: bool) -> Session {
    let mut s = s.clone();
    if let Some(tr) = s.track_mut(t) {
        if !effects {
            tr.mixer.inserts.iter_mut().for_each(|i| *i = None);
        }
        if let Some(p) = tr.playlist_mut() {
            p.clips.retain(|c| clips.contains(&c.id));
            p.clips.iter_mut().for_each(|c| c.muted = false);
        }
    }
    s
}

/// The first start and last end of `clips`, with `tail` samples after it.
fn span(cmd: &str, s: &Session, clips: &[ClipId], tail: Samples) -> Result<Range> {
    let ranges: Vec<Range> = clips.iter().filter_map(|c| s.find_clip(*c)).map(|(_, c)| c.range()).collect();
    let start = ranges.iter().map(|r| r.start).min();
    let end = ranges.iter().map(|r| r.end).max();
    match start.zip(end) {
        Some((start, end)) if end > start => Ok(Range::new(start.max(0), end.saturating_add(tail))),
        _ => Err(refuse(cmd, "there is nothing to bounce")),
    }
}

fn fits(cmd: &str, range: Range, channels: usize) -> Result<usize> {
    usize::try_from(range.len())
        .ok()
        .filter(|n| *n <= soundcraft_mix::MAX_RENDER_SAMPLES / channels.max(2))
        .ok_or_else(|| refuse(cmd, "too long to render"))
}

/// Renders `clips` of track `t` into a new audio region on a new track below, or back onto the
/// same audio track. Returns the track the result is on.
pub(crate) fn in_place(e: &mut Engine, cmd: &str, t: TrackId, clips: &[ClipId], how: How) -> Result<TrackId> {
    let How { effects, tail, same_track, after } = how;
    let s = e.session();
    let tr = s.track(t).ok_or_else(|| refuse(cmd, "no such track"))?;
    let audio_track = tr.kind == TrackKind::Audio;
    if !(tr.kind.is_audio_path() || tr.kind.is_midi() && tr.instrument.is_some()) || tr.kind == TrackKind::Master || tr.inactive {
        return Err(refuse(cmd, format!("`{}` makes no sound of its own to bounce", tr.name)));
    }
    if same_track && !(audio_track && after == SourceAfter::Delete) {
        return Err(refuse(cmd, "only an audio track takes the bounce itself, replacing its regions"));
    }
    for (_, c) in clips.iter().filter_map(|c| s.find_clip(*c)) {
        super::render::refuse_missing_clip(s, cmd, c)?;
    }
    let range = span(cmd, s, clips, tail)?;
    let format = soundcraft_mix::strip_processing_format(tr, tr.format.channels());
    let frames = fits(cmd, range, format.channels())?;
    let heard = alone(s, t, clips, effects);
    let audio = super::render::render_track_checked(&heard, t, range, &tr.name, |s, t, r| soundcraft_mix::render_track_pre_fader(s, t, r).audio)?;
    if audio.len() != format.channels() || audio.iter().any(|c| c.len() != frames) {
        return Err(EngineError::Io("the bounce did not render its whole range".into()));
    }
    let name = format!("{}.bip", tr.name);
    let (mixer, mut automation) = (tr.mixer.clone(), tr.automation.clone());
    if effects {
        automation.retain(|lane| !matches!(lane.param, AutoParam::Plugin { slot, .. } if slot != u8::MAX));
    }
    let buffer = AudioBuffer { sample_rate: s.sample_rate.hz(), channels: audio };
    let folder = RenderFolder::for_session(e);
    let s = e.session_mut();
    let source = add_rendered(s, folder.as_ref(), &name, buffer);
    match after {
        SourceAfter::Leave => {}
        SourceAfter::Mute => clips.iter().for_each(|c| {
            if let Some(c) = s.find_clip_mut(*c) {
                c.muted = true;
            }
        }),
        SourceAfter::Delete => {
            if let Some(p) = s.track_mut(t).and_then(|tr| tr.playlist_mut()) {
                p.clips.retain(|c| !clips.contains(&c.id));
            }
            s.edit.selected_clips.retain(|c| !clips.contains(c));
        }
    }
    let target = if same_track {
        t
    } else {
        let new = s.add_track(TrackKind::Audio, format, Some(&name));
        if let (Some(at), Some(made)) = (s.track_index(t), s.track_index(new)) {
            let track = s.tracks.remove(made);
            s.tracks.insert((at + 1).min(s.tracks.len()), track);
        }
        if let Some(track) = s.track_mut(new) {
            let Mixer { input, record_arm, input_monitor, inserts, .. } = track.mixer.clone();
            // Effects that are in the sound must not run again.
            let inserts = if effects { inserts } else { mixer.inserts.clone() };
            track.mixer = Mixer { input, record_arm, input_monitor, inserts, ..mixer };
            track.automation = automation;
        }
        new
    };
    let id = s.new_clip_id();
    if let Some(p) = s.track_mut(target).and_then(|tr| tr.playlist_mut()) {
        p.clips.push(Clip::audio(id, name, source, 0, range.start, range.len()));
        p.clips.sort_by_key(|c| c.start);
    }
    Ok(target)
}

/// The browser has no folders to keep a library in.
#[cfg(target_arch = "wasm32")]
pub(crate) fn export_loop(_: &Engine, cmd: &str, _: &[ClipId], _: &str, _: &str, _: &[String], _: bool) -> Result<PathBuf> {
    Err(refuse(cmd, "the browser has no loop folders"))
}

/// Writes what `clips` sound like together, over whole bars, as a WAV named for the loop library:
/// `<name> <tempo>bpm <tags>.wav`. Returns the file.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn export_loop(e: &Engine, cmd: &str, clips: &[ClipId], dir: &str, name: &str, tags: &[String], effects: bool) -> Result<PathBuf> {
    let s = e.session();
    for (_, c) in clips.iter().filter_map(|c| s.find_clip(*c)) {
        super::render::refuse_missing_clip(s, cmd, c)?;
    }
    let used = span(cmd, s, clips, 0)?;
    let rate = s.sample_rate;
    let bar_at = |bar| s.tempo.samples_at_bar_beat(soundcraft_time::BarBeat { bar, beat: 1, tick: 0 }, rate);
    let first = s.tempo.bar_beat_at(used.start.saturating_add(1), rate).bar;
    // Positions are read to the nearest tick, so an end on a bar line can read as the bar after it:
    // within a millisecond of a line is on it.
    let slack = rate.samples(0.001);
    let mut end_bar = s.tempo.bar_beat_at(used.end, rate).bar;
    if bar_at(end_bar).saturating_add(slack) < used.end {
        end_bar = end_bar.saturating_add(1);
    }
    let range = Range::new(bar_at(first).max(0), bar_at(end_bar.max(first.saturating_add(1))));
    fits(cmd, range, ChannelFormat::Stereo.channels())?;
    let mut heard = s.clone();
    for track in &mut heard.tracks {
        if !effects {
            track.mixer.inserts.iter_mut().for_each(|i| *i = None);
        }
        track.mixer.solo = false;
        if let Some(p) = track.playlist_mut() {
            p.clips.retain(|c| clips.contains(&c.id));
            p.clips.iter_mut().for_each(|c| c.muted = false);
        }
    }
    let buffer = AudioBuffer { sample_rate: rate.hz(), channels: soundcraft_mix::render_range(&heard, range, 1024) };
    let format = craft_audio::encode_format_for("wav").ok_or_else(|| EngineError::Io("no WAV writer".into()))?;
    let bytes = craft_audio::encode(&buffer, &craft_audio::EncodeOptions::new(format)).map_err(|why| EngineError::Io(why.to_string()))?;
    let bpm = (s.tempo.tempo_at_tick(s.tempo.samples_to_ticks(range.start, rate)) * 100.0).round() / 100.0;
    let words: Vec<String> = tags.iter().map(|t| super::sanitize_name(t)).filter(|t| !t.is_empty()).collect();
    let stem = super::sanitize_name(format!("{name} {bpm}bpm {}", words.join(" ")).trim());
    super::make_dir(dir)?;
    // Creating the file takes the name: nothing there is written through or replaced.
    for n in 1..1000 {
        let file = if n == 1 { format!("{stem}.wav") } else { format!("{stem}-{n}.wav") };
        let path = Path::new(dir).join(file);
        if let Some(mut file) = super::create_new_file(&path)? {
            std::io::Write::write_all(&mut file, &bytes).map_err(|why| EngineError::Io(format!("{}: {why}", path.display())))?;
            return Ok(path);
        }
    }
    Err(EngineError::Io(format!("{dir}: too many files named {stem}")))
}
