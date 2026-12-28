//! `sampler.*`: the Sampler as an instrument of its own. Creating a sampler track from a file or
//! an audio clip, its settings, its key and velocity zones, slicing its sample, and a MIDI region
//! that plays the slices back in order. Every sample lands in the session's audio, so a session
//! stays self-contained. Zones and slices are kept in the track's extension data
//! ([`soundcraft_model::SamplerProgram`]); the rest are instrument parameters.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};
use soundcraft_model::{
    Clip, ClipContent, ClipId, Insert, MAX_SLICES, MAX_ZONES, SAMPLER_KEY, SamplerProgram, SamplerZone, SourceId, TrackId, TrackKind,
};
use soundcraft_time::TICKS_PER_QUARTER;

use super::extension::{self, Scope};
use super::{CommandSpec, always, bad, position_param, sampler_tempo, str_param, tracks_required};
use crate::{Engine, EngineError, Result, cmd};

const SAMPLER: &str = "sampler";
const CREATE: &str = "sampler.create_track";
const LOAD: &str = "sampler.load";
const GET: &str = "sampler.get";
const SET: &str = "sampler.set";
const ADD_ZONE: &str = "sampler.add_zone";
const SET_ZONE: &str = "sampler.set_zone";
const REMOVE_ZONE: &str = "sampler.remove_zone";
const SLICE: &str = "sampler.slice";
const TO_REGION: &str = "sampler.slices_to_region";
const AUTO_MAP: &str = "sampler.auto_map";

/// `play_mode` by name.
const MODES: [&str; 3] = ["classic", "one_shot", "slice"];
/// The key the first zone of a drum-style map, and by default the first slice, sits on.
const FIRST_PAD: u8 = 36;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "sampler.create_track",
            "New Sampler Track",
            [],
            None,
            "{path? | paths? | clip? | source?, name?, mode?: classic|one_shot|slice}: a new instrument track whose Sampler plays the file, or the part of the file the audio clip plays → {track, source}. Two or more `paths` each get a key of their own, from C1 up",
            always,
            create
        ),
        cmd!(
            "sampler.load",
            "Load into Sampler",
            [],
            None,
            "{track?, path | clip | source}: replace the Sampler's sample; zones and slices go → {track, source}",
            always,
            load
        ),
        cmd!(
            query "sampler.get",
            "Get Sampler",
            [],
            None,
            "{track?} → {track, mode, params: every parameter, sample: {source, name, frames, sample_rate} | null, zones, slices: fractions of the sample, follow_tempo: {source, bpm, algorithm} | null}",
            always,
            get
        ),
        cmd!(
            "sampler.set",
            "Set Sampler",
            [],
            None,
            "{track?, mode?: classic|one_shot|slice, params?: {id: value}}: several settings in one undo step (ids: `mix.plugin_params` with `slot` \"instrument\")",
            always,
            set
        ),
        cmd!(
            "sampler.add_zone",
            "Add Sampler Zone",
            [],
            None,
            "{track?, path | clip | source, root?, key_low?, key_high?, vel_low?, vel_high?, tune?: semitones, gain_db?, pan?: -1..1, start?, end?, loop_mode?: off|forward|ping_pong, loop_start?, loop_end?, crossfade_ms?, one_shot?, reverse?, choke?: 0..16, name?}; positions are fractions 0..1 → {zone}",
            always,
            add_zone
        ),
        cmd!(
            "sampler.set_zone",
            "Set Sampler Zone",
            [],
            None,
            "{track?, zone: id, ...any field of sampler.add_zone but the audio}",
            always,
            set_zone
        ),
        cmd!("sampler.remove_zone", "Remove Sampler Zone", [], None, "{track?, zone: id | all: true}", always, remove_zone),
        cmd!(
            "sampler.slice",
            "Slice Sample",
            [],
            None,
            "{track?, by?: transients|beats|equal|manual, sensitivity?: 0..1, division?: \"1/4\"|\"1/8\"|\"1/16\", bpm?: the sample's tempo, count?: equal parts, positions?: [0..1], add?: position, remove?: index, move?: {index, to}, clear?: true}: set or edit the slices and play them (Slice mode) → {slices}",
            always,
            slice
        ),
        cmd!(
            "sampler.slices_to_region",
            "Slices to MIDI Region",
            [],
            None,
            "{track?, at?, bars?: fit the sample to this many bars of the session tempo, velocity?: 1..127}: a MIDI region that plays the slices in order, each at its place in the sample (or scaled to `bars`, which follows the session tempo; only sampler.follow_tempo time-stretches the audio) → {clip, notes}",
            always,
            to_region
        ),
        cmd!(
            "sampler.auto_map",
            "Map Samples to Keys",
            [],
            None,
            "{track?, paths?: [..] | folder?, by?: auto|name|pitch|order, base?: first key for order, middle_c?: 3|4 (the octave number of key 60 in file names)}: zones from several files, rooted by the note in the name (else detected pitch), or one key each in order; a new track without `track` → {track, zones, unpitched}",
            always,
            auto_map
        ),
    ]
}

/// The instrument track a command names (or the selected one) whose instrument is the Sampler.
pub(super) fn sampler_track(e: &Engine, cmd: &str, p: &Value) -> Result<TrackId> {
    let t = tracks_required(e, cmd, p)?.first().copied().ok_or_else(|| bad(cmd, "no track"))?;
    let is = e.session().track(t).and_then(|x| x.instrument.as_ref()).is_some_and(|i| i.plugin == SAMPLER);
    if !is {
        return Err(bad(cmd, "the track's instrument is not the Sampler"));
    }
    Ok(t)
}

pub(super) fn insert<'a>(e: &'a Engine, cmd: &str, t: TrackId) -> Result<&'a Insert> {
    e.session().track(t).and_then(|x| x.instrument.as_ref()).ok_or_else(|| bad(cmd, "the track has no instrument"))
}

pub(super) fn insert_mut<'a>(e: &'a mut Engine, cmd: &str, t: TrackId) -> Result<&'a mut Insert> {
    e.session_mut().track_mut(t).and_then(|x| x.instrument.as_mut()).ok_or_else(|| bad(cmd, "the track has no instrument"))
}

pub(super) fn program(e: &Engine, t: TrackId) -> SamplerProgram {
    e.session().track(t).map(|x| SamplerProgram::of(&x.extensions)).unwrap_or_default()
}

pub(super) fn store(e: &mut Engine, t: TrackId, mut p: SamplerProgram) -> Result<()> {
    p.sanitize();
    let first = p.zones.first().map(|z| z.source);
    extension::set(e.session_mut(), Scope::Track(t), SAMPLER_KEY, p.to_value().as_ref())?;
    // The Sampler needs a sample to be handed anything: the first zone's when it has none.
    if let Some(first) = first {
        let ins = e.session_mut().track_mut(t).and_then(|x| x.instrument.as_mut());
        if let Some(ins) = ins {
            let had = ins.sample;
            ins.sample = had.or(Some(first));
        }
    }
    Ok(())
}

/// Audio a command names: a source of the session, and the part of it in question.
struct Picked {
    source: SourceId,
    name: String,
    /// Fractions of the source.
    start: f32,
    end: f32,
}

/// Reads and decodes a file into the session.
fn import(e: &mut Engine, cmd: &str, path: &str) -> Result<Picked> {
    let bytes = crate::io::read_file(path)?;
    let name = Path::new(path).file_name().and_then(std::ffi::OsStr::to_str).unwrap_or("Sample").to_string();
    let ext = Path::new(path).extension().and_then(std::ffi::OsStr::to_str).map(str::to_ascii_lowercase);
    let (file, buf) = craft_audio::decode(&bytes, ext.as_deref()).map_err(|err| EngineError::Io(format!("{name}: {err}")))?;
    if buf.frames() == 0 || buf.num_channels() == 0 {
        return Err(bad(cmd, format!("{name}: no audio")));
    }
    let own = super::track_more::file_identity(&buf.channels, buf.sample_rate);
    let buf = crate::io::at_rate(buf, e.session().sample_rate.hz(), super::sampler::MAX_SAMPLE_VALUES)
        .map_err(|r| EngineError::Io(format!("{name}: {}", r.message("too long for a sample (ten minutes of 192 kHz stereo at most)"))))?;
    let source = crate::io::add_source(e.session_mut(), &name, buf, Some(path), soundcraft_model::FileFormat::of(&file));
    super::track_more::remember_file_audio(e, source, own);
    let name = e.session().source(source).map_or(name, |s| s.name.clone());
    Ok(Picked { source, name, start: 0.0, end: 1.0 })
}

/// The audio of `source`, or the stretch of it that audio clip `clip` plays.
fn pick(e: &mut Engine, cmd: &str, p: &Value) -> Result<Picked> {
    if let Some(path) = str_param(p, "path") {
        let path = path.to_string();
        return import(e, cmd, &path);
    }
    let s = e.session();
    if let Some(c) = p.get("clip").and_then(Value::as_u64) {
        let clip = s.all_clips().find(|x| x.id == ClipId(c)).ok_or_else(|| bad(cmd, format!("no clip with id {c}")))?;
        let ClipContent::Audio { source, offset } = clip.content else { return Err(bad(cmd, "not an audio clip")) };
        let src = s.source(source).filter(|x| x.frames > 0).ok_or_else(|| bad(cmd, "the clip's audio is not available"))?;
        let at = |x: i64| (x.max(0) as f64 / src.frames as f64).min(1.0) as f32;
        return Ok(Picked { source, name: clip.name.clone(), start: at(offset), end: at(offset.saturating_add(clip.length)) });
    }
    if let Some(id) = p.get("source").and_then(Value::as_u64) {
        let src = s.source(SourceId(id)).ok_or_else(|| bad(cmd, format!("no audio file with id {id}")))?;
        return Ok(Picked { source: src.id, name: src.name.clone(), start: 0.0, end: 1.0 });
    }
    Err(bad(cmd, "`path`, `clip` or `source` required"))
}

/// Makes `picked` the sample of `t`'s Sampler, which becomes its instrument.
fn give(e: &mut Engine, cmd: &str, t: TrackId, picked: &Picked) -> Result<()> {
    let info = soundcraft_dsp::plugin_info(SAMPLER).ok_or_else(|| bad(cmd, "the sampler is not available"))?;
    let tr = e.session_mut().track_mut(t).ok_or_else(|| bad(cmd, "no track"))?;
    if !matches!(tr.kind, TrackKind::Instrument | TrackKind::Midi) {
        return Err(bad(cmd, "only instrument and MIDI tracks have a sampler"));
    }
    tr.extensions.remove(SAMPLER_KEY);
    let replaces = !tr.instrument.as_ref().is_some_and(|i| i.plugin == SAMPLER);
    if replaces {
        let mut ins = Insert::new(SAMPLER);
        ins.params.extend(info.params.iter().map(|p| (p.id.to_string(), p.default)));
        super::instrument::fill_slot(tr, Some(ins));
    }
    if let Some(ins) = tr.instrument.as_mut() {
        ins.sample = Some(picked.source);
        ins.params.insert("start".into(), picked.start * 100.0);
        ins.params.insert("end".into(), picked.end * 100.0);
        ins.params.insert("loop_start".into(), picked.start * 100.0);
        ins.params.insert("loop_end".into(), picked.end * 100.0);
    }
    if replaces {
        e.replace_plugin_state(t, soundcraft_mix::INSTRUMENT_SLOT);
    }
    Ok(())
}

fn mode_param(cmd: &str, p: &Value) -> Result<Option<f32>> {
    let Some(v) = p.get("mode") else { return Ok(None) };
    let i = v.as_str().and_then(|m| MODES.iter().position(|x| *x == m));
    i.map(|i| Some(i as f32)).ok_or_else(|| bad(cmd, "`mode` must be classic, one_shot or slice"))
}

fn new_track(e: &mut Engine, cmd: &str, name: &str) -> Result<TrackId> {
    let name = e.session().unique_track_name(name);
    let made = super::track::new_track(e, &json!({"kind": "instrument", "name": name}))?;
    made.get("tracks").and_then(|t| t.get(0)).and_then(Value::as_u64).map(TrackId).ok_or_else(|| bad(cmd, "no track was made"))
}

/// The key the first of several files is put on.
const FIRST_KEY: u8 = 36;

/// A sampler track with one zone, a key each, for each of `paths`.
fn create_kit(e: &mut Engine, p: &Value, paths: &[Value]) -> Result<Value> {
    let paths: Vec<&str> =
        paths.iter().map(Value::as_str).collect::<Option<_>>().ok_or_else(|| bad(CREATE, "`paths` must be a list of file paths"))?;
    let most = MAX_ZONES.min(usize::from(128 - FIRST_KEY));
    if paths.len() < 2 || paths.len() > most {
        return Err(bad(CREATE, format!("`paths` takes 2 to {most} files")));
    }
    let picked = paths.iter().map(|path| import(e, CREATE, path)).collect::<Result<Vec<_>>>()?;
    let name = str_param(p, "name").map(str::to_string).unwrap_or_else(|| "Sampler".into());
    let t = new_track(e, CREATE, &name)?;
    let mut prog = SamplerProgram::default();
    for (i, x) in picked.iter().enumerate() {
        let key = FIRST_KEY.saturating_add(u8::try_from(i).unwrap_or(u8::MAX)).min(127);
        prog.zones.push(SamplerZone {
            id: next_id(&prog),
            source: x.source,
            name: x.name.clone(),
            root: key,
            key_low: key,
            key_high: key,
            one_shot: true,
            ..SamplerZone::default()
        });
    }
    let tr = e.session_mut().track_mut(t).ok_or_else(|| bad(CREATE, "no track"))?;
    super::instrument::fill_slot(tr, Some(Insert::new(SAMPLER)));
    store(e, t, prog)?;
    Ok(json!({"track": t, "sources": picked.iter().map(|x| x.source).collect::<Vec<_>>()}))
}

fn create(e: &mut Engine, p: &Value) -> Result<Value> {
    if let Some(paths) = p.get("paths") {
        return create_kit(e, p, paths.as_array().map_or(&[][..], Vec::as_slice));
    }
    let mode = mode_param(CREATE, p)?;
    let picked = if ["path", "clip", "source"].iter().any(|k| p.get(k).is_some()) { Some(pick(e, CREATE, p)?) } else { None };
    let name = str_param(p, "name").map(str::to_string).or_else(|| picked.as_ref().map(|x| x.name.clone())).unwrap_or_else(|| "Sampler".into());
    let t = new_track(e, CREATE, &name)?;
    match &picked {
        Some(picked) => give(e, CREATE, t, picked)?,
        None => {
            let tr = e.session_mut().track_mut(t).ok_or_else(|| bad(CREATE, "no track"))?;
            super::instrument::fill_slot(tr, Some(Insert::new(SAMPLER)));
        }
    }
    if let Some(mode) = mode {
        insert_mut(e, CREATE, t)?.params.insert("play_mode".into(), mode);
    }
    Ok(json!({"track": t, "source": picked.map(|p| p.source)}))
}

fn load(e: &mut Engine, p: &Value) -> Result<Value> {
    let t = tracks_required(e, LOAD, p)?.first().copied().ok_or_else(|| bad(LOAD, "no track"))?;
    let picked = pick(e, LOAD, p)?;
    give(e, LOAD, t, &picked)?;
    Ok(json!({"track": t, "source": picked.source}))
}

fn get(e: &mut Engine, p: &Value) -> Result<Value> {
    let t = sampler_track(e, GET, p)?;
    let info = soundcraft_dsp::plugin_info(SAMPLER).ok_or_else(|| bad(GET, "the sampler is not available"))?;
    let ins = insert(e, GET, t)?;
    let params: Map<String, Value> =
        info.params.iter().map(|x| (x.id.to_string(), json!(ins.params.get(x.id).copied().unwrap_or(x.default)))).collect();
    let mode = MODES.get(ins.params.get("play_mode").copied().unwrap_or(0.0).round() as usize).copied().unwrap_or("classic");
    let s = e.session();
    let sample =
        ins.sample.and_then(|id| s.source(id)).map(|x| json!({"source": x.id, "name": x.name, "frames": x.frames, "sample_rate": x.sample_rate}));
    let prog = program(e, t);
    Ok(
        json!({"track": t, "mode": mode, "params": params, "sample": sample, "zones": prog.zones, "slices": prog.slices, "follow_tempo": sampler_tempo::told(prog.follow.as_ref())}),
    )
}

fn set(e: &mut Engine, p: &Value) -> Result<Value> {
    let t = sampler_track(e, SET, p)?;
    let info = soundcraft_dsp::plugin_info(SAMPLER).ok_or_else(|| bad(SET, "the sampler is not available"))?;
    let mut values = Vec::new();
    if let Some(v) = p.get("params") {
        let obj = v.as_object().ok_or_else(|| bad(SET, "`params` must be an object"))?;
        for (k, v) in obj {
            let pi = info.param(k).ok_or_else(|| bad(SET, format!("the sampler has no parameter `{k}`")))?;
            let x = v.as_f64().filter(|x| x.is_finite()).ok_or_else(|| bad(SET, format!("`{k}` must be a number")))?;
            values.push((k.clone(), pi.clamp(x as f32)));
        }
    }
    if let Some(mode) = mode_param(SET, p)? {
        values.push(("play_mode".into(), mode));
    }
    if values.is_empty() {
        return Err(bad(SET, "pass `mode` or `params`"));
    }
    insert_mut(e, SET, t)?.params.extend(values);
    Ok(json!({"track": t}))
}

const ZONE_FIELDS: [&str; 18] = [
    "name",
    "root",
    "key_low",
    "key_high",
    "vel_low",
    "vel_high",
    "tune",
    "gain_db",
    "pan",
    "start",
    "end",
    "loop_mode",
    "loop_start",
    "loop_end",
    "crossfade_ms",
    "one_shot",
    "reverse",
    "choke",
];

/// `zone` with the fields `p` names changed.
fn overlay(cmd: &str, zone: &SamplerZone, p: &Value) -> Result<SamplerZone> {
    let mut v = serde_json::to_value(zone).map_err(|e| bad(cmd, e.to_string()))?;
    let (Some(obj), Some(given)) = (v.as_object_mut(), p.as_object()) else { return Err(bad(cmd, "parameters must be an object")) };
    for (k, x) in given {
        if ZONE_FIELDS.contains(&k.as_str()) {
            obj.insert(k.clone(), x.clone());
        } else if !["track", "zone", "path", "clip", "source"].contains(&k.as_str()) {
            return Err(bad(cmd, format!("a zone has no `{k}`")));
        }
    }
    let mut z: SamplerZone = serde_json::from_value(v).map_err(|e| bad(cmd, e.to_string()))?;
    z.sanitize();
    Ok(z)
}

fn next_id(p: &SamplerProgram) -> u64 {
    p.zones.iter().map(|z| z.id).max().unwrap_or(0).saturating_add(1)
}

fn add_zone(e: &mut Engine, p: &Value) -> Result<Value> {
    let t = sampler_track(e, ADD_ZONE, p)?;
    let mut prog = program(e, t);
    if prog.zones.len() >= MAX_ZONES {
        return Err(bad(ADD_ZONE, format!("a sampler holds at most {MAX_ZONES} zones")));
    }
    let picked = pick(e, ADD_ZONE, p)?;
    let root = p.get("root").and_then(Value::as_u64).map(|r| r.min(127) as u8);
    let base = SamplerZone {
        id: next_id(&prog),
        source: picked.source,
        name: picked.name,
        root: root.unwrap_or(60),
        start: picked.start,
        end: picked.end,
        loop_start: picked.start,
        loop_end: picked.end,
        ..SamplerZone::default()
    };
    let zone = overlay(ADD_ZONE, &base, p)?;
    let id = zone.id;
    prog.zones.push(zone);
    store(e, t, prog)?;
    Ok(json!({"track": t, "zone": id}))
}

fn zone_index(cmd: &str, prog: &SamplerProgram, p: &Value) -> Result<usize> {
    let id = p.get("zone").and_then(Value::as_u64).ok_or_else(|| bad(cmd, "`zone` required"))?;
    prog.zones.iter().position(|z| z.id == id).ok_or_else(|| bad(cmd, format!("no zone {id}")))
}

fn set_zone(e: &mut Engine, p: &Value) -> Result<Value> {
    let t = sampler_track(e, SET_ZONE, p)?;
    let mut prog = program(e, t);
    let i = zone_index(SET_ZONE, &prog, p)?;
    if let Some(z) = prog.zones.get_mut(i) {
        *z = overlay(SET_ZONE, z, p)?;
    }
    store(e, t, prog)?;
    Ok(json!({"track": t}))
}

fn remove_zone(e: &mut Engine, p: &Value) -> Result<Value> {
    let t = sampler_track(e, REMOVE_ZONE, p)?;
    let mut prog = program(e, t);
    if p.get("all").and_then(Value::as_bool) == Some(true) {
        prog.zones.clear();
    } else {
        let i = zone_index(REMOVE_ZONE, &prog, p)?;
        prog.zones.remove(i);
    }
    let left = prog.zones.len();
    store(e, t, prog)?;
    Ok(json!({"track": t, "zones": left}))
}

/// Where `start`..`end` of the sample is, in frames of its source.
pub(super) fn region(e: &Engine, cmd: &str, t: TrackId) -> Result<(SourceId, usize, usize, usize)> {
    let ins = insert(e, cmd, t)?;
    let id = ins.sample.ok_or_else(|| bad(cmd, "the sampler has no sample"))?;
    let frames = e.session().pool.get(id).map(|a| a.frames()).filter(|n| *n > 0).ok_or_else(|| bad(cmd, "the sample's audio is not available"))?;
    let at = |k: &str, d: f32| (f64::from(ins.params.get(k).copied().unwrap_or(d) / 100.0).clamp(0.0, 1.0) * frames as f64) as usize;
    let (a, b) = (at("start", 0.0), at("end", 100.0));
    Ok((id, frames, a.min(b), a.max(b)))
}

/// Quarter notes in a note value like `1/8`.
fn quarters(cmd: &str, text: &str) -> Result<f64> {
    let (n, d) = text.split_once('/').ok_or_else(|| bad(cmd, "`division` must be a note value like \"1/8\""))?;
    let (n, d): (f64, f64) = (n.trim().parse().unwrap_or(0.0), d.trim().parse().unwrap_or(0.0));
    let q = 4.0 * n / d;
    if q.is_finite() && q > 0.0 && q <= 64.0 { Ok(q) } else { Err(bad(cmd, "`division` must be a note value like \"1/8\"")) }
}

fn slice(e: &mut Engine, p: &Value) -> Result<Value> {
    let t = sampler_track(e, SLICE, p)?;
    let (id, frames, from, to) = region(e, SLICE, t)?;
    let mut prog = program(e, t);
    let fraction = |frame: usize| (frame as f64 / frames as f64) as f32;
    let number = |v: &Value| v.as_f64().filter(|x| x.is_finite() && (0.0..1.0).contains(x)).map(|x| x as f32);
    let outside = || bad(SLICE, "a slice position is a fraction of the sample, 0 up to 1");
    let index = |v: &Value, len: usize| v.as_u64().map(|i| i as usize).filter(|i| *i < len).ok_or_else(|| bad(SLICE, "no such slice"));
    if p.get("clear").and_then(Value::as_bool) == Some(true) {
        prog.slices.clear();
    } else if let Some(v) = p.get("add") {
        prog.slices.push(number(v).ok_or_else(outside)?);
    } else if let Some(v) = p.get("remove") {
        let i = index(v, prog.slices.len())?;
        prog.slices.remove(i);
    } else if let Some(v) = p.get("move") {
        let i = index(v.get("index").unwrap_or(&Value::Null), prog.slices.len())?;
        let pos = v.get("to").and_then(number).ok_or_else(outside)?;
        if let Some(x) = prog.slices.get_mut(i) {
            *x = pos;
        }
    } else {
        let by = str_param(p, "by").unwrap_or(if p.get("positions").is_some() { "manual" } else { "transients" });
        let rate = e.session().sample_rate.as_f64();
        prog.slices = match by {
            "transients" => {
                let audio = e.session().pool.get(id).ok_or_else(|| bad(SLICE, "the sample's audio is not available"))?;
                let channels: Vec<Vec<f32>> = (0..audio.buffer.num_channels())
                    .filter_map(|c| audio.channel(usize::from(c)))
                    .filter_map(|c| c.get(from..to))
                    .map(<[f32]>::to_vec)
                    .collect();
                let sensitivity = p.get("sensitivity").and_then(Value::as_f64).unwrap_or(0.5).clamp(0.0, 1.0) as f32;
                let hits = soundcraft_dsp::offline::detect_transients(&channels, rate as f32, sensitivity);
                // The first slice begins with the sample; an onset within 20 ms of it is it.
                let near = (rate * 0.02) as usize;
                std::iter::once(from).chain(hits.into_iter().filter(|h| *h > near).map(|h| from + h)).map(fraction).collect()
            }
            "beats" => {
                let division = quarters(SLICE, str_param(p, "division").unwrap_or("1/8"))?;
                // A sample that follows the session is at its tempo.
                let given = p.get("bpm").and_then(Value::as_f64).filter(|_| prog.follow.is_none());
                let bpm = given.unwrap_or_else(|| e.session().tempo.tempo_at_tick(0));
                if !(bpm.is_finite() && (20.0..=999.0).contains(&bpm)) {
                    return Err(bad(SLICE, "`bpm` must be 20 to 999"));
                }
                let step = rate * 60.0 / bpm * division;
                (0..MAX_SLICES).map(|i| from + (i as f64 * step).round() as usize).take_while(|x| *x + 1 < to).map(fraction).collect()
            }
            "equal" => {
                let count = p.get("count").and_then(Value::as_u64).unwrap_or(16).clamp(1, MAX_SLICES as u64) as usize;
                (0..count).map(|i| fraction(from + (to - from) * i / count)).collect()
            }
            "manual" => {
                let list = p.get("positions").and_then(Value::as_array).ok_or_else(|| bad(SLICE, "`positions` required"))?;
                list.iter().map(|v| number(v).ok_or_else(outside)).collect::<Result<_>>()?
            }
            _ => return Err(bad(SLICE, "`by` must be transients, beats, equal or manual")),
        };
    }
    prog.sanitize();
    let slices = prog.slices.clone();
    store(e, t, prog)?;
    if !slices.is_empty() {
        insert_mut(e, SLICE, t)?.params.insert("play_mode".into(), 2.0);
    }
    Ok(json!({"track": t, "slices": slices}))
}

fn to_region(e: &mut Engine, p: &Value) -> Result<Value> {
    let t = sampler_track(e, TO_REGION, p)?;
    let (id, frames, _, to) = region(e, TO_REGION, t)?;
    let slices = program(e, t).slices;
    if slices.is_empty() {
        return Err(bad(TO_REGION, "slice the sample first (sampler.slice)"));
    }
    let root = insert(e, TO_REGION, t)?.params.get("slice_root").copied().unwrap_or(f32::from(FIRST_PAD)).round().clamp(0.0, 127.0) as u8;
    let velocity = p.get("velocity").and_then(Value::as_u64).unwrap_or(100).clamp(1, 127) as u8;
    let at = match position_param(e, TO_REGION, p, "at")? {
        Some(at) => at.max(0),
        None => e.transport.position.max(0),
    };
    let name = e.session().source(id).map_or_else(|| "Slices".to_string(), |s| format!("{} slices", s.name));
    let s = e.session();
    let (tempo, sr) = (&s.tempo, s.sample_rate);
    let base = tempo.samples_to_ticks(at, sr);
    let first = slices.first().map_or(0, |x| (f64::from(*x) * frames as f64) as usize);
    let span = to.saturating_sub(first).max(1);
    let fit = match p.get("bars") {
        None => None,
        Some(v) => {
            let bars = v.as_f64().filter(|b| *b > 0.0 && *b <= 128.0).ok_or_else(|| bad(TO_REGION, "`bars` must be above 0, at most 128"))?;
            let meter = tempo.meter_at_tick(base);
            Some(bars * f64::from(meter.numerator) * 4.0 / f64::from(meter.denominator.max(1)) * TICKS_PER_QUARTER as f64)
        }
    };
    // Where frame `x` of the sample falls, in ticks from the region's start.
    let tick = |x: usize| match fit {
        Some(ticks) => (x.saturating_sub(first) as f64 / span as f64 * ticks).round() as i64,
        None => tempo.samples_to_ticks(at + x.saturating_sub(first) as i64, sr) - base,
    };
    let mut seq = soundcraft_midi::Sequence::default();
    for (i, x) in slices.iter().enumerate() {
        let from = (f64::from(*x) * frames as f64) as usize;
        let until = slices.get(i + 1).map_or(to, |y| (f64::from(*y) * frames as f64) as usize).min(to);
        let Some(pitch) = u8::try_from(usize::from(root) + i).ok().filter(|k| *k <= 127) else { break };
        if until <= from {
            continue;
        }
        let start = tick(from);
        seq.notes.push(soundcraft_midi::Note { pitch, velocity, release_velocity: 64, channel: 0, start, length: (tick(until) - start).max(1) });
    }
    let notes = seq.notes.len();
    let end = tempo.tick_to_samples(base + tick(to), sr);
    let s = e.session_mut();
    let clip = s.new_clip_id();
    crate::edit::place_clip(s, t, Clip::midi(clip, name, at, (end - at).max(1), seq));
    insert_mut(e, TO_REGION, t)?.params.insert("play_mode".into(), 2.0);
    Ok(json!({"track": t, "clip": clip, "notes": notes}))
}

/// The note a file name ends with or holds, like `C3` or `F#2`, with key 60 written `C<middle_c>`.
/// The last one in the name counts.
fn note_in_name(name: &str, middle_c: i32) -> Option<u8> {
    let chars: Vec<char> = name.chars().collect();
    let mut found = None;
    for (i, c) in chars.iter().enumerate() {
        if i.checked_sub(1).and_then(|j| chars.get(j)).is_some_and(|p| p.is_alphanumeric()) {
            continue;
        }
        let Some(class) = [('c', 0), ('d', 2), ('e', 4), ('f', 5), ('g', 7), ('a', 9), ('b', 11)].iter().find(|x| x.0 == c.to_ascii_lowercase())
        else {
            continue;
        };
        let mut at = i + 1;
        let mut pc: i32 = class.1;
        match chars.get(at) {
            Some('#') => (pc, at) = (pc + 1, at + 1),
            Some('b') => (pc, at) = (pc - 1, at + 1),
            _ => {}
        }
        let negative = chars.get(at) == Some(&'-');
        if negative {
            at += 1;
        }
        let Some(octave) = chars.get(at).and_then(|d| d.to_digit(10)) else { continue };
        if chars.get(at + 1).is_some_and(|n| n.is_alphanumeric()) {
            continue;
        }
        let octave = if negative { -(octave as i32) } else { octave as i32 };
        // Key 0 is five octaves under middle C.
        let key = (octave + 5 - middle_c) * 12 + pc;
        found = u8::try_from(key).ok().filter(|k| *k <= 127).or(found);
    }
    found
}

/// The pitch of a sample: the middle one of what is found over its first second.
fn note_in_audio(e: &Engine, id: SourceId) -> Option<u8> {
    let audio = e.session().pool.get(id)?;
    let rate = audio.buffer.sample_rate as f32;
    let data = audio.channel(0)?;
    let window = 4096;
    let mut found: Vec<f32> = (0..16)
        .filter_map(|i| {
            // Past the attack, then every 50 ms.
            let at = (rate * (0.03 + 0.05 * i as f32)) as usize;
            let frame = data.get(at..at + window)?;
            soundcraft_dsp::pitch_detect::yin(frame, rate, 30.0, 4000.0, 0.15)
        })
        .collect();
    found.sort_by(f32::total_cmp);
    let hz = found.get(found.len() / 2)?;
    let key = (69.0 + 12.0 * (hz / 440.0).log2()).round();
    (0.0..=127.0).contains(&key).then_some(key as u8)
}

fn files_of(cmd: &str, p: &Value) -> Result<Vec<PathBuf>> {
    let mut paths: Vec<PathBuf> = match p.get("paths") {
        Some(v) => v
            .as_array()
            .and_then(|a| a.iter().map(|x| x.as_str().map(PathBuf::from)).collect::<Option<_>>())
            .ok_or_else(|| bad(cmd, "`paths` must be a list of files"))?,
        None => {
            let folder = str_param(p, "folder").ok_or_else(|| bad(cmd, "`paths` or `folder` required"))?;
            // Listed through the checked helper, which keeps agents inside their folders.
            crate::io::folder_files(std::path::Path::new(folder))?
                .into_iter()
                .filter(|x| {
                    let ext = x.extension().and_then(std::ffi::OsStr::to_str).map(str::to_ascii_lowercase);
                    ext.is_some_and(|ext| craft_audio::DECODE_EXTENSIONS.contains(&ext.as_str()))
                })
                .collect()
        }
    };
    if p.get("paths").is_none() {
        paths.sort();
    }
    if paths.is_empty() || paths.len() > MAX_ZONES {
        return Err(bad(cmd, format!("between 1 and {MAX_ZONES} audio files")));
    }
    Ok(paths)
}

fn auto_map(e: &mut Engine, p: &Value) -> Result<Value> {
    let by = str_param(p, "by").unwrap_or("auto");
    if !["auto", "name", "pitch", "order"].contains(&by) {
        return Err(bad(AUTO_MAP, "`by` must be auto, name, pitch or order"));
    }
    let middle_c = p.get("middle_c").and_then(Value::as_i64).unwrap_or(3).clamp(3, 5) as i32;
    let base = p.get("base").and_then(Value::as_u64).unwrap_or(u64::from(FIRST_PAD)).min(127) as u8;
    let existing = if p.get("track").is_some() {
        Some(tracks_required(e, AUTO_MAP, p)?.first().copied().ok_or_else(|| bad(AUTO_MAP, "no track"))?)
    } else {
        None
    };
    let files = files_of(AUTO_MAP, p)?;
    let mut picked = Vec::new();
    for f in &files {
        picked.push(import(e, AUTO_MAP, f.to_str().ok_or_else(|| bad(AUTO_MAP, "a file name is not text"))?)?);
    }
    let mut unpitched = Vec::new();
    let mut zones: Vec<SamplerZone> = Vec::new();
    for (i, x) in picked.iter().enumerate() {
        let zone = SamplerZone { id: i as u64 + 1, source: x.source, name: x.name.clone(), ..SamplerZone::default() };
        if by == "order" {
            let Some(key) = u8::try_from(usize::from(base) + i).ok().filter(|k| *k <= 127) else { break };
            zones.push(SamplerZone { root: key, key_low: key, key_high: key, one_shot: true, ..zone });
            continue;
        }
        let named = (by != "pitch").then(|| note_in_name(&x.name, middle_c)).flatten();
        match named.or_else(|| (by != "name").then(|| note_in_audio(e, x.source)).flatten()) {
            Some(root) => zones.push(SamplerZone { root, ..zone }),
            None => unpitched.push(x.name.clone()),
        }
    }
    if zones.is_empty() {
        return Err(bad(AUTO_MAP, "no note found in the files' names or sound; map them in order with `by: \"order\"`"));
    }
    if by != "order" {
        spread(&mut zones);
    }
    let t = match existing {
        Some(t) => t,
        None => {
            let folder = files.first().and_then(|f| f.parent()).and_then(Path::file_name).and_then(std::ffi::OsStr::to_str);
            let name = folder.unwrap_or("Sampler").to_string();
            new_track(e, AUTO_MAP, &name)?
        }
    };
    let first = zones.first().map(|z| Picked { source: z.source, name: String::new(), start: 0.0, end: 1.0 });
    if let Some(first) = &first {
        give(e, AUTO_MAP, t, first)?;
    }
    let count = zones.len();
    store(e, t, SamplerProgram { zones, ..Default::default() })?;
    Ok(json!({"track": t, "zones": count, "unpitched": unpitched}))
}

/// Gives each root the keys nearest it, and files with the same root their own velocities.
fn spread(zones: &mut [SamplerZone]) {
    zones.sort_by(|a, b| a.root.cmp(&b.root).then_with(|| a.name.cmp(&b.name)));
    let mut roots: Vec<u8> = zones.iter().map(|z| z.root).collect();
    roots.dedup();
    for (i, root) in roots.iter().enumerate() {
        let low = i.checked_sub(1).and_then(|j| roots.get(j)).map_or(0, |prev| ((u16::from(*prev) + u16::from(*root)) / 2 + 1) as u8);
        let high = roots.get(i + 1).map_or(127, |next| ((u16::from(*root) + u16::from(*next)) / 2) as u8);
        let layers = zones.iter().filter(|z| z.root == *root).count();
        for (n, z) in zones.iter_mut().filter(|z| z.root == *root).enumerate() {
            (z.key_low, z.key_high) = (low, high);
            z.vel_low = (n * 127 / layers + 1) as u8;
            z.vel_high = ((n + 1) * 127 / layers) as u8;
        }
    }
}

#[cfg(test)]
mod tests;
