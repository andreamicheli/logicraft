//! The audio a user patch plays: a Sampler's sample, zones and slices, and an IR Reverb's impulse.
//! It is copied into the library (`patches/audio/`), so a patch works in any session.

use super::bad;
use super::patch::{Patch, PatchPlugin};
use crate::{Result, io};
use serde_json::Value;
use soundcraft_model::{Insert, SAMPLER_KEY, SamplerProgram, Session, SourceId, TrackId, remap_sampler_sources, sampler_sources};
use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::path::Path;

const FOLDER: &str = "audio";
/// The largest audio file a patch brings in.
const MAX_BYTES: u64 = 512 << 20;

/// A name `write` could have given: a plain file in the library's audio folder.
fn plain(file: &str) -> bool {
    !file.is_empty() && !file.starts_with('.') && !file.contains(['/', '\\', ':']) && file.ends_with(".wav")
}

/// Copies the audio of `id` into the library and returns its file name; a file with the same audio
/// is written once. `None`, with a note, when the session hasn't the audio.
fn keep(s: &Session, dir: &Path, id: SourceId, notes: &mut Vec<String>) -> Result<Option<String>> {
    const CMD: &str = "patch.save";
    let (Some(source), Some(audio)) = (s.source(id), s.pool.get(id)) else {
        notes.push("some audio of the sound is missing from the session and is not in the patch".into());
        return Ok(None);
    };
    let audio = soundcraft_mix::whole(audio).map_err(crate::EngineError::Io)?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    audio.buffer.sample_rate.hash(&mut h);
    for c in &audio.buffer.channels {
        c.len().hash(&mut h);
        c.iter().for_each(|x| x.to_bits().hash(&mut h));
    }
    let stem: String = source.name.chars().filter(|c| c.is_alphanumeric() || " -_".contains(*c)).take(40).collect();
    let file = format!("{}-{:016x}.wav", if stem.trim().is_empty() { "audio" } else { stem.trim() }, h.finish());
    let folder = dir.join(FOLDER);
    let path = folder.join(&file);
    if !io::file_found(&path) {
        io::make_dir(&folder)?;
        let options = craft_audio::EncodeOptions::new(craft_audio::EncodeFormat::Wav).with_bit_depth(craft_audio::BitDepth::Float32);
        let bytes = craft_audio::encode(&audio.buffer, &options).map_err(|err| bad(CMD, err.to_string()))?;
        io::write_file_replacing(&path.to_string_lossy(), &bytes)?;
    }
    Ok(Some(file))
}

/// Adds the audio of track `t`'s sound to `patch`, copying it into the library at `dir`.
pub(crate) fn capture(s: &Session, t: TrackId, dir: &Path, patch: &mut Patch, notes: &mut Vec<String>) -> Result<()> {
    let Some(tr) = s.track(t) else { return Ok(()) };
    let mut program = SamplerProgram::of(&tr.extensions);
    // A sample that follows the tempo is kept as it was loaded, and stretched where it is loaded.
    let followed = program.follow.as_mut().map(|f| {
        f.made = None;
        f.source
    });
    if let (Some(instrument), Some(tr_instrument)) = (patch.instrument.as_mut(), tr.instrument.as_ref())
        && let Some(id) = followed.or(tr_instrument.sample)
    {
        instrument.sample = keep(s, dir, id, notes)?;
    }
    for (slot, insert) in patch.inserts.iter_mut().zip(&tr.mixer.inserts) {
        if let (Some(slot), Some(id)) = (slot.as_mut(), insert.as_ref().and_then(|i| i.sample)) {
            slot.sample = keep(s, dir, id, notes)?;
        }
    }
    if patch.instrument.is_some() && !program.is_empty() {
        for id in sampler_sources(tr) {
            if let Some(file) = keep(s, dir, id, notes)? {
                patch.zone_audio.insert(id.0.to_string(), file);
            }
        }
        patch.sampler = program.to_value();
    }
    Ok(())
}

/// Brings one library file into the session, or finds it there from an earlier load.
fn bring(s: &mut Session, dir: &Path, file: &str, notes: &mut Vec<String>) -> Option<SourceId> {
    let name = file.strip_suffix(".wav").unwrap_or(file);
    if let Some(found) = s.sources.iter().find(|x| x.name == name && s.pool.get(x.id).is_some()) {
        return Some(found.id);
    }
    let read = || -> Option<craft_audio::AudioBuffer> {
        let bytes = io::read_file_capped(dir.join(FOLDER).join(file), MAX_BYTES).ok()?;
        let (_, buf) = craft_audio::decode(&bytes, Some("wav")).ok()?;
        (buf.frames() > 0).then_some(buf)
    };
    let audio = plain(file).then(read).flatten().and_then(|buf| io::at_rate(buf, s.sample_rate.hz(), io::MAX_IMPORT_SAMPLES).ok());
    match audio {
        Some(buf) => Some(io::add_audio(s, name, buf)),
        None => {
            notes.push(format!("the audio file `{file}` of the patch can't be read"));
            None
        }
    }
}

/// Gives the plugin its audio.
fn give(s: &mut Session, dir: Option<&Path>, patch: Option<&PatchPlugin>, insert: Option<&mut Insert>, notes: &mut Vec<String>) {
    if let (Some(dir), Some(file), Some(insert)) = (dir, patch.and_then(|p| p.sample.as_deref()), insert) {
        insert.sample = bring(s, dir, file, notes);
    }
}

/// Puts the patch's audio behind the plugins just made for track `t`, and its zones and slices.
pub(crate) fn restore(s: &mut Session, t: TrackId, dir: Option<&Path>, patch: &Patch, notes: &mut Vec<String>) {
    let Some(mut tr) = s.track(t).cloned() else { return };
    give(s, dir, patch.instrument.as_ref(), tr.instrument.as_mut(), notes);
    for (slot, insert) in patch.inserts.iter().zip(tr.mixer.inserts.iter_mut()) {
        give(s, dir, slot.as_ref(), insert.as_mut(), notes);
    }
    if let (Some(dir), Some(program)) = (dir, patch.sampler.as_ref()) {
        let ids: BTreeMap<u64, SourceId> =
            patch.zone_audio.iter().filter_map(|(old, file)| Some((old.parse().ok()?, bring(s, dir, file, notes)?))).collect();
        tr.extensions.insert(SAMPLER_KEY.into(), Value::clone(program));
        remap_sampler_sources(&mut tr, |old| ids.get(&old.0).copied());
    }
    if let Some(held) = s.track_mut(t) {
        *held = tr;
    }
}

/// Removes the library's audio files that none of `patches` plays.
pub(crate) fn sweep(dir: &Path, patches: &[Patch]) {
    let used: std::collections::BTreeSet<&str> = patches
        .iter()
        .flat_map(|p| std::iter::once(p).chain(&p.members))
        .flat_map(|p| {
            p.instrument.iter().chain(p.inserts.iter().flatten()).filter_map(|x| x.sample.as_deref()).chain(p.zone_audio.values().map(String::as_str))
        })
        .collect();
    io::remove_files_named(&dir.join(FOLDER), |name| plain(name) && !used.contains(name));
}
