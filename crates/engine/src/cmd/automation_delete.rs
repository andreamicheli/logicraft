//! Deleting whole automation lanes: those a track shows, or all it has.

use super::{CommandSpec, bad, has_selection, tracks_required};
use crate::{Engine, Result, arrange, cmd};
use serde_json::{Value, json};
use soundcraft_model::{AutoParam, Session, Track, TrackId, TrackKind, parse_auto_param};
use std::collections::BTreeMap;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "automation.delete_visible",
            "Delete Visible Automation of the Selected Tracks",
            [],
            None,
            "{tracks?} — every point of the automation lanes the tracks show, the extra lanes under them included → {removed, lanes}",
            has_selection,
            |e, p| {
                let tracks = tracks_required(e, "automation.delete_visible", p)?;
                delete(e, "automation.delete_visible", &tracks, true)
            }
        ),
        cmd!(
            "automation.delete_lanes",
            "Delete All Automation of the Selected Tracks",
            [],
            None,
            "{tracks?} — every point of all their automation, shown or not → {removed, lanes}",
            has_selection,
            |e, p| {
                let tracks = tracks_required(e, "automation.delete_lanes", p)?;
                delete(e, "automation.delete_lanes", &tracks, false)
            }
        ),
        cmd!(
            "automation.delete_visible_everywhere",
            "Delete Visible Automation of All Tracks",
            [],
            None,
            "{} — as automation.delete_visible, on every track → {removed, lanes}",
            has_automation,
            |e, _| delete(e, "automation.delete_visible_everywhere", &every(e), true)
        ),
        cmd!(
            "automation.delete_everywhere",
            "Delete All Automation of All Tracks",
            [],
            None,
            "{} — as automation.delete_lanes, on every track → {removed, lanes}",
            has_automation,
            |e, _| delete(e, "automation.delete_everywhere", &every(e), false)
        ),
    ]
}

fn has_automation(e: &Engine) -> std::result::Result<(), String> {
    let any = e.session().tracks.iter().any(|t| t.automation.iter().any(|l| !l.points.is_empty()));
    any.then_some(()).ok_or_else(|| "no track has automation".into())
}

fn every(e: &Engine) -> Vec<TrackId> {
    e.session().tracks.iter().map(|t| t.id).collect()
}

/// The parameters whose lines `track` shows: its view's, or volume where nothing else is ever shown, and the extra lanes.
fn visible(s: &Session, track: &Track) -> Vec<AutoParam> {
    let Some(main) = parse_auto_param(&track.view) else {
        return if matches!(track.kind, TrackKind::Master | TrackKind::Aux | TrackKind::Vca) { vec![AutoParam::Volume] } else { Vec::new() };
    };
    std::iter::once(main).chain(arrange::open_lanes(s, track.id).iter().filter_map(|id| parse_auto_param(id))).collect()
}

fn delete(e: &mut Engine, id: &str, tracks: &[TrackId], only_visible: bool) -> Result<Value> {
    let s = e.session();
    let mut gone: BTreeMap<TrackId, Vec<AutoParam>> = BTreeMap::new();
    let (mut removed, mut lanes) = (0, 0);
    for t in tracks.iter().filter_map(|t| s.track(*t)) {
        let shown = visible(s, t);
        for l in t.automation.iter().filter(|l| !l.points.is_empty() && (!only_visible || shown.contains(&l.param))) {
            removed += l.points.len();
            lanes += 1;
            gone.entry(t.id).or_default().push(l.param.clone());
        }
    }
    if gone.is_empty() {
        return Err(bad(id, if only_visible { "the tracks show no automation" } else { "the tracks have no automation" }));
    }
    let s = e.session_mut();
    for (track, params) in gone {
        if let Some(t) = s.track_mut(track) {
            t.automation.retain(|l| !params.contains(&l.param));
        }
    }
    Ok(json!({"removed": removed, "lanes": lanes}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use soundcraft_model::ChannelFormat;

    #[test]
    fn deleting_the_visible_automation_leaves_the_rest_and_all_takes_it() {
        let mut e = Engine::default();
        let mut add = |name| e.session_mut().add_track(TrackKind::Audio, ChannelFormat::Mono, Some(name)).0;
        let (a, b) = (add("A"), add("B"));
        for t in [a, b] {
            for param in ["volume", "pan", "mute"] {
                e.execute("automation.set_point", &json!({"track": t, "param": param, "at": 10, "value": 0.0})).unwrap();
            }
        }
        e.execute("track.view", &json!({"track": a, "view": "volume"})).unwrap();
        e.execute("arrange.automation_lane", &json!({"track": a, "param": "pan", "open": true})).unwrap();
        let left = |e: &Engine, t| e.session().track(TrackId(t)).unwrap().automation.iter().map(|l| l.param.clone()).collect::<Vec<_>>();
        assert!(e.execute("automation.delete_visible", &json!({"tracks": [b]})).is_err(), "B shows its regions");
        e.execute("automation.delete_visible_everywhere", &json!({})).unwrap();
        assert_eq!((left(&e, a), left(&e, b).len()), (vec![AutoParam::Mute], 3));
        e.execute("automation.delete_everywhere", &json!({})).unwrap();
        assert!(left(&e, a).is_empty() && left(&e, b).is_empty());
        e.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(left(&e, b).len(), 3, "in one step");
    }
}
