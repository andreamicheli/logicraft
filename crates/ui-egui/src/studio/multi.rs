//! Several selected strips edited together: a move of the fader, or a click on Mute or Solo, on one of them does the
//! same to the others, and so does a change of its pan, inserts or sends. Faders, pans and send levels keep the
//! distance between them.

use crate::SoundApp;
use serde_json::{Value, json};
use soundcraft_model::{Insert, Route, SendSlot, Session, Track, TrackId};
use std::sync::Arc;

/// The other selected tracks, when `id` is one of several selected; those its group moves anyway are left out.
fn others(app: &SoundApp, id: TrackId) -> Vec<u64> {
    let s = app.engine.session();
    if !s.edit.selected_tracks.contains(&id) {
        return Vec::new();
    }
    let group = soundcraft_engine::cmd::group_members(s, id, None);
    s.edit.selected_tracks.iter().filter(|t| **t != id && !group.contains(t)).map(|t| t.0).collect()
}

/// The strip's fader dragged from `db` to `next`.
pub(super) fn fader(app: &mut SoundApp, id: TrackId, db: f32, next: f32) {
    crate::mix_window::move_track_fader(app, id, db, next);
    let tracks = others(app, id);
    if !tracks.is_empty() && next != db {
        let params = json!({"tracks": tracks, "delta_db": next - db});
        if let Err(e) = app.engine.execute_merged("mix.volume", &params, &format!("fader:{}", id.0)) {
            app.ui.say(e.to_string());
        }
    }
}

/// A click on the strip's Mute or Solo (`command`, which is on when `on`): with other strips selected and no key held,
/// all of them follow it. Returns whether it did.
pub(super) fn toggle(app: &mut SoundApp, id: TrackId, command: &str, on: bool, modifiers: egui::Modifiers) -> bool {
    let mut tracks = others(app, id);
    if tracks.is_empty() || modifiers.any() {
        return false;
    }
    tracks.push(id.0);
    if let Err(e) = app.run(command, json!({"tracks": tracks, "value": !on})) {
        app.ui.say(e);
    }
    true
}

/// Runs `edit`, which may change the strip of `id`, and does what it changed to the other selected strips.
pub(crate) fn mirrored<T>(app: &mut SoundApp, id: TrackId, edit: impl FnOnce(&mut SoundApp) -> T) -> T {
    let before = (crate::studio::on(app) && !others(app, id).is_empty()).then(|| app.engine.session_arc());
    let done = edit(app);
    if let Some(before) = before {
        follow(app, &before, id);
    }
    done
}

/// Does to the other selected strips what was done to the pan, inserts and sends of `id` since `before`.
pub(crate) fn follow(app: &mut SoundApp, before: &Arc<Session>, id: TrackId) {
    let after = app.engine.session_arc();
    if Arc::ptr_eq(before, &after) {
        return;
    }
    let tracks = others(app, id);
    let (Some(old), Some(new)) = (before.track(id), after.track(id)) else { return };
    let edits: Vec<(&str, Value)> = tracks
        .iter()
        .filter_map(|t| after.track(TrackId(*t)))
        .flat_map(|other| pan_edits(old, new, other).into_iter().chain(insert_edits(old, new, other)).chain(send_edits(&after, old, new, other)))
        .collect();
    if edits.is_empty() {
        return;
    }
    // A drag's ticks share its key, so they stay one undo step; after a click the others' edits join the click's.
    let held = app.engine.merge_key().map(str::to_owned);
    let steps = app.engine.undo_steps();
    for (command, params) in edits {
        if let Err(e) = app.engine.execute_merged(command, &params, held.as_deref().unwrap_or("selected strips")) {
            app.ui.say(e.to_string());
        }
    }
    if held.is_none() {
        app.engine.end_merge();
        app.engine.join_undo_steps(app.engine.undo_steps().saturating_sub(steps));
    }
}

fn pan_edits(old: &Track, new: &Track, other: &Track) -> Vec<(&'static str, Value)> {
    let moved = old.mixer.pan.iter().zip(&new.mixer.pan).zip(&other.mixer.pan).enumerate();
    moved
        .filter(|(_, ((a, b), _))| a != b)
        .map(|(i, ((a, b), at))| ("mix.pan", json!({"track": other.id.0, "index": i, "pan": (at + b - a).clamp(-1.0, 1.0)})))
        .collect()
}

/// A plug-in dragged from one slot to another of the same strip: the slots it left and reached, and whether it stayed
/// in the first (a copy).
fn moved_slot(old: &Track, new: &Track) -> Option<(usize, usize, bool)> {
    let (was, is) = (&old.mixer.inserts, &new.mixer.inserts);
    was.iter().zip(is).enumerate().find_map(|(to, (before, after))| {
        let plugin = after.as_ref().filter(|_| before != after)?;
        let from = was.iter().enumerate().position(|(i, x)| i != to && x.as_ref() == Some(plugin))?;
        match is.get(from)? {
            None => Some((from, to, false)),
            kept => (kept.as_ref() == Some(plugin)).then_some((from, to, true)),
        }
    })
}

fn insert_edits(old: &Track, new: &Track, other: &Track) -> Vec<(&'static str, Value)> {
    let t = other.id.0;
    let instrument = param_edits(old.instrument.as_ref(), new.instrument.as_ref(), other.instrument.as_ref(), t, json!("instrument"));
    let holds = |slot: usize, plugin: &str| other.mixer.inserts.get(slot).and_then(Option::as_ref).is_some_and(|x| x.plugin == plugin);
    if let Some((from, to, copy)) = moved_slot(old, new) {
        // The others move their own, with their own settings.
        let same = new.mixer.inserts.get(to).and_then(Option::as_ref).is_some_and(|x| holds(from, &x.plugin));
        let params = json!({"track": t, "slot": from, "to_track": t, "to_slot": to, "copy": copy});
        return if same { vec![("mix.insert_transfer", params)] } else { Vec::new() };
    }
    let slots = old.mixer.inserts.iter().zip(&new.mixer.inserts).enumerate();
    slots
        .flat_map(|(slot, (a, b))| match (a, b) {
            (Some(a), None) if holds(slot, &a.plugin) => vec![("mix.insert_remove", json!({"track": t, "slot": slot}))],
            (Some(a), Some(b)) if a.plugin == b.plugin => {
                let theirs = other.mixer.inserts.get(slot).and_then(Option::as_ref);
                let mut edits = param_edits(Some(a), Some(b), theirs, t, json!(slot));
                if a.bypass != b.bypass && holds(slot, &b.plugin) {
                    edits.push(("mix.insert_bypass", json!({"tracks": [t], "slots": [slot], "value": b.bypass})));
                }
                edits
            }
            (_, Some(b)) => vec![("mix.insert", json!({"tracks": [t], "slot": slot, "plugin": b.plugin, "params": b.params}))],
            _ => Vec::new(),
        })
        .chain(instrument)
        .collect()
}

/// The parameters turned from `a` to `b`, set on `theirs` when that is the same plug-in.
fn param_edits(a: Option<&Insert>, b: Option<&Insert>, theirs: Option<&Insert>, track: u64, slot: Value) -> Vec<(&'static str, Value)> {
    let (Some(a), Some(b), Some(theirs)) = (a, b, theirs) else { return Vec::new() };
    if a.plugin != b.plugin || theirs.plugin != b.plugin {
        return Vec::new();
    }
    let turned: serde_json::Map<String, Value> =
        b.params.iter().filter(|(id, v)| a.params.get(*id) != Some(*v)).map(|(id, v)| (id.clone(), json!(v))).collect();
    if turned.is_empty() {
        return Vec::new();
    }
    vec![("mix.insert_params", json!({"track": track, "slot": slot, "params": turned, "preset": b.preset}))]
}

/// The `bus` or `output` of `mix.send` that names where `send` goes.
fn target(send: &SendSlot, s: &Session) -> Option<(&'static str, String)> {
    match &send.target {
        Route::Bus(bus) => Some(("bus", s.bus(*bus)?.name.clone())),
        Route::Hardware(path) => Some(("output", path.clone())),
        Route::Main => Some(("output", "main".to_owned())),
        Route::None | Route::Instrument { .. } => None,
    }
}

fn send_edits(s: &Session, old: &Track, new: &Track, other: &Track) -> Vec<(&'static str, Value)> {
    let slots = old.mixer.sends.iter().zip(&new.mixer.sends).enumerate();
    let emptied = slots.clone().any(|(_, (a, b))| a.is_some() && b.is_none());
    let filled = slots.clone().any(|(_, (a, b))| a.is_none() && b.is_some());
    if emptied && filled {
        return Vec::new();
    }
    let t = other.id.0;
    slots
        .filter_map(|(slot, (a, b))| {
            let theirs = other.mixer.sends.get(slot)?.as_ref();
            match (a, b) {
                (Some(a), None) => theirs.filter(|x| x.target == a.target).map(|_| ("mix.send_remove", json!({"track": t, "slot": slot}))),
                (Some(a), Some(b)) if a.target == b.target => {
                    let x = theirs.filter(|x| x.target == b.target)?;
                    let mut p = json!({"track": t, "slot": slot});
                    if a.level_db != b.level_db {
                        // A send that was silent has no distance to keep.
                        let db = if a.level_db <= -144.0 { b.level_db } else { x.level_db + b.level_db - a.level_db };
                        p["db"] = json!(db.clamp(-144.0, 12.0));
                    }
                    if a.pan != b.pan {
                        p["pan"] = json!((x.pan + b.pan - a.pan).clamp(-1.0, 1.0));
                    }
                    if a.mute != b.mute {
                        p["mute"] = json!(b.mute);
                    }
                    if a.pre_fader != b.pre_fader {
                        p["pre_fader"] = json!(b.pre_fader);
                    }
                    p.as_object().is_some_and(|o| o.len() > 2).then_some(("mix.send_level", p))
                }
                (_, Some(b)) => {
                    let (key, name) = target(b, s)?;
                    let mut p = json!({"track": t, "slot": slot, "level_db": b.level_db, "pre_fader": b.pre_fader});
                    p[key] = json!(name);
                    Some(("mix.send", p))
                }
                _ => None,
            }
        })
        .collect()
}
