//! Warp ([`crate::warp`]): the switch and algorithm of a track, transients, markers, slicing. What they change is
//! rendered after the command, in the same undo step.

use super::{CommandSpec, always, bad, bool_or, clip_id, clip_ids_param, f32_or, position_param, tracks_param};
use crate::warp::{self, Layout, TRACK_KEY, WarpClip};
use crate::{Engine, Result, cmd};
use serde_json::{Value, json};
use soundcraft_dsp::warp::Algorithm;
use soundcraft_model::{Clip, ClipId, Session, SourceId, TrackKind};
use soundcraft_time::Samples;

const TRACK: &str = "warp.track";
const REGION: &str = "warp.region";
const GET: &str = "warp.get";
const DETECT: &str = "warp.detect";
const TRANSIENT_ADD: &str = "warp.transient_add";
const TRANSIENT_MOVE: &str = "warp.transient_move";
const TRANSIENT_REMOVE: &str = "warp.transient_remove";
const MARKER: &str = "warp.marker_move";
const MARKER_REMOVE: &str = "warp.marker_remove";
const RESET: &str = "warp.reset";
const SLICE: &str = "warp.slice";

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "warp.track",
            "Warp Track",
            [],
            None,
            "{tracks?, on?: bool, algorithm?: slicing|rhythmic|monophonic|polyphonic|speed} — with Warp on, the track's audio regions keep to the bars when the tempo changes and take Warp markers and Quantize. An algorithm turns it on; without either parameter it switches. Off plays the regions as recorded and keeps their markers — {tracks: [{track, on, algorithm}]}",
            always,
            track
        ),
        cmd!(
            "warp.region",
            "Warp Region",
            [],
            None,
            "{clip?/clips?, on?: bool} — takes regions of a track with Warp on out of it, or back in; without `on` it switches — {regions}",
            always,
            region
        ),
        cmd!(
            query "warp.get",
            "Get Warp",
            [],
            None,
            "{clip?/clips?} — {regions: [{clip, on, algorithm, rendered, transients: [{source, at}], markers: [{source, at}], quantized: [{source, at}]}]}; `source` is a sample of the audio file, `at` where it plays on the timeline",
            always,
            get
        ),
        cmd!(
            "warp.detect",
            "Detect Transients",
            [],
            None,
            "{clip?/clips?, sensitivity?: 0..1 (0.5)} — finds the transients of the regions' audio files anew, for every region that plays them; edited ones are lost — {files: [{source, transients}]}",
            always,
            detect
        ),
        cmd!("warp.transient_add", "Add Transient", [], None, "{clip, at: position} — {source}", always, transient_add),
        cmd!(
            "warp.transient_move",
            "Move Transient",
            [],
            None,
            "{clip, transient: source sample as warp.get gives it, to: position} — corrects where the attack is; nothing is stretched by it — {source}",
            always,
            transient_move
        ),
        cmd!("warp.transient_remove", "Remove Transient", [], None, "{clip, transient: source sample}", always, transient_remove),
        cmd!(
            "warp.marker_move",
            "Move Warp Marker",
            [],
            None,
            "{clip, marker: source sample, or from: position, to: position, neighbours?: bool (false)} — what plays there plays at `to` instead, and the audio up to the markers on either side stretches with it. Makes the marker when there is none. With `neighbours` the transients on either side get markers first, so nothing past them moves. Stops where the audio would play under a tenth or over eight times as long — {source, at}",
            always,
            marker_move
        ),
        cmd!("warp.marker_remove", "Remove Warp Marker", [], None, "{clip, marker: source sample}", always, marker_remove),
        cmd!("warp.reset", "Remove Warp Markers", [], None, "{clip?/clips?} — {removed}", always, reset),
        cmd!(
            "warp.slice",
            "Slice at Transients",
            [],
            None,
            "{clip?/clips?} — splits warped regions at their transients, where those play now — {slices}",
            always,
            slice
        ),
    ]
}

fn track(e: &mut Engine, p: &Value) -> Result<Value> {
    let algorithm = match p.get("algorithm") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_str().and_then(Algorithm::from_id).ok_or_else(|| {
            let ids: Vec<&str> = Algorithm::ALL.iter().map(|a| a.id()).collect();
            bad(TRACK, format!("`algorithm` must be one of {}", ids.join(", ")))
        })?),
    };
    let on = on_param(TRACK, p)?;
    let ids = tracks_param(e, TRACK, p)?;
    let ids: Vec<_> = ids.into_iter().filter(|t| e.session().track(*t).is_some_and(|t| t.kind == TrackKind::Audio)).collect();
    if ids.is_empty() {
        return Err(bad(TRACK, "no audio track: pass `tracks` or select one"));
    }
    let now = |t| e.session().track(t).and_then(warp::algorithm);
    let on = on.unwrap_or_else(|| algorithm.is_some() || !ids.iter().all(|t| now(*t).is_some()));
    let kept = |t| e.session().track(t).and_then(|t| t.extensions.get(LAST_KEY)?.as_str().and_then(Algorithm::from_id));
    let set: Vec<_> = ids.iter().map(|t| (*t, algorithm.or_else(|| now(*t)).or_else(|| kept(*t)).unwrap_or_default())).collect();
    let s = e.session_mut();
    for (id, algorithm) in &set {
        let Some(t) = s.track_mut(*id) else { continue };
        if on {
            t.extensions.insert(TRACK_KEY.into(), json!({"algorithm": algorithm.id()}));
            t.extensions.remove(LAST_KEY);
        } else {
            t.extensions.remove(TRACK_KEY);
            if *algorithm != Algorithm::default() {
                t.extensions.insert(LAST_KEY.into(), algorithm.id().into());
            }
        }
    }
    Ok(json!({"tracks": set.iter().map(|(t, a)| json!({"track": t.0, "on": on, "algorithm": a.id()})).collect::<Vec<_>>()}))
}

/// On a track with Warp off: the algorithm it had.
const LAST_KEY: &str = "warp.last_algorithm";

fn on_param(cmd: &str, p: &Value) -> Result<Option<bool>> {
    match p.get("on") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_bool().map(Some).ok_or_else(|| bad(cmd, "`on` must be true or false")),
    }
}

/// A region with Warp on, and what it remembers.
fn warped(s: &Session, cmd: &str, id: ClipId) -> Result<(Clip, WarpClip)> {
    let (t, c) = s.find_clip(id).ok_or_else(|| bad(cmd, format!("no clip {} on a playlist shown", id.0)))?;
    if !c.is_audio() {
        return Err(bad(cmd, format!("“{}” is not an audio region", c.name)));
    }
    if warp::in_folder(c) {
        return Err(bad(cmd, warp::why_not_in_folder(c)));
    }
    if s.track(t).and_then(|t| warp::algorithm_of(t, c)).is_none() {
        return Err(bad(cmd, format!("Warp is off for the track of “{}”; `warp.track` turns it on", c.name)));
    }
    let w = WarpClip::of(s, c).ok_or_else(|| bad(cmd, format!("“{}” can't be warped: its speed was changed or its audio is missing", c.name)))?;
    if w.off {
        return Err(bad(cmd, format!("Warp is off for “{}”; `warp.region` turns it on", c.name)));
    }
    Ok((c.clone(), w))
}

/// The same for all regions a command is for.
fn all_warped(e: &Engine, cmd: &str, p: &Value) -> Result<Vec<(Clip, WarpClip)>> {
    let ids = clip_ids_param(e, p);
    if ids.is_empty() {
        return Err(bad(cmd, "no regions: pass `clip`/`clips` or select some"));
    }
    ids.into_iter().map(|id| warped(e.session(), cmd, id)).collect()
}

fn region(e: &mut Engine, p: &Value) -> Result<Value> {
    let ids = clip_ids_param(e, p);
    let given = on_param(REGION, p)?;
    let s = e.session();
    let mut all = Vec::new();
    for id in ids {
        let (t, c) = s.find_clip(id).ok_or_else(|| bad(REGION, format!("no clip {} on a playlist shown", id.0)))?;
        if warp::in_folder(c) {
            return Err(bad(REGION, warp::why_not_in_folder(c)));
        }
        let w = WarpClip::of(s, c).filter(|_| s.track(t).and_then(|t| warp::algorithm_of(t, c)).is_some());
        all.push((id, w.ok_or_else(|| bad(REGION, format!("“{}” is not an audio region on a track with Warp on", c.name)))?));
    }
    if all.is_empty() {
        return Err(bad(REGION, "no regions: pass `clip`/`clips` or select some"));
    }
    let on = given.unwrap_or_else(|| all.iter().any(|(_, w)| w.off));
    let regions: Vec<u64> = all.iter().map(|(id, _)| id.0).collect();
    for (id, mut w) in all.into_iter().filter(|(_, w)| w.off == on) {
        w.off = !on;
        store(e, id, &w);
    }
    Ok(json!({"regions": regions, "on": on}))
}

fn store(e: &mut Engine, id: ClipId, w: &WarpClip) {
    if let Some(c) = e.session_mut().find_clip_mut(id) {
        w.write(c);
    }
}

fn get(e: &mut Engine, p: &Value) -> Result<Value> {
    let s = e.session();
    let mut regions = Vec::new();
    for id in clip_ids_param(e, p) {
        let (t, c) = s.find_clip(id).ok_or_else(|| bad(GET, format!("no clip {} on a playlist shown", id.0)))?;
        let algorithm = s.track(t).and_then(|t| warp::algorithm_of(t, c));
        let Some(w) = WarpClip::of(s, c).filter(|w| algorithm.is_some() && !w.off) else {
            regions.push(json!({"clip": id.0, "on": false}));
            continue;
        };
        let l = Layout::new(s, c, &w);
        let shown = |src: f64| (l.from..=l.to).contains(&src);
        let place = |src: f64| json!({"source": src.round() as i64, "at": l.time(src).round() as i64});
        let transients = warp::transients(s, w.source).unwrap_or_default().into_iter().map(|t| t as f64);
        regions.push(json!({
            "clip": id.0,
            "on": true,
            "algorithm": algorithm.map(Algorithm::id),
            "rendered": w.render.is_some(),
            "transients": transients.filter(|t| shown(*t)).map(place).collect::<Vec<_>>(),
            "markers": w.markers.iter().map(|m| m.src).filter(|m| shown(*m)).map(place).collect::<Vec<_>>(),
            "quantized": l.quantized_markers().into_iter().map(|m| m.src).filter(|m| shown(*m)).map(place).collect::<Vec<_>>(),
        }));
    }
    Ok(json!({"regions": regions}))
}

fn detect(e: &mut Engine, p: &Value) -> Result<Value> {
    let sensitivity = f32_or(p, "sensitivity", 0.5).clamp(0.0, 1.0);
    let mut sources: Vec<u64> = all_warped(e, DETECT, p)?.iter().map(|(_, w)| w.source).collect();
    sources.sort_unstable();
    sources.dedup();
    let mut found = Vec::new();
    let mut waits = false;
    for source in sources {
        let made = {
            let s = e.session();
            let audio = s.pool.get(SourceId(source)).ok_or_else(|| bad(DETECT, "the audio file is missing"))?;
            let task = warp::Task::Transients { audio: std::sync::Arc::clone(audio), rate: s.sample_rate, sensitivity };
            e.slow(task).map_err(|why| bad(DETECT, &why))?
        };
        match made {
            Some(warp::Made::Transients(list)) => found.push((source, list)),
            _ => waits = true,
        }
    }
    if waits {
        return Ok(Value::Null);
    }
    let files: Vec<Value> = found.iter().map(|(source, list)| json!({"source": source, "transients": list.len()})).collect();
    for (source, list) in found {
        warp::set_transients(e.session_mut(), source, Some(list));
    }
    Ok(json!({"files": files}))
}

/// The region a command names, and where its audio lies.
fn one(e: &Engine, cmd: &str, p: &Value) -> Result<(ClipId, WarpClip, Layout)> {
    let id = clip_id(p, cmd)?;
    let (c, w) = warped(e.session(), cmd, id)?;
    let l = Layout::new(e.session(), &c, &w);
    Ok((id, w, l))
}

/// The source sample that plays at the position `key`, which must be in the region.
fn source_at(e: &Engine, cmd: &str, p: &Value, key: &str, l: &Layout) -> Result<f64> {
    let at = position_param(e, cmd, p, key)?.ok_or_else(|| bad(cmd, format!("`{key}` is required")))?;
    let src = l.src(at as f64);
    if src > l.from && src < l.to { Ok(src) } else { Err(bad(cmd, format!("`{key}` is not inside the region"))) }
}

/// The transient or marker `key` names, which must be one of `list`.
fn named(cmd: &str, p: &Value, key: &str, list: impl Iterator<Item = f64>) -> Result<f64> {
    let want = p.get(key).and_then(Value::as_f64).ok_or_else(|| bad(cmd, format!("`{key}` is required: a source sample as `warp.get` gives it")))?;
    list.min_by(|a, b| (a - want).abs().total_cmp(&(b - want).abs()))
        .filter(|x| (x - want).abs() <= 1.0)
        .ok_or_else(|| bad(cmd, format!("no {key} at {want}; `warp.get` lists them")))
}

fn edit_transients(e: &mut Engine, source: u64, remove: Option<f64>, add: Option<f64>) {
    let mut list = warp::transients(e.session(), source).unwrap_or_default();
    list.retain(|t| remove != Some(*t as f64));
    list.extend(add.map(|a| a.round().max(0.0) as usize));
    warp::set_transients(e.session_mut(), source, Some(list));
}

fn known(e: &Engine, source: u64) -> impl Iterator<Item = f64> + use<> {
    warp::transients(e.session(), source).unwrap_or_default().into_iter().map(|t| t as f64)
}

fn transient_add(e: &mut Engine, p: &Value) -> Result<Value> {
    let (_, w, l) = one(e, TRANSIENT_ADD, p)?;
    let src = source_at(e, TRANSIENT_ADD, p, "at", &l)?;
    edit_transients(e, w.source, None, Some(src));
    Ok(json!({"source": src.round() as i64}))
}

fn transient_move(e: &mut Engine, p: &Value) -> Result<Value> {
    let (_, w, l) = one(e, TRANSIENT_MOVE, p)?;
    let was = named(TRANSIENT_MOVE, p, "transient", known(e, w.source))?;
    let src = source_at(e, TRANSIENT_MOVE, p, "to", &l)?;
    edit_transients(e, w.source, Some(was), Some(src));
    Ok(json!({"source": src.round() as i64}))
}

fn transient_remove(e: &mut Engine, p: &Value) -> Result<Value> {
    let (_, w, _) = one(e, TRANSIENT_REMOVE, p)?;
    let was = named(TRANSIENT_REMOVE, p, "transient", known(e, w.source))?;
    edit_transients(e, w.source, Some(was), None);
    Ok(json!({"removed": was as i64}))
}

fn marker_move(e: &mut Engine, p: &Value) -> Result<Value> {
    let (id, mut w, l) = one(e, MARKER, p)?;
    let src = match p.get("marker") {
        // Any place in the source will do: one without a marker gets it.
        Some(v) => v.as_f64().filter(|x| *x > l.from && *x < l.to).ok_or_else(|| bad(MARKER, "`marker` is not inside the region"))?,
        // A place next to a marker or a transient means that one.
        None => {
            let at = source_at(e, MARKER, p, "from", &l)?;
            let close = e.session().sample_rate.as_f64() * 0.01;
            let there = w.markers.iter().map(|m| m.src).chain(known(e, w.source)).filter(|x| (x - at).abs() < close && *x > l.from && *x < l.to);
            there.min_by(|a, b| (a - at).abs().total_cmp(&(b - at).abs())).unwrap_or(at)
        }
    };
    let to = position_param(e, MARKER, p, "to")?.ok_or_else(|| bad(MARKER, "`to` is required"))?;
    let neighbours = bool_or(p, "neighbours", false).then(|| warp::transients(e.session(), w.source).unwrap_or_default());
    let at = w.place_marker(&l, src, to as f64, neighbours.as_deref()).map_err(|why| bad(MARKER, why))?;
    store(e, id, &w);
    Ok(json!({"source": src.round() as i64, "at": at.round() as i64}))
}

fn marker_remove(e: &mut Engine, p: &Value) -> Result<Value> {
    let (id, mut w, l) = one(e, MARKER_REMOVE, p)?;
    let src = named(MARKER_REMOVE, p, "marker", w.markers.iter().map(|m| m.src))?;
    w.remove_marker(&l, src);
    store(e, id, &w);
    Ok(json!({"removed": src.round() as i64}))
}

fn reset(e: &mut Engine, p: &Value) -> Result<Value> {
    let mut removed = 0;
    for (c, mut w) in all_warped(e, RESET, p)? {
        if w.markers.is_empty() && w.ends.is_empty() {
            continue;
        }
        removed += w.markers.len();
        w.markers.clear();
        w.ends.clear();
        store(e, c.id, &w);
    }
    Ok(json!({"removed": removed}))
}

fn slice(e: &mut Engine, p: &Value) -> Result<Value> {
    let mut slices = 0;
    let all = all_warped(e, SLICE, p)?;
    for (c, w) in all {
        let s = e.session();
        let l = Layout::new(s, &c, &w);
        let inside = |at: &Samples| *at > c.start && *at < c.end();
        let cuts: Vec<Samples> =
            known(e, w.source).filter(|t| *t > l.from && *t < l.to).map(|t| l.time(t).round() as Samples).filter(inside).collect();
        let Some((t, _)) = s.find_clip(c.id) else { continue };
        slices += 1 + crate::edit::separate_at_each(e.session_mut(), t, &cuts);
    }
    Ok(json!({"slices": slices}))
}
