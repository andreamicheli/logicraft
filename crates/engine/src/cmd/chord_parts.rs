//! What can be made from the chord track: ideas for the next chord (`chords.next`) and a bass line and a pad written
//! as ordinary MIDI regions (`chords.write_parts`).

use super::chords::{diatonic, list};
use super::{CommandSpec, always, bad};
use crate::{Engine, Result, cmd};
use serde_json::{Value, json};
use soundcraft_midi::{Note, Sequence};
use soundcraft_mix::tonality_at;
use soundcraft_model::chords::{Chord, ChordEvent, Tonality};
use soundcraft_model::{Clip, TrackId, TrackKind};

/// Where a degree of the key usually goes, degrees counted from 0 (the tonic).
const MOVES: [&[usize]; 7] = [&[3, 4, 5, 1], &[4, 6, 3], &[5, 3], &[4, 0, 1], &[0, 5, 3], &[1, 3, 4, 2], &[0, 2]];

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            query "chords.next",
            "Suggest Next Chord",
            [],
            None,
            "{id? | symbol?: the chord to go on from, default the last on the track, bar? | at?: whose key} — {after, chords: [symbol], likeliest first}",
            always,
            next
        ),
        cmd!(
            "chords.write_parts",
            "Write Bass and Pad",
            [],
            None,
            "{bass?: true, pad?: true, bass_style?: \"beats\" | \"sustain\" | \"offbeat\"} — writes the chord track as MIDI regions on the tracks `Chord Bass` and `Chord Pad`, made when missing; what lay there is replaced — {tracks, clips}",
            always,
            write_parts
        ),
    ]
}

/// The chords that may follow `after` in `key`, likeliest first. A chord from outside the key leads a fifth down if the
/// key has a chord there, else home.
pub fn following(key: Tonality, after: Option<&Chord>) -> Vec<String> {
    let all = diatonic(key);
    let triads = all.get(..7).unwrap_or_default();
    let roots: Vec<u8> = key.scale().map(|n| n.pc % 12).collect();
    let degree = |pc: u8| roots.iter().position(|r| *r == pc % 12);
    let next: Vec<usize> = match after {
        None => vec![0, 3, 4, 5],
        Some(c) => match degree(c.root.pc) {
            Some(d) => MOVES.get(d).copied().unwrap_or_default().to_vec(),
            None => degree(c.root.pc + 5).into_iter().chain([0]).collect(),
        },
    };
    let mut out: Vec<String> = next.iter().filter_map(|&d| triads.get(d).cloned()).collect();
    // A minor key's dominant is usually major.
    if key.minor && next.contains(&4) {
        out.insert(out.len().min(1), format!("{}7", key.tonic.up(4, 7).name()));
    }
    out.dedup();
    out
}

fn next(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "chords.next";
    let events = list(e.session());
    let chosen = match p.get("id").and_then(Value::as_u64) {
        Some(id) => Some(events.iter().find(|c| c.id == id).ok_or_else(|| bad(CMD, format!("no chord {id}")))?),
        None => events.last(),
    };
    let symbol = p.get("symbol").and_then(Value::as_str).map(str::to_owned).or_else(|| chosen.map(|c| c.symbol.clone()));
    let chord = match &symbol {
        Some(s) => Some(Chord::parse(s).ok_or_else(|| bad(CMD, "not a chord"))?),
        None => None,
    };
    let at = p.get("at").and_then(Value::as_i64).or_else(|| chosen.map(|c| c.at)).unwrap_or(0);
    Ok(json!({"after": symbol, "chords": following(tonality_at(e.session(), at), chord.as_ref())}))
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum BassStyle {
    Beats,
    Sustain,
    Offbeat,
}

fn note(pitch: u8, velocity: u8, start: i64, length: i64) -> Note {
    Note { pitch, velocity, release_velocity: 64, channel: 0, start, length: length.max(1) }
}

/// The bass under one chord, in ticks from `origin`: the bass note, the fifth on the third beat.
fn bass_notes(out: &mut Vec<Note>, c: &ChordEvent, chord: &Chord, beat: i64, origin: i64, style: BassStyle) {
    // From E1, so that no root sits lower than a bass goes.
    let low = |pc: u8| 28 + (pc + 12 - 4) % 12;
    let root = low(chord.bass.pc);
    let fifth = low((chord.root.pc + 7) % 12);
    let fifth = if chord.pitches() & (1 << ((chord.root.pc + 7) % 12)) != 0 { fifth } else { root };
    let (start, end) = (c.at - origin, c.at - origin + c.len);
    if style == BassStyle::Sustain {
        out.push(note(root, 100, start, c.len));
        return;
    }
    let off = if style == BassStyle::Offbeat { beat / 2 } else { 0 };
    let length = if style == BassStyle::Offbeat { beat / 2 } else { beat * 9 / 10 };
    let beats = (0..).map(|i| (i, start + i * beat + off)).take_while(|(_, at)| *at < end);
    for (i, at) in beats.take(4096) {
        let pitch = if i % 4 == 2 { fifth } else { root };
        out.push(note(pitch, if i % 4 == 0 { 105 } else { 92 }, at, length.min(end - at)));
    }
}

/// The pad's keys for `chord`: each tone as near as it can be to `centre`, so that the voices move little.
fn pad_keys(chord: &Chord, centre: i32) -> Vec<u8> {
    let tones = chord.pitches();
    let mut keys: Vec<u8> = (0..12)
        .filter(|pc| tones & (1 << pc) != 0)
        .filter_map(|pc| {
            let up = (pc - centre).rem_euclid(12);
            u8::try_from(centre + if up > 6 { up - 12 } else { up }).ok()
        })
        .collect();
    keys.sort_unstable();
    keys
}

/// The instrument track `name`, made from the factory patch `patch` when there is none.
fn part_track(e: &mut Engine, name: &str, patch: &str) -> Result<TrackId> {
    if let Some(t) = e.session().tracks.iter().find(|t| t.kind == TrackKind::Instrument && t.name == name) {
        return Ok(t.id);
    }
    let made = super::patch::load(e, &json!({"name": patch, "new": true}))?;
    let id = TrackId(made.get("track").and_then(Value::as_u64).ok_or_else(|| bad("chords.write_parts", "no track was made"))?);
    if let Some(t) = e.session_mut().track_mut(id) {
        t.name = name.to_string();
    }
    Ok(id)
}

fn write_parts(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "chords.write_parts";
    let wants = |key: &str| p.get(key).and_then(Value::as_bool).unwrap_or(true);
    let style = match p.get("bass_style").and_then(Value::as_str) {
        None | Some("beats") => BassStyle::Beats,
        Some("sustain") => BassStyle::Sustain,
        Some("offbeat") => BassStyle::Offbeat,
        Some(_) => return Err(bad(CMD, "`bass_style` must be \"beats\", \"sustain\" or \"offbeat\"")),
    };
    if !wants("bass") && !wants("pad") {
        return Err(bad(CMD, "neither `bass` nor `pad` was asked for"));
    }
    let events = list(e.session());
    let (Some(first), Some(last)) = (events.first(), events.last()) else { return Err(bad(CMD, "the chord track is empty")) };
    let (origin, end) = (first.at, last.at.saturating_add(last.len));
    let s = e.session();
    let start = s.tempo.tick_to_samples(origin, s.sample_rate);
    let length = s.tempo.tick_to_samples(end, s.sample_rate).saturating_sub(start);
    let mut bass = Vec::new();
    let mut pad = Vec::new();
    let mut centre = 64;
    for c in &events {
        let Some(chord) = Chord::parse(&c.symbol) else { continue };
        bass_notes(&mut bass, c, &chord, s.tempo.meter_at_tick(c.at).ticks_per_beat().max(1), origin, style);
        let keys = pad_keys(&chord, centre);
        if !keys.is_empty() {
            // Drift back to the middle, so a long run of chords doesn't climb or sink away.
            let mean = keys.iter().map(|k| i32::from(*k)).sum::<i32>() / keys.len() as i32;
            centre = (mean * 3 + 64) / 4;
        }
        pad.extend(keys.into_iter().map(|k| note(k, 80, c.at - origin, c.len)));
    }
    let mut tracks = Vec::new();
    let mut clips = Vec::new();
    for (wanted, name, patch, notes) in [(wants("bass"), "Chord Bass", "Round Sub", bass), (wants("pad"), "Chord Pad", "Chord Pad", pad)] {
        if !wanted {
            continue;
        }
        let track = part_track(e, name, patch)?;
        let s = e.session_mut();
        let id = s.new_clip_id();
        let mut sequence = Sequence { notes, ..Sequence::default() };
        sequence.notes.sort_by_key(|n| (n.start, n.pitch));
        crate::edit::place_clip(s, track, Clip::midi(id, name, start, length, sequence));
        tracks.push(track.0);
        clips.push(id.0);
    }
    Ok(json!({"tracks": tracks, "clips": clips}))
}
