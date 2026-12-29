//! `region.bounce_in_place`, `track.bounce_in_place` and `loops.export_selection`.

use serde_json::{Value, json};
use soundcraft_model::{ClipId, TrackId};

use super::{bad, clip_ids_param, has_selection, str_param, tracks_required};
use crate::io::bounce::{How, SourceAfter, export_loop, in_place};
use crate::{CommandSpec, Engine, Result, cmd};

const MAX_TAIL_SECONDS: f64 = 30.0;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "region.bounce_in_place",
            "Bounce Regions in Place",
            [],
            None,
            "{clips?: else the selected, destination?: new_track|same_track (audio tracks, with source delete), source?: leave|mute|delete (default mute), effects?: true, tail?: seconds 0..30 (default 0)} → {tracks}",
            has_selection,
            regions
        ),
        cmd!(
            "track.bounce_in_place",
            "Bounce Tracks in Place",
            [],
            None,
            "{tracks?, source?: leave|mute|delete (default mute), effects?: true, tail?: seconds 0..30 (default 2)} → {tracks}",
            has_selection,
            tracks
        ),
        cmd!(
            noundo "loops.export_selection",
            "Export Selection as Loop",
            [],
            None,
            "{dir: the folder of the loop (added to the library), name?, tags?: [words, as the library reads them from the name], clips?: else the selected, effects?: true} → {path} — a WAV over whole bars, named with the tempo and tags",
            has_selection,
            export
        ),
    ]
}

fn how(e: &Engine, p: &Value, id: &str, tail: f64) -> Result<How> {
    let after = match str_param(p, "source").unwrap_or("mute") {
        "leave" => SourceAfter::Leave,
        "mute" => SourceAfter::Mute,
        "delete" => SourceAfter::Delete,
        _ => return Err(bad(id, "`source` must be leave, mute or delete")),
    };
    let tail = match p.get("tail") {
        None | Some(Value::Null) => tail,
        Some(v) => v.as_f64().filter(|t| (0.0..=MAX_TAIL_SECONDS).contains(t)).ok_or_else(|| bad(id, "`tail` must be 0 to 30 seconds"))?,
    };
    let effects = p.get("effects").and_then(Value::as_bool).unwrap_or(true);
    Ok(How { effects, tail: e.session().sample_rate.samples(tail), same_track: false, after })
}

fn chosen(e: &Engine, p: &Value, id: &str) -> Result<Vec<ClipId>> {
    let ids: Vec<ClipId> = clip_ids_param(e, p).into_iter().filter(|c| e.session().find_clip(*c).is_some()).collect();
    if ids.is_empty() {
        return Err(bad(id, "select the regions first"));
    }
    Ok(ids)
}

fn regions(e: &mut Engine, p: &Value) -> Result<Value> {
    const ID: &str = "region.bounce_in_place";
    let mut how = how(e, p, ID, 0.0)?;
    how.same_track = match str_param(p, "destination").unwrap_or("new_track") {
        "new_track" => false,
        "same_track" => true,
        _ => return Err(bad(ID, "`destination` must be new_track or same_track")),
    };
    let ids = chosen(e, p, ID)?;
    let mut by_track: Vec<(TrackId, Vec<ClipId>)> = Vec::new();
    for id in ids {
        let Some((t, _)) = e.session().find_clip(id) else { continue };
        match by_track.iter_mut().find(|(track, _)| *track == t) {
            Some((_, clips)) => clips.push(id),
            None => by_track.push((t, vec![id])),
        }
    }
    let mut made = Vec::new();
    for (t, clips) in by_track {
        made.push(in_place(e, ID, t, &clips, how)?.0);
    }
    Ok(json!({"tracks": made}))
}

fn tracks(e: &mut Engine, p: &Value) -> Result<Value> {
    const ID: &str = "track.bounce_in_place";
    let how = how(e, p, ID, 2.0)?;
    let mut made = Vec::new();
    for t in tracks_required(e, ID, p)? {
        let clips: Vec<ClipId> = e.session().track(t).map_or(&[][..], |t| t.clips()).iter().filter(|c| !c.muted).map(|c| c.id).collect();
        if clips.is_empty() {
            continue;
        }
        // The source is the whole track here: muted or removed as a track.
        made.push(in_place(e, ID, t, &clips, How { after: SourceAfter::Leave, ..how })?.0);
        match how.after {
            SourceAfter::Leave => {}
            SourceAfter::Mute => {
                if let Some(tr) = e.session_mut().track_mut(t) {
                    tr.mixer.mute = true;
                }
            }
            SourceAfter::Delete => {
                let delete = crate::find_command("track.delete").ok_or_else(|| bad(ID, "`track.delete` is missing"))?;
                (delete.run)(e, &json!({"tracks": [t.0]}))?;
            }
        }
    }
    if made.is_empty() {
        return Err(bad(ID, "there is nothing to bounce"));
    }
    Ok(json!({"tracks": made}))
}

fn export(e: &mut Engine, p: &Value) -> Result<Value> {
    const ID: &str = "loops.export_selection";
    let dir = str_param(p, "dir").filter(|d| !d.is_empty()).ok_or_else(|| bad(ID, "`dir` required: the folder to keep the loop in"))?.to_string();
    let clips = chosen(e, p, ID)?;
    let first = clips.first().and_then(|c| e.session().find_clip(*c)).map(|(_, c)| c.name.clone()).unwrap_or_default();
    let name = str_param(p, "name").map(str::trim).filter(|n| !n.is_empty()).map_or(first, str::to_string);
    let tags: Vec<String> = p.get("tags").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
    let effects = p.get("effects").and_then(Value::as_bool).unwrap_or(true);
    let path = export_loop(e, ID, &clips, &dir, &name, &tags, effects)?;
    // The folder joins the library and is indexed, so the loop shows in the browser.
    for (command, params) in [("loops.folders_add", json!({"path": dir})), ("loops.scan", json!({}))] {
        let c = crate::find_command(command).ok_or_else(|| bad(ID, format!("`{command}` is missing")))?;
        (c.run)(e, &params)?;
    }
    Ok(json!({"path": path}))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn a_bounce_makes_an_audio_region_and_treats_its_source_as_asked() {
        let mut e = crate::demo::demo_engine();
        let keys = e.session().track_by_name("Keys").unwrap().id;
        let clip = e.session().track(keys).unwrap().clips()[0].clone();
        let r = e.execute("region.bounce_in_place", &json!({"clips": [clip.id.0], "source": "mute"})).unwrap();
        let made = soundcraft_model::TrackId(r["tracks"][0].as_u64().unwrap());
        let t = e.session().track(made).unwrap();
        assert_eq!((t.clips()[0].start, t.clips()[0].length), (clip.start, clip.length));
        assert!(t.instrument.is_none());
        assert!(e.session().find_clip(clip.id).unwrap().1.muted);
        assert!(e.undo());
        assert!(e.session().track(made).is_none() && !e.session().find_clip(clip.id).unwrap().1.muted);

        let n = e.session().tracks.len();
        e.execute("track.bounce_in_place", &json!({"tracks": [keys.0], "source": "delete", "effects": false, "tail": 1.0})).unwrap();
        assert_eq!(e.session().tracks.len(), n, "one made, one deleted");
        assert!(e.session().track(keys).is_none());
        assert!(e.execute("region.bounce_in_place", &json!({"source": "leave", "destination": "same_track"})).is_err());
    }

    #[test]
    fn the_selection_exports_as_a_loop_the_library_indexes() {
        let mut e = crate::demo::demo_engine();
        let kick = e.session().track_by_name("Kick").unwrap().id;
        let clip = e.session().track(kick).unwrap().clips()[0].id;
        let dir = std::env::temp_dir().join(format!("soundcraft-loop-{}", std::process::id()));
        let r = e.execute("loops.export_selection", &json!({"clips": [clip.0], "dir": dir, "name": "Thump", "tags": ["drums", "dark"]})).unwrap();
        let path = r["path"].as_str().unwrap().to_string();
        assert!(path.ends_with("Thump 104bpm drums dark.wav"), "{path}");
        let found = e.execute("loops.search", &json!({"text": "Thump"})).unwrap();
        assert_eq!((found["total"].as_u64(), found["items"][0]["tempo"].as_f64()), (Some(1), Some(104.0)));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_loop_of_one_bar_is_one_bar_long() {
        // At 124 BPM a bar is not a whole number of samples.
        let mut e = crate::Engine::default();
        e.execute("project.new", &json!({"template": "electronic"})).unwrap();
        let (track, clip) = (e.session().tracks[0].id, e.session().tracks[0].clips()[0].id);
        e.execute("edit.select", &json!({"tracks": [track.0], "clips": [clip.0]})).unwrap();
        let dir = std::env::temp_dir().join(format!("soundcraft-one-bar-{}", std::process::id()));
        e.execute("loops.export_selection", &json!({"dir": dir, "name": "One"})).unwrap();
        let found = e.execute("loops.search", &json!({"text": "One 124"})).unwrap();
        assert_eq!(found["items"][0]["beats"].as_f64(), Some(4.0), "{found}");
        std::fs::remove_dir_all(dir).ok();
    }
}
