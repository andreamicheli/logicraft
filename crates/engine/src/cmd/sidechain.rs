//! Side chains (key inputs) of insert plugins: `plugin.sidechain.get`/`.set` and `track.duck_from`.

use super::mix::{slot_error, slot_of};
use super::{CommandSpec, bad, has_tracks, track_param, tracks_required};
use crate::{Engine, Result, cmd};
use serde_json::{Value, json};
use soundcraft_model::{INSERT_SLOTS, Insert, InsertKey, KeySource, Session, TrackId, TrackKind};
use std::collections::HashMap;
use std::sync::Mutex;

/// The compressor settings `track.duck_from` starts with: a fast grab and a release that breathes with the beat.
const DUCK: [(&str, f32); 6] = [("threshold", -32.0), ("ratio", 8.0), ("attack", 1.0), ("release", 200.0), ("knee", 8.0), ("makeup", 0.0)];

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            query "plugin.sidechain.get",
            "Get Side Chain",
            [],
            None,
            "{track?, slot} — {supported, reason?, source, tap, hpf, lpf, listen, loop, sources: [{value, kind, name, loop?}]}",
            has_tracks,
            |e, p| {
                let (t, slot) = target(e, "plugin.sidechain.get", p)?;
                state(e, "plugin.sidechain.get", t, slot)
            }
        ),
        cmd!(
            "plugin.sidechain.set",
            "Set Side Chain",
            [],
            None,
            "{track?, slot, source?: \"none\" | track name or id | \"track:ID\" | \"bus:NAME\" | \"input:In 1\", tap?: \"pre\"|\"post\", hpf?: Hz|null, lpf?: Hz|null, listen?: bool} — as plugin.sidechain.get",
            has_tracks,
            set
        ),
        cmd!(
            "track.duck_from",
            "Duck From",
            [],
            None,
            "{track?, source: track name or id | \"bus:NAME\", slot?} — puts a compressor keyed from `source` on the track — {slot, plugin}",
            has_tracks,
            duck_from
        ),
    ]
}

fn target(e: &Engine, cmd: &str, p: &Value) -> Result<(TrackId, usize)> {
    let t = tracks_required(e, cmd, p)?.first().copied().ok_or_else(|| bad(cmd, "no track"))?;
    let slot = slot_of(p, "slot", INSERT_SLOTS).ok_or_else(|| slot_error(cmd, INSERT_SLOTS))?;
    Ok((t, slot))
}

fn insert_of<'a>(s: &'a Session, cmd: &str, t: TrackId, slot: usize) -> Result<&'a Insert> {
    s.track(t).and_then(|t| t.mixer.inserts.get(slot)?.as_ref()).ok_or_else(|| bad(cmd, "empty slot"))
}

/// Why the plugin of `ins` can't be keyed, or `Ok` when it can. Hosted plugins are loaded once to ask them.
pub fn key_support(ins: &Insert) -> std::result::Result<(), &'static str> {
    static KNOWN: Mutex<Option<HashMap<String, std::result::Result<(), &'static str>>>> = Mutex::new(None);
    let mut known = KNOWN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let known = known.get_or_insert_with(HashMap::new);
    if let Some(answer) = known.get(&ins.plugin) {
        return *answer;
    }
    let state = ins.state_bytes();
    let answer = match soundcraft_mix::create_instance(&ins.plugin, state.as_deref(), 48_000.0, 64, 2) {
        Some(made) if made.plugin.accepts_key() => Ok(()),
        // The host never feeds a side chain to these, whatever the plugin has.
        Some(_) if ins.plugin.starts_with("au:") => Err("SoundCraft's Audio Unit host does not feed side chains yet"),
        Some(_) => Err("This plugin has no side chain input"),
        None => return Err("This plugin could not be loaded"),
    };
    known.insert(ins.plugin.clone(), answer);
    answer
}

/// What a key can be taken from for an insert of `target`.
pub struct SourceChoice {
    pub source: KeySource,
    pub name: String,
    /// Keying from it would feed back into itself.
    pub loops: bool,
}

/// The tracks, buses and inputs an insert of `target` could listen to.
pub fn source_choices(s: &Session, target: TrackId) -> Vec<SourceChoice> {
    let choice = |source: KeySource, name: String| {
        let loops = soundcraft_mix::would_loop(s, target, &source);
        SourceChoice { source, name, loops }
    };
    let tracks = s
        .tracks
        .iter()
        .filter(|t| t.id != target && !matches!(t.kind, TrackKind::Master | TrackKind::Vca))
        .map(|t| choice(KeySource::Track(t.id), t.name.clone()));
    let buses = s.busses.iter().map(|b| choice(KeySource::Bus(b.id), b.name.clone()));
    let mono = (1..=crate::no_input::NUMBERED_INPUT_COUNT).map(|n| format!("In {n}"));
    let pairs = (0..crate::no_input::NUMBERED_INPUT_COUNT / 2).map(|n| format!("In {}-{}", n * 2 + 1, n * 2 + 2));
    let inputs = mono.chain(pairs).map(|name| choice(KeySource::Input(name.clone()), name));
    tracks.chain(buses).chain(inputs).collect()
}

/// The command value that names `source`.
pub fn source_value(source: &KeySource) -> String {
    match source {
        KeySource::Track(id) => format!("track:{}", id.0),
        KeySource::Bus(id) => format!("bus:{}", id.0),
        KeySource::Input(name) => format!("input:{name}"),
    }
}

fn kind(source: &KeySource) -> &'static str {
    match source {
        KeySource::Track(_) => "track",
        KeySource::Bus(_) => "bus",
        KeySource::Input(_) => "input",
    }
}

/// The source a command value names; `None` for no source.
fn parse_source(e: &Engine, cmd: &str, v: &Value) -> Result<Option<KeySource>> {
    let s = e.session();
    if v.is_null() {
        return Ok(None);
    }
    if v.is_u64() {
        let id = track_param(e, cmd, &json!({"s": v}), "s")?.ok_or_else(|| bad(cmd, "no such track"))?;
        return Ok(Some(KeySource::Track(id)));
    }
    let text = v.as_str().ok_or_else(|| bad(cmd, "`source` must be text, a track id or null"))?;
    if text.is_empty() || text.eq_ignore_ascii_case("none") {
        return Ok(None);
    }
    let track = |t: &str| {
        let by_id = t.parse::<u64>().ok().and_then(|n| s.track(TrackId(n)));
        by_id.or_else(|| s.track_by_name(t)).map(|t| Some(KeySource::Track(t.id))).ok_or_else(|| bad(cmd, format!("no track `{t}`")))
    };
    match text.split_once(':') {
        Some(("track", t)) => track(t),
        Some(("bus", b)) => {
            let found = s.busses.iter().find(|x| x.name == b || b.parse::<u64>() == Ok(x.id.0));
            found.map(|x| Some(KeySource::Bus(x.id))).ok_or_else(|| bad(cmd, format!("no bus `{b}`")))
        }
        Some(("input", name)) if crate::no_input::first_input_channel(name).is_some() => Ok(Some(KeySource::Input(name.to_string()))),
        _ => track(text),
    }
}

fn check(s: &Session, cmd: &str, t: TrackId, source: &KeySource) -> Result<()> {
    if !soundcraft_mix::source_exists(s, source) {
        return Err(bad(cmd, "a master fader or VCA can't be a side chain source"));
    }
    if soundcraft_mix::would_loop(s, t, source) {
        return Err(bad(cmd, "that side chain would feed back into itself: the source hears this track, directly or through a bus"));
    }
    Ok(())
}

fn state(e: &Engine, cmd: &str, t: TrackId, slot: usize) -> Result<Value> {
    let s = e.session();
    let ins = insert_of(s, cmd, t, slot)?;
    let support = key_support(ins);
    let key = ins.sidechain.clone().unwrap_or_default();
    let source = key.source.as_ref().filter(|src| soundcraft_mix::source_exists(s, src));
    let choices = source_choices(s, t);
    let named = |src: &KeySource| {
        let name = choices.iter().find(|c| &c.source == src).map_or_else(|| source_value(src), |c| c.name.clone());
        json!({"value": source_value(src), "kind": kind(src), "name": name})
    };
    let sources: Vec<Value> =
        choices.iter().map(|c| json!({"value": source_value(&c.source), "kind": kind(&c.source), "name": c.name, "loop": c.loops})).collect();
    Ok(json!({
        "track": t.0,
        "slot": slot,
        "plugin": ins.plugin,
        "supported": support.is_ok(),
        "reason": support.err(),
        "source": source.map(named),
        "tap": if key.post_fader { "post" } else { "pre" },
        "hpf": key.hpf_hz,
        "lpf": key.lpf_hz,
        "listen": key.listen,
        // Routing changed since it was set: the key is silent until the loop is broken.
        "loop": source.is_some_and(|src| soundcraft_mix::would_loop(s, t, src)),
        "sources": sources,
    }))
}

fn corner(cmd: &str, p: &Value, name: &str) -> Result<Option<Option<f32>>> {
    match p.get(name) {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(v) => {
            let hz = v.as_f64().filter(|v| (20.0..=20_000.0).contains(v));
            hz.map(|v| Some(Some(v as f32))).ok_or_else(|| bad(cmd, format!("`{name}` is a frequency from 20 to 20000 Hz, or null")))
        }
    }
}

fn set(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "plugin.sidechain.set";
    let (t, slot) = target(e, CMD, p)?;
    let ins = insert_of(e.session(), CMD, t, slot)?;
    let mut key = ins.sidechain.clone().unwrap_or_default();
    let support = key_support(ins);
    if let Some(v) = p.get("source") {
        key.source = parse_source(e, CMD, v)?;
        if let Some(source) = &key.source {
            check(e.session(), CMD, t, source)?;
        }
    }
    match p.get("tap").map(|v| v.as_str()) {
        None => {}
        Some(Some("pre")) => key.post_fader = false,
        Some(Some("post")) => key.post_fader = true,
        Some(_) => return Err(bad(CMD, "`tap` is \"pre\" or \"post\"")),
    }
    if let Some(v) = corner(CMD, p, "hpf")? {
        key.hpf_hz = v;
    }
    if let Some(v) = corner(CMD, p, "lpf")? {
        key.lpf_hz = v;
    }
    if let Some(v) = p.get("listen") {
        key.listen = v.as_bool().ok_or_else(|| bad(CMD, "`listen` is true or false"))?;
    }
    // Clearing always works; anything else needs a plugin that takes a key.
    if !key.is_empty()
        && let Err(reason) = support
    {
        return Err(bad(CMD, reason));
    }
    store(e, t, slot, (!key.is_empty() || key.post_fader).then_some(key));
    state(e, CMD, t, slot)
}

fn store(e: &mut Engine, t: TrackId, slot: usize, key: Option<InsertKey>) {
    if let Some(ins) = e.session_mut().track_mut(t).and_then(|t| t.mixer.inserts.get_mut(slot)?.as_mut()) {
        ins.sidechain = key;
    }
}

fn duck_from(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "track.duck_from";
    let t = tracks_required(e, CMD, p)?.first().copied().ok_or_else(|| bad(CMD, "no track"))?;
    let source = p.get("source").map(|v| parse_source(e, CMD, v)).transpose()?.flatten();
    let source = source.ok_or_else(|| bad(CMD, "`source` is required: the track or bus to duck from"))?;
    let s = e.session();
    check(s, CMD, t, &source)?;
    let track = s.track(t).ok_or_else(|| bad(CMD, "no track"))?;
    if !track.kind.is_audio_path() {
        return Err(bad(CMD, format!("“{}” has no inserts", track.name)));
    }
    let slot = match p.get("slot") {
        Some(_) => slot_of(p, "slot", INSERT_SLOTS).ok_or_else(|| slot_error(CMD, INSERT_SLOTS))?,
        None => track.mixer.inserts.iter().position(Option::is_none).ok_or_else(|| bad(CMD, "every insert slot is taken"))?,
    };
    if track.mixer.inserts.get(slot).is_some_and(Option::is_some) {
        return Err(bad(CMD, "that insert slot is taken"));
    }
    let mut comp = Insert::new("compressor");
    comp.params.extend(DUCK.iter().map(|(id, v)| (id.to_string(), *v)));
    comp.preset = "Ducking".into();
    comp.sidechain = Some(InsertKey { source: Some(source), ..Default::default() });
    if let Some(at) = e.session_mut().track_mut(t).and_then(|t| t.mixer.inserts.get_mut(slot)) {
        *at = Some(comp);
    }
    Ok(json!({"track": t.0, "slot": slot, "plugin": "compressor"}))
}

/// Takes out the side chain sources that only mean something in the session they were set in.
pub(super) fn drop_session_keys(mixer: &mut soundcraft_model::Mixer) {
    for ins in mixer.inserts.iter_mut().flatten() {
        if let Some(key) = &mut ins.sidechain
            && !matches!(key.source, Some(KeySource::Input(_)))
        {
            key.source = None;
        }
    }
}

/// Points the side chains of tracks brought in from `donor` at this session's tracks and buses. `here` is the
/// new id of each donor track that came along; a bus is found by name.
pub(super) fn import_keys(s: &mut Session, donor: &Session, tracks: &[TrackId], here: &std::collections::BTreeMap<u64, TrackId>) {
    let bus_here: HashMap<u64, _> = donor.busses.iter().filter_map(|b| Some((b.id.0, s.bus_by_name(&b.name)?.id))).collect();
    for id in tracks {
        let Some(t) = s.track_mut(*id) else { continue };
        for key in t.mixer.inserts.iter_mut().flatten().filter_map(|i| i.sidechain.as_mut()) {
            key.source = match key.source.take() {
                Some(KeySource::Track(old)) => here.get(&old.0).map(|id| KeySource::Track(*id)),
                Some(KeySource::Bus(old)) => bus_here.get(&old.0).map(|id| KeySource::Bus(*id)),
                other => other,
            };
        }
    }
}
