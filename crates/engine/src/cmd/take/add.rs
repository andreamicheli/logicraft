//! `take.add`: a take folder of regions and files that are there already, for comping without recording.

use super::{describe, name_param};
use crate::cmd::{bad, flag_param, grid::aside, position_param, track_param};
use crate::takes;
use crate::{Engine, Result, edit, grid};
use serde_json::{Value, json};
use soundcraft_model::{Clip, ClipId, TrackId};
use soundcraft_time::Range;

const C: &str = "take.add";

pub(super) fn add(e: &mut Engine, p: &Value) -> Result<Value> {
    let items = p.get("takes").and_then(Value::as_array).filter(|all| !all.is_empty()).ok_or_else(|| bad(C, "`takes` must be a list"))?;
    if items.len() > takes::MAX_TAKES {
        return Err(bad(C, format!("a folder holds at most {} takes", takes::MAX_TAKES)));
    }
    let keep = flag_param(p, C, "keep")?;
    let mut track = track_param(e, C, p, "track")?;
    let mut at = position_param(e, C, p, "at")?;
    let mut clips = Vec::new();
    let mut moved: Vec<ClipId> = Vec::new();
    for item in items {
        let given = |key: &str| item.get(key).filter(|v| !v.is_null());
        let clip = match (given("clip"), given("path")) {
            (Some(id), None) => {
                let id = id.as_u64().map(ClipId).ok_or_else(|| bad(C, "`clip` must be a region's id or name"))?;
                let (of, clip) = region(e, id)?;
                if !keep && (clip.edit_locked || clip.time_locked) {
                    return Err(bad(C, format!("`{}` is locked: give `keep` to leave it where it is", clip.name)));
                }
                track.get_or_insert(of);
                at.get_or_insert(clip.start);
                moved.push(id);
                clip
            }
            (None, Some(path)) => {
                let file = json!({"path": path, "new_track": true, "at": 0, "conform": false});
                aside(e, |e, _| crate::cmd::loops::insert(e, &file), None, "")?
            }
            _ => return Err(bad(C, "each take is a `clip` or a `path`")),
        };
        clips.push(clip);
    }
    let track = track.ok_or_else(|| bad(C, "`track` required, as no take is a region"))?;
    let start = at.unwrap_or(0).max(0);
    if !keep {
        edit::remove_clips(e.session_mut(), &moved, false);
    }
    // Regions of as many bars can be a sample apart, by where they were: no take is to stick out by that.
    let longest = clips.iter().map(|c| c.range().len()).max().unwrap_or(0);
    let even = clips.iter().map(|c| c.range().len()).filter(|n| longest - n <= 2).min().unwrap_or(longest);
    let mut length = 0;
    let mut added = Vec::new();
    for mut clip in clips {
        if let Some(why) = grid::refusal(e.session(), &clip, track) {
            return Err(bad(C, why));
        }
        grid::renew(e.session_mut(), &mut clip);
        clip.start = start;
        if clip.range().len() > even {
            clip.trim_end_to(start.saturating_add(even));
        }
        length = length.max(clip.range().len());
        added.push(vec![clip]);
    }
    if e.session().track(track).is_some_and(|t| t.clips().iter().any(|c| c.range().overlaps(&Range::new(start, start + length)) && c.edit_locked)) {
        return Err(bad(C, "a locked region is in the way"));
    }
    takes::record_takes(e.session_mut(), track, &added)
        .map_err(|why| bad(C, why))?
        .ok_or_else(|| bad(C, "a take folder takes two takes or more, or one over a region"))?;
    let within = |e: &Engine| takes::instances(e.session(), track).into_iter().find(|i| i.range.contains(start));
    let inst = within(e).ok_or_else(|| bad(C, "the takes are too short"))?;
    name(e, &inst, items)?;
    let inst = within(e).ok_or_else(|| bad(C, "the takes are too short"))?;
    e.session_mut().edit.selected_clips.clone_from(&inst.parts);
    describe(e, &inst).ok_or_else(|| bad(C, "the take folder's data is missing"))
}

/// The region `id`, which is in no take folder and no cell of the Clip Grid.
fn region(e: &Engine, id: ClipId) -> Result<(TrackId, Clip)> {
    let s = e.session();
    let found = s.tracks.iter().find_map(|t| Some((t.id, t.clips().iter().find(|c| c.id == id)?.clone())));
    let (track, clip) = found.ok_or_else(|| bad(C, format!("no region {}", id.0)))?;
    if takes::tag(&clip).is_some() {
        return Err(bad(C, format!("`{}` is in a take folder already", clip.name)));
    }
    Ok((track, clip))
}

/// The new takes, the last of the folder, get the names given with them.
fn name(e: &mut Engine, inst: &takes::Instance, items: &[Value]) -> Result<()> {
    let Some(mut folder) = takes::folder(e.session(), inst.folder) else { return Ok(()) };
    let first = folder.takes.len().saturating_sub(items.len());
    for (take, item) in folder.takes.iter_mut().skip(first).zip(items) {
        if item.get("name").is_some_and(|n| !n.is_null()) {
            take.name = name_param(C, item, "name")?.to_owned();
        }
    }
    takes::store(e.session_mut(), inst.folder, &folder).map_err(|why| bad(C, why))
}
