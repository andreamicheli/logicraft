//! `loops.*`: the loop library's commands ([`crate::loops`]). The library is not part of the
//! session: only `loops.insert` changes the document.

use super::{CommandSpec, always, bad, flag_param, position_param, str_param, track_param};
use crate::loops::analyze::{Key, Mode};
use crate::loops::search::{self, Query, Sort};
use crate::loops::{DEFAULT_FILES_PER_SCAN, Item, ItemKind, MAX_FILES_PER_SCAN, MAX_MIDI_BYTES, ScanJob};
use crate::{Engine, EngineError, Result, cmd};
use craft_audio::AudioBuffer;
use serde_json::{Value, json};
use soundcraft_model::{ChannelFormat, Clip, Insert, Session, TrackId, TrackKind};
use soundcraft_time::{Samples, TICKS_PER_QUARTER};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

/// The stretch a conformed loop may need: out of this it is refused.
const RATIOS: std::ops::RangeInclusive<f64> = 0.25..=4.0;
/// The most samples (frames × channels) of a file that is stretched or transposed.
const MAX_CONFORM_SAMPLES: u64 = 1 << 26;
const MAX_CONFORM_BYTES: u64 = 512 << 20;
/// The longest MIDI preview.
const MAX_MIDI_PREVIEW_SECONDS: f64 = 120.0;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(query "loops.folders_add", "Add Loop Folder", [], None, "{path: a folder} — adds it to the loop library; `loops.scan` then indexes it", always, folders_add),
        cmd!(query "loops.folders_remove", "Remove Loop Folder", [], None, "{path} — takes the folder out of the library; its files stay on disk", always, folders_remove),
        cmd!(query "loops.folders_list", "List Loop Folders", [], None, "{}", always, folders_list),
        cmd!(query "loops.scan", "Scan Loop Folders", [], None, "{max_files?: 5000 (new and changed files read in this call; `remaining` says how many are left), full?: false (read every file again)}", always, scan),
        cmd!(query "loops.search", "Search Loops", [], None, "{text?, tags?: [..], instrument?, key?: 'C minor'|'F#m'|'Bb', compatible?: false (also keys that mix with `key`), scale?: major|minor, tempo_min?, tempo_max?, kind?: audio|midi, favorites?: false, folder?: one library folder, sort?: name|tempo|key|duration|path|beats|kind|favorite, descending?: false, limit?: 100 (at most 1000), offset?: 0}", always, search_loops),
        cmd!(query "loops.facets", "Count Loop Tags", [], None, "{text?, tags?, instrument?, key?, compatible?, scale?, tempo_min?, tempo_max?, kind?, favorites?, folder?} as in `loops.search` — counts per tag, key and kind", always, facets),
        cmd!(query "loops.favorite", "Favorite Loop", [], None, "{path, favorite?: true}", always, favorite),
        cmd!(query "loops.preview", "Preview Loop", [], None, "{path, sync?: true (stretch to the session tempo), transpose?: false (move to the session key)}", always, preview),
        cmd!(query "loops.preview_stop", "Stop Loop Preview", [], None, "{}", always, |e, _| {
            if e.live_audio {
                e.transport_requests.push(crate::TransportRequest::PreviewStop);
            }
            Ok(json!({}))
        }),
        cmd!(
            "loops.insert",
            "Insert Loop",
            [],
            None,
            "{path, track?: audio track for audio, instrument or MIDI track for MIDI, new_track?: true when no `track` (false uses the selected track), bar?: bar number, at?: position, conform?: true (stretch audio to the session tempo), transpose?: false (move to the session key)}",
            always,
            insert
        ),
    ]
}

/// `path` made absolute, as a folder or file of the library is named.
fn path_param(p: &Value, id: &str) -> Result<PathBuf> {
    let path = str_param(p, "path").filter(|s| !s.is_empty()).ok_or_else(|| bad(id, "`path` required"))?;
    std::path::absolute(path).map(|p| library_path(&p)).map_err(|e| EngineError::Io(format!("{path}: {e}")))
}

/// `path` as the library spells its files and folders: without Windows' `\\?\` prefix or a separator at the end.
fn library_path(path: &Path) -> PathBuf {
    crate::file_access::plain(path.to_path_buf()).components().collect()
}

fn readable(path: &Path) -> Result<()> {
    crate::file_access::check_read(path).map_err(EngineError::Io)
}

fn saved_reply(mut reply: Value, saved: Result<()>) -> Value {
    reply["saved"] = json!(saved.is_ok());
    if let Err(e) = saved {
        reply["note"] = json!(format!("in force until the app closes, but not saved: {e}"));
    }
    reply
}

fn folders_add(e: &mut Engine, p: &Value) -> Result<Value> {
    let id = "loops.folders_add";
    let path = path_param(p, id)?;
    let folder = crate::io::real_folder(&path)?.into_os_string().into_string().map_err(|_| bad(id, "the folder's name isn't valid Unicode"))?;
    let saved = e.loop_library().add_folder(folder.clone())?;
    Ok(saved_reply(json!({"path": folder}), saved))
}

fn folders_remove(e: &mut Engine, p: &Value) -> Result<Value> {
    let id = "loops.folders_remove";
    let given = str_param(p, "path").ok_or_else(|| bad(id, "`path` required"))?;
    // As listed, or another spelling of a folder that is there.
    let listed = e.loop_library().folders().iter().find(|f| *f == given).cloned();
    let folder = match listed {
        Some(f) => f,
        None => {
            crate::io::real_folder(Path::new(given)).ok().and_then(|p| p.into_os_string().into_string().ok()).unwrap_or_else(|| given.to_string())
        }
    };
    readable(Path::new(&folder))?;
    let saved = e.loop_library().remove_folder(&folder)?;
    Ok(saved_reply(json!({"path": folder}), saved))
}

fn folders_list(e: &mut Engine, _: &Value) -> Result<Value> {
    let lib = e.loop_library();
    let folders: Vec<Value> = lib
        .folders()
        .iter()
        .filter(|f| readable(Path::new(f)).is_ok())
        .map(|f| {
            let items = lib.items.values().filter(|i| !i.broken && &i.folder == f).count();
            json!({"path": f, "items": items, "available": crate::io::folder_found(Path::new(f))})
        })
        .collect();
    Ok(json!({"folders": folders}))
}

fn scan(e: &mut Engine, p: &Value) -> Result<Value> {
    let id = "loops.scan";
    let max_files = match p.get("max_files").filter(|v| !v.is_null()) {
        None => DEFAULT_FILES_PER_SCAN,
        Some(v) => v
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .filter(|n| (1..=MAX_FILES_PER_SCAN).contains(n))
            .ok_or_else(|| bad(id, format!("`max_files` must be 1..={MAX_FILES_PER_SCAN}")))?,
    };
    let full = flag_param(p, id, "full")?;
    let cancel = e.loop_scan_cancel();
    let job = ScanJob::new(e, max_files, full);
    let scanned = job.run(&cancel);
    cancel.store(false, Ordering::Relaxed);
    let (report, saved) = job.apply(e, scanned);
    let reply = serde_json::to_value(report).map_err(|err| EngineError::Io(err.to_string()))?;
    Ok(saved_reply(reply, saved))
}

fn query(p: &Value, id: &str) -> Result<Query> {
    let text = |key: &str| match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.trim()).filter(|s| !s.is_empty())),
        Some(_) => Err(bad(id, format!("`{key}` must be text"))),
    };
    let number = |key: &str| match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_f64().filter(|v| v.is_finite()).map(Some).ok_or_else(|| bad(id, format!("`{key}` must be a number"))),
    };
    let tags = match p.get("tags") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) => {
            a.iter().map(|v| v.as_str().map(str::to_lowercase).ok_or_else(|| bad(id, "`tags` must be a list of words"))).collect::<Result<_>>()?
        }
        Some(_) => return Err(bad(id, "`tags` must be a list of words")),
    };
    let key = text("key")?.map(|k| Key::parse(k).ok_or_else(|| bad(id, format!("`{k}` is not a key")))).transpose()?;
    let scale = match text("scale")? {
        None => None,
        Some("major") => Some(Mode::Major),
        Some("minor") => Some(Mode::Minor),
        Some(_) => return Err(bad(id, "`scale` must be major or minor")),
    };
    let kind = match text("kind")? {
        None => None,
        Some("audio") => Some(ItemKind::Audio),
        Some("midi") => Some(ItemKind::Midi),
        Some(_) => return Err(bad(id, "`kind` must be audio or midi")),
    };
    Ok(Query {
        words: text("text")?.map(|t| t.to_lowercase().split_whitespace().map(str::to_string).collect()).unwrap_or_default(),
        tags,
        instrument: text("instrument")?.map(str::to_lowercase),
        key,
        compatible: flag_param(p, id, "compatible")?,
        scale,
        tempo_min: number("tempo_min")?,
        tempo_max: number("tempo_max")?,
        kind,
        favorites: flag_param(p, id, "favorites")?,
        folder: text("folder")?.map(|f| library_path(Path::new(f)).to_string_lossy().into_owned()),
    })
}

fn sort_param(p: &Value, id: &str) -> Result<Sort> {
    match str_param(p, "sort") {
        None => Ok(Sort::default()),
        Some(s) => Sort::parse(s).ok_or_else(|| bad(id, "`sort` must be name, tempo, key, duration, path, beats, kind or favorite")),
    }
}

/// Whether the caller may see a library file: under automation roots, only one it may read.
fn visible(confined: bool) -> impl Fn(&Item) -> bool {
    move |i| !confined || readable(Path::new(&i.path)).is_ok()
}

fn whole(p: &Value, id: &str, key: &str, default: usize) -> Result<usize> {
    match p.get(key).filter(|v| !v.is_null()) {
        None => Ok(default),
        Some(v) => v.as_u64().and_then(|n| usize::try_from(n).ok()).ok_or_else(|| bad(id, format!("`{key}` must be a whole number"))),
    }
}

fn search_loops(e: &mut Engine, p: &Value) -> Result<Value> {
    let id = "loops.search";
    let q = query(p, id)?;
    let sort = sort_param(p, id)?;
    let limit = whole(p, id, "limit", search::DEFAULT_LIMIT)?.min(search::MAX_LIMIT);
    let offset = whole(p, id, "offset", 0)?;
    let descending = flag_param(p, id, "descending")?;
    let lib = e.loop_library();
    let found = search::find(lib, &q, sort, descending, visible(crate::file_access::current().is_some()));
    let items: Vec<Value> = found.iter().skip(offset).take(limit).map(|i| i.to_json(lib.is_favorite(&i.path))).collect();
    Ok(json!({"items": items, "total": found.len(), "offset": offset, "limit": limit}))
}

fn facets(e: &mut Engine, p: &Value) -> Result<Value> {
    let q = query(p, "loops.facets")?;
    let lib = e.loop_library();
    let found = search::find(lib, &q, Sort::Path, false, visible(crate::file_access::current().is_some()));
    Ok(search::facets(&found))
}

fn favorite(e: &mut Engine, p: &Value) -> Result<Value> {
    let id = "loops.favorite";
    let path = path_param(p, id)?;
    readable(&path)?;
    let on = match p.get("favorite") {
        None | Some(Value::Null) => true,
        Some(v) => v.as_bool().ok_or_else(|| bad(id, "`favorite` must be true or false"))?,
    };
    let text = path.to_string_lossy().into_owned();
    let lib = e.loop_library();
    if on && !lib.items.contains_key(&text) {
        return Err(bad(id, "not a file of the loop library: scan its folder first"));
    }
    let saved = lib.set_favorite(&text, on)?;
    Ok(saved_reply(json!({"path": text, "favorite": on}), saved))
}

/// A yes-or-no parameter that is yes when absent.
fn default_on(p: &Value, id: &str, key: &str) -> Result<bool> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(true),
        Some(v) => v.as_bool().ok_or_else(|| bad(id, format!("`{key}` must be true or false"))),
    }
}

/// What the library knows of the file at `path`, read now when it isn't indexed or has changed.
fn item_of(e: &mut Engine, path: &Path, id: &str) -> Result<Item> {
    readable(path)?;
    let kind = ItemKind::of(path).ok_or_else(|| bad(id, "not an audio or MIDI file"))?;
    let (size, _) = crate::io::file_stamp(path)?.ok_or_else(|| EngineError::Io(format!("{}: no such file", path.display())))?;
    let lib = e.loop_library();
    let text = path.to_string_lossy();
    let known = lib.items.get(text.as_ref()).filter(|i| !i.broken && i.size == size);
    if let Some(item) = known {
        return Ok(item.clone());
    }
    let root = lib.folders().iter().map(Path::new).find(|f| path.starts_with(f)).or_else(|| path.parent()).unwrap_or(path);
    Ok(crate::loops::read_item(path, &crate::loops::folder_names(path, root), kind, size))
}

/// What a browser shows of one file.
#[derive(Debug, Clone)]
pub struct Row {
    pub path: String,
    pub name: String,
    pub kind: ItemKind,
    pub beats: Option<f64>,
    pub key: Option<Key>,
    pub tempo: Option<f64>,
    pub favorite: bool,
    pub one_shot: bool,
}

/// The library as `loops.search` and `loops.facets` see it, all at once: a browser that lists
/// every match can't page through JSON each time a filter changes.
#[derive(Debug, Clone, Default)]
pub struct View {
    pub rows: Vec<Row>,
    /// The counts of `loops.facets` over `rows`.
    pub facets: Value,
    /// The counts over the whole library, which say which tags there are at all.
    pub all: Value,
    pub folders: Vec<String>,
}

/// The files the filters and sorting of `loops.search` in `p` find. `limit` and `offset` are left out.
pub fn view(e: &mut Engine, p: &Value) -> Result<View> {
    let id = "loops.search";
    let q = query(p, id)?;
    let sort = sort_param(p, id)?;
    let descending = flag_param(p, id, "descending")?;
    let confined = crate::file_access::current().is_some();
    let lib = e.loop_library();
    let found = search::find(lib, &q, sort, descending, visible(confined));
    let rows = found
        .iter()
        .map(|i| Row {
            path: i.path.clone(),
            name: i.name.clone(),
            kind: i.kind,
            beats: i.beats,
            key: i.key,
            tempo: i.tempo,
            favorite: lib.is_favorite(&i.path),
            one_shot: i.one_shot,
        })
        .collect();
    let facets = search::facets(&found);
    let all = search::facets(&search::find(lib, &Query::default(), Sort::Path, false, visible(confined)));
    let folders = lib.folders().iter().filter(|f| readable(Path::new(f)).is_ok()).cloned().collect();
    Ok(View { rows, facets, all, folders })
}

/// The length a loop takes when `loops.insert` puts it at `at`, from the index alone, so a host can
/// draw it while it is dragged. `None` when the index doesn't say.
pub fn clip_length(e: &mut Engine, path: &str, at: Samples) -> Option<Samples> {
    let path = library_path(Path::new(path));
    let item = e.loop_library().items.get(path.to_str()?)?.clone();
    let s = e.session();
    if item.kind == ItemKind::Midi {
        let tick = s.tempo.samples_to_ticks(at, s.sample_rate);
        let bar = s.tempo.meter_at_tick(tick).ticks_per_bar().max(1);
        let end = ((item.beats? * TICKS_PER_QUARTER as f64).round() as i64).max(1);
        let ticks = (end.saturating_add(bar - 1) / bar).saturating_mul(bar);
        return Some(s.tempo.tick_to_samples(tick.saturating_add(ticks), s.sample_rate).saturating_sub(s.tempo.tick_to_samples(tick, s.sample_rate)));
    }
    let frames = (item.duration? * s.sample_rate.as_f64()).round() as usize;
    Some(conformed_frames(s, &item, frames, at, &mut Vec::new()).unwrap_or(frames) as Samples)
}

/// The session's key at `at`. A session without a key signature is in C major, as its key ruler
/// and displays say; `None` is a signature that can't be read.
pub fn session_key(s: &Session, at: Samples) -> Option<Key> {
    let at_or_before = s.key_signatures.iter().rev().find(|(t, _)| *t <= at);
    match at_or_before.or_else(|| s.key_signatures.first()) {
        Some((_, k)) => Key::parse(k),
        None => Some(Key::new(0, Some(Mode::Major))),
    }
}

/// The semitones that move `item` to the session's key, or why it can't be moved.
fn transposition(s: &Session, item: &Item, at: Samples, warnings: &mut Vec<String>) -> i32 {
    match (item.key, session_key(s, at)) {
        (Some(from), Some(to)) => from.semitones_to(to),
        (None, _) => {
            warnings.push("the file's key is unknown: it is not transposed".into());
            0
        }
        (_, None) => {
            warnings.push("the session's key signature can't be read: the file is not transposed".into());
            0
        }
    }
}

fn tempo_at(s: &Session, at: Samples) -> f64 {
    s.tempo.tempo_at_tick(s.tempo.samples_to_ticks(at, s.sample_rate))
}

/// The length a loop of `frames` takes at the session tempo from `at`: by the tempo map when the
/// file's beats agree with its length, else by the ratio of the tempos. `None` leaves it as it is.
fn conformed_frames(s: &Session, item: &Item, frames: usize, at: Samples, warnings: &mut Vec<String>) -> Option<usize> {
    if item.one_shot {
        return None;
    }
    let Some(tempo) = item.tempo else {
        warnings.push("the file's tempo is unknown: it plays at its own speed".into());
        return None;
    };
    let seconds = frames as f64 / s.sample_rate.as_f64();
    let by_beats = item.beats.filter(|b| (b * 60.0 / tempo - seconds).abs() <= seconds * 0.01).map(|beats| {
        let ticks = (beats * TICKS_PER_QUARTER as f64).round() as i64;
        let start = s.tempo.samples_to_ticks(at, s.sample_rate);
        s.tempo.tick_to_samples(start.saturating_add(ticks), s.sample_rate).saturating_sub(s.tempo.tick_to_samples(start, s.sample_rate))
    });
    let out = by_beats.unwrap_or_else(|| (frames as f64 * tempo / tempo_at(s, at)).round() as Samples);
    usize::try_from(out).ok().filter(|&n| n > 0)
}

/// How long a file is at its own tempo.
pub(super) struct Own {
    /// `None`: it plays at its own speed.
    pub(super) ticks: Option<f64>,
    pub(super) warning: Option<&'static str>,
}

/// What `p`, as for `loops.insert`, asks of the file's length in ticks.
pub(super) fn own_ticks(e: &mut Engine, id: &str, p: &Value) -> Result<Own> {
    let own = |ticks, warning| Ok(Own { ticks, warning });
    let item = item_of(e, &path_param(p, id)?, id)?;
    if !default_on(p, id, "conform")? || item.kind == ItemKind::Midi || item.one_shot {
        return own(None, None);
    }
    let (Some(tempo), Some(seconds)) = (item.tempo.filter(|t| *t > 0.0), item.duration) else {
        return own(None, Some("the file's tempo is unknown: it plays at its own speed"));
    };
    let ratio = tempo / e.session().tempo.tempo_at_tick(0);
    if !RATIOS.contains(&ratio) {
        return Err(bad(id, format!("the file would have to be stretched {ratio:.2} times: pass `conform: false` to keep its speed")));
    }
    let beats = item.beats.filter(|b| (b * 60.0 / tempo - seconds).abs() <= seconds * 0.01).unwrap_or(seconds * tempo / 60.0);
    own(Some(beats * TICKS_PER_QUARTER as f64), None)
}

/// The whole file at the session rate.
fn decode(path: &Path, rate: u32) -> Result<AudioBuffer> {
    let bytes = crate::io::read_file_capped(path, MAX_CONFORM_BYTES)?;
    let name = path.display();
    if bytes.len() as u64 > MAX_CONFORM_BYTES {
        return Err(EngineError::Io(format!("{name}: too large to stretch")));
    }
    let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase());
    let options = craft_audio::DecodeOptions::default().with_max_samples(MAX_CONFORM_SAMPLES);
    let (_, mut buf) = craft_audio::decode_with(&bytes, ext.as_deref(), &options).map_err(|e| EngineError::Io(format!("{name}: {e}")))?;
    if buf.sample_rate != rate && buf.sample_rate > 0 {
        let out = soundcraft_dsp::offline::converted_len(buf.frames() as u64, buf.sample_rate, rate);
        if out.saturating_mul(buf.num_channels() as u64) > MAX_CONFORM_SAMPLES {
            return Err(EngineError::Io(format!("{name}: too long to stretch")));
        }
        buf.channels = soundcraft_dsp::offline::resample(&buf.channels, buf.sample_rate, rate);
        buf.sample_rate = rate;
    }
    if buf.frames() == 0 {
        return Err(EngineError::Io(format!("{name}: no audio")));
    }
    Ok(buf)
}

/// `buf` stretched to `frames` (pitch kept), then transposed (length kept).
fn render(mut buf: AudioBuffer, frames: Option<usize>, semitones: i32, id: &str) -> Result<AudioBuffer> {
    let rate = buf.sample_rate as f32;
    let have = buf.frames();
    if let Some(want) = frames.filter(|&n| n != have) {
        let ratio = want as f64 / have as f64;
        if !RATIOS.contains(&ratio) || (want as u64).saturating_mul(buf.num_channels() as u64) > MAX_CONFORM_SAMPLES {
            return Err(bad(id, format!("the file would have to be stretched {ratio:.2} times: pass `conform: false` to keep its speed")));
        }
        buf.channels = soundcraft_dsp::offline::time_stretch(&buf.channels, ratio, rate);
        buf.channels.iter_mut().for_each(|c| c.resize(want, 0.0));
    }
    if semitones != 0 {
        let length = buf.frames();
        buf.channels = soundcraft_dsp::offline::pitch_shift(&buf.channels, semitones as f32, rate);
        buf.channels.iter_mut().for_each(|c| c.resize(length, 0.0));
    }
    Ok(buf)
}

/// Whether `frames` asks for a real change from `have` (a sample of rounding is none).
fn changes_length(frames: Option<usize>, have: usize) -> Option<usize> {
    frames.filter(|n| n.abs_diff(have) > 1)
}

/// The notes of a MIDI file as one sequence, transposed. Drum channel notes stay where they are.
fn midi_sequence(path: &Path, semitones: i32, id: &str) -> Result<soundcraft_midi::Sequence> {
    let bytes = crate::io::read_file_capped(path, MAX_MIDI_BYTES)?;
    if bytes.len() as u64 > MAX_MIDI_BYTES {
        return Err(bad(id, "the MIDI file is too large"));
    }
    let mut sequences = crate::loops::parse_midi(&bytes)?.tracks.into_iter().map(|t| t.sequence);
    let mut all = sequences.next().ok_or_else(|| bad(id, "the MIDI file has no notes"))?;
    for s in sequences {
        all.notes.extend(s.notes);
        all.ctrls.extend(s.ctrls);
        all.sysex.extend(s.sysex);
    }
    if all.notes.is_empty() {
        return Err(bad(id, "the MIDI file has no notes"));
    }
    for n in all.notes.iter_mut().filter(|n| n.channel != 9) {
        let mut pitch = i32::from(n.pitch) + semitones;
        // Back by octaves into range.
        while pitch < 0 {
            pitch += 12;
        }
        while pitch > 127 {
            pitch -= 12;
        }
        n.pitch = pitch as u8;
    }
    all.sort();
    Ok(all)
}

/// The synth a new instrument track gets for `sequence`.
fn synth_for(sequence: &soundcraft_midi::Sequence, item: &Item) -> Insert {
    let drums = sequence.notes.iter().all(|n| n.channel == 9) || item.instrument.iter().any(|i| i == "drums");
    Insert::new(if drums { "drum_synth" } else { "subtractive_synth" })
}

/// The clip length of `sequence` placed at `tick`: its end rounded up to whole bars.
fn whole_bars(s: &Session, sequence: &soundcraft_midi::Sequence, tick: i64) -> i64 {
    let bar = s.tempo.meter_at_tick(tick).ticks_per_bar().max(1);
    let end = sequence.end_tick().max(1);
    (end.saturating_add(bar - 1) / bar).saturating_mul(bar)
}

struct Insertion {
    path: PathBuf,
    item: Item,
    at: Samples,
    /// `None` makes a new track.
    track: Option<TrackId>,
    conform: bool,
    semitones: i32,
    warnings: Vec<String>,
}

fn insert_target(e: &Engine, p: &Value, kind: ItemKind) -> Result<Option<TrackId>> {
    let id = "loops.insert";
    let fits = |k: TrackKind| match kind {
        ItemKind::Audio => k == TrackKind::Audio,
        ItemKind::Midi => matches!(k, TrackKind::Instrument | TrackKind::Midi),
    };
    let wrong = || match kind {
        ItemKind::Audio => bad(id, "audio files go on audio tracks"),
        ItemKind::Midi => bad(id, "MIDI files go on instrument or MIDI tracks"),
    };
    let new_track = match p.get("new_track") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_bool().ok_or_else(|| bad(id, "`new_track` must be true or false"))?),
    };
    if let Some(t) = track_param(e, id, p, "track")? {
        if new_track == Some(true) {
            return Err(bad(id, "`track` and `new_track` can't both be used"));
        }
        return if e.session().track(t).is_some_and(|x| fits(x.kind)) { Ok(Some(t)) } else { Err(wrong()) };
    }
    if new_track != Some(false) {
        return Ok(None);
    }
    let s = e.session();
    let selected = s.edit.selected_tracks.iter().find(|t| s.track(**t).is_some_and(|x| fits(x.kind)));
    selected.map(|t| Some(*t)).ok_or_else(|| bad(id, "`new_track: false` needs `track` or a selected track of the file's kind"))
}

fn insert_at(e: &Engine, p: &Value) -> Result<Samples> {
    let id = "loops.insert";
    let bar = p.get("bar").filter(|v| !v.is_null());
    let at = position_param(e, id, p, "at")?;
    let s = e.session();
    let at = match (bar, at) {
        (Some(_), Some(_)) => return Err(bad(id, "give `bar` or `at`, not both")),
        (Some(v), None) => {
            let bar = v.as_i64().filter(|b| b.unsigned_abs() <= 1_000_000).ok_or_else(|| bad(id, "`bar` must be a bar number"))?;
            s.tempo.tick_to_samples(s.tempo.bar_start_tick(bar), s.sample_rate)
        }
        (None, Some(at)) => at,
        (None, None) => s.edit.selection.start,
    };
    Ok(at.max(0))
}

pub(super) fn insert(e: &mut Engine, p: &Value) -> Result<Value> {
    let id = "loops.insert";
    let path = path_param(p, id)?;
    let conform = default_on(p, id, "conform")?;
    let transpose = flag_param(p, id, "transpose")?;
    let item = item_of(e, &path, id)?;
    let at = insert_at(e, p)?;
    let track = insert_target(e, p, item.kind)?;
    let mut warnings = Vec::new();
    let semitones = if transpose { transposition(e.session(), &item, at, &mut warnings) } else { 0 };
    let what = Insertion { path, item, at, track, conform, semitones, warnings };
    match what.item.kind {
        ItemKind::Audio => insert_audio(e, what),
        ItemKind::Midi => insert_midi(e, what),
    }
}

fn reply(what: &Insertion, mut r: Value) -> Value {
    r["at"] = json!(what.at);
    r["tempo"] = json!(what.item.tempo);
    r["semitones"] = json!(what.semitones);
    if !what.warnings.is_empty() {
        r["warning"] = json!(what.warnings.join("\n"));
    }
    r
}

fn insert_audio(e: &mut Engine, mut what: Insertion) -> Result<Value> {
    let id = "loops.insert";
    let rate = e.session().sample_rate.hz();
    let name = what.path.file_name().and_then(std::ffi::OsStr::to_str).unwrap_or("Audio").to_string();
    // The length the file has at the session rate, when its header told it.
    let have = what.item.duration.map(|d| (d * f64::from(rate)).round() as usize);
    let stretches = what.conform
        && have.is_none_or(|have| changes_length(conformed_frames(e.session(), &what.item, have, what.at, &mut Vec::new()), have).is_some());
    if !stretches && what.semitones == 0 {
        if what.conform {
            // For its warnings: an unknown tempo leaves the file as it is.
            conformed_frames(e.session(), &what.item, have.unwrap_or(0), what.at, &mut what.warnings);
        }
        // Nothing to change: the file is imported as `file.import_audio` does it.
        let large = crate::io::LargeImport::for_session(e, None);
        let text = what.path.to_str().ok_or_else(|| bad(id, "the file's name isn't valid Unicode"))?;
        let decoded = crate::io::decode_import_into(text, rate, large.as_ref())?;
        let (mut r, placed) = crate::io::place_decoded(e, &name, decoded, Some(text), what.track, what.at)?;
        placed.keep();
        r["stretch_ratio"] = json!(1.0);
        return Ok(reply(&what, r));
    }
    let buf = decode(&what.path, rate)?;
    let have = buf.frames();
    let want = if what.conform { conformed_frames(e.session(), &what.item, have, what.at, &mut what.warnings) } else { None };
    let buf = render(buf, changes_length(want, have), what.semitones, id)?;
    let ratio = buf.frames() as f64 / have as f64;
    let mut r = crate::io::place_buffer(e, &name, buf, what.track, what.at)?;
    r["stretch_ratio"] = json!(ratio);
    Ok(reply(&what, r))
}

fn insert_midi(e: &mut Engine, what: Insertion) -> Result<Value> {
    let id = "loops.insert";
    let sequence = midi_sequence(&what.path, what.semitones, id)?;
    let synth = synth_for(&sequence, &what.item);
    let s = e.session_mut();
    let tick = s.tempo.samples_to_ticks(what.at, s.sample_rate);
    let ticks = whole_bars(s, &sequence, tick);
    let origin = s.tempo.tick_to_samples(tick, s.sample_rate);
    let length = s.tempo.tick_to_samples(tick.saturating_add(ticks), s.sample_rate).saturating_sub(origin).max(1);
    if length > s.sample_rate.samples(3600.0) {
        return Err(bad(id, "the MIDI file is longer than an hour"));
    }
    let mut name = what.item.name.clone();
    soundcraft_model::truncate_chars(&mut name, soundcraft_model::MAX_NAME_CHARS);
    let track = match what.track {
        Some(t) => t,
        None => {
            let t = s.add_track(TrackKind::Instrument, ChannelFormat::Stereo, Some(&name));
            if let Some(t) = s.track_mut(t) {
                t.instrument = Some(synth);
            }
            t
        }
    };
    let clip = s.new_clip_id();
    crate::edit::place_clip(s, track, Clip::midi(clip, name, origin, length, sequence));
    Ok(reply(&what, json!({"track": track, "clip": clip, "frames": length})))
}

#[cfg(not(any(unix, windows)))]
fn preview(_: &mut Engine, _: &Value) -> Result<Value> {
    Err(bad("loops.preview", "the browser has no files to play"))
}

#[cfg(any(unix, windows))]
fn preview(e: &mut Engine, p: &Value) -> Result<Value> {
    let id = "loops.preview";
    let path = path_param(p, id)?;
    let sync = default_on(p, id, "sync")?;
    let transpose = flag_param(p, id, "transpose")?;
    let item = item_of(e, &path, id)?;
    let at = e.session().edit.selection.start;
    let mut warnings = Vec::new();
    let semitones = if transpose { transposition(e.session(), &item, at, &mut warnings) } else { 0 };
    let buf = match item.kind {
        ItemKind::Midi => Some(midi_preview(e, &path, &item, sync, semitones, id)?),
        ItemKind::Audio => audio_preview(e, &path, &item, sync, semitones, &mut warnings)?,
    };
    let mut reply = match buf {
        // Nothing to render: the file itself is played.
        None => super::file::preview_audio(e, &json!({"path": path.to_string_lossy()}))?,
        Some(buf) => play_rendered(e, &buf)?,
    };
    reply["path"] = json!(path.to_string_lossy());
    reply["semitones"] = json!(semitones);
    reply["tempo"] = json!(if sync && !item.one_shot && item.tempo.is_some() { Some(tempo_at(e.session(), at)) } else { item.tempo });
    if !warnings.is_empty() {
        reply["warning"] = json!(warnings.join("\n"));
    }
    Ok(reply)
}

/// The audio to play in place of the file, when it is stretched or transposed.
#[cfg(any(unix, windows))]
fn audio_preview(e: &Engine, path: &Path, item: &Item, sync: bool, semitones: i32, warnings: &mut Vec<String>) -> Result<Option<AudioBuffer>> {
    let rate = e.session().sample_rate.hz();
    let at = e.session().edit.selection.start;
    let have = item.duration.map(|d| (d * f64::from(rate)).round() as usize);
    let stretches = sync && have.is_none_or(|have| changes_length(conformed_frames(e.session(), item, have, at, &mut Vec::new()), have).is_some());
    if !stretches && semitones == 0 {
        if sync {
            conformed_frames(e.session(), item, have.unwrap_or(0), at, warnings);
        }
        return Ok(None);
    }
    let buf = decode(path, rate)?;
    let have = buf.frames();
    let want = if sync { conformed_frames(e.session(), item, have, at, warnings) } else { None };
    render(buf, changes_length(want, have), semitones, "loops.preview").map(Some)
}

/// A MIDI file played by the built-in synth, at the session tempo with `sync`, else its own.
#[cfg(any(unix, windows))]
fn midi_preview(e: &Engine, path: &Path, item: &Item, sync: bool, semitones: i32, id: &str) -> Result<AudioBuffer> {
    let sequence = midi_sequence(path, semitones, id)?;
    let session = e.session();
    let bpm = if sync { tempo_at(session, session.edit.selection.start) } else { item.tempo.unwrap_or(120.0) };
    let mut s = Session { sample_rate: session.sample_rate, ..Session::default() };
    s.tempo.set_tempo(0, bpm).map_err(|err| bad(id, err.to_string()))?;
    let length = s.tempo.tick_to_samples(whole_bars(&s, &sequence, 0), s.sample_rate);
    if length > s.sample_rate.samples(MAX_MIDI_PREVIEW_SECONDS) {
        return Err(bad(id, "the MIDI file is too long to preview"));
    }
    let synth = synth_for(&sequence, item);
    let track = s.add_track(TrackKind::Instrument, ChannelFormat::Stereo, None);
    if let Some(t) = s.track_mut(track) {
        t.instrument = Some(synth);
    }
    let clip = s.new_clip_id();
    crate::edit::place_clip(&mut s, track, Clip::midi(clip, item.name.clone(), 0, length.max(1), sequence));
    let channels = soundcraft_mix::render_range(&s, soundcraft_time::Range::new(0, length), 512);
    Ok(AudioBuffer { sample_rate: s.sample_rate.hz(), channels })
}

/// Plays `buf` through the file preview, from a temporary file of the app's own that lasts until the
/// next rendered preview.
#[cfg(any(unix, windows))]
fn play_rendered(e: &mut Engine, buf: &AudioBuffer) -> Result<Value> {
    use std::io::Write as _;
    let options = craft_audio::EncodeOptions::new(craft_audio::EncodeFormat::Wav).with_bit_depth(craft_audio::BitDepth::Float32);
    let bytes = craft_audio::encode(buf, &options).map_err(|err| EngineError::Io(err.to_string()))?;
    let io = |err: std::io::Error| EngineError::Io(format!("loop preview: {err}"));
    let mut file = tempfile::Builder::new().prefix("soundcraft-loop-").suffix(".wav").tempfile().map_err(io)?;
    file.write_all(&bytes).map_err(io)?;
    let file = file.into_temp_path();
    let path = file.to_string_lossy().into_owned();
    // The file is the app's own, in no automation root.
    let reply = crate::file_access::unconfined(|| super::file::preview_audio(e, &json!({"path": path})))?;
    e.loop_preview = Some(file);
    Ok(reply)
}
