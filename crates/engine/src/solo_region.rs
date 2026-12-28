//! The Studio layout's Solo tool: hearing one region alone from a point. What plays is a copy of
//! the session; the document, its mixer and its Undo history stay as they are.

use std::sync::Arc;

use serde_json::{Value, json};
use soundcraft_model::{ClipId, Session};
use soundcraft_time::Samples;

use crate::cmd::{clip_ids_param, position_param};
use crate::{Engine, EngineError, Result, TransportRequest};

const ID: &str = "transport.solo_region";

/// The region being heard alone, and where the transport was before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RegionSolo {
    pub clip: ClipId,
    pub playhead: Samples,
    pub was_playing: bool,
}

/// `session` as it sounds with `clip` alone: its track soloed and no other, the track's other
/// regions muted. Sends and buses still carry it.
pub fn soloed(session: &Arc<Session>, clip: ClipId) -> Arc<Session> {
    let Some((track, _)) = session.find_clip(clip) else { return Arc::clone(session) };
    let mut s = Session::clone(session);
    let others: Vec<ClipId> = s.track(track).map_or(&[][..], |t| t.clips()).iter().map(|c| c.id).filter(|c| *c != clip).collect();
    for t in &mut s.tracks {
        t.mixer.solo = t.id == track;
    }
    if let Some(t) = s.track_mut(track) {
        t.mixer.mute = false;
    }
    for id in others {
        if let Some(c) = s.find_clip_mut(id) {
            c.muted = true;
        }
    }
    if let Some(c) = s.find_clip_mut(clip) {
        c.muted = false;
    }
    Arc::new(s)
}

/// `{clip?, from?, on?}`: starts (or with `on: false` ends) hearing a region alone.
pub(crate) fn run(e: &mut Engine, p: &Value) -> Result<Value> {
    if p.get("on").and_then(Value::as_bool) == Some(false) {
        if let Some(was) = e.region_solo.take() {
            // Redraw, and give playback the whole session again.
            let _ = e.runtime_session_mut();
            if !was.was_playing {
                e.transport_requests.push(TransportRequest::Stop);
                e.transport_requests.push(TransportRequest::Locate(was.playhead));
            }
        }
        return Ok(json!({"on": false}));
    }
    if e.records_on() {
        return Err(EngineError::Disabled(ID.into(), "stop recording first".into()));
    }
    let clip = clip_ids_param(e, p).first().copied().ok_or_else(|| crate::cmd::bad(ID, "`clip` required, or select a region"))?;
    let range =
        e.session().find_clip(clip).map(|(_, c)| c.range()).ok_or_else(|| crate::cmd::bad(ID, format!("no clip {} on a playlist shown", clip.0)))?;
    let from = position_param(e, ID, p, "from")?.unwrap_or(range.start).clamp(range.start, range.end.saturating_sub(1).max(range.start));
    let (playhead, was_playing) = match e.region_solo {
        Some(was) => (was.playhead, was.was_playing),
        None => (e.session().edit.playhead, e.transport.playing),
    };
    e.region_solo = Some(RegionSolo { clip, playhead, was_playing });
    let _ = e.runtime_session_mut();
    e.transport_requests.push(TransportRequest::PlayFrom(from));
    Ok(json!({"on": true, "clip": clip.0, "from": from}))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::soloed;
    use crate::TransportRequest;

    #[test]
    fn a_soloed_region_is_alone_in_what_plays_and_nowhere_else() {
        let mut e = crate::demo::demo_engine();
        let t = e.session().tracks.iter().find(|t| !t.clips().is_empty()).map(|t| t.id);
        let t = t.and_then(|t| e.session().track(t)).map(|t| (t.id, t.clips()[0].id, t.clips()[0].range()));
        let Some((track, clip, range)) = t else { panic!("the demo has regions") };
        let undo = e.undo_history().len();
        e.execute("transport.solo_region", &json!({"clip": clip.0, "from": range.start + 10})).unwrap();
        assert!(matches!(e.transport_requests.last(), Some(TransportRequest::PlayFrom(at)) if *at == range.start + 10));
        let heard = soloed(&e.session_arc(), clip);
        assert!(heard.tracks.iter().all(|t| t.mixer.solo == (t.id == track)));
        assert!(heard.track(track).unwrap().clips().iter().all(|c| c.muted == (c.id != clip)));
        assert!(e.session().tracks.iter().all(|t| !t.mixer.solo), "the document's mixer is untouched");
        assert_eq!(e.undo_history().len(), undo);
        e.execute("transport.stop", &json!({})).unwrap();
        assert_eq!(e.region_solo, None, "Stop ends it too");
    }
}
