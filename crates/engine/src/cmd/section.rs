//! Section commands on the cycle range: cut, copy, insert, repeat and silence a stretch of the
//! song, for every track or some. With every track, what belongs to the song goes along: tempo,
//! key signatures, chords, markers and, where they fit the bar lines, meter changes.

use std::sync::Arc;

use serde_json::{Value, json};
use soundcraft_model::{Session, TrackId};
use soundcraft_time::{Range, Samples};

use super::{bad, has_tracks, position_param};
use crate::{Clipboard, CommandSpec, Engine, Result, cmd};

/// What Copy Section took: the clips as a clipboard, and the session they came from for the
/// markers, keys and tempo of the range.
pub struct Section {
    clipboard: Clipboard,
    from: Arc<Session>,
    range: Range,
    tracks: Vec<TrackId>,
    all: bool,
}

/// The most copies Repeat Section makes at once.
const MAX_REPEATS: u64 = 64;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(noundo "section.copy", "Copy Section", ["Edit"], None, "{start?, end?: else the cycle range, else the selection; tracks?: these only; selected?: the selected tracks only}", has_tracks, |e, p| {
            let section = take(e, p, "section.copy")?;
            let length = section.range.len();
            e.section = Some(Arc::new(section));
            Ok(json!({"length": length}))
        }),
        cmd!(
            "section.cut",
            "Cut Section",
            ["Edit"],
            None,
            "{start?, end?, tracks?, selected?} — copies the section and closes the gap",
            has_tracks,
            cut
        ),
        cmd!(
            "section.insert",
            "Insert Section at Playhead",
            ["Edit"],
            None,
            "{at?: else the playhead} — puts in the copied section, moving what follows",
            has_section,
            |e, p| {
                let section = e.section.clone().ok_or_else(|| bad("section.insert", "copy or cut a section first"))?;
                let at = position_param(e, "section.insert", p, "at")?.unwrap_or_else(|| head(e)).max(0);
                insert(e, &section, at)
            }
        ),
        cmd!(
            "section.repeat",
            "Repeat Section...",
            ["Edit"],
            None,
            "{count: copies to add after it, start?, end?, tracks?, selected?}",
            has_tracks,
            repeat
        ),
        cmd!(
            "section.repeat_selected",
            "Repeat Section on Selected Tracks...",
            ["Edit"],
            None,
            "{count, start?, end?} — `section.repeat` for the selected tracks only",
            has_tracks,
            |e, p| {
                let mut p = p.clone();
                p["selected"] = json!(true);
                repeat(e, &p)
            }
        ),
        cmd!(
            "section.insert_silence",
            "Insert Silent Section",
            ["Edit"],
            None,
            "{start?, end?, tracks?, selected?} — puts empty time at the section, moving what follows",
            has_tracks,
            silence
        ),
    ]
}

fn has_section(e: &Engine) -> std::result::Result<(), String> {
    if e.section.is_some() { Ok(()) } else { Err("copy or cut a section first".into()) }
}

pub(super) fn head(e: &Engine) -> Samples {
    if e.transport.playing || e.pastes_at_playhead { e.transport.position } else { e.session().edit.playhead }
}

/// The range a section command works on.
fn range(e: &Engine, p: &Value, id: &str) -> Result<Range> {
    let edit = &e.session().edit;
    let cycle = (!edit.link_timeline_edit && !edit.timeline_selection.is_empty()).then_some(edit.timeline_selection);
    let shown = cycle.unwrap_or(edit.selection);
    let start = position_param(e, id, p, "start")?.unwrap_or(shown.start).max(0);
    let end = position_param(e, id, p, "end")?.unwrap_or(shown.end);
    let r = Range::new(start, end.max(start));
    if r.is_empty() {
        return Err(bad(id, "no section: set a cycle range or pass `start` and `end`"));
    }
    Ok(r)
}

/// The tracks it works on, and whether those are all of them.
fn tracks(e: &Engine, p: &Value, id: &str) -> Result<(Vec<TrackId>, bool)> {
    let s = e.session();
    let every: Vec<TrackId> = s.tracks.iter().map(|t| t.id).collect();
    let some = if p.get("selected").and_then(Value::as_bool) == Some(true) {
        s.edit.selected_tracks.clone()
    } else if p.get("tracks").is_some() {
        super::tracks_required(e, id, p)?
    } else {
        return Ok((every, true));
    };
    if some.is_empty() {
        return Err(bad(id, "select the tracks first"));
    }
    let some: Vec<TrackId> = every.iter().copied().filter(|t| some.contains(t)).collect();
    let all = some.len() == every.len();
    Ok((some, all))
}

fn ids(tracks: &[TrackId]) -> Vec<u64> {
    tracks.iter().map(|t| t.0).collect()
}

fn take(e: &mut Engine, p: &Value, id: &str) -> Result<Section> {
    let range = range(e, p, id)?;
    let (tracks, all) = tracks(e, p, id)?;
    let params = json!({"tracks": ids(&tracks), "start": range.start, "end": range.end});
    let mine = std::mem::take(&mut e.clipboard);
    let copied = super::edit::cut_copy(e, &params, false, "edit.copy");
    let clipboard = std::mem::replace(&mut e.clipboard, mine);
    copied?;
    Ok(Section { clipboard, from: e.session_arc(), range, tracks, all })
}

/// Takes the song's section `r`, on every track, to `to` (a position now, outside `r`), or puts a
/// copy of it there. Returns where it landed.
pub(super) fn relocate(e: &mut Engine, r: Range, to: Samples, copy: bool) -> Result<Samples> {
    let section = take(e, &json!({"start": r.start, "end": r.end}), "arrangement.move")?;
    let mut at = to;
    if !copy {
        super::event::cut_time(e, &json!({"start": r.start, "end": r.end}))?;
        if to >= r.end {
            at = to.saturating_sub(r.len());
        }
    }
    insert(e, &section, at)?;
    Ok(at)
}

fn cut(e: &mut Engine, p: &Value) -> Result<Value> {
    let section = take(e, p, "section.cut")?;
    let r = section.range;
    if section.all {
        super::event::cut_time(e, &json!({"start": r.start, "end": r.end}))?;
    } else {
        super::event::remove_time(e.session_mut(), &section.tracks, r);
    }
    let s = e.session_mut();
    s.edit.selection = Range::point(r.start);
    s.edit.selected_clips.clear();
    e.section = Some(Arc::new(section));
    Ok(json!({"removed": r.len()}))
}

fn silence(e: &mut Engine, p: &Value) -> Result<Value> {
    let r = range(e, p, "section.insert_silence")?;
    let (tracks, all) = tracks(e, p, "section.insert_silence")?;
    let s = e.session_mut();
    super::event::add_time(s, &tracks, r);
    if all {
        super::event::add_time_to_song(s, r);
        super::arrangement::inserted(s, r)?;
        super::event::move_tempo_and_meter(s, r.start, r.start, r.end).map_err(|err| bad("section.insert_silence", err.to_string()))?;
        super::chord_song::inserted(s, r)?;
    }
    Ok(json!({"inserted": r.len()}))
}

fn repeat(e: &mut Engine, p: &Value) -> Result<Value> {
    let count = p.get("count").and_then(Value::as_f64).filter(|c| c.is_finite() && *c >= 1.0);
    let count = count.map(|c| (c.round() as u64).min(MAX_REPEATS)).ok_or_else(|| bad("section.repeat", "`count` required: how many copies"))?;
    let section = take(e, p, "section.repeat")?;
    let mut at = section.range.end;
    for _ in 0..count {
        insert(e, &section, at)?;
        at = at.saturating_add(section.range.len());
    }
    Ok(json!({"copies": count, "end": at}))
}

/// Puts the section in at `at`.
fn insert(e: &mut Engine, section: &Section, at: Samples) -> Result<Value> {
    const ID: &str = "section.insert";
    let len = section.range.len();
    let room = Range::new(at, at.saturating_add(len));
    let present: Vec<TrackId> = section.tracks.iter().copied().filter(|t| e.session().track(*t).is_some()).collect();
    if present.len() != section.tracks.len() {
        return Err(bad(ID, "a track the section was taken from is gone: copy it again"));
    }
    let moving: Vec<TrackId> = if section.all { e.session().tracks.iter().map(|t| t.id).collect() } else { present.clone() };
    let mut meter_kept = false;
    let s = e.session_mut();
    super::event::add_time(s, &moving, room);
    if section.all {
        super::event::add_time_to_song(s, room);
        super::arrangement::inserted(s, room)?;
        super::arrangement::carry(s, &section.from, section.range, at)?;
        meter_kept = carry_song(s, section, at).map_err(|why| bad(ID, why))?;
        super::chord_song::inserted(s, room)?;
        super::chord_song::carry(s, &section.from, section.range, at)?;
    }
    // The room is made: the paste lands in it and pushes nothing further.
    let mode = s.edit.edit_mode;
    s.edit.edit_mode = soundcraft_model::EditMode::Slip;
    let mine = std::mem::replace(&mut e.clipboard, section.clipboard.clone());
    let pasted = super::edit::paste(e, &json!({"tracks": ids(&present), "at": at}));
    e.clipboard = mine;
    e.session_mut().edit.edit_mode = mode;
    pasted?;
    Ok(json!({"inserted": len, "meter_left_alone": meter_kept}))
}

/// The song's own data of the section, into the room made at `at`: tempo, keys and markers, and
/// meter changes where `at` is a bar line. True when a meter change had to be left out.
fn carry_song(s: &mut Session, section: &Section, at: Samples) -> std::result::Result<bool, String> {
    let (from, r) = (&section.from, section.range);
    let sr = s.sample_rate;
    let (first, last) = (from.tempo.samples_to_ticks(r.start, from.sample_rate), from.tempo.samples_to_ticks(r.end, from.sample_rate));
    let ticks = last.saturating_sub(first);
    // What was in force where the room went in is in force again after it.
    let to = s.tempo.samples_to_ticks(at, sr);
    let (bpm, meter) = (s.tempo.tempo_at_tick(to), s.tempo.meter_at_tick(to));
    let after = s.tempo.tick_to_samples(to.saturating_add(ticks), sr);
    super::event::move_tempo_and_meter(s, at, at, after).map_err(|e| e.to_string())?;
    let changes = from.tempo.tempos().iter().filter(|t| t.tick > first && t.tick < last);
    let mut tempos = vec![(to, from.tempo.tempo_at_tick(first))];
    tempos.extend(changes.map(|t| (to + (t.tick - first), t.bpm)));
    tempos.push((to.saturating_add(ticks), bpm));
    for (tick, bpm) in tempos {
        if (s.tempo.tempo_at_tick(tick) - bpm).abs() > f64::EPSILON {
            s.tempo.set_tempo(tick, bpm).map_err(|e| e.to_string())?;
        }
    }
    let same = |a: soundcraft_time::MeterEvent, b: soundcraft_time::MeterEvent| (a.numerator, a.denominator) == (b.numerator, b.denominator);
    let mut meters = vec![(to, from.tempo.meter_at_tick(first))];
    meters.extend(from.tempo.meters().iter().filter(|m| m.tick > first && m.tick < last).map(|m| (to + (m.tick - first), *m)));
    meters.push((to.saturating_add(ticks), meter));
    let differs = meters.iter().any(|(_, m)| !same(*m, meter));
    let mut left_out = false;
    if differs {
        if s.tempo.bar_start_tick(s.tempo.bar_beat_at_tick(to).bar) == to {
            for (tick, m) in meters {
                if !same(s.tempo.meter_at_tick(tick), m) {
                    s.tempo.set_meter(tick, m.numerator, m.denominator).map_err(|e| e.to_string())?;
                }
            }
        } else {
            left_out = true;
        }
    }
    let key_at = |s: &Session, when: Samples| s.key_signatures.iter().filter(|(k, _)| *k <= when).max_by_key(|(k, _)| *k).map(|k| k.1.clone());
    let end = at.saturating_add(r.len());
    let resume = key_at(s, at.saturating_sub(1).max(0));
    let mut keys: Vec<(Samples, String)> = key_at(from, r.start).map(|k| (at, k)).into_iter().collect();
    keys.extend(from.key_signatures.iter().filter(|(k, _)| *k > r.start && *k < r.end).map(|(k, key)| (at + (k - r.start), key.clone())));
    if !keys.is_empty() && !s.key_signatures.iter().any(|(k, _)| *k == end) {
        keys.extend(resume.map(|k| (end, k)));
    }
    for (when, key) in keys {
        s.key_signatures.retain(|(k, _)| *k != when);
        if key_at(s, when).as_ref() != Some(&key) {
            s.key_signatures.push((when, key));
            s.key_signatures.sort_by_key(|(k, _)| *k);
        }
    }
    for marker in from.markers.iter().filter(|m| r.contains(m.start)) {
        let mut m = marker.clone();
        m.id = soundcraft_model::MarkerId(s.alloc());
        m.start = at + (marker.start - r.start);
        m.end = m.start + (marker.end - marker.start);
        s.markers.push(m);
    }
    s.markers.sort_by_key(|m| m.start);
    Ok(left_out)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::demo::demo_engine;

    #[test]
    fn a_repeated_section_carries_clips_markers_and_tempo_and_a_cut_takes_them_back() {
        let mut e = demo_engine();
        let bar = e.session().tempo.samples_at_bar_beat(soundcraft_time::BarBeat { bar: 2, beat: 1, tick: 0 }, e.session().sample_rate);
        let (start, end) = (bar, bar * 2);
        let mid = start + bar / 2;
        e.execute("markers.add", &json!({"at": mid, "name": "drop"})).unwrap();
        let count = |e: &crate::Engine| e.session().tracks.iter().flat_map(|t| t.clips()).filter(|c| c.start >= end && c.start < end + bar).count();
        let before = (e.session().content_end(), e.session().markers.len());
        e.execute("section.repeat", &json!({"start": start, "end": end, "count": 1})).unwrap();
        assert_eq!(e.session().content_end(), before.0 + bar);
        assert!(e.session().markers.iter().any(|m| m.start == mid + bar), "the marker repeats");
        assert!(count(&e) > 0, "the clips repeat");
        assert!(e.undo());
        assert_eq!((e.session().content_end(), e.session().markers.len()), before, "one undo step");

        // Cut and put back further on.
        let kick = e.session().track_by_name("Kick").unwrap().id;
        let start = e.session().track(kick).unwrap().clips()[0].start;
        let end = start + bar;
        let others = |e: &crate::Engine| e.session().tracks.iter().filter(|t| t.id != kick).map(|t| t.clips().to_vec()).collect::<Vec<_>>();
        let untouched = others(&e);
        e.execute("section.cut", &json!({"start": start, "end": end, "tracks": [kick.0]})).unwrap();
        assert_eq!(others(&e), untouched, "only the named tracks move");
        e.execute("section.insert", &json!({"at": start})).unwrap();
        assert!(e.session().track(kick).unwrap().clips().iter().any(|c| c.start == start));
    }
}
