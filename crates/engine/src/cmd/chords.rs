//! The chord track: `chords.*`. The chords live in the session's extension data ([`CHORDS_KEY`]), in time order and
//! never overlapping.

use super::extension::{self, Scope};
use super::{CommandSpec, always, bad, clip_ids_param, track_param};
use crate::{Engine, Result, cmd};
use serde_json::{Value, json};
use soundcraft_mix::tonality_at;
use soundcraft_model::chords::{self, CHORDS_KEY, Chord, ChordEvent, Spelled, Tonality};
use soundcraft_model::{ClipContent, ClipId, Session, TrackId};

/// The most chords the track holds.
const MOST_CHORDS: usize = 4_096;

/// A built-in progression: each chord as its letter steps and semitones above the key's tonic, and its suffix.
pub struct Progression {
    pub name: &'static str,
    pub chords: &'static [(u8, u8, &'static str)],
}

pub const PROGRESSIONS: [Progression; 8] = [
    Progression { name: "Pop: I V vi IV", chords: &[(0, 0, ""), (4, 7, ""), (5, 9, "m"), (3, 5, "")] },
    Progression { name: "Ballad: I vi IV V", chords: &[(0, 0, ""), (5, 9, "m"), (3, 5, ""), (4, 7, "")] },
    Progression { name: "Jazz: ii V I", chords: &[(1, 2, "m7"), (4, 7, "7"), (0, 0, "maj7"), (0, 0, "maj7")] },
    Progression { name: "Turnaround: I vi ii V", chords: &[(0, 0, "maj7"), (5, 9, "m7"), (1, 2, "m7"), (4, 7, "7")] },
    Progression {
        name: "Twelve-bar blues",
        chords: &[
            (0, 0, "7"),
            (0, 0, "7"),
            (0, 0, "7"),
            (0, 0, "7"),
            (3, 5, "7"),
            (3, 5, "7"),
            (0, 0, "7"),
            (0, 0, "7"),
            (4, 7, "7"),
            (3, 5, "7"),
            (0, 0, "7"),
            (4, 7, "7"),
        ],
    },
    Progression {
        name: "Circle: I V vi iii IV I IV V",
        chords: &[(0, 0, ""), (4, 7, ""), (5, 9, "m"), (2, 4, "m"), (3, 5, ""), (0, 0, ""), (3, 5, ""), (4, 7, "")],
    },
    Progression { name: "Minor: i VI III VII", chords: &[(0, 0, "m"), (5, 8, ""), (2, 3, ""), (6, 10, "")] },
    Progression { name: "Descending minor: i VII VI V", chords: &[(0, 0, "m"), (6, 10, ""), (5, 8, ""), (4, 7, "")] },
];

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(query "chords.get", "Get Chord Track", [], None, "— {key, chords: [{id, symbol, at, len, bar, bars, root, bass, notes}]}", always, get),
        cmd!(
            "chords.add",
            "Add Chord",
            [],
            None,
            "{symbol: \"F#m7/E\", bar?: 1-based, at?: ticks, bars?: length, len?: ticks} — the chords under it give way — {id, chords}",
            always,
            add
        ),
        cmd!("chords.set", "Edit Chord", [], None, "{id, symbol?, bar? | at?, bars? | len?}", always, set),
        cmd!("chords.delete", "Delete Chords", [], None, "{id | ids: [..]}", always, delete),
        cmd!("chords.duplicate", "Copy Chord", [], None, "{id, bar? | at?: default right after it} — {id, chords}", always, duplicate),
        cmd!(query "chords.suggest", "Suggest Chords", [], None, "{bar? | at?} — the diatonic chords of the key there — {key, chords: [symbol]}", always, suggest),
        cmd!(query "chords.progressions", "List Chord Progressions", [], None, "— {progressions: [{name, chords: [symbol]}]} in the key at the start", always, list_progressions),
        cmd!(
            "chords.insert_progression",
            "Insert Chord Progression",
            [],
            None,
            "{name, bar?: default 1 | at?: ticks, bars?: per chord, default 1}",
            always,
            insert_progression
        ),
        cmd!(
            "chords.from_midi",
            "Chords From Region",
            [],
            None,
            "{clip?: default the selected MIDI regions, per?: \"bar\" | \"half\"} — reads the harmony of the notes — {added, chords}",
            always,
            from_midi
        ),
        cmd!(
            noundo "chords.audition",
            "Audition Chord",
            [],
            None,
            "{on: bool, symbol? | id?, track?: default the selected or first instrument track} — {sent, reason?, message?}",
            always,
            audition
        ),
    ]
}

/// The chords of the track.
pub fn list(s: &Session) -> Vec<ChordEvent> {
    chords::events(&s.extensions).map(|(id, at, len, symbol)| ChordEvent { id, at, len, symbol: symbol.to_string() }).collect()
}

/// The diatonic triads of `key`, then its seventh chords. A minor key also has its major dominant.
pub fn diatonic(key: Tonality) -> Vec<String> {
    let scale: Vec<Spelled> = key.scale().collect();
    let tones = |degree: usize| {
        let root = scale.get(degree % 7).copied().unwrap_or(key.tonic);
        let above = |n: usize| scale.get((degree + n) % 7).map_or(0, |t| (t.pc + 12 - root.pc) % 12);
        (root, above(2), above(4), above(6))
    };
    let mut triads = Vec::new();
    let mut sevenths = Vec::new();
    for degree in 0..7 {
        let (root, third, fifth, seventh) = tones(degree);
        let (triad, four) = match (third, fifth, seventh) {
            (4, 7, 11) => ("", "maj7"),
            (4, 7, _) => ("", "7"),
            (3, 6, _) => ("dim", "m7b5"),
            _ => ("m", "m7"),
        };
        triads.push(format!("{}{triad}", root.name()));
        sevenths.push(format!("{}{four}", root.name()));
    }
    if key.minor {
        let five = key.tonic.up(4, 7).name();
        triads.push(five.clone());
        sevenths.push(format!("{five}7"));
    }
    triads.extend(sevenths);
    triads
}

/// The symbols of `progression` in `key`.
pub fn spell(progression: &Progression, key: Tonality) -> Vec<String> {
    progression.chords.iter().map(|(step, semitones, suffix)| format!("{}{suffix}", key.tonic.up(*step, *semitones).name())).collect()
}

pub(super) fn save(s: &mut Session, mut events: Vec<ChordEvent>) -> Result<()> {
    events.sort_by_key(|c| c.at);
    let value = (!events.is_empty()).then_some(&events);
    extension::set(s, Scope::Session, CHORDS_KEY, value)?;
    Ok(())
}

/// Puts `new` on the track: what it covers goes, and the chords reaching into it are cut back.
fn place(events: &mut Vec<ChordEvent>, new: ChordEvent) {
    let end = new.at.saturating_add(new.len);
    events.retain_mut(|c| {
        let c_end = c.at.saturating_add(c.len);
        if c_end <= new.at || c.at >= end {
            return true;
        }
        if c.at < new.at {
            c.len = new.at - c.at;
            return true;
        }
        if c_end > end {
            c.len = c_end - end;
            c.at = end;
            return true;
        }
        false
    });
    events.push(new);
}

fn next_id(events: &[ChordEvent]) -> u64 {
    events.iter().map(|c| c.id).max().unwrap_or(0).saturating_add(1)
}

/// The tick `p` names with `bar` (1-based, fractions within the bar) or `at` (ticks).
fn position(s: &Session, cmd: &str, p: &Value) -> Result<Option<i64>> {
    if let Some(v) = p.get("at") {
        let at = v.as_i64().filter(|at| (0..=i64::from(u32::MAX)).contains(at)).ok_or_else(|| bad(cmd, "`at` must be ticks from the start"))?;
        return Ok(Some(at));
    }
    let Some(v) = p.get("bar") else { return Ok(None) };
    let bar = v.as_f64().filter(|b| (1.0..=100_000.0).contains(b)).ok_or_else(|| bad(cmd, "`bar` must be 1 or more"))?;
    let whole = bar.floor() as i64;
    let start = s.tempo.bar_start_tick(whole);
    let length = s.tempo.bar_start_tick(whole + 1).saturating_sub(start);
    Ok(Some(start.saturating_add((length as f64 * bar.fract()).round() as i64)))
}

/// The length `p` gives with `len` (ticks) or `bars`, counted at `at`.
fn length(s: &Session, cmd: &str, p: &Value, at: i64) -> Result<Option<i64>> {
    let ticks = match (p.get("len"), p.get("bars")) {
        (Some(v), _) => v.as_i64(),
        (None, Some(v)) => {
            let bar = s.tempo.meter_at_tick(at).ticks_per_bar().max(1);
            v.as_f64().filter(|b| (0.0..=10_000.0).contains(b)).map(|b| (b * bar as f64).round() as i64)
        }
        (None, None) => return Ok(None),
    };
    ticks.filter(|t| (1..=i64::from(u32::MAX)).contains(t)).map(Some).ok_or_else(|| bad(cmd, "the length must be more than nothing"))
}

fn symbol_of(cmd: &str, p: &Value) -> Result<Option<String>> {
    let Some(v) = p.get("symbol") else { return Ok(None) };
    let text = v.as_str().map(str::trim).filter(|t| t.len() <= 32 && Chord::parse(t).is_some());
    text.map(|t| Some(t.to_string())).ok_or_else(|| bad(cmd, "`symbol` must be a chord such as C, F#m7/E, Bbmaj7, Gsus4 or Ddim"))
}

fn id_of(cmd: &str, p: &Value, events: &[ChordEvent]) -> Result<u64> {
    let id = p.get("id").and_then(Value::as_u64).ok_or_else(|| bad(cmd, "`id` required"))?;
    events.iter().any(|c| c.id == id).then_some(id).ok_or_else(|| bad(cmd, format!("no chord {id}")))
}

fn describe(s: &Session, c: &ChordEvent) -> Value {
    let chord = Chord::parse(&c.symbol);
    let bar = s.tempo.bar_beat_at_tick(c.at).bar;
    let per_bar = s.tempo.meter_at_tick(c.at).ticks_per_bar().max(1);
    let into = c.at.saturating_sub(s.tempo.bar_start_tick(bar));
    json!({
        "id": c.id, "symbol": c.symbol, "at": c.at, "len": c.len,
        "bar": bar as f64 + into as f64 / per_bar as f64, "bars": c.len as f64 / per_bar as f64,
        "root": chord.map(|c| c.root.name()), "bass": chord.map(|c| c.bass.name()),
        "notes": chord.map(|c| c.voicing().collect::<Vec<_>>()),
    })
}

fn described(s: &Session) -> Value {
    Value::from(list(s).iter().map(|c| describe(s, c)).collect::<Vec<_>>())
}

pub(super) fn key_name(key: Tonality) -> String {
    format!("{}{}", key.tonic.name(), if key.minor { "min" } else { "maj" })
}

fn get(e: &mut Engine, _: &Value) -> Result<Value> {
    let s = e.session();
    Ok(json!({"key": key_name(tonality_at(s, 0)), "chords": described(s)}))
}

fn insert(e: &mut Engine, cmd: &str, at: i64, len: i64, symbol: String) -> Result<Value> {
    let mut events = list(e.session());
    let id = next_id(&events);
    place(&mut events, ChordEvent { id, at, len, symbol });
    if events.len() > MOST_CHORDS {
        return Err(bad(cmd, format!("the chord track holds at most {MOST_CHORDS} chords")));
    }
    save(e.session_mut(), events)?;
    Ok(json!({"id": id, "chords": described(e.session())}))
}

fn add(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "chords.add";
    let symbol = symbol_of(CMD, p)?.ok_or_else(|| bad(CMD, "`symbol` required"))?;
    let s = e.session();
    let at = position(s, CMD, p)?.unwrap_or(0);
    let len = length(s, CMD, p, at)?.unwrap_or_else(|| s.tempo.meter_at_tick(at).ticks_per_bar().max(1));
    insert(e, CMD, at, len, symbol)
}

fn set(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "chords.set";
    let mut events = list(e.session());
    let id = id_of(CMD, p, &events)?;
    let Some(index) = events.iter().position(|c| c.id == id) else { return Err(bad(CMD, "no such chord")) };
    let mut c = events.remove(index);
    let s = e.session();
    if let Some(symbol) = symbol_of(CMD, p)? {
        c.symbol = symbol;
    }
    c.at = position(s, CMD, p)?.unwrap_or(c.at);
    c.len = length(s, CMD, p, c.at)?.unwrap_or(c.len);
    place(&mut events, c);
    save(e.session_mut(), events)?;
    Ok(json!({"id": id, "chords": described(e.session())}))
}

fn delete(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "chords.delete";
    let ids: Vec<u64> = match (p.get("ids").and_then(Value::as_array), p.get("id").and_then(Value::as_u64)) {
        (Some(ids), _) => ids.iter().filter_map(Value::as_u64).collect(),
        (None, Some(id)) => vec![id],
        _ => return Err(bad(CMD, "`id` or `ids` required")),
    };
    let mut events = list(e.session());
    let before = events.len();
    events.retain(|c| !ids.contains(&c.id));
    let deleted = before - events.len();
    if deleted == 0 {
        return Err(bad(CMD, "no such chord"));
    }
    save(e.session_mut(), events)?;
    Ok(json!({"deleted": deleted, "chords": described(e.session())}))
}

fn duplicate(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "chords.duplicate";
    let events = list(e.session());
    let id = id_of(CMD, p, &events)?;
    let Some(c) = events.iter().find(|c| c.id == id) else { return Err(bad(CMD, "no such chord")) };
    let at = position(e.session(), CMD, p)?.unwrap_or_else(|| c.at.saturating_add(c.len));
    let (len, symbol) = (c.len, c.symbol.clone());
    insert(e, CMD, at, len, symbol)
}

fn suggest(e: &mut Engine, p: &Value) -> Result<Value> {
    let s = e.session();
    let key = tonality_at(s, position(s, "chords.suggest", p)?.unwrap_or(0));
    Ok(json!({"key": key_name(key), "chords": diatonic(key)}))
}

fn list_progressions(e: &mut Engine, _: &Value) -> Result<Value> {
    let key = tonality_at(e.session(), 0);
    let all: Vec<Value> = PROGRESSIONS.iter().map(|p| json!({"name": p.name, "chords": spell(p, key)})).collect();
    Ok(json!({"progressions": all}))
}

fn insert_progression(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "chords.insert_progression";
    let name = p.get("name").and_then(Value::as_str).ok_or_else(|| bad(CMD, "`name` required (see chords.progressions)"))?;
    let progression = PROGRESSIONS.iter().find(|g| g.name == name).ok_or_else(|| bad(CMD, format!("no progression `{name}`")))?;
    let s = e.session();
    let mut at = position(s, CMD, p)?.unwrap_or(0);
    let each = p.get("bars").and_then(Value::as_f64).unwrap_or(1.0);
    if !(0.125..=64.0).contains(&each) {
        return Err(bad(CMD, "`bars` per chord must be from 0.125 to 64"));
    }
    let symbols = spell(progression, tonality_at(s, at));
    let mut events = list(s);
    for symbol in symbols {
        let len = (each * s.tempo.meter_at_tick(at).ticks_per_bar().max(1) as f64).round() as i64;
        let id = next_id(&events);
        place(&mut events, ChordEvent { id, at, len: len.max(1), symbol });
        at = at.saturating_add(len);
    }
    if events.len() > MOST_CHORDS {
        return Err(bad(CMD, format!("the chord track holds at most {MOST_CHORDS} chords")));
    }
    save(e.session_mut(), events)?;
    Ok(json!({"chords": described(e.session())}))
}

/// The chord qualities the analysis tells apart, plainest first.
const QUALITIES: [(&str, &[u8]); 8] = [
    ("", &[0, 4, 7]),
    ("m", &[0, 3, 7]),
    ("7", &[0, 4, 7, 10]),
    ("maj7", &[0, 4, 7, 11]),
    ("m7", &[0, 3, 7, 10]),
    ("dim", &[0, 3, 6]),
    ("sus4", &[0, 5, 7]),
    ("m7b5", &[0, 3, 6, 10]),
];

/// The chord that explains `weights` (how long each pitch class sounds) over the lowest note `low`.
fn recognise(weights: &[i64; 12], low: u8, spelled: &[Spelled; 12]) -> Option<String> {
    let total: i64 = weights.iter().sum();
    if total <= 0 {
        return None;
    }
    let weight = |pc: u8| weights.get(usize::from(pc % 12)).copied().unwrap_or(0);
    let mut best: Option<(i64, u8, &str)> = None;
    for root in 0..12u8 {
        for (suffix, tones) in QUALITIES {
            let inside: i64 = tones.iter().map(|t| weight(root + t)).sum();
            let missing = tones.iter().filter(|t| weight(root + **t) == 0).count() as i64;
            // Notes outside count against it, as do tones nobody plays; a root in the bass counts for it.
            let score = inside * 10 - (total - inside) * 8 - missing * total * 2 - tones.len() as i64 * total / 20
                + if low % 12 == root { total * 2 } else { 0 };
            if best.is_none_or(|(s, ..)| score > s) {
                best = Some((score, root, suffix));
            }
        }
    }
    let (_, root, suffix) = best?;
    let name = |pc: u8| spelled.get(usize::from(pc % 12)).map_or_else(String::new, |n| n.name());
    let bass = if low % 12 == root { String::new() } else { format!("/{}", name(low)) };
    Some(format!("{}{suffix}{bass}", name(root)))
}

/// A spelling for each pitch class: the key's own notes, else flats in flat keys and sharps in the others.
fn spellings(key: Tonality) -> [Spelled; 12] {
    let flats = matches!((key.tonic.pc, key.minor), (5 | 10 | 3 | 8 | 1, false) | (2 | 7 | 0 | 5 | 10, true));
    let sharp = [(0, 0), (0, 1), (1, 2), (1, 3), (2, 4), (3, 5), (3, 6), (4, 7), (4, 8), (5, 9), (5, 10), (6, 11)];
    let flat = [(0, 0), (1, 1), (1, 2), (2, 3), (2, 4), (3, 5), (4, 6), (4, 7), (5, 8), (5, 9), (6, 10), (6, 11)];
    let mut out = if flats { flat } else { sharp }.map(|(letter, pc)| Spelled { letter, pc });
    for note in key.scale() {
        if let Some(slot) = out.get_mut(usize::from(note.pc % 12)) {
            *slot = note;
        }
    }
    out
}

fn from_midi(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "chords.from_midi";
    let half = match p.get("per").and_then(Value::as_str) {
        None | Some("bar") => false,
        Some("half") => true,
        Some(_) => return Err(bad(CMD, "`per` must be \"bar\" or \"half\"")),
    };
    let s = e.session();
    let ids: Vec<ClipId> = clip_ids_param(e, p);
    // (start, end, pitch) in ticks from the start of the session.
    let mut notes: Vec<(i64, i64, u8)> = Vec::new();
    let mut span: Option<(i64, i64)> = None;
    for id in ids {
        let Some((_, c)) = s.find_clip(id) else { continue };
        let ClipContent::Midi { sequence } = &c.content else { continue };
        let (start, end) = (s.tempo.samples_to_ticks(c.start, s.sample_rate), s.tempo.samples_to_ticks(c.end(), s.sample_rate));
        span = Some(span.map_or((start, end), |(a, b)| (a.min(start), b.max(end))));
        notes.extend(sequence.notes.iter().filter_map(|n| {
            let on = start.saturating_add(n.start);
            let off = on.saturating_add(n.length).min(end);
            (on < off).then_some((on, off, n.pitch))
        }));
    }
    let Some((from, to)) = span.filter(|_| !notes.is_empty()) else { return Err(bad(CMD, "select a MIDI region with notes")) };
    let mut events = list(s);
    let spelled = spellings(tonality_at(s, from));
    let mut found: Vec<(i64, i64, String)> = Vec::new();
    let mut bar = s.tempo.bar_beat_at_tick(from).bar;
    while s.tempo.bar_start_tick(bar) < to && found.len() < MOST_CHORDS {
        let (start, next) = (s.tempo.bar_start_tick(bar), s.tempo.bar_start_tick(bar + 1));
        let middle = start + (next - start) / 2;
        let parts = if half { vec![(start, middle), (middle, next)] } else { vec![(start, next)] };
        for (a, b) in parts {
            let mut weights = [0i64; 12];
            let mut low = 127u8;
            for (on, off, pitch) in &notes {
                let overlap = (*off).min(b) - (*on).max(a);
                if overlap > 0 {
                    if let Some(w) = weights.get_mut(usize::from(pitch % 12)) {
                        *w += overlap;
                    }
                    low = low.min(*pitch);
                }
            }
            if let Some(symbol) = recognise(&weights, low, &spelled) {
                match found.last_mut() {
                    Some((_, end, same)) if *end == a && *same == symbol => *end = b,
                    _ => found.push((a, b, symbol)),
                }
            }
        }
        bar += 1;
    }
    let added = found.len();
    for (a, b, symbol) in found {
        let id = next_id(&events);
        place(&mut events, ChordEvent { id, at: a, len: b - a, symbol });
    }
    if events.len() > MOST_CHORDS {
        return Err(bad(CMD, format!("the chord track holds at most {MOST_CHORDS} chords")));
    }
    save(e.session_mut(), events)?;
    Ok(json!({"added": added, "chords": described(e.session())}))
}

/// The track that sounds an auditioned chord: the one asked for, else a selected instrument track, else the first.
fn audition_track(e: &Engine, p: &Value) -> Result<TrackId> {
    const CMD: &str = "chords.audition";
    if let Some(t) = track_param(e, CMD, p, "track")? {
        return Ok(t);
    }
    let s = e.session();
    let plays = |t: &&soundcraft_model::Track| t.kind.is_midi() && !t.inactive && t.instrument.is_some();
    let selected = s.edit.selected_tracks.iter().filter_map(|id| s.track(*id)).find(plays);
    selected.or_else(|| s.tracks.iter().find(plays)).map(|t| t.id).ok_or_else(|| bad(CMD, "there is no instrument track to play the chord on"))
}

fn audition(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "chords.audition";
    let on = p.get("on").and_then(Value::as_bool).ok_or_else(|| bad(CMD, "`on` (true or false) required"))?;
    let track = audition_track(e, p)?;
    if !on {
        return super::midi::audition(e, &json!({"track": track.0, "on": false}));
    }
    let symbol = match symbol_of(CMD, p)? {
        Some(symbol) => symbol,
        None => {
            let events = list(e.session());
            let id = id_of(CMD, p, &events)?;
            events.into_iter().find(|c| c.id == id).map(|c| c.symbol).unwrap_or_default()
        }
    };
    let chord = Chord::parse(&symbol).ok_or_else(|| bad(CMD, "not a chord"))?;
    let mut reply = Value::Null;
    for note in chord.voicing() {
        reply = super::midi::audition(e, &json!({"track": track.0, "note": note, "on": true, "velocity": 90}))?;
    }
    if let Some(o) = reply.as_object_mut() {
        o.remove("note");
    }
    Ok(reply)
}
