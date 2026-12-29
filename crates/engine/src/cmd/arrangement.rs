//! Arrangement sections: named stretches of the song (Intro, Verse, Drop, ...). Moving or copying
//! one takes everything under it along, by the section commands. Also removing meter and key
//! changes, which only the global tracks need.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use soundcraft_model::Session;
use soundcraft_time::{BarBeat, Range, Samples};

use super::extension::{self, Scope};
use super::{always, bad, position_param, str_param};
use crate::{CommandSpec, Engine, Result, cmd};

const KEY: &str = "arrangement.sections";
/// The names a new section is offered, in turn.
pub const NAMES: [&str; 6] = ["Intro", "Verse", "Build", "Drop", "Break", "Outro"];
const MAX_SECTIONS: usize = 512;
const DEFAULT_BARS: i64 = 8;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Part {
    pub id: u64,
    pub name: String,
    pub start: Samples,
    pub end: Samples,
}

/// The arrangement, in song order. Data that does not read is no arrangement.
pub fn parts(s: &Session) -> Vec<Part> {
    extension::get::<Vec<Part>>(s, Scope::Session, KEY).ok().flatten().unwrap_or_default()
}

fn store(s: &mut Session, mut parts: Vec<Part>) -> Result<()> {
    parts.sort_by_key(|p| p.start);
    let value = (!parts.is_empty()).then_some(parts);
    extension::set(s, Scope::Session, KEY, value.as_ref())?;
    Ok(())
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(query "arrangement.list", "List Arrangement Sections", [], None, "{} → {sections: [{id, name, start, end}]}", always, |e, _| {
            Ok(json!({"sections": parts(e.session())}))
        }),
        cmd!(
            "arrangement.add",
            "New Arrangement Section",
            [],
            None,
            "{name?, at?: else after the last one, length?: samples, else 8 bars}",
            always,
            add
        ),
        cmd!("arrangement.rename", "Rename Arrangement Section", [], None, "{id, name}", has_parts, rename),
        cmd!("arrangement.resize", "Resize Arrangement Section", [], None, "{id, start?, end?} — stops at its neighbours", has_parts, resize),
        cmd!(
            "arrangement.move",
            "Move Arrangement Section",
            [],
            None,
            "{id, to: position outside the section, copy?} — takes everything under it on every track along",
            has_parts,
            move_part
        ),
        cmd!(
            "arrangement.delete",
            "Delete Arrangement Section",
            [],
            None,
            "{id, content?: true also cuts what is under it on every track}",
            has_parts,
            delete
        ),
        cmd!("event.meter_remove", "Remove Meter Change", [], None, "{at}", always, meter_remove),
        cmd!("event.key_remove", "Remove Key Change", [], None, "{at}", always, key_remove),
    ]
}

fn has_parts(e: &Engine) -> std::result::Result<(), String> {
    if parts(e.session()).is_empty() { Err("there are no arrangement sections".into()) } else { Ok(()) }
}

fn chosen(e: &Engine, p: &Value, id: &str) -> Result<(Vec<Part>, usize)> {
    let all = parts(e.session());
    let n = p.get("id").and_then(Value::as_u64).ok_or_else(|| bad(id, "`id` of a section is required"))?;
    let i = all.iter().position(|part| part.id == n).ok_or_else(|| bad(id, "no such section"))?;
    Ok((all, i))
}

fn name_of(p: &Value, id: &str) -> Result<Option<String>> {
    match str_param(p, "name").map(str::trim) {
        Some(n) if n.is_empty() || n.chars().count() > 64 => Err(bad(id, "a name has 1 to 64 characters")),
        n => Ok(n.map(str::to_string)),
    }
}

/// The start of the bar `bars` after the one `at` is in.
fn bars_later(s: &Session, at: Samples, bars: i64) -> Samples {
    let here = s.tempo.bar_beat_at(at, s.sample_rate).bar;
    s.tempo.samples_at_bar_beat(BarBeat { bar: here.saturating_add(bars), beat: 1, tick: 0 }, s.sample_rate)
}

fn add(e: &mut Engine, p: &Value) -> Result<Value> {
    const ID: &str = "arrangement.add";
    let mut all = parts(e.session());
    if all.len() >= MAX_SECTIONS {
        return Err(bad(ID, "no more sections fit"));
    }
    let after = all.iter().map(|part| part.end).max().unwrap_or(0);
    let start = position_param(e, ID, p, "at")?.unwrap_or(after).max(0);
    if all.iter().any(|part| part.start <= start && start < part.end) {
        return Err(bad(ID, "there is a section there already"));
    }
    let s = e.session();
    let wanted = match p.get("length").and_then(Value::as_i64) {
        Some(len) if len > 0 => start.saturating_add(len),
        Some(_) => return Err(bad(ID, "`length` must be positive")),
        None => bars_later(s, start, DEFAULT_BARS),
    };
    let next = all.iter().map(|part| part.start).filter(|at| *at > start).min();
    let end = next.map_or(wanted, |n| wanted.min(n));
    let name = name_of(p, ID)?.unwrap_or_else(|| NAMES.get(all.len() % NAMES.len()).copied().unwrap_or("Intro").to_string());
    let id = e.session_mut().alloc();
    all.push(Part { id, name: name.clone(), start, end });
    store(e.session_mut(), all)?;
    Ok(json!({"id": id, "name": name, "start": start, "end": end}))
}

fn rename(e: &mut Engine, p: &Value) -> Result<Value> {
    const ID: &str = "arrangement.rename";
    let (mut all, i) = chosen(e, p, ID)?;
    let name = name_of(p, ID)?.ok_or_else(|| bad(ID, "`name` is required"))?;
    if let Some(part) = all.get_mut(i) {
        part.name = name;
    }
    store(e.session_mut(), all)?;
    Ok(json!({}))
}

fn resize(e: &mut Engine, p: &Value) -> Result<Value> {
    const ID: &str = "arrangement.resize";
    let (mut all, i) = chosen(e, p, ID)?;
    let before = i.checked_sub(1).and_then(|k| all.get(k)).map_or(0, |part| part.end);
    let after = all.get(i.saturating_add(1)).map_or(Samples::MAX, |part| part.start);
    let start = position_param(e, ID, p, "start")?;
    let end = position_param(e, ID, p, "end")?;
    let part = all.get_mut(i).ok_or_else(|| bad(ID, "no such section"))?;
    let start = start.map_or(part.start, |at| at.max(before));
    let end = end.map_or(part.end, |at| at.min(after));
    if start >= end {
        return Err(bad(ID, "a section cannot be empty"));
    }
    (part.start, part.end) = (start, end);
    store(e.session_mut(), all)?;
    Ok(json!({"start": start, "end": end}))
}

fn move_part(e: &mut Engine, p: &Value) -> Result<Value> {
    const ID: &str = "arrangement.move";
    let (all, i) = chosen(e, p, ID)?;
    let part = all.get(i).cloned().ok_or_else(|| bad(ID, "no such section"))?;
    let to = position_param(e, ID, p, "to")?.ok_or_else(|| bad(ID, "`to` is required"))?.max(0);
    let copy = p.get("copy").and_then(Value::as_bool).unwrap_or(false);
    if to > part.start && to < part.end || (!copy && (to == part.start || to == part.end)) {
        return Err(bad(ID, "drop the section outside itself"));
    }
    // A section put into the middle of another would split it.
    if all.iter().any(|other| other.id != part.id && other.start < to && to < other.end) {
        return Err(bad(ID, "drop the section between sections, not inside one"));
    }
    // The moved range is not left selected: a bounce would then export only that.
    let selected = e.session().edit.selection;
    let at = super::section::relocate(e, Range::new(part.start, part.end), to, copy)?;
    e.session_mut().edit.selection = selected;
    Ok(json!({"at": at}))
}

fn delete(e: &mut Engine, p: &Value) -> Result<Value> {
    const ID: &str = "arrangement.delete";
    let (mut all, i) = chosen(e, p, ID)?;
    let part = all.remove(i);
    if p.get("content").and_then(Value::as_bool) == Some(true) {
        super::event::cut_time(e, &json!({"start": part.start, "end": part.end}))?;
    } else {
        store(e.session_mut(), all)?;
    }
    Ok(json!({}))
}

/// Time `r` was put into the song: sections after it move on, one around it grows.
pub(super) fn inserted(s: &mut Session, r: Range) -> Result<()> {
    let mut all = parts(s);
    for part in &mut all {
        if part.start >= r.start {
            part.start = part.start.saturating_add(r.len());
        }
        if part.end > r.start {
            part.end = part.end.saturating_add(r.len());
        }
    }
    store(s, all)
}

/// Time `r` was cut out of the song.
pub(super) fn removed(s: &mut Session, r: Range) -> Result<()> {
    let back = |at: Samples| if at >= r.end { at.saturating_sub(r.len()) } else { at.min(r.start) };
    let mut all = parts(s);
    for part in &mut all {
        (part.start, part.end) = (back(part.start), back(part.end));
    }
    all.retain(|part| part.end > part.start);
    store(s, all)
}

/// The sections wholly inside `r` of `from`, again at `at`.
pub(super) fn carry(s: &mut Session, from: &Session, r: Range, at: Samples) -> Result<()> {
    let mut all = parts(s);
    for part in parts(from).into_iter().filter(|p| p.start >= r.start && p.end <= r.end) {
        let start = at.saturating_add(part.start - r.start);
        let id = s.alloc();
        all.push(Part { id, start, end: start.saturating_add(part.end - part.start), ..part });
    }
    store(s, all)
}

fn meter_remove(e: &mut Engine, p: &Value) -> Result<Value> {
    const ID: &str = "event.meter_remove";
    let at = position_param(e, ID, p, "at")?.ok_or_else(|| bad(ID, "`at` is required"))?;
    let s = e.session_mut();
    let tick = s.tempo.samples_to_ticks(at, s.sample_rate);
    let near = s.tempo.meters().iter().map(|m| m.tick).filter(|t| *t > 0).min_by_key(|t| t.abs_diff(tick));
    match near {
        Some(t) if t.abs_diff(tick) <= 1 && s.tempo.remove_meter(t) => Ok(json!({})),
        _ => Err(bad(ID, "no meter change there (the first one stays)")),
    }
}

fn key_remove(e: &mut Engine, p: &Value) -> Result<Value> {
    const ID: &str = "event.key_remove";
    let at = position_param(e, ID, p, "at")?.ok_or_else(|| bad(ID, "`at` is required"))?;
    let s = e.session_mut();
    let was = s.key_signatures.len();
    s.key_signatures.retain(|(k, _)| *k != at);
    if s.key_signatures.len() == was {
        return Err(bad(ID, "no key change there"));
    }
    Ok(json!({}))
}

#[cfg(test)]
mod tests {
    use super::parts;
    use serde_json::json;

    fn names(e: &crate::Engine) -> Vec<String> {
        parts(e.session()).into_iter().map(|p| p.name).collect()
    }

    #[test]
    fn sections_reorder_the_song_copy_and_go_with_or_without_their_content() {
        let mut e = crate::demo::demo_engine();
        let bar = |e: &crate::Engine, n: i64| {
            e.session().tempo.samples_at_bar_beat(soundcraft_time::BarBeat { bar: n, beat: 1, tick: 0 }, e.session().sample_rate)
        };
        let (b5, b7, b9) = (bar(&e, 5), bar(&e, 7), bar(&e, 9));
        let first = e.execute("arrangement.add", &json!({"at": b5, "length": b7 - b5})).unwrap()["id"].clone();
        let second = e.execute("arrangement.add", &json!({"at": b7, "length": b9 - b7})).unwrap()["id"].clone();
        e.execute("markers.add", &json!({"at": b5 + 100, "name": "in the first"})).unwrap();
        let end = e.session().content_end();
        e.execute("arrangement.move", &json!({"id": first, "to": b9})).unwrap();
        assert_eq!(names(&e), ["Verse", "Intro"]);
        assert_eq!(e.session().content_end(), end, "reordering adds nothing");
        assert!(e.session().edit.selection.is_empty(), "so that a bounce is still the whole song");
        assert!(e.session().markers.iter().any(|m| m.start.abs_diff(b7 + 100) <= 1), "the marker travels with its section");
        assert!(e.undo());
        assert_eq!(names(&e), ["Intro", "Verse"], "one undo step");

        e.execute("arrangement.move", &json!({"id": second, "to": b5, "copy": true})).unwrap();
        assert_eq!(names(&e), ["Verse", "Intro", "Verse"]);
        assert_eq!(e.session().content_end(), end + (b9 - b7));
        e.execute("arrangement.delete", &json!({"id": first})).unwrap();
        assert_eq!(e.session().content_end(), end + (b9 - b7), "the content stays");
        e.execute("arrangement.delete", &json!({"id": second, "content": true})).unwrap();
        assert_eq!(e.session().content_end(), end);
        assert!(e.execute("arrangement.move", &json!({"id": second, "to": 0})).is_err());
    }

    #[test]
    fn the_chords_travel_with_their_section() {
        let mut e = crate::demo::demo_engine();
        for (symbol, bar) in [("C", 5), ("F", 7)] {
            e.execute("chords.add", &json!({"symbol": symbol, "bar": bar, "bars": 2})).unwrap();
        }
        let bar = |n: i64| {
            let s = e.session();
            s.tempo.samples_at_bar_beat(soundcraft_time::BarBeat { bar: n, beat: 1, tick: 0 }, s.sample_rate)
        };
        let (b5, b7, b9) = (bar(5), bar(7), bar(9));
        let first = e.execute("arrangement.add", &json!({"at": b5, "length": b7 - b5})).unwrap()["id"].clone();
        e.execute("arrangement.move", &json!({"id": first, "to": b9})).unwrap();
        let shown = e.execute("chords.get", &json!({})).unwrap();
        let shown: Vec<_> = shown["chords"].as_array().unwrap().iter().map(|c| (c["symbol"].clone(), c["bar"].as_f64().unwrap().round())).collect();
        assert_eq!(shown, [(json!("F"), 5.0), (json!("C"), 7.0)]);
    }
}
