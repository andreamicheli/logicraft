//! Data that features keep on the session, a track or a clip ([`soundcraft_model::Extensions`]):
//! the `extension.get` / `extension.set` commands, and the typed [`get`] and [`set`] that engine
//! modules use for their own keys.

use super::{CommandSpec, always, bad};
use crate::{Engine, EngineError, Result, cmd};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use soundcraft_model::{ClipId, Extensions, MAX_EXTENSION_KEY_CHARS, Session, TrackId};

const GET: &str = "extension.get";
const SET: &str = "extension.set";

/// What the data belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Session,
    Track(TrackId),
    /// A clip on any playlist, alternates included.
    Clip(ClipId),
}

/// The extensions of `scope`.
pub fn extensions(s: &Session, scope: Scope) -> Result<&Extensions> {
    match scope {
        Scope::Session => Ok(&s.extensions),
        Scope::Track(id) => s.track(id).map(|t| &t.extensions).ok_or_else(|| EngineError::NotFound(format!("no track {}", id.0))),
        Scope::Clip(id) => {
            s.all_clips().find(|c| c.id == id).map(|c| &c.extensions).ok_or_else(|| EngineError::NotFound(format!("no clip {}", id.0)))
        }
    }
}

fn extensions_mut(s: &mut Session, scope: Scope) -> Result<&mut Extensions> {
    match scope {
        Scope::Session => Ok(&mut s.extensions),
        Scope::Track(id) => s.track_mut(id).map(|t| &mut t.extensions).ok_or_else(|| EngineError::NotFound(format!("no track {}", id.0))),
        Scope::Clip(id) => s
            .tracks
            .iter_mut()
            .flat_map(|t| &mut t.playlists)
            .find_map(|p| p.clip_mut(id))
            .map(|c| &mut c.extensions)
            .ok_or_else(|| EngineError::NotFound(format!("no clip {}", id.0))),
    }
}

/// The value under `key`, read as `T`; `None` when there is none.
pub fn get<T: DeserializeOwned>(s: &Session, scope: Scope, key: &str) -> Result<Option<T>> {
    extensions(s, scope)?.get(key).map(|v| T::deserialize(v).map_err(|e| bad(GET, format!("`{key}`: {e}")))).transpose()
}

/// Store `value` under `key`, or remove the key with `None`. Returns whether anything changed.
/// Data too large to be saved is refused, leaving what was there.
pub fn set<T: Serialize>(s: &mut Session, scope: Scope, key: &str, value: Option<&T>) -> Result<bool> {
    let value = value.map(serde_json::to_value).transpose().map_err(|e| bad(SET, e.to_string()))?;
    store(s, scope, key, value)
}

fn store(s: &mut Session, scope: Scope, key: &str, value: Option<Value>) -> Result<bool> {
    if key.is_empty() || key.chars().nth(MAX_EXTENSION_KEY_CHARS).is_some() {
        return Err(bad(SET, format!("`key` must have 1 to {MAX_EXTENSION_KEY_CHARS} characters")));
    }
    if extensions(s, scope)?.get(key) == value.as_ref() {
        return Ok(false);
    }
    let put = |map: &mut Extensions, value: Option<Value>| match value {
        Some(v) => map.insert(key.to_string(), v),
        None => map.remove(key),
    };
    let added = value.is_some();
    let old = put(extensions_mut(s, scope)?, value);
    // Removing can't break the limits, and stays possible in a session that is over them.
    if added && let Err(e) = s.check_extensions() {
        put(extensions_mut(s, scope)?, old);
        return Err(bad(SET, e.to_string()));
    }
    Ok(true)
}

fn target(cmd: &str, p: &Value) -> Result<(Scope, Option<String>)> {
    let id = || p.get("id").and_then(Value::as_u64).ok_or_else(|| bad(cmd, "`id` is required for this scope"));
    let scope = match p.get("scope").and_then(Value::as_str) {
        Some("session") => Scope::Session,
        Some("track") => Scope::Track(TrackId(id()?)),
        Some("clip") => Scope::Clip(ClipId(id()?)),
        _ => return Err(bad(cmd, "`scope` must be \"session\", \"track\" or \"clip\"")),
    };
    let key = match p.get("key") {
        None | Some(Value::Null) => None,
        Some(Value::String(key)) => Some(key.clone()),
        Some(_) => return Err(bad(cmd, "`key` must be text")),
    };
    Ok((scope, key))
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            query "extension.get",
            "Get Extension Data",
            [],
            None,
            "{scope: \"session\"|\"track\"|\"clip\", id?: track or clip id, key?} — {value} (null when unset), or without key {extensions}",
            always,
            read
        ),
        cmd!(
            "extension.set",
            "Set Extension Data",
            [],
            None,
            "{scope: \"session\"|\"track\"|\"clip\", id?: track or clip id, key, value: any JSON, null removes} — {changed}",
            always,
            write
        ),
    ]
}

fn read(e: &mut Engine, p: &Value) -> Result<Value> {
    let (scope, key) = target(GET, p)?;
    let map = extensions(e.session(), scope)?;
    Ok(match key {
        Some(key) => json!({"value": map.get(&key)}),
        None => json!({"extensions": map}),
    })
}

fn write(e: &mut Engine, p: &Value) -> Result<Value> {
    let (scope, key) = target(SET, p)?;
    let key = key.ok_or_else(|| bad(SET, "`key` is required"))?;
    let value = match p.get("value") {
        Some(Value::Null) => None,
        Some(v) => Some(v.clone()),
        None => return Err(bad(SET, "`value` is required; null removes the key")),
    };
    // Asking for the document marks it changed, so look first.
    if extensions(e.session(), scope)?.get(&key) == value.as_ref() {
        return Ok(json!({"changed": false}));
    }
    let changed = store(e.session_mut(), scope, &key, value)?;
    Ok(json!({"changed": changed}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use soundcraft_model::{ChannelFormat, Clip, SourceId, TrackKind};

    fn engine() -> (Engine, TrackId, ClipId) {
        let mut s = Session::default();
        let track = s.add_track(TrackKind::Audio, ChannelFormat::Mono, None);
        let id = s.new_clip_id();
        crate::edit::place_clip(&mut s, track, Clip::audio(id, "c", SourceId(900), 0, 0, 48_000));
        (Engine::new(s), track, id)
    }

    fn value(e: &mut Engine, scope: &str, id: u64) -> Value {
        e.execute(GET, &json!({"scope": scope, "id": id, "key": "k"})).unwrap()["value"].clone()
    }

    #[test]
    fn values_survive_saving_and_follow_undo() {
        let (mut e, track, clip) = engine();
        let clean = e.session().to_json().unwrap();
        let targets = [("session", 0), ("track", track.0), ("clip", clip.0)];
        for (scope, id) in targets {
            e.execute(SET, &json!({"scope": scope, "id": id, "key": "k", "value": {"in": [scope, 0.5]}})).unwrap();
        }
        assert!(e.is_dirty());
        let mut reopened = Engine::new(Session::from_json(&e.session().to_json().unwrap()).unwrap());
        for (scope, id) in targets {
            assert_eq!(value(&mut reopened, scope, id), json!({"in": [scope, 0.5]}), "{scope}");
        }
        for _ in targets {
            assert!(e.undo());
        }
        assert_eq!(e.session().to_json().unwrap(), clean, "no trace of extensions is left in the file");
        assert!(!e.is_dirty());
        assert!(e.redo());
        assert_eq!(value(&mut e, "session", 0), json!({"in": ["session", 0.5]}));
    }

    #[test]
    fn split_copy_and_track_duplicate_keep_them() {
        let (mut e, track, clip) = engine();
        for (scope, id) in [("track", track.0), ("clip", clip.0)] {
            e.execute(SET, &json!({"scope": scope, "id": id, "key": "k", "value": scope})).unwrap();
        }
        e.execute("edit.separate", &json!({"tracks": [track.0], "at": 24_000})).unwrap();
        e.execute("edit.select", &json!({"tracks": [track.0], "start": 0, "end": 48_000})).unwrap();
        e.execute("edit.copy", &json!({})).unwrap();
        e.execute("edit.select", &json!({"tracks": [track.0], "start": 96_000, "end": 96_000})).unwrap();
        e.execute("edit.paste", &json!({})).unwrap();
        e.execute("track.duplicate", &json!({"tracks": [track.0]})).unwrap();
        assert_eq!(e.session().tracks.len(), 2);
        for t in &e.session().tracks {
            assert_eq!(t.extensions.get("k"), Some(&json!("track")));
            assert_eq!(t.clips().len(), 4, "both halves and their copies");
            assert!(t.clips().iter().all(|c| c.extensions.get("k") == Some(&json!("clip"))));
        }
    }

    #[test]
    fn data_that_could_not_be_reopened_is_refused() {
        let (mut e, ..) = engine();
        let mut deep = json!(0);
        for _ in 0..soundcraft_model::MAX_EXTENSION_DEPTH {
            deep = json!([deep]);
        }
        let big = vec![0; soundcraft_model::MAX_EXTENSION_NODES];
        for value in [deep, json!(big)] {
            assert!(e.execute(SET, &json!({"scope": "session", "key": "k", "value": value})).is_err());
        }
        assert!(e.session().extensions.is_empty());
        assert!(!e.is_dirty());
    }
}
