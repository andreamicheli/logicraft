//! Projects started from the built-in templates, and the backups kept when saving.

use serde_json::{Value, json};

use super::{always, bad, str_param};
use crate::{CommandSpec, Engine, Result, cmd};

const ID: &str = "project.new";

/// A built-in template: its id, its name, its tempo, its tracks (kind, name) and its sections.
pub struct Template {
    pub id: &'static str,
    pub name: &'static str,
    bpm: f64,
    tracks: &'static [(&'static str, &'static str)],
    sections: &'static [&'static str],
}

pub const TEMPLATES: [Template; 5] = [
    Template { id: "empty", name: "Empty", bpm: 120.0, tracks: &[], sections: &[] },
    Template {
        id: "electronic",
        name: "Electronic",
        bpm: 124.0,
        // The bass and pad are named as `chords.write_parts` names them, so that it writes onto these.
        tracks: &[("pattern", "Drums"), ("instrument", "Chord Bass"), ("instrument", "Lead"), ("instrument", "Chord Pad"), ("audio", "Vocal")],
        sections: &["Intro", "Build", "Drop", "Break", "Drop", "Outro"],
    },
    Template {
        id: "hiphop",
        name: "Hip-hop Beat",
        bpm: 90.0,
        tracks: &[("pattern", "Drums"), ("instrument", "Sub Bass"), ("sampler", "Chops"), ("audio", "Vocal")],
        sections: &["Intro", "Verse", "Hook", "Verse", "Outro"],
    },
    Template {
        id: "live_grid",
        name: "Live Grid",
        bpm: 120.0,
        tracks: &[("pattern", "Drums"), ("instrument", "Bass"), ("instrument", "Keys"), ("audio", "Loops")],
        sections: &[],
    },
    Template {
        id: "songwriter",
        name: "Songwriter",
        bpm: 100.0,
        tracks: &[("audio", "Vocal"), ("audio", "Guitar"), ("instrument", "Keys"), ("pattern", "Drums")],
        sections: &["Intro", "Verse", "Chorus", "Verse", "Chorus", "Outro"],
    },
];

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            noundo "project.new",
            "New from Template",
            [],
            None,
            "{template: empty|electronic|hiphop|live_grid|songwriter, name?, replace?: false} — a new project with that template's tracks, tempo and sections",
            always,
            new_project
        ),
        cmd!(query "session.backups", "List Backups", [], None, "{path?: else the open session's file} → {backups: [{path, saved_unix}]}, newest first; open one with session.open", always, backups),
    ]
}

/// The library patch a template's track starts with.
fn sound_of(track: &str) -> Option<&'static str> {
    match track {
        "Chord Bass" | "Bass" => Some("Saw Bass"),
        "Sub Bass" => Some("Round Sub"),
        "Lead" => Some("Bright Lead"),
        "Chord Pad" => Some("Chord Pad"),
        "Keys" => Some("Warm Pad"),
        _ => None,
    }
}

fn part(e: &mut Engine, id: &str, p: &Value) -> Result<Value> {
    let c = crate::find_command(id).ok_or_else(|| bad(ID, format!("`{id}` is missing")))?;
    (c.run)(e, p)
}

fn new_project(e: &mut Engine, p: &Value) -> Result<Value> {
    let wanted = str_param(p, "template").unwrap_or("empty");
    let t = TEMPLATES.iter().find(|t| t.id == wanted).ok_or_else(|| bad(ID, "no such template"))?;
    let mut new = json!({"template": "blank", "replace": p.get("replace").and_then(Value::as_bool).unwrap_or(false)});
    if let Some(name) = str_param(p, "name") {
        new["name"] = json!(name);
    }
    part(e, "session.new", &new)?;
    // Before the tracks: Smart snap and no overlaps, as the empty project the app opens with has.
    e.start_studio_session();
    part(e, "event.tempo", &json!({"bpm": t.bpm}))?;
    let mut first = None;
    for (kind, name) in t.tracks {
        let mut setup = json!({"kind": kind, "name": name});
        if let Some(patch) = sound_of(name) {
            setup["patch"] = json!(patch);
        }
        let made = part(e, "track.new_setup", &setup)?;
        first = first.or_else(|| made.get("tracks").and_then(|t| t.get(0)).and_then(Value::as_u64));
    }
    for name in t.sections {
        part(e, "arrangement.add", &json!({"name": name}))?;
    }
    // Work starts on the first track, not on the last one made.
    if let Some(first) = first {
        part(e, "edit.select", &json!({"tracks": [first]}))?;
    }
    Ok(json!({"template": t.id, "tracks": t.tracks.len()}))
}

fn backups(e: &mut Engine, p: &Value) -> Result<Value> {
    const ID: &str = "session.backups";
    let path = str_param(p, "path").map(str::to_string).or_else(|| e.path.clone()).ok_or_else(|| bad(ID, "the session has not been saved"))?;
    let found = crate::io::backups(&crate::io::session_file(&path))?;
    Ok(json!({"backups": found.into_iter().map(|(path, saved)| json!({"path": path, "saved_unix": saved})).collect::<Vec<_>>()}))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn every_template_makes_its_project_and_saving_twice_keeps_a_backup() {
        for t in &super::TEMPLATES {
            let mut e = crate::Engine::default();
            e.execute("project.new", &json!({"template": t.id})).unwrap();
            assert!(e.session().edit.flag(soundcraft_model::SNAP_SMART), "{}: snap is on", t.id);
            // A patch may add the effect track it sends to.
            let own = e.session().tracks.iter().filter(|t| t.kind != soundcraft_model::TrackKind::Aux).count();
            assert_eq!(own, t.tracks.len(), "{}", t.id);
            assert_eq!(e.session().edit.selected_tracks.first(), e.session().tracks.first().map(|t| &t.id), "{}", t.id);
            assert_eq!(super::super::arrangement::parts(e.session()).len(), t.sections.len(), "{}", t.id);
        }
        // A one-bar beat loops over the whole arrangement.
        let mut e = crate::Engine::default();
        e.execute("project.new", &json!({"template": "electronic"})).unwrap();
        let clip = e.session().tracks[0].clips()[0].id;
        e.execute("arrange.loop", &json!({"clips": [clip.0]})).unwrap();
        let bars = 6 * 8;
        assert_eq!(e.session().tracks[0].clips().len(), bars);
        let dir = std::env::temp_dir().join(format!("soundcraft-backup-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("Song.scraft");
        let mut e = crate::Engine::default();
        e.execute("project.new", &json!({"template": "songwriter"})).unwrap();
        e.execute("session.save_as", &json!({"path": file})).unwrap();
        e.execute("session.save", &json!({})).unwrap();
        let found = e.execute("session.backups", &json!({})).unwrap();
        let backup = found["backups"][0]["path"].as_str().unwrap().to_string();
        e.execute("session.open", &json!({"path": backup, "replace": true})).unwrap();
        assert!(e.session().track_by_name("Vocal").is_some());
        std::fs::remove_dir_all(dir).ok();
    }
}
