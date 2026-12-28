//! Region parameters ([`soundcraft_mix::RegionParams`]) and looped regions ([`crate::live_loop`]).

use super::extension::{self, Scope};
use super::{CommandSpec, always, bad, clip_ids_param, position_param};
use crate::live_loop as looped;
use crate::{Engine, Result, cmd};
use serde_json::{Map, Value, json};
use soundcraft_mix::{REGION_PARAMS_KEY, RegionParams, Shape};
use soundcraft_model::chords::Follow;
use soundcraft_model::{Clip, ClipContent, ClipId, Session, TrackId};
use std::collections::HashSet;
use std::sync::Arc;

const GET: &str = "region.params";
const SET: &str = "region.set_params";
const NORMALIZE: &str = "region.normalize_params";
const LOOP: &str = "region.loop";
const TO_COPIES: &str = "region.loop_to_copies";

/// The grids that have a name, in ticks. `t`: triplets.
const GRIDS: [(&str, i64); 14] = [
    ("off", 0),
    ("1/1", 3840),
    ("1/1t", 2560),
    ("1/2", 1920),
    ("1/2t", 1280),
    ("1/4", 960),
    ("1/4t", 640),
    ("1/8", 480),
    ("1/8t", 320),
    ("1/16", 240),
    ("1/16t", 160),
    ("1/32", 120),
    ("1/32t", 80),
    ("1/64", 60),
];

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            query "region.params",
            "Get Region Parameters",
            [],
            None,
            "{clip?/clips?} — {regions: [{clip, kind, params?, muted, gain_db, fade_in, fade_out, loop: {on, of?, repeats, end, stopped_by}}]}; params only for MIDI regions and, those that quantize, audio regions with Warp on",
            always,
            get
        ),
        cmd!(
            "region.set_params",
            "Set Region Parameters",
            [],
            None,
            "MIDI regions; the notes stay as they are. Audio regions with Warp on take grid, swing and strength, which move their transients. {clip?/clips?, grid?: \"off\"|\"1/1\"..\"1/64\", \"t\" for triplets, or ticks, swing?: 0..100, strength?: 0..100, transpose?: semitones, velocity?: -127..127, dynamics?: percent, gate?: percent, delay?: ticks, follow?: \"off\"|\"chords\"|\"bass\"|\"scale\" (the chord track)}; null resets one — {regions}",
            always,
            set
        ),
        cmd!(
            "region.quantize",
            "Quantize Regions",
            [],
            None,
            "MIDI regions: sets their quantize grid, to `grid` or else the one last used (1/16 at first). {clip?/clips?, grid?} — {regions}",
            always,
            quantize
        ),
        cmd!(
            "region.normalize_params",
            "Normalize Region Parameters",
            [],
            None,
            "Writes the region parameters into the notes and resets them. {clip?/clips?} — {normalized, note_map}",
            always,
            normalize
        ),
        cmd!(
            "region.loop",
            "Loop Region",
            [],
            None,
            "Repeats regions up to the next region on the track or the end of the session; the repeats follow every edit. {clip?/clips?, on?: true, length?: from the region's start, or until?: position} — {regions: [{clip, on, repeats, end, stopped_by}]}",
            always,
            set_loop
        ),
        cmd!(
            "region.loop_to_copies",
            "Convert Loops to Regions",
            [],
            None,
            "Turns the repeats of looped regions into regions of their own. {clip?/clips?} — {copies}",
            always,
            to_copies
        ),
    ]
}

/// The clips a command is for, each with its track. An id that names none is an error.
fn targets(e: &Engine, cmd: &str, p: &Value) -> Result<Vec<(TrackId, ClipId)>> {
    let ids = clip_ids_param(e, p);
    if ids.is_empty() {
        return Err(bad(cmd, "no regions: pass `clip`/`clips` or select some"));
    }
    ids.into_iter()
        .map(|id| e.session().find_clip(id).map(|(t, _)| (t, id)).ok_or_else(|| bad(cmd, format!("no clip {} on a playlist shown", id.0))))
        .collect()
}

/// As [`targets`], with the looped region in place of a repeat of it.
fn loop_targets(e: &Engine, cmd: &str, p: &Value) -> Result<Vec<(TrackId, ClipId)>> {
    let mut seen = HashSet::new();
    let targets = targets(e, cmd, p)?.into_iter().map(|(t, id)| {
        let source = e.session().find_clip(id).and_then(|(_, c)| looped::repeats(c)).filter(|s| e.session().find_clip(*s).is_some());
        (t, source.unwrap_or(id))
    });
    Ok(targets.filter(|t| seen.insert(*t)).collect())
}

fn grid_name(ticks: i64) -> Value {
    GRIDS.iter().find(|(_, t)| *t == ticks).map_or(Value::from(ticks), |(name, _)| Value::from(*name))
}

fn describe(s: &Session, track: TrackId, c: &Clip) -> Value {
    let kind = match c.content {
        ClipContent::Audio { .. } => "audio",
        ClipContent::Midi { .. } => "midi",
        ClipContent::Video { .. } => "video",
    };
    let mut out = json!({
        "clip": c.id.0,
        "track": track.0,
        "name": c.name,
        "kind": kind,
        "muted": c.muted,
        "gain_db": c.gain_db,
        "fade_in": c.fade_in.len,
        "fade_out": c.fade_out.len,
        "loop": loop_status(s, track, c),
    });
    if kind == "midi" || takes_quantize(s, track, c) {
        let p = RegionParams::of(&c.extensions);
        let mut params = serde_json::to_value(p).unwrap_or_default();
        if let Some(grid) = params.get_mut("grid") {
            *grid = grid_name(p.grid);
        }
        if let Some(params) = params.as_object_mut().filter(|_| kind == "audio") {
            params.retain(|name, _| FOR_AUDIO.contains(&name.as_str()));
        }
        if let Some(out) = out.as_object_mut() {
            out.insert("params".into(), params);
        }
    }
    out
}

/// The parameters of an audio region on a track with Warp on.
const FOR_AUDIO: [&str; 3] = ["grid", "swing", "strength"];

/// Whether `c` is an audio region that Warp can move to a grid.
fn takes_quantize(s: &Session, track: TrackId, c: &Clip) -> bool {
    s.track(track).and_then(|t| crate::warp::algorithm_of(t, c)).is_some() && crate::warp::WarpClip::of(s, c).is_some_and(|w| !w.off)
}

fn loop_status(s: &Session, track: TrackId, c: &Clip) -> Value {
    if let Some(of) = looped::repeats(c) {
        return json!({"on": false, "of": of.0});
    }
    if !looped::loops(c) {
        return json!({"on": false});
    }
    let status = looped::status(s, track, c);
    json!({"on": true, "repeats": status.repeats, "end": status.end, "stopped_by": status.stopped_by})
}

fn get(e: &mut Engine, p: &Value) -> Result<Value> {
    let targets = targets(e, GET, p)?;
    Ok(json!({"regions": described(e.session(), &targets)}))
}

fn described(s: &Session, targets: &[(TrackId, ClipId)]) -> Vec<Value> {
    targets.iter().filter_map(|(t, id)| s.find_clip(*id).map(|(_, c)| describe(s, *t, c))).collect()
}

/// The parameters `p` gives, checked: each with its new value, `None` for the default.
fn patch(p: &Value) -> Result<Vec<(&'static str, i64)>> {
    let given = p.as_object().into_iter().flatten().filter(|(k, _)| !matches!(k.as_str(), "clip" | "clips"));
    let mut patch = Vec::new();
    for (key, value) in given {
        let Some((name, min, max)) = RegionParams::RANGES.into_iter().find(|(name, ..)| name == key) else {
            let known: Vec<&str> = RegionParams::RANGES.iter().map(|(name, ..)| *name).collect();
            return Err(bad(SET, format!("no region parameter `{key}`; there are {}", known.join(", "))));
        };
        let mut defaults = RegionParams::default();
        let n = match value {
            Value::Null => defaults.slot(name).copied(),
            Value::String(follow) if name == "follow" => Follow::NAMES.iter().position(|n| n == follow).map(|i| i as i64),
            Value::String(grid) if name == "grid" => GRIDS.iter().find(|(g, _)| g == grid).map(|(_, ticks)| *ticks),
            // JSON from some callers has 12.0 for 12.
            v => v.as_i64().or_else(|| v.as_f64().filter(|f| f.fract() == 0.0 && f.abs() < 1e9).map(|f| f as i64)),
        };
        let n = n.filter(|n| (min..=max).contains(n)).ok_or_else(|| {
            let names: Vec<&str> = GRIDS.iter().map(|(g, _)| *g).collect();
            let or = match name {
                "grid" => format!(", or one of {}", names.join(", ")),
                "follow" => format!(", or one of {}", Follow::NAMES.join(", ")),
                _ => String::new(),
            };
            bad(SET, format!("`{name}` must be a whole number from {min} to {max}{or}"))
        })?;
        patch.push((name, n));
    }
    if patch.is_empty() { Err(bad(SET, "give at least one parameter")) } else { Ok(patch) }
}

/// The session value that remembers the quantize grid last used, in ticks.
const LAST_GRID: &str = "region.quantize_last";

fn quantize(e: &mut Engine, p: &Value) -> Result<Value> {
    let last = e.session().edit.values.get(LAST_GRID).map(|v| *v as i64).filter(|t| *t > 0);
    let grid = p.get("grid").cloned().unwrap_or_else(|| grid_name(last.unwrap_or(240)));
    let mut params = json!({"grid": grid});
    // Of a selection, the MIDI regions are quantized; an audio region among them stays.
    let midi: Vec<u64> = targets(e, "region.quantize", p)?
        .into_iter()
        .filter(|(_, id)| e.session().find_clip(*id).is_some_and(|(_, c)| matches!(c.content, ClipContent::Midi { .. })))
        .map(|(_, id)| id.0)
        .collect();
    if midi.is_empty() {
        return Err(bad("region.quantize", "select MIDI regions to quantize"));
    }
    params["clips"] = json!(midi);
    set(e, &params)
}

fn set(e: &mut Engine, p: &Value) -> Result<Value> {
    let patch = patch(p)?;
    let targets = targets(e, SET, p)?;
    let mut changed = Vec::new();
    for (track, id) in &targets {
        let Some((_, c)) = e.session().find_clip(*id) else { continue };
        let quantizes = patch.iter().all(|(name, _)| FOR_AUDIO.contains(name)) && takes_quantize(e.session(), *track, c);
        if !quantizes && !matches!(c.content, ClipContent::Midi { .. }) {
            return Err(bad(
                SET,
                format!(
                    "“{}” is not a MIDI region, and these parameters change notes. An audio region takes `grid`, `swing` and `strength` when Warp is on for its \
                     track (`warp.track`). SoundCraft can't transpose or fine-tune an audio region while it plays; \
                     `audiosuite.process` with pitch shift makes new audio. Gain, fades and mute are clip settings (`clip.gain`, `edit.fades_create`, `edit.mute_clips`)",
                    c.name
                ),
            ));
        }
        let was = RegionParams::of(&c.extensions);
        let mut now = was;
        for (name, n) in &patch {
            if let Some(slot) = now.slot(name) {
                *slot = *n;
            }
        }
        if now != was {
            changed.push((*id, now));
        }
    }
    let used = patch.iter().find(|(name, n)| *name == "grid" && *n > 0).map(|(_, n)| *n);
    if let Some(ticks) = used
        && e.session().edit.values.get(LAST_GRID) != Some(&(ticks as f64))
    {
        e.session_mut().edit.values.insert(LAST_GRID.into(), ticks as f64);
    }
    if !changed.is_empty() {
        let s = e.session_mut();
        for (id, now) in changed {
            extension::set(s, Scope::Clip(id), REGION_PARAMS_KEY, stored(now).as_ref())?;
        }
    }
    Ok(json!({"regions": described(e.session(), &targets)}))
}

/// What a clip keeps for `p`: the parameters that differ from their defaults, nothing when none does.
fn stored(mut p: RegionParams) -> Option<Map<String, Value>> {
    let mut defaults = RegionParams::default();
    let set = RegionParams::RANGES.into_iter().filter_map(|(name, ..)| {
        let n = *p.slot(name)?;
        (Some(n) != defaults.slot(name).copied()).then(|| (name.to_string(), Value::from(n)))
    });
    Some(set.collect::<Map<_, _>>()).filter(|m| !m.is_empty())
}

fn normalize(e: &mut Engine, p: &Value) -> Result<Value> {
    let targets = targets(e, NORMALIZE, p)?;
    let mut done = Vec::new();
    for (_, id) in targets {
        let s = e.session();
        let Some((_, c)) = s.find_clip(id).filter(|(_, c)| c.extensions.contains_key(REGION_PARAMS_KEY)) else { continue };
        let ClipContent::Midi { sequence } = &c.content else { continue };
        let shape = Shape::region_only(s, c);
        let mut sequence = sequence.clone();
        for n in &mut sequence.notes {
            *n = shape.note(n);
        }
        for c in &mut sequence.ctrls {
            c.tick = shape.tick(c.tick);
            if let soundcraft_midi::CtrlKind::PolyPressure(key) = &mut c.kind {
                *key = shape.key(*key);
            }
        }
        let new_of = super::midi::sort_tracked(&mut sequence);
        done.push((id, sequence, super::midi::note_map(id, new_of.into_iter().map(Some))));
    }
    let mut maps = Vec::new();
    for (id, new, map) in done {
        if let Some(c) = e.session_mut().find_clip_mut(id) {
            c.extensions.remove(REGION_PARAMS_KEY);
            c.content = ClipContent::Midi { sequence: new };
            maps.push(map);
        }
    }
    Ok(json!({"normalized": maps.len(), "note_map": maps}))
}

pub(super) fn set_loop(e: &mut Engine, p: &Value) -> Result<Value> {
    let on = match p.get("on") {
        None | Some(Value::Null | Value::Bool(true)) => true,
        Some(Value::Bool(false)) => false,
        Some(_) => return Err(bad(LOOP, "`on` must be true or false")),
    };
    let (length, until) = (position_param(e, LOOP, p, "length")?, position_param(e, LOOP, p, "until")?);
    if length.is_some() && until.is_some() {
        return Err(bad(LOOP, "give `length` or `until`, not both"));
    }
    if !on && (length.is_some() || until.is_some()) {
        return Err(bad(LOOP, "`length` and `until` are for turning the loop on"));
    }
    let targets = loop_targets(e, LOOP, p)?;
    for (_, id) in &targets {
        let Some((_, c)) = e.session().find_clip(*id) else { continue };
        let limit = length.or(until.map(|at| at.saturating_sub(c.start)));
        if limit.is_some_and(|l| l <= c.length) {
            return Err(bad(LOOP, format!("the loop has to end after “{}” does", c.name)));
        }
        let mut new = c.clone();
        looped::make_ordinary(&mut new);
        if on {
            looped::turn_on(&mut new, limit);
        } else if looped::loops(c) && !e.session().all_clips().any(|x| x.id != *id && x.loop_id == new.loop_id && looped::repeats(x) != Some(*id)) {
            new.loop_id = None;
        }
        // The mark that `clip.unloop` knows a loop by.
        let marked = !on || new.loop_id.is_some();
        if !marked || new != *c {
            let s = e.session_mut();
            if !marked {
                new.loop_id = Some(s.alloc());
            }
            if let Some(c) = s.find_clip_mut(*id) {
                *c = new;
            }
        }
    }
    // Done after every command, but the reply says how the loops turned out.
    let now = Arc::clone(&e.doc);
    looped::follow(&now, &mut e.doc);
    let s = e.session();
    let regions = targets.iter().filter_map(|(t, id)| {
        let (_, c) = s.find_clip(*id)?;
        let mut status = loop_status(s, *t, c);
        status.as_object_mut()?.insert("clip".into(), Value::from(id.0));
        Some(status)
    });
    Ok(json!({"regions": regions.collect::<Vec<_>>()}))
}

fn to_copies(e: &mut Engine, p: &Value) -> Result<Value> {
    let targets = loop_targets(e, TO_COPIES, p)?;
    let sources: HashSet<ClipId> =
        targets.iter().map(|(_, id)| *id).filter(|id| e.session().find_clip(*id).is_some_and(|(_, c)| looped::loops(c))).collect();
    if sources.is_empty() {
        return Err(bad(TO_COPIES, "none of these regions is looped"));
    }
    let mut copies = 0;
    let s = e.session_mut();
    for source in sources {
        let loop_id = s.find_clip(source).and_then(|(_, c)| c.loop_id).unwrap_or_else(|| s.alloc());
        for c in s.tracks.iter_mut().flat_map(|t| &mut t.playlists).flat_map(|pl| &mut pl.clips) {
            let repeats = looped::repeats(c) == Some(source);
            if repeats || c.id == source {
                looped::make_ordinary(c);
                c.loop_id = Some(loop_id);
                copies += usize::from(repeats);
            }
        }
    }
    Ok(json!({"copies": copies}))
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use soundcraft_time::Range;

    use crate::Engine;
    use crate::io::{MidiTakeEvent, add_midi_recording};

    #[test]
    fn quantize_uses_the_grid_last_used_and_smart_snap_follows_the_zoom() {
        let mut e = Engine::default();
        e.start_studio_session();
        assert!(!e.is_dirty() && !e.can_undo(), "defaults are not work to lose");
        let grid = |e: &Engine| e.session().grid_value(0).label();
        e.execute("view.zoom_set", &json!({"samples_per_px": 100.0})).unwrap();
        assert_eq!(grid(&e), "1/16 note");
        e.execute("view.zoom_set", &json!({"samples_per_px": 1_000.0})).unwrap();
        assert_eq!(grid(&e), "1/4 note");
        e.execute("view.zoom_set", &json!({"samples_per_px": 8_000.0})).unwrap();
        assert_eq!(grid(&e), "1 bar");
        e.execute("view.grid", &json!({"value": "1/8"})).unwrap();
        assert_eq!(grid(&e), "1/8 note", "a chosen grid ends Smart");

        let t = e.execute("track.new", &json!({"name": "Keys", "kind": "instrument"})).unwrap()["tracks"][0].as_u64().unwrap();
        e.execute("mix.record_arm", &json!({"tracks": [t], "value": true})).unwrap();
        let ev = |at, status| MidiTakeEvent { at, device: 0, status, data1: 60, data2: 100 };
        add_midi_recording(&mut e, Range::new(0, 48_000), &[ev(100, 0x90), ev(2_000, 0x80)], &["Keys".into()], false);
        let clip = e.session().tracks[0].clips()[0].id.0;
        let params = |e: &mut Engine| e.execute("region.params", &json!({"clip": clip})).unwrap()["regions"][0]["params"]["grid"].clone();
        e.execute("region.quantize", &json!({"clips": [clip]})).unwrap();
        assert_eq!(params(&mut e), "1/16");
        e.execute("region.set_params", &json!({"clips": [clip], "grid": "1/8"})).unwrap();
        e.execute("region.set_params", &json!({"clips": [clip], "grid": "off"})).unwrap();
        e.execute("region.quantize", &json!({"clips": [clip]})).unwrap();
        assert_eq!(params(&mut e), "1/8", "the last grid used, not \"off\"");
    }
}
