//! Free-form data stored on the session, its tracks and its clips, keyed by the feature that owns
//! it. The document carries it without reading it.
//!
//! What a file may hold is bounded, and writers enforce the same bounds, so a session that was
//! saved can be opened again. A `serde_json::Value` tree takes many times its text's size, so the
//! total is counted while it is read, not after.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::fmt;

use serde::de::{DeserializeSeed, Deserializer, Error, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Number, Value};

use crate::{Session, SessionError};

/// The `extensions` field of [`Session`], [`crate::Track`] and [`crate::Clip`].
pub type Extensions = BTreeMap<String, Value>;

/// The most characters in an extension key.
pub const MAX_EXTENSION_KEY_CHARS: usize = 256;
/// The deepest an extension value may nest. Well inside `serde_json`'s recursion limit, which the
/// document's own nesting counts against too.
pub const MAX_EXTENSION_DEPTH: usize = 64;
/// The most JSON values, containers and their contents alike, in all extensions of one session.
pub const MAX_EXTENSION_NODES: usize = 1 << 20;

thread_local! {
    /// The values still allowed in the session being read; `None` outside [`Session::from_json`].
    static BUDGET: Cell<Option<usize>> = const { Cell::new(None) };
}

/// Ends the session-wide budget, also when reading fails.
struct Reading;

impl Drop for Reading {
    fn drop(&mut self) {
        BUDGET.set(None);
    }
}

/// Run `read` with one budget shared by every extension map it reads.
pub(crate) fn with_session_budget<T>(read: impl FnOnce() -> T) -> T {
    BUDGET.set(Some(MAX_EXTENSION_NODES));
    let _reading = Reading;
    read()
}

/// `deserialize_with` for the `extensions` fields. A map read on its own has the whole budget.
pub(crate) fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Extensions, D::Error> {
    let shared = BUDGET.get();
    let mut left = shared.unwrap_or(MAX_EXTENSION_NODES);
    let map = deserializer.deserialize_map(TopVisitor { left: &mut left })?;
    if shared.is_some() {
        BUDGET.set(Some(left));
    }
    Ok(map)
}

struct TopVisitor<'a> {
    left: &'a mut usize,
}

impl<'de> Visitor<'de> for TopVisitor<'_> {
    type Value = Extensions;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("an object of extensions")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut access: A) -> Result<Extensions, A::Error> {
        let mut map = Extensions::new();
        while let Some(key) = access.next_key::<String>()? {
            if key.chars().nth(MAX_EXTENSION_KEY_CHARS).is_some() {
                return Err(A::Error::custom("an extension key is too long"));
            }
            let value = access.next_value_seed(Bounded { left: self.left, depth: 1 })?;
            map.insert(key, value);
        }
        Ok(map)
    }
}

/// Reads one value, counting it and everything in it.
struct Bounded<'a> {
    left: &'a mut usize,
    depth: usize,
}

impl Bounded<'_> {
    fn child(&mut self) -> Bounded<'_> {
        Bounded { left: self.left, depth: self.depth + 1 }
    }
}

impl<'de> DeserializeSeed<'de> for Bounded<'_> {
    type Value = Value;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Value, D::Error> {
        if self.depth > MAX_EXTENSION_DEPTH {
            return Err(D::Error::custom("extensions nest too deeply"));
        }
        *self.left = self.left.checked_sub(1).ok_or_else(|| D::Error::custom("extensions hold too many values"))?;
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Bounded<'_> {
    type Value = Value;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a JSON value")
    }

    fn visit_bool<E>(self, v: bool) -> Result<Value, E> {
        Ok(Value::Bool(v))
    }
    fn visit_i64<E>(self, v: i64) -> Result<Value, E> {
        Ok(Value::from(v))
    }
    fn visit_u64<E>(self, v: u64) -> Result<Value, E> {
        Ok(Value::from(v))
    }
    fn visit_f64<E>(self, v: f64) -> Result<Value, E> {
        Ok(Number::from_f64(v).map_or(Value::Null, Value::Number))
    }
    fn visit_str<E>(self, v: &str) -> Result<Value, E> {
        Ok(Value::String(v.to_owned()))
    }
    fn visit_string<E>(self, v: String) -> Result<Value, E> {
        Ok(Value::String(v))
    }
    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_none<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_seq<A: SeqAccess<'de>>(mut self, mut access: A) -> Result<Value, A::Error> {
        let mut values = Vec::new();
        while let Some(value) = access.next_element_seed(self.child())? {
            values.push(value);
        }
        Ok(Value::Array(values))
    }

    fn visit_map<A: MapAccess<'de>>(mut self, mut access: A) -> Result<Value, A::Error> {
        let mut map = Map::new();
        while let Some(key) = access.next_key::<String>()? {
            let value = access.next_value_seed(self.child())?;
            map.insert(key, value);
        }
        Ok(Value::Object(map))
    }
}

/// Count `value` and everything in it against `left`, refusing what [`Bounded`] would.
fn measure(value: &Value, depth: usize, left: &mut usize) -> Result<(), &'static str> {
    if depth > MAX_EXTENSION_DEPTH {
        return Err("extensions nest too deeply");
    }
    *left = left.checked_sub(1).ok_or("extensions hold too many values")?;
    match value {
        Value::Array(values) => values.iter().try_for_each(|v| measure(v, depth + 1, left)),
        Value::Object(map) => map.values().try_for_each(|v| measure(v, depth + 1, left)),
        _ => Ok(()),
    }
}

impl Session {
    /// Refuse extensions that could not be read back. Every writer of a session calls this.
    pub fn check_extensions(&self) -> Result<(), SessionError> {
        let clips = self.all_clips().map(|c| &c.extensions);
        let maps = std::iter::once(&self.extensions).chain(self.tracks.iter().map(|t| &t.extensions)).chain(clips);
        let mut left = MAX_EXTENSION_NODES;
        for (key, value) in maps.flatten() {
            if key.chars().nth(MAX_EXTENSION_KEY_CHARS).is_some() {
                return Err(SessionError::Invalid("an extension key is too long".into()));
            }
            measure(value, 1, &mut left).map_err(|e| SessionError::Invalid(e.into()))?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::{ChannelFormat, Clip, SourceId, TrackKind};

    fn session() -> Session {
        let mut s = Session::default();
        let t = s.add_track(TrackKind::Audio, ChannelFormat::Mono, None);
        let id = s.new_clip_id();
        s.track_mut(t).unwrap().playlist_mut().unwrap().clips.push(Clip::audio(id, "c", SourceId(9), 0, 0, 100));
        s
    }

    #[test]
    fn extensions_round_trip_and_stay_out_of_files_that_have_none() {
        let mut s = session();
        assert!(!s.to_json().unwrap().contains("extensions"));
        let value = serde_json::json!({"a": [1, -2, 0.25, true, null, "x"], "b": {}});
        s.extensions.insert("s".into(), value.clone());
        s.tracks[0].extensions.insert("t".into(), value.clone());
        s.tracks[0].playlists[0].clips[0].extensions.insert("c".into(), value);
        assert_eq!(Session::from_json(&s.to_json().unwrap()).unwrap(), s);
    }

    #[test]
    fn reading_bounds_the_values_of_all_maps_together() {
        let mut s = session();
        // Each map is within the limit; the two together are not.
        let half = serde_json::json!(vec![0; MAX_EXTENSION_NODES / 2]);
        s.extensions.insert("s".into(), half.clone());
        s.tracks[0].extensions.insert("t".into(), half);
        assert!(s.to_json().is_err());
        // As a file another program wrote, which no writer here would.
        let text = serde_json::to_string(&s).unwrap();
        let error = Session::from_json(&text).unwrap_err().to_string();
        assert!(error.contains("too many values"), "{error}");
        // The refused read leaves no spent budget behind.
        s.tracks[0].extensions.clear();
        assert!(Session::from_json(&s.to_json().unwrap()).is_ok());
    }

    #[test]
    fn reading_refuses_deep_values_and_long_keys() {
        let mut s = session();
        let mut deep = serde_json::json!(0);
        for _ in 0..MAX_EXTENSION_DEPTH {
            deep = serde_json::json!([deep]);
        }
        s.extensions.insert("k".into(), deep);
        assert!(Session::from_json(&serde_json::to_string(&s).unwrap()).is_err());
        s.extensions.clear();
        s.extensions.insert("k".repeat(MAX_EXTENSION_KEY_CHARS + 1), Value::Null);
        assert!(Session::from_json(&serde_json::to_string(&s).unwrap()).is_err());
    }
}
