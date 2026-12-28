//! Track stacks. A summing stack is a routing folder: its members play into its bus and its fader works on the sum.
//! A folder stack keeps the members' outputs: its fader, mute and solo work on each of them, as a VCA's do.

use super::{bad, has_selection, str_param, tracks_required};
use crate::{CommandSpec, Engine, Result, cmd};
use serde_json::{Value, json};
use soundcraft_model::{Route, TrackId};

pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "track.stack",
            "New Track Stack",
            [],
            None,
            "{tracks?, kind?: summing|folder, name?} → {folder} — summing: the tracks play into the stack, whose fader works on their sum; folder: their outputs stay, and the stack's fader, mute and solo work on each",
            has_selection,
            stack
        ),
        cmd!(
            "track.unpack_stack",
            "Unpack Track Stack",
            [],
            None,
            "{tracks?} — the stacks among these tracks, or those they are in, give up their members and go",
            has_selection,
            unpack
        ),
    ]
}

fn stack(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "track.stack";
    let kind = str_param(p, "kind").unwrap_or("summing");
    if !["summing", "folder"].contains(&kind) {
        return Err(bad(CMD, "`kind` must be `summing` or `folder`"));
    }
    let tracks = tracks_required(e, CMD, p)?;
    let outputs: Vec<(TrackId, Route)> = tracks.iter().filter_map(|t| Some((*t, e.session().track(*t)?.mixer.output.clone()))).collect();
    let made = super::track::move_to_folder(e, p)?;
    let folder = made["folder"].as_u64().map(TrackId).ok_or_else(|| bad(CMD, "no stack was made"))?;
    if kind == "summing" {
        return Ok(json!({"folder": folder, "bus": made["bus"]}));
    }
    let s = e.session_mut();
    if let Some(bus) = made["bus"].as_u64() {
        s.busses.retain(|b| b.id.0 != bus);
    }
    for (id, output) in outputs {
        if let Some(t) = s.track_mut(id) {
            t.mixer.output = output;
        }
    }
    if let Some(f) = s.track_mut(folder) {
        f.mixer.input = Route::None;
    }
    crate::folders::sync_stack_faders(s);
    Ok(json!({"folder": folder}))
}

fn unpack(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "track.unpack_stack";
    let tracks = tracks_required(e, CMD, p)?;
    let s = e.session();
    let is_folder = |id: &TrackId| s.track(*id).is_some_and(|t| t.is_folder());
    let mut folders: Vec<TrackId> =
        tracks.iter().filter_map(|id| if is_folder(id) { Some(*id) } else { s.track(*id).and_then(|t| t.folder) }).collect();
    folders.sort_by_key(|id| id.0);
    folders.dedup();
    if folders.is_empty() {
        return Err(bad(CMD, "none of these tracks is in a stack"));
    }
    for t in &mut e.session_mut().tracks {
        if t.mixer.vca.is_some_and(|v| folders.iter().any(|f| f.0 == v)) {
            t.mixer.vca = None;
        }
    }
    super::track::delete(e, &json!({"tracks": folders}))?;
    Ok(json!({"unpacked": folders.len()}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use soundcraft_model::Session;

    fn output(s: &Session, name: &str) -> Route {
        s.track_by_name(name).unwrap().mixer.output.clone()
    }

    #[test]
    fn a_folder_stack_keeps_outputs_and_puts_members_under_its_fader_until_they_leave() {
        let mut e = crate::demo::demo_engine();
        let folder = TrackId(e.execute("track.stack", &json!({"tracks": ["Kick", "Snare"], "kind": "folder"})).unwrap()["folder"].as_u64().unwrap());
        let s = e.session();
        assert_eq!(output(s, "Kick"), Route::Main);
        assert_eq!(s.track_by_name("Kick").unwrap().mixer.vca, Some(folder.0));

        // Dragged out of the stack, a track leaves its fader.
        e.execute("track.remove_from_folder", &json!({"tracks": ["Kick"]})).unwrap();
        assert_eq!(e.session().track_by_name("Kick").unwrap().mixer.vca, None);

        e.execute("track.unpack_stack", &json!({"tracks": ["Snare"]})).unwrap();
        let s = e.session();
        assert!(s.track(folder).is_none());
        assert_eq!((s.track_by_name("Snare").unwrap().mixer.vca, s.track_by_name("Snare").unwrap().folder), (None, None));

        // A summing stack takes the outputs and gives them back.
        e.execute("track.stack", &json!({"tracks": ["Kick", "Snare"]})).unwrap();
        assert!(matches!(output(e.session(), "Kick"), Route::Bus(_)));
        e.execute("track.unpack_stack", &json!({"tracks": ["Kick"]})).unwrap();
        assert_eq!(output(e.session(), "Kick"), Route::Main);
    }
}
