//! The icon a track shows, kept in its extension data under [`TRACK_ICON_KEY`].

use super::extension::{self, Scope};
use super::{CommandSpec, bad, has_selection, tracks_required};
use crate::{Engine, Result, cmd};
use serde_json::{Value, json};

/// Where a track keeps the id of its icon.
pub const TRACK_ICON_KEY: &str = "track.icon";

/// The icons a track can have. The window draws each one.
pub const TRACK_ICONS: [&str; 14] =
    ["waveform", "keys", "fader", "sum", "folder", "film", "speaker", "microphone", "drum", "guitar", "synth", "note", "headphones", "star"];

pub fn specs() -> Vec<CommandSpec> {
    vec![cmd!(
        "track.icon",
        "Track Icon",
        [],
        None,
        "{tracks?, icon: waveform|keys|fader|sum|folder|film|speaker|microphone|drum|guitar|synth|note|headphones|star, or null for the track kind's own} — {icon}",
        has_selection,
        set
    )]
}

fn set(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "track.icon";
    let tracks = tracks_required(e, CMD, p)?;
    let icon = match p.get("icon") {
        Some(Value::Null) => None,
        Some(Value::String(s)) if TRACK_ICONS.contains(&s.as_str()) => Some(s.clone()),
        _ => return Err(bad(CMD, format!("`icon` must be null or one of {}", TRACK_ICONS.join(", ")))),
    };
    let s = e.session_mut();
    for t in &tracks {
        extension::set(s, Scope::Track(*t), TRACK_ICON_KEY, icon.as_ref())?;
    }
    Ok(json!({"icon": icon}))
}

#[cfg(test)]
mod tests {
    use super::TRACK_ICON_KEY;
    use crate::Engine;
    use serde_json::json;
    use soundcraft_model::TrackId;

    #[test]
    fn an_icon_is_kept_cleared_and_refused_when_unknown() {
        let mut e = Engine::default();
        let t = e.execute("track.new", &json!({"kind": "audio"})).unwrap()["tracks"][0].as_u64().unwrap();
        let held = |e: &Engine| e.session().track(TrackId(t)).unwrap().extensions.get(TRACK_ICON_KEY).cloned();
        e.execute("track.icon", &json!({"tracks": [t], "icon": "drum"})).unwrap();
        assert_eq!(held(&e), Some(json!("drum")));
        assert!(e.execute("track.icon", &json!({"tracks": [t], "icon": "nothing"})).is_err());
        assert_eq!(held(&e), Some(json!("drum")));
        e.execute("track.icon", &json!({"tracks": [t], "icon": null})).unwrap();
        assert_eq!(held(&e), None);
    }
}
