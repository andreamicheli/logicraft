//! Patches: a track's sound in one named piece — its kind, instrument, MIDI effects, inserts,
//! sends, Quick Controls and icon. Factory patches are built in (`patch_factory`); the user's are
//! JSON files in the settings folder. Loading one keeps the track's regions.

use super::controls::CONTROLS_KEY;
use super::track_icon::TRACK_ICON_KEY;
use super::{CommandSpec, always, bad, str_param, track_param};
use crate::{Engine, Result, cmd, file_access, io};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use soundcraft_model::{ChannelFormat, Insert, Route, SendSlot, Session, TrackId, TrackKind};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// The folder of the user's patches, inside the settings folder.
const FOLDER: &str = "patches";
/// A patch file is small; anything bigger isn't one.
const MAX_BYTES: u64 = 1 << 20;
const MAX_FILES: usize = 2000;
const SLOTS: usize = 10;

pub const CATEGORIES: [&str; 9] = ["Bass", "Lead", "Pad", "Pluck", "Keys", "Drums", "FX", "Vocal", "Bus"];

/// What kind of track a patch is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PatchKind {
    Instrument,
    Audio,
    Aux,
    /// A summing stack with its tracks.
    Stack,
}

impl PatchKind {
    fn name(self) -> &'static str {
        match self {
            Self::Instrument => "instrument",
            Self::Audio => "audio",
            Self::Aux => "aux",
            Self::Stack => "stack",
        }
    }

    /// Whether a patch of this kind can go on a track of `kind`. An effect chain goes on any track
    /// that carries audio; an instrument needs an instrument track.
    pub fn fits(self, kind: TrackKind) -> bool {
        match self {
            // A stack is always loaded as tracks of its own.
            Self::Stack => false,
            Self::Instrument => kind == TrackKind::Instrument,
            Self::Audio | Self::Aux => matches!(kind, TrackKind::Audio | TrackKind::Aux | TrackKind::Instrument | TrackKind::Master),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PatchPlugin {
    pub plugin: String,
    #[serde(default)]
    pub params: BTreeMap<String, f32>,
    #[serde(default)]
    pub bypass: bool,
    /// The saved state of a third-party plugin, base64.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    /// The audio it plays, a file of the library's audio folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PatchSend {
    pub bus: String,
    pub level_db: f32,
    #[serde(default)]
    pub pan: f32,
    #[serde(default)]
    pub pre_fader: bool,
    /// The plugins of the aux that returns the bus, for when the session has none.
    #[serde(default)]
    pub returns: Vec<PatchPlugin>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Patch {
    pub version: u32,
    pub name: String,
    pub category: String,
    pub kind: PatchKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instrument: Option<PatchPlugin>,
    /// `{type, params?, bypass?}`, in the order notes go through them.
    #[serde(default)]
    pub midi_effects: Vec<Value>,
    /// By slot, from the first.
    #[serde(default)]
    pub inserts: Vec<Option<PatchPlugin>>,
    #[serde(default)]
    pub sends: Vec<PatchSend>,
    /// The track's own Quick Controls, when it has any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub controls: Option<Value>,
    /// A Sampler's zones and slices, and which library file each of their sources is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sampler: Option<Value>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub zone_audio: BTreeMap<String, String>,
    /// The tracks of a stack.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub members: Vec<Patch>,
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            query "patch.list",
            "List Patches",
            [],
            None,
            "{query?: part of a name or category, category?} → {patches: [{name, category, kind: instrument|audio|aux, source: factory|user}], categories, can_save}",
            always,
            list
        ),
        cmd!(query "patch.get", "Get Patch", [], None, "{name} → the patch", always, |e, p| {
            let name = name_of(p, "patch.get")?;
            serde_json::to_value(find(e, "patch.get", name)?.0).map_err(|err| bad("patch.get", err.to_string()))
        }),
        cmd!(
            query "patch.params",
            "List Patch Settings",
            [],
            None,
            "{name} — all that a patch sets, without loading it → {name, category, kind, instrument: null or a plugin's parameters as in mix.plugin_params, with the patch's values, midi_effects: as in midifx.get, inserts: [{slot, bypass, ..those of the plugin}], sends: [{bus, level_db, pan, pre_fader}], knobs: as in controls.get, tracks: of a stack, each in the same form, notes: what is not available here}",
            always,
            params
        ),
        cmd!(
            "patch.load",
            "Load Patch",
            [],
            None,
            "{name, track?: id | name, new?: make a new track for it} → {track, notes: [what could not be restored]} — replaces the track's instrument, MIDI effects, inserts, sends, Quick Controls and icon; regions stay. Without a track, a selected one that fits, else a new one",
            always,
            load
        ),
        cmd!(
            "patch.save",
            "Save Patch",
            [],
            None,
            "{name, category, track?: id | name, overwrite?: false} → {name, notes} — keeps the track's sound as a user patch (a file in the settings folder; not an edit of the session)",
            always,
            save
        ),
        cmd!("patch.rename", "Rename Patch", [], None, "{name, to?, category?} — renames or re-files a user patch", always, rename),
        cmd!("patch.delete", "Delete Patch", [], None, "{name} — deletes a user patch's file, and audio no other patch plays", always, delete),
        cmd!(
            "patch.favorite",
            "Favorite Patch",
            [],
            None,
            "{name, value?: bool (default: switches)} → {name, favorite} — kept in the settings folder",
            always,
            favorite
        ),
    ]
}

fn name_of<'a>(p: &'a Value, cmd: &str) -> Result<&'a str> {
    str_param(p, "name").map(str::trim).filter(|n| !n.is_empty()).ok_or_else(|| bad(cmd, "`name` is required"))
}

/// A name a file can hold.
fn file_name<'a>(name: &'a str, cmd: &str) -> Result<&'a str> {
    let fine = !name.is_empty()
        && name.chars().count() <= 64
        && !name.starts_with('.')
        && !name.chars().any(|c| c.is_control() || "/\\:*?\"<>|".contains(c))
        && !file_access::names_no_file(name.as_ref());
    if fine { Ok(name) } else { Err(bad(cmd, "a patch name is 1 to 64 characters that a file name can hold")) }
}

fn folder(e: &Engine, cmd: &str) -> Result<PathBuf> {
    e.settings_dir.as_ref().map(|d| d.join(FOLDER)).ok_or_else(|| bad(cmd, "this program has no settings folder to keep patches in"))
}

/// The user's patches and their files. A file that isn't a patch is left out, and so is one
/// outside the automation read root.
fn user_patches(e: &Engine) -> Vec<(Patch, PathBuf)> {
    let Some(dir) = e.settings_dir.as_ref().map(|d| d.join(FOLDER)) else { return Vec::new() };
    let mut files = io::folder_files(&dir).unwrap_or_default();
    files.retain(|f| f.extension().is_some_and(|x| x.eq_ignore_ascii_case("json")));
    files.sort();
    files.truncate(MAX_FILES);
    files.into_iter().filter_map(|f| Some((read(&f)?, f))).collect()
}

fn read(file: &std::path::Path) -> Option<Patch> {
    let bytes = io::read_file_capped(file, MAX_BYTES).ok()?;
    if bytes.len() as u64 > MAX_BYTES {
        return None;
    }
    let patch: Patch = serde_json::from_slice(&bytes).ok()?;
    (!patch.name.trim().is_empty()).then_some(patch)
}

/// The patch called `name`, and its file when it is the user's.
fn find(e: &Engine, cmd: &str, name: &str) -> Result<(Patch, Option<PathBuf>)> {
    if let Some(patch) = super::patch_factory::all().into_iter().find(|p| p.name.eq_ignore_ascii_case(name)) {
        return Ok((patch, None));
    }
    let found = user_patches(e).into_iter().find(|(p, _)| p.name.eq_ignore_ascii_case(name));
    found.map(|(p, f)| (p, Some(f))).ok_or_else(|| bad(cmd, format!("no patch named `{name}`")))
}

fn list(e: &mut Engine, p: &Value) -> Result<Value> {
    let query = str_param(p, "query").unwrap_or_default().trim().to_lowercase();
    let category = str_param(p, "category");
    let favorites = favorites(e);
    let entry = |patch: &Patch, source: &str| {
        let favorite = favorites.iter().any(|f| f.eq_ignore_ascii_case(&patch.name));
        json!({"name": patch.name, "category": patch.category, "kind": patch.kind.name(), "source": source, "favorite": favorite})
    };
    let wanted = |patch: &Patch| {
        category.is_none_or(|c| patch.category.eq_ignore_ascii_case(c))
            && (patch.name.to_lowercase().contains(&query) || patch.category.to_lowercase().contains(&query))
    };
    let mut patches: Vec<Value> = super::patch_factory::all().iter().filter(|x| wanted(x)).map(|x| entry(x, "factory")).collect();
    let user = user_patches(e);
    patches.extend(user.iter().filter(|(x, _)| wanted(x)).map(|(x, _)| entry(x, "user")));
    let mut categories: Vec<String> = CATEGORIES.iter().map(|c| c.to_string()).collect();
    for (patch, _) in &user {
        if !categories.iter().any(|c| c.eq_ignore_ascii_case(&patch.category)) {
            categories.push(patch.category.clone());
        }
    }
    Ok(json!({"patches": patches, "categories": categories, "can_save": e.settings_dir.is_some()}))
}

/// The track `p` names, or else the first selected one.
fn target(e: &Engine, cmd: &str, p: &Value) -> Result<Option<TrackId>> {
    match track_param(e, cmd, p, "track")? {
        Some(t) => Ok(Some(t)),
        None => Ok(e.session().edit.selected_tracks.first().copied().filter(|t| e.session().track(*t).is_some())),
    }
}

/// A session of its own with one track that has the plugin `id`, the instrument or in the first slot.
pub(super) fn try_plugin(cmd: &str, id: &str) -> Result<(Engine, TrackId)> {
    let info = super::clap::plugin_info(id).ok_or_else(|| bad(cmd, super::names::unknown_plugin(id)))?;
    let mut s = Session::default();
    let kind = if info.is_instrument { TrackKind::Instrument } else { TrackKind::Audio };
    let track = s.add_track(kind, ChannelFormat::Stereo, None);
    if let Some(t) = s.track_mut(track) {
        if info.is_instrument {
            t.instrument = Some(Insert::new(id));
        } else if let Some(slot) = t.mixer.inserts.first_mut() {
            *slot = Some(Insert::new(id));
        }
    }
    Ok((Engine::new(s), track))
}

/// A session of its own with one track that has the patch `name`, the patch and what of it is not available.
pub(super) fn try_patch(e: &Engine, cmd: &str, name: &str) -> Result<((Engine, TrackId), Patch, Vec<String>)> {
    let (patch, _) = find(e, cmd, name)?;
    let mut s = Session::default();
    let kind = match patch.kind {
        PatchKind::Instrument => TrackKind::Instrument,
        PatchKind::Audio => TrackKind::Audio,
        PatchKind::Aux => TrackKind::Aux,
        PatchKind::Stack => {
            let mut tried = Engine::new(s);
            let made = load_stack(&mut tried, &patch)?;
            let track = made["track"].as_u64().map(TrackId).ok_or_else(|| bad(cmd, "no stack was made"))?;
            let notes = made["notes"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect();
            return Ok(((tried, track), patch, notes));
        }
    };
    let track = s.add_track(kind, ChannelFormat::Stereo, None);
    let mut tried = Engine::new(s);
    let mut notes = Vec::new();
    apply(&mut tried, track, &patch, &mut notes)?;
    Ok(((tried, track), patch, notes))
}

fn params(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "patch.params";
    let ((mut tried, track), patch, notes) = try_patch(e, CMD, name_of(p, CMD)?)?;
    let mut all = params_on(&mut tried, track, &patch)?;
    if patch.kind == PatchKind::Stack {
        // The members' tracks are in the order of the patch.
        let ids: Vec<TrackId> = tried.session().tracks.iter().map(|t| t.id).filter(|id| *id != track).collect();
        let members = patch.members.iter().filter(|m| m.kind != PatchKind::Stack);
        let members = ids.into_iter().zip(members).map(|(id, member)| params_on(&mut tried, id, member));
        all["tracks"] = json!(members.collect::<Result<Vec<_>>>()?);
    }
    all["notes"] = json!(notes);
    Ok(all)
}

/// What `patch` set on `track`.
fn params_on(tried: &mut Engine, track: TrackId, patch: &Patch) -> Result<Value> {
    let knobs = tried.execute("controls.get", &json!({"track": track}))?;
    // Only a track that plays notes has them.
    let effects = if patch.kind == PatchKind::Instrument { tried.execute("midifx.get", &json!({"track": track}))? } else { json!({"effects": []}) };
    let t = tried.session().track(track).ok_or_else(|| bad("patch.params", "no track"))?;
    let inserts = t.mixer.inserts.iter().enumerate().filter_map(|(slot, x)| {
        let x = x.as_ref()?;
        let mut all = super::plugin_params::all_of(x)?;
        (all["slot"], all["bypass"]) = (json!(slot), json!(x.bypass));
        Some(all)
    });
    let sends = patch.sends.iter().map(|x| json!({"bus": x.bus, "level_db": x.level_db, "pan": x.pan, "pre_fader": x.pre_fader}));
    Ok(json!({
        "name": patch.name,
        "category": patch.category,
        "kind": patch.kind,
        "instrument": t.instrument.as_ref().and_then(super::plugin_params::all_of),
        "midi_effects": effects["effects"],
        "inserts": inserts.collect::<Vec<_>>(),
        "sends": sends.collect::<Vec<_>>(),
        "knobs": knobs["knobs"],
    }))
}

pub(super) fn load(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "patch.load";
    let (patch, _) = find(e, CMD, name_of(p, CMD)?)?;
    let new = p.get("new").and_then(Value::as_bool).unwrap_or(false);
    let named = track_param(e, CMD, p, "track")?;
    let fits = |e: &Engine, t: TrackId| e.session().track(t).is_some_and(|t| patch.kind.fits(t.kind));
    let existing = if new { None } else { target(e, CMD, p)? };
    let track = match existing {
        Some(t) if fits(e, t) => t,
        // A track asked for by name that can't take it is an error; a selection that can't isn't.
        Some(_) if named.is_some() => {
            return Err(bad(CMD, format!("`{}` is a patch for {} tracks", patch.name, patch.kind.name())));
        }
        _ => {
            let (kind, format) = match patch.kind {
                PatchKind::Instrument => (TrackKind::Instrument, ChannelFormat::Stereo),
                PatchKind::Audio => (TrackKind::Audio, ChannelFormat::Mono),
                PatchKind::Aux => (TrackKind::Aux, ChannelFormat::Stereo),
                PatchKind::Stack => return load_stack(e, &patch),
            };
            let s = e.session_mut();
            let id = s.add_track(kind, format, Some(&patch.name));
            s.edit.selected_tracks = vec![id];
            id
        }
    };
    let mut notes = Vec::new();
    apply(e, track, &patch, &mut notes)?;
    Ok(json!({"track": track, "notes": notes}))
}

/// An insert made of a patch's plugin, with its values held to their ranges. `None`, with a note,
/// when the plugin isn't there.
fn insert_of(x: &PatchPlugin, notes: &mut Vec<String>) -> Option<Insert> {
    let Some(info) = super::clap::plugin_info(&x.plugin) else {
        notes.push(format!("the plug-in `{}` is not available", x.plugin));
        return None;
    };
    let mut insert = Insert::new(x.plugin.clone());
    for (id, value) in &x.params {
        match info.param(id) {
            Some(pi) if value.is_finite() => {
                insert.params.insert(id.clone(), value.clamp(pi.min, pi.max));
            }
            _ => notes.push(format!("`{}` has no setting `{id}`", info.name)),
        }
    }
    insert.bypass = x.bypass;
    insert.state.clone_from(&x.state);
    // Its audio is brought in by `patch_audio::restore`.
    Some(insert)
}

fn apply(e: &mut Engine, t: TrackId, patch: &Patch, notes: &mut Vec<String>) -> Result<()> {
    let instrument = patch.instrument.as_ref().and_then(|x| insert_of(x, notes));
    let inserts: Vec<Option<Insert>> = patch.inserts.iter().take(SLOTS).map(|x| x.as_ref().and_then(|x| insert_of(x, notes))).collect();
    let s = e.session_mut();
    let sends: Vec<SendSlot> = patch.sends.iter().take(SLOTS).filter_map(|x| send_of(s, x, t, notes)).collect();
    let Some(tr) = s.track_mut(t) else { return Err(bad("patch.load", "no such track")) };
    if patch.kind == PatchKind::Instrument {
        tr.instrument = instrument;
        tr.extensions.remove(soundcraft_mix::MIDI_FX_KEY);
        tr.extensions.remove(soundcraft_model::SAMPLER_KEY);
    }
    let slots = tr.mixer.inserts.len().max(inserts.len());
    tr.mixer.inserts = inserts;
    tr.mixer.inserts.resize_with(slots, || None);
    let slots = tr.mixer.sends.len().max(sends.len());
    tr.mixer.sends = sends.into_iter().map(Some).collect();
    tr.mixer.sends.resize_with(slots, || None);
    // Automation of the plugins that were there would drive whatever is there now.
    tr.automation.retain(|l| !matches!(l.param, soundcraft_model::AutoParam::Plugin { .. }));
    match &patch.controls {
        Some(map) => _ = tr.extensions.insert(CONTROLS_KEY.into(), map.clone()),
        None => _ = tr.extensions.remove(CONTROLS_KEY),
    }
    match patch.icon.as_ref().filter(|i| super::track_icon::TRACK_ICONS.contains(&i.as_str())) {
        Some(icon) => _ = tr.extensions.insert(TRACK_ICON_KEY.into(), json!(icon)),
        None => _ = tr.extensions.remove(TRACK_ICON_KEY),
    }
    let dir = e.settings_dir.as_ref().map(|d| d.join(FOLDER));
    super::patch_audio::restore(e.session_mut(), t, dir.as_deref(), patch, notes);
    if patch.kind == PatchKind::Instrument {
        for fx in &patch.midi_effects {
            let mut add = fx.clone();
            if let Some(add) = add.as_object_mut() {
                add.insert("track".into(), json!(t.0));
                add.remove("id");
            }
            if super::midifx::add(e, &add).is_err() {
                notes.push("a MIDI effect could not be restored".into());
            }
        }
    }
    Ok(())
}

/// The send a patch asks for. A bus the session lacks is made, with an aux returning it through the
/// plugins the patch names.
fn send_of(s: &mut Session, x: &PatchSend, from: TrackId, notes: &mut Vec<String>) -> Option<SendSlot> {
    let name = x.bus.trim();
    if name.is_empty() || !x.level_db.is_finite() {
        return None;
    }
    let bus = match s.bus_by_name(name) {
        Some(b) => b.id,
        None => {
            let id = s.add_bus(name, ChannelFormat::Stereo);
            let returns: Vec<Option<Insert>> = x.returns.iter().take(SLOTS).map(|r| insert_of(r, notes)).collect();
            let aux = s.add_track(TrackKind::Aux, ChannelFormat::Stereo, Some(name));
            if let Some(aux) = s.track_mut(aux) {
                aux.mixer.input = Route::Bus(id);
                for (slot, insert) in aux.mixer.inserts.iter_mut().zip(returns) {
                    *slot = insert;
                }
            }
            id
        }
    };
    // A track that hears the bus it would send to would feed back.
    if s.track(from).is_some_and(|t| t.mixer.input == Route::Bus(bus)) {
        notes.push(format!("the send to `{name}` was left out: the track is fed by it"));
        return None;
    }
    let mut send = SendSlot::new(Route::Bus(bus));
    send.level_db = x.level_db.clamp(-144.0, 12.0);
    send.pan = if x.pan.is_finite() { x.pan.clamp(-1.0, 1.0) } else { 0.0 };
    send.pre_fader = x.pre_fader;
    Some(send)
}

fn plugin_of(x: &Insert) -> PatchPlugin {
    PatchPlugin { plugin: x.plugin.clone(), params: x.params.clone(), bypass: x.bypass, state: x.state.clone(), sample: None }
}

/// The sound of track `t` as a patch.
fn capture(s: &Session, t: TrackId, name: &str, category: &str) -> Result<Patch> {
    const CMD: &str = "patch.save";
    let tr = s.track(t).ok_or_else(|| bad(CMD, "no such track"))?;
    let kind = match tr.kind {
        TrackKind::Instrument => PatchKind::Instrument,
        TrackKind::Audio => PatchKind::Audio,
        TrackKind::Aux | TrackKind::Master => PatchKind::Aux,
        TrackKind::Folder if !soundcraft_mix::is_folder_stack(tr) => PatchKind::Stack,
        _ => return Err(bad(CMD, format!("`{}` has no sound of its own to save", tr.name))),
    };
    let mut inserts: Vec<Option<PatchPlugin>> = tr.mixer.inserts.iter().map(|x| x.as_ref().map(plugin_of)).collect();
    while inserts.last().is_some_and(Option::is_none) {
        inserts.pop();
    }
    let sends = tr.mixer.sends.iter().flatten().filter_map(|send| {
        let Route::Bus(id) = send.target else { return None };
        let bus = s.busses.iter().find(|b| b.id == id)?;
        let returns = s.tracks.iter().find(|a| a.kind == TrackKind::Aux && a.mixer.input == Route::Bus(id));
        let returns = returns.map(|a| a.mixer.inserts.iter().flatten().map(plugin_of).collect()).unwrap_or_default();
        Some(PatchSend { bus: bus.name.clone(), level_db: send.level_db, pan: send.pan, pre_fader: send.pre_fader, returns })
    });
    let midi_effects = tr.extensions.get(soundcraft_mix::MIDI_FX_KEY).and_then(Value::as_array).cloned().unwrap_or_default();
    Ok(Patch {
        version: 1,
        name: name.to_string(),
        category: category.to_string(),
        kind,
        icon: tr.extensions.get(TRACK_ICON_KEY).and_then(Value::as_str).map(str::to_string),
        instrument: tr.instrument.as_ref().map(plugin_of),
        midi_effects,
        inserts,
        sends: sends.collect(),
        controls: tr.extensions.get(CONTROLS_KEY).cloned(),
        sampler: None,
        zone_audio: BTreeMap::new(),
        members: Vec::new(),
    })
}

/// The stack of track `t` as a patch: its own strip, and each track directly in it that has a sound.
fn capture_stack(e: &Engine, t: TrackId, name: &str, category: &str, dir: &std::path::Path, notes: &mut Vec<String>) -> Result<Patch> {
    let s = e.session();
    let mut patch = capture(s, t, name, category)?;
    super::patch_audio::capture(s, t, dir, &mut patch, notes)?;
    if patch.kind != PatchKind::Stack {
        return Ok(patch);
    }
    for member in s.tracks.iter().filter(|x| x.folder == Some(t)) {
        let Ok(mut held) = capture(s, member.id, &member.name, category) else {
            notes.push(format!("`{}` has no sound of its own and is not in the patch", member.name));
            continue;
        };
        if held.kind == PatchKind::Stack {
            notes.push(format!("`{}` is a stack inside the stack and is not in the patch", member.name));
            continue;
        }
        super::patch_audio::capture(s, member.id, dir, &mut held, notes)?;
        patch.members.push(held);
    }
    if patch.members.is_empty() {
        return Err(bad("patch.save", "the stack has no tracks with a sound to save"));
    }
    Ok(patch)
}

/// Makes a stack patch's tracks, stacks them and gives the stack its own strip.
fn load_stack(e: &mut Engine, patch: &Patch) -> Result<Value> {
    const CMD: &str = "patch.load";
    let mut notes = Vec::new();
    let mut members = Vec::new();
    for member in patch.members.iter().take(MAX_MEMBERS) {
        let (kind, format) = match member.kind {
            PatchKind::Instrument => (TrackKind::Instrument, ChannelFormat::Stereo),
            PatchKind::Audio => (TrackKind::Audio, ChannelFormat::Mono),
            PatchKind::Aux => (TrackKind::Aux, ChannelFormat::Stereo),
            PatchKind::Stack => continue,
        };
        let id = e.session_mut().add_track(kind, format, Some(&member.name));
        apply(e, id, member, &mut notes)?;
        members.push(id.0);
    }
    if members.is_empty() {
        return Err(bad(CMD, "the stack patch has no tracks"));
    }
    let made = super::track::move_to_folder(e, &json!({"tracks": members, "name": patch.name}))?;
    let folder = made["folder"].as_u64().map(TrackId).ok_or_else(|| bad(CMD, "no stack was made"))?;
    apply(e, folder, patch, &mut notes)?;
    e.session_mut().edit.selected_tracks = vec![folder];
    Ok(json!({"track": folder, "notes": notes}))
}

fn category_of<'a>(p: &'a Value, cmd: &str) -> Result<Option<&'a str>> {
    match str_param(p, "category").map(str::trim) {
        None => Ok(None),
        Some(c) if !c.is_empty() && c.chars().count() <= 32 => Ok(Some(c)),
        Some(_) => Err(bad(cmd, "a category is 1 to 32 characters")),
    }
}

/// Refuses `name` when a patch other than the file `own` has it.
fn free(e: &Engine, cmd: &str, name: &str, own: Option<&PathBuf>) -> Result<()> {
    match find(e, cmd, name) {
        Ok((_, None)) => Err(bad(cmd, "a factory patch has that name")),
        Ok((_, file)) if file.as_ref() != own => Err(bad(cmd, format!("a patch named `{name}` exists; pass `overwrite: true` to replace it"))),
        _ => Ok(()),
    }
}

fn write(file: &std::path::Path, patch: &Patch, cmd: &str) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(patch).map_err(|err| bad(cmd, err.to_string()))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(bad(cmd, "this sound is too large to keep as a patch"));
    }
    io::write_file_replacing(&file.to_string_lossy(), &bytes)
}

fn save(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "patch.save";
    let name = file_name(name_of(p, CMD)?, CMD)?;
    let category = category_of(p, CMD)?.ok_or_else(|| bad(CMD, "`category` is required"))?;
    let t = target(e, CMD, p)?.ok_or_else(|| bad(CMD, "select a track to save its sound"))?;
    let dir = folder(e, CMD)?;
    let overwrite = p.get("overwrite").and_then(Value::as_bool).unwrap_or(false);
    let existing = user_patches(e).into_iter().find(|(x, _)| x.name.eq_ignore_ascii_case(name)).map(|(_, f)| f);
    free(e, CMD, name, existing.as_ref().filter(|_| overwrite))?;
    let mut notes = Vec::new();
    // Refused before anything is made for a track that has no sound.
    capture(e.session(), t, name, category)?;
    io::make_dir(&dir)?;
    let patch = capture_stack(e, t, name, category, &dir, &mut notes)?;
    let file = match existing {
        Some(f) => f,
        None => dir.join(format!("{name}.json")),
    };
    write(&file, &patch, CMD)?;
    Ok(json!({"name": name, "notes": notes}))
}

/// The user's patch called `name`, and its file.
fn own(e: &Engine, cmd: &str, name: &str) -> Result<(Patch, PathBuf)> {
    match find(e, cmd, name)? {
        (patch, Some(file)) => Ok((patch, file)),
        _ => Err(bad(cmd, "factory patches can't be changed")),
    }
}

fn rename(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "patch.rename";
    let (mut patch, file) = own(e, CMD, name_of(p, CMD)?)?;
    let to = str_param(p, "to").map(str::trim).map(|n| file_name(n, CMD)).transpose()?;
    if let Some(category) = category_of(p, CMD)? {
        patch.category = category.to_string();
    }
    let mut target = file.clone();
    if let Some(to) = to {
        free(e, CMD, to, Some(&file))?;
        patch.name = to.to_string();
        // A change of letter case alone keeps the file: some disks hold the two names as one.
        if !file.file_stem().and_then(|s| s.to_str()).is_some_and(|s| s.eq_ignore_ascii_case(to)) {
            target = folder(e, CMD)?.join(format!("{to}.json"));
            if io::file_found(&target) {
                return Err(bad(CMD, format!("a file for `{to}` is there already")));
            }
        }
    }
    write(&target, &patch, CMD)?;
    if target != file {
        io::remove_file(&file)?;
    }
    Ok(json!({"name": patch.name, "category": patch.category}))
}

fn delete(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "patch.delete";
    let (patch, file) = own(e, CMD, name_of(p, CMD)?)?;
    io::remove_file(&file)?;
    if let Ok(dir) = folder(e, CMD) {
        let left: Vec<Patch> = user_patches(e).into_iter().map(|(p, _)| p).collect();
        super::patch_audio::sweep(&dir, &left);
    }
    Ok(json!({"deleted": patch.name}))
}

/// The names marked as favorites.
const FAVORITES: &str = "favorites.json";
const MAX_MEMBERS: usize = 64;

fn favorites(e: &Engine) -> Vec<String> {
    let Some(file) = e.settings_dir.as_ref().map(|d| d.join(FOLDER).join(FAVORITES)) else { return Vec::new() };
    let bytes = io::read_file_capped(&file, MAX_BYTES).unwrap_or_default();
    serde_json::from_slice(&bytes).unwrap_or_default()
}

fn favorite(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "patch.favorite";
    let (patch, _) = find(e, CMD, name_of(p, CMD)?)?;
    let dir = folder(e, CMD)?;
    let mut names = favorites(e);
    let was = names.iter().any(|n| n.eq_ignore_ascii_case(&patch.name));
    let on = p.get("value").and_then(Value::as_bool).unwrap_or(!was);
    names.retain(|n| !n.eq_ignore_ascii_case(&patch.name));
    if on {
        names.push(patch.name.clone());
    }
    io::make_dir(&dir)?;
    let bytes = serde_json::to_vec_pretty(&names).map_err(|err| bad(CMD, err.to_string()))?;
    io::write_file_replacing(&dir.join(FAVORITES).to_string_lossy(), &bytes)?;
    Ok(json!({"name": patch.name, "favorite": on}))
}

#[cfg(test)]
#[path = "tests_patch.rs"]
mod tests;
