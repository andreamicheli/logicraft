//! Regions stretched in time by an edge: audio as Warp plays it, with its pitch kept, and the notes of a MIDI region in
//! the same proportion.

use super::{DragMode, Edges, settle_edges};
use crate::edit::locked;
use crate::note_quantize;
use crate::warp::{self, Clock, Place, TRACK_KEY, WarpClip};
use soundcraft_midi::Sequence;
use soundcraft_model::{Clip, ClipContent, ClipId, Session, TrackId};
use soundcraft_time::{Range, Samples};
use std::ops::RangeInclusive;

/// How far audio may end up from the speed it was recorded at. Beyond this no algorithm sounds like the recording.
const AUDIO: RangeInclusive<f64> = 0.25..=4.0;
/// How far one drag may stretch notes.
const NOTES: RangeInclusive<f64> = 0.01..=100.0;

/// A drag of one edge of regions that stretches what is in them.
#[derive(Clone, Debug)]
pub struct Stretch {
    pub clips: Vec<ClipId>,
    /// The region whose edge goes to `to`; the others are stretched as much.
    pub clip: ClipId,
    pub start: bool,
    pub to: Samples,
    pub mode: DragMode,
}

/// Stretches the regions, and says how much longer they are now, and where the one dragged lies. What Warp makes of the
/// audio follows the edit.
pub fn stretch(s: &mut Session, r: &Stretch) -> Result<(f64, Range), String> {
    let was = s.find_clip(r.clip).ok_or("no such region")?.1.range();
    let ids: Vec<ClipId> = std::iter::once(r.clip).chain(r.clips.iter().copied().filter(|c| *c != r.clip)).collect();
    let mut bounds = (f64::MIN_POSITIVE, f64::MAX);
    for id in &ids {
        let b = room(s, *id)?;
        bounds = (bounds.0.max(b.0), bounds.1.min(b.1));
    }
    let to = r.to.max(0);
    let wanted = if r.start { was.end.saturating_sub(to) } else { to.saturating_sub(was.start) };
    // Regions stretched before by different amounts may leave no room at all: they stay.
    let ratio = (wanted.max(1) as f64 / was.len().max(1) as f64).max(bounds.0.min(1.0)).min(bounds.1.max(1.0));
    let mut done = Vec::new();
    for id in ids {
        let Some((track, c)) = s.find_clip(id).map(|(t, c)| (t, c.clone())) else { continue };
        let old = c.range();
        // The one dragged ends where the pointer is, not a sample beside it.
        let len = soundcraft_time::to_samples(old.len() as f64 * ratio).max(1);
        let len = if id == r.clip && (len - wanted).abs() <= 1 { wanted.max(1) } else { len };
        let new =
            if r.start { Range::new(old.end.saturating_sub(len).max(0), old.end) } else { Range::new(old.start, old.start.saturating_add(len)) };
        one(s, track, &c, new)?;
        done.push((track, id, old, new));
    }
    settle_edges(s, &done, &Edges { mode: r.mode, start: r.start });
    s.find_clip(r.clip).map(|(_, c)| (ratio, c.range())).ok_or_else(|| "no such region".into())
}

/// How much shorter and longer region `id` can become, or why it can't be stretched.
fn room(s: &Session, id: ClipId) -> Result<(f64, f64), String> {
    let (_, c) = s.find_clip(id).ok_or("no such region")?;
    if locked(c) {
        return Err("the region is locked: unlock it first".into());
    }
    if c.extensions.contains_key(crate::takes::PART_KEY) {
        return Err(format!("“{}” is part of a take folder; flatten the folder to stretch it", c.name));
    }
    if matches!(c.content, ClipContent::Video { .. }) {
        return Err("a video region can't be stretched".into());
    }
    if !c.is_audio() {
        return Ok((*NOTES.start(), *NOTES.end()));
    }
    let w = WarpClip::of_or_new(s, c)
        .ok_or_else(|| format!("“{}” can't be stretched: its speed was changed another way, or its audio is missing", c.name))?;
    if w.off {
        return Err(format!("Warp is off for “{}”; `warp.region` turns it on", c.name));
    }
    Ok((AUDIO.start() / w.stretched, AUDIO.end() / w.stretched))
}

fn one(s: &mut Session, track: TrackId, c: &Clip, new: Range) -> Result<(), String> {
    let old = c.range();
    let ratio = {
        let clock = Clock::of(s, c);
        let ticks = |r: Range| clock.tick_at(r.end as f64) - clock.tick_at(r.start as f64);
        ticks(new) / ticks(old).max(1e-6)
    };
    let mut n = c.clone();
    (n.start, n.length) = (new.start, new.len());
    let longer = new.len() as f64 / old.len().max(1) as f64;
    let scaled = |x: Samples| soundcraft_time::to_samples(x as f64 * longer);
    (n.fade_in.len, n.fade_out.len) = (scaled(c.fade_in.len), scaled(c.fade_out.len));
    n.clamp_fades();
    match &mut n.content {
        ClipContent::Audio { offset, .. } => {
            let mut w = WarpClip::of_or_new(s, c).ok_or("its audio is missing")?;
            // The length is told here: the audio that has it is made once the edit is done.
            let (from, to) = w.shown(c);
            w.stretch(ratio);
            w.place = Some(Place { offset: *offset, length: new.len(), from, to });
            w.write(&mut n);
            if let Some(t) = s.track_mut(track).filter(|t| warp::algorithm_of(t, c).is_none()) {
                let algorithm = soundcraft_dsp::warp::Algorithm::default().id();
                t.extensions.insert(TRACK_KEY.into(), serde_json::json!({"algorithm": algorithm}));
            }
        }
        ClipContent::Midi { sequence } => {
            let moved = note_quantize::read(c).into_iter().map(|(i, by)| (i, (by as f64 * ratio).round() as i64)).collect();
            scale(sequence, ratio);
            if let Some(played) = s.midi_originals.get_mut(&c.id.0) {
                scale(played, ratio);
            }
            n.sync_point = scaled(c.sync_point);
            n.gain_env.iter_mut().for_each(|p| p.0 = scaled(p.0));
            note_quantize::write(&mut n, &moved);
        }
        ClipContent::Video { .. } => {}
    }
    if let Some(c) = s.find_clip_mut(c.id) {
        *c = n;
    }
    Ok(())
}

/// Has everything in `q` come `ratio` times as late, and last as many times as long.
fn scale(q: &mut Sequence, ratio: f64) {
    let at = |tick: i64| (tick as f64 * ratio).round() as i64;
    for n in &mut q.notes {
        // Notes that touched still do.
        let end = at(n.start.saturating_add(n.length));
        n.start = at(n.start);
        n.length = end.saturating_sub(n.start).max(1);
    }
    q.ctrls.iter_mut().for_each(|c| c.tick = at(c.tick));
    q.sysex.iter_mut().for_each(|e| e.tick = at(e.tick));
}
