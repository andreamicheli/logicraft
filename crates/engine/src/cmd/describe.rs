//! What a session is as music, and how it measures: reads for agents, which can't look at the window or listen.

use super::plugin_params::pagination;
use super::{CommandSpec, always, bad, clap, midi::scientific_note_name, position_param, str_param, tracks_param};
use crate::analyze::{self, Job, MAX_TRACKS, Section};
use crate::{Engine, Result, cmd};
use serde_json::{Value, json};
use soundcraft_mix::tonality_at;
use soundcraft_model::{AutoParam, ClipContent, Session, Track, TrackKind};
use soundcraft_time::Range;

const DESCRIBE: &str = "session.describe";
/// Tracks on a page, unless it is asked for more.
const TRACKS: usize = 50;
/// The most of each other list.
const LISTED: usize = 200;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            query "session.describe",
            "Describe Session",
            [],
            None,
            "{offset?: 0, limit?: 50 tracks (1..1000)} — the session as music. {name, seconds, bars, tempo: [{bar, bpm}], meter: [{bar, meter}], key: {name, set: false when no key signature says so}, pitch_classes: the most used in the MIDI regions, by length, sections: [{name, bar, bars, start, end, tracks: names of those that play}] of the arrangement, or else from the markers, chords: [{bar, bars, symbol}], scenes: [{id, name, cells}], total: tracks, offset, limit, next_offset: null on the last page, tracks: [{id, name, kind, role, role_from: name|icon|instrument|notes|kind (a guess), instrument, midi_effects, inserts, sends, output, volume_db, pan, mute, solo, inactive, regions, bars: how many it plays in, notes: {count, lowest, highest}, automation}]}. Lists have 200 entries at most; `more` names those cut off. Levels as heard: audio.analyze",
            always,
            describe
        ),
        cmd!(
            query "audio.analyze",
            "Analyze Audio",
            [],
            None,
            "{path?: an audio file, such as a bounce | start?, end?, tracks?: [each also as it is heard alone, 32 at most]} — without `path` the mix from the session's start to its end, without the Clip Grid. {seconds, lufs, loudest_lufs: of any 3 s, peak_db, true_peak_db, crest_db, clipping: {samples: at full scale, runs: of 3 or more in a row}, bands: [{band, from_hz, to_hz, share_db: of all the energy}], stereo: {correlation: -1..1, balance_db: right over left}, silence: {before, after: seconds}, sections: [{name, start, end, lufs}] as in session.describe, or equal parts of a file, findings: [what is likely wrong, in words], tracks: [{track, name, lufs, peak_db, true_peak_db, crest_db, bands, stereo}]}. A level is null where it is silent",
            always,
            |e, p| analyze_job(e, p)?.run()
        ),
    ]
}

/// The measuring `audio.analyze` does, to be run where it doesn't hold up anything.
pub fn analyze_job(e: &Engine, p: &Value) -> Result<Job> {
    const CMD: &str = analyze::ID;
    let given = |key: &str| p.get(key).is_some_and(|v| !v.is_null());
    if given("path") {
        if ["start", "end", "tracks", "track"].into_iter().any(given) {
            return Err(bad(CMD, "a `path` is measured whole, without a range or tracks"));
        }
        let path = str_param(p, "path").ok_or_else(|| bad(CMD, "`path` must be a text"))?;
        return Job::file(path.into());
    }
    let start = position_param(e, CMD, p, "start")?.unwrap_or(0);
    let end = position_param(e, CMD, p, "end")?.unwrap_or_else(|| e.session().content_end());
    let tracks = if given("tracks") || given("track") { tracks_param(e, CMD, p)? } else { Vec::new() };
    if tracks.len() > MAX_TRACKS {
        return Err(bad(CMD, format!("at most {MAX_TRACKS} tracks are measured in one go")));
    }
    Job::mix(e, Range::new(start.max(0), end.max(0)), tracks)
}

/// Bar `tick` is in, and how far into it, as one number from 1.
fn bar(s: &Session, tick: i64) -> f64 {
    let whole = s.tempo.bar_beat_at_tick(tick).bar;
    let start = s.tempo.bar_start_tick(whole);
    let length = s.tempo.meter_at_tick(tick).ticks_per_bar().max(1);
    let exact = whole as f64 + tick.saturating_sub(start) as f64 / length as f64;
    (exact * 100.0).round() / 100.0
}

fn bar_at(s: &Session, at: i64) -> f64 {
    bar(s, s.tempo.samples_to_ticks(at, s.sample_rate))
}

fn rounded(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

fn describe(e: &mut Engine, p: &Value) -> Result<Value> {
    let page = if p.get("limit").is_some_and(|v| !v.is_null()) {
        p.clone()
    } else {
        json!({"offset": p.get("offset").unwrap_or(&json!(0)), "limit": TRACKS})
    };
    let (offset, limit) = pagination(DESCRIBE, &page)?;
    let s = e.session();
    let end = s.content_end();
    let mut more = Vec::new();
    let mut cut = |name: &str, mut all: Vec<Value>| {
        if all.len() > LISTED {
            all.truncate(LISTED);
            more.push(name.to_owned());
        }
        all
    };
    let tempo = cut("tempo", s.tempo.tempos().iter().map(|t| json!({"bar": bar(s, t.tick), "bpm": t.bpm})).collect());
    let meters = s.tempo.meters().iter().map(|m| json!({"bar": bar(s, m.tick), "meter": format!("{}/{}", m.numerator, m.denominator)}));
    let meter = cut("meter", meters.collect());
    let key = json!({"name": super::chords::key_name(tonality_at(s, 0)), "set": !s.key_signatures.is_empty()});
    let sections = cut("sections", analyze::sections(s).iter().map(|x| section(s, x)).collect());
    let chords = super::chords::list(s).into_iter().map(|c| {
        let bars = c.len as f64 / s.tempo.meter_at_tick(c.at).ticks_per_bar().max(1) as f64;
        json!({"bar": bar(s, c.at), "bars": rounded(bars), "symbol": c.symbol})
    });
    let chords = cut("chords", chords.collect());
    let cells = |scene: u64| s.tracks.iter().flat_map(soundcraft_mix::cells).filter(|(_, c)| c.scene == scene).count();
    let scenes = crate::grid::scenes(s).into_iter().map(|x| json!({"id": x.id, "name": x.name, "cells": cells(x.id)}));
    let scenes = cut("scenes", scenes.collect());
    let tracks: Vec<Value> = s.tracks.iter().skip(offset).take(limit).map(|t| track(s, t)).collect();
    let next = offset.saturating_add(tracks.len());
    Ok(json!({
        "name": s.name,
        "seconds": rounded(s.sample_rate.seconds(end)),
        "bars": if end > 0 { (bar_at(s, end) - 1.0).ceil() } else { 0.0 },
        "tempo": tempo,
        "meter": meter,
        "key": key,
        "pitch_classes": pitch_classes(s),
        "sections": sections,
        "chords": chords,
        "scenes": scenes,
        "more": more,
        "total": s.tracks.len(),
        "offset": offset,
        "limit": limit,
        "next_offset": (next < s.tracks.len()).then_some(next),
        "tracks": tracks,
    }))
}

fn section(s: &Session, x: &Section) -> Value {
    let plays = |t: &&Track| !t.mixer.mute && !t.inactive && t.clips().iter().any(|c| !c.muted && c.range().overlaps(&x.range));
    let (from, to) = (bar_at(s, x.range.start), bar_at(s, x.range.end));
    json!({
        "name": x.name, "bar": from, "bars": rounded(to - from), "start": x.range.start, "end": x.range.end,
        "tracks": s.tracks.iter().filter(plays).map(|t| &t.name).collect::<Vec<_>>(),
    })
}

/// The pitch classes the regions' notes use, the longest heard first. Drums and slices have none.
fn pitch_classes(s: &Session) -> Vec<&'static str> {
    const NAMES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
    let mut heard = [0_i64; 12];
    for t in s.tracks.iter().filter(|t| role(t).0 != Some("drums") && !slices(t)) {
        for c in t.clips().iter().filter(|c| !c.muted) {
            let ClipContent::Midi { sequence } = &c.content else { continue };
            for n in &sequence.notes {
                if let Some(sum) = heard.get_mut(usize::from(n.pitch % 12)) {
                    *sum = sum.saturating_add(n.length.max(0));
                }
            }
        }
    }
    let mut all: Vec<(i64, &'static str)> = heard.into_iter().zip(NAMES).filter(|(sum, _)| *sum > 0).collect();
    all.sort_by_key(|(sum, _)| std::cmp::Reverse(*sum));
    all.into_iter().map(|(_, name)| name).collect()
}

fn plugin(id: &str) -> String {
    clap::plugin_info(id).map_or_else(|| id.to_owned(), |p| p.name.to_owned())
}

fn track(s: &Session, t: &Track) -> Value {
    let (role, from) = role(t);
    let clips: Vec<_> = t.clips().iter().filter(|c| !c.muted).collect();
    let mut bars = std::collections::BTreeSet::new();
    let mut notes: Option<(usize, u8, u8)> = None;
    for c in &clips {
        // A region that starts on a bar can start a sample before it, as samples are whole.
        let first = s.tempo.samples_to_ticks(c.start.saturating_add(2), s.sample_rate);
        let last = s.tempo.samples_to_ticks(c.end().saturating_sub(2), s.sample_rate).max(first);
        bars.extend(s.tempo.bar_beat_at_tick(first).bar..=s.tempo.bar_beat_at_tick(last).bar);
        if let ClipContent::Midi { sequence } = &c.content {
            for n in &sequence.notes {
                let (count, low, high) = notes.unwrap_or((0, n.pitch, n.pitch));
                notes = Some((count + 1, low.min(n.pitch), high.max(n.pitch)));
            }
        }
    }
    let output = match &t.mixer.output {
        soundcraft_model::Route::Bus(id) => s.bus(*id).map(|b| b.name.clone()),
        soundcraft_model::Route::Main => Some("main".into()),
        soundcraft_model::Route::None => None,
        soundcraft_model::Route::Hardware(path) => Some(path.clone()),
        soundcraft_model::Route::Instrument { .. } => None,
    };
    let sends = t.mixer.sends.iter().flatten().filter_map(|x| match x.target {
        soundcraft_model::Route::Bus(id) => s.bus(id).map(|b| json!({"to": b.name, "level_db": x.level_db, "mute": x.mute})),
        _ => None,
    });
    let lanes = t.automation.iter().filter(|l| !l.points.is_empty()).map(|l| lane(&l.param));
    json!({
        "id": t.id, "name": t.name, "kind": t.kind, "role": role, "role_from": from,
        "instrument": t.instrument.as_ref().map(|i| plugin(&i.plugin)),
        "midi_effects": super::midifx::types_on(t),
        "inserts": t.mixer.inserts.iter().flatten().filter(|i| !i.bypass).map(|i| plugin(&i.plugin)).collect::<Vec<_>>(),
        "sends": sends.collect::<Vec<_>>(),
        "output": output,
        "volume_db": t.mixer.volume_db, "pan": t.mixer.pan,
        "mute": t.mixer.mute, "solo": t.mixer.solo, "inactive": t.inactive,
        "regions": clips.len(), "bars": bars.len(),
        "notes": notes.map(|(count, low, high)| json!({"count": count, "lowest": scientific_note_name(low), "highest": scientific_note_name(high)})),
        "automation": lanes.collect::<Vec<_>>(),
    })
}

fn lane(p: &AutoParam) -> String {
    soundcraft_model::auto_param_label(p)
}

/// Whether the track's notes choose slices of a sample, and so aren't pitches.
fn slices(t: &Track) -> bool {
    t.instrument.as_ref().is_some_and(|i| i.plugin == "sampler") && !soundcraft_model::SamplerProgram::of(&t.extensions).slices.is_empty()
}

/// What a track is there for, as far as its name, icon, instrument, notes or kind tell, and which of them did.
fn role(t: &Track) -> (Option<&'static str>, Option<&'static str>) {
    const WORDS: [(&str, &[&str]); 9] = [
        ("drums", &["drum", "kick", "snare", "hat", "perc", "clap", "tom", "cymbal", "beat", "shaker"]),
        ("bass", &["bass", "sub", "808"]),
        ("vocals", &["voc", "vox", "voice", "choir", "sing"]),
        ("guitar", &["guitar", "gtr"]),
        ("keys", &["piano", "key", "organ", "chord", "stab"]),
        ("pad", &["pad", "string", "atmo", "drone"]),
        ("lead", &["lead", "melody", "arp", "pluck", "hook"]),
        ("effects", &["fx", "riser", "impact", "sweep", "noise"]),
        ("return", &["reverb", "delay", "echo"]),
    ];
    let name = t.name.to_lowercase();
    let words: Vec<&str> = name.split(|c: char| !c.is_alphanumeric()).collect();
    let named = |all: &[&str]| all.iter().any(|w| words.iter().any(|x| x.starts_with(w)));
    if let Some((role, _)) = WORDS.iter().find(|(_, all)| named(all)) {
        return (Some(role), Some("name"));
    }
    let icon = match t.extensions.get(super::track_icon::TRACK_ICON_KEY).and_then(Value::as_str) {
        Some("drum") => Some("drums"),
        Some("microphone") => Some("vocals"),
        Some("guitar") => Some("guitar"),
        Some("keys") => Some("keys"),
        _ => None,
    };
    if icon.is_some() {
        return (icon, Some("icon"));
    }
    if t.instrument.as_ref().is_some_and(|i| i.plugin == "drum_synth") {
        return (Some("drums"), Some("instrument"));
    }
    let highest = t.clips().iter().filter_map(|c| match &c.content {
        ClipContent::Midi { sequence } => sequence.notes.iter().map(|n| n.pitch).max(),
        _ => None,
    });
    if !slices(t) && highest.max().is_some_and(|pitch| pitch < 52) {
        return (Some("bass"), Some("notes"));
    }
    match t.kind {
        TrackKind::Master => (Some("master"), Some("kind")),
        TrackKind::Aux => (Some("return"), Some("kind")),
        _ => (None, None),
    }
}
