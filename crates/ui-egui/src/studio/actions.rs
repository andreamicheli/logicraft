//! What the Studio layout's keys and menus do beside the engine's own commands: `studio.*` commands that act on the
//! selection, and [`ACTIONS`], commands that are another one with its choice made, so that a key can be given to each.

use super::cycle;
use crate::SoundApp;
use serde_json::{Value, json};
use soundcraft_model::{ClipId, Session, Track, TrackId, TrackKind};

/// Commands that run another one with its parameters: id, command, parameters as JSON. Their labels are in
/// [`crate::menus::UI_COMMANDS`].
pub(crate) const ACTIONS: &[(&str, &str, &str)] = &[
    // Panes.
    ("studio.library", "studio.toggle_pane", r#"{"pane": "library"}"#),
    ("studio.inspector", "studio.toggle_pane", r#"{"pane": "inspector"}"#),
    ("studio.toolbar", "studio.toggle_pane", r#"{"pane": "toolbar"}"#),
    ("studio.quick_controls", "studio.toggle_pane", r#"{"pane": "quick_controls"}"#),
    ("studio.mixer", "studio.toggle_pane", r#"{"pane": "mixer"}"#),
    ("studio.editors", "studio.toggle_pane", r#"{"pane": "editors"}"#),
    ("studio.piano_roll", "studio.editor", r#"{"view": "piano_roll"}"#),
    ("studio.step_sequencer", "studio.editor", r#"{"view": "step_grid"}"#),
    ("studio.loop_browser", "studio.toggle_pane", r#"{"pane": "loop_browser"}"#),
    ("studio.file_browser", "studio.toggle_pane", r#"{"pane": "file_browser"}"#),
    ("studio.list_editors", "studio.toggle_pane", r#"{"pane": "list_editors"}"#),
    ("studio.notes", "studio.toggle_pane", r#"{"pane": "notes"}"#),
    ("studio.global_tracks", "studio.toggle_pane", r#"{"pane": "global_tracks"}"#),
    // Playhead and cycle.
    ("studio.bar_back", "studio.step", r#"{"bars": -1}"#),
    ("studio.bar_forward", "studio.step", r#"{"bars": 1}"#),
    ("studio.bars_back", "studio.step", r#"{"bars": -8}"#),
    ("studio.bars_forward", "studio.step", r#"{"bars": 8}"#),
    ("studio.cycle_back", "studio.cycle_move", r#"{"by": -1}"#),
    ("studio.cycle_forward", "studio.cycle_move", r#"{"by": 1}"#),
    // Tools.
    ("studio.tool_pointer", "studio.tool", r#"{"tool": "pointer"}"#),
    ("studio.tool_pencil", "studio.tool", r#"{"tool": "pencil"}"#),
    ("studio.tool_eraser", "studio.tool", r#"{"tool": "eraser"}"#),
    ("studio.tool_text", "studio.tool", r#"{"tool": "text"}"#),
    ("studio.tool_scissors", "studio.tool", r#"{"tool": "scissors"}"#),
    ("studio.tool_glue", "studio.tool", r#"{"tool": "glue"}"#),
    ("studio.tool_mute", "studio.tool", r#"{"tool": "mute"}"#),
    ("studio.tool_zoom", "studio.tool", r#"{"tool": "zoom"}"#),
    ("studio.tool_fade", "studio.tool", r#"{"tool": "fade"}"#),
    ("studio.tool_automation_curve", "studio.tool", r#"{"tool": "automation_curve"}"#),
    ("studio.tool_marquee", "studio.tool", r#"{"tool": "marquee"}"#),
    ("studio.tool_gain", "studio.tool", r#"{"tool": "gain"}"#),
    // Selecting.
    ("studio.next_region", "arrange.select", r#"{"what": "next"}"#),
    ("studio.previous_region", "arrange.select", r#"{"what": "previous"}"#),
    ("studio.add_next_region", "arrange.select", r#"{"what": "next", "add": true}"#),
    ("studio.add_previous_region", "arrange.select", r#"{"what": "previous", "add": true}"#),
    ("studio.track_above", "studio.select_track", r#"{"by": -1}"#),
    ("studio.track_below", "studio.select_track", r#"{"by": 1}"#),
    ("studio.select_following", "arrange.select", r#"{"what": "following"}"#),
    ("studio.select_following_on_track", "arrange.select", r#"{"what": "following_on_track"}"#),
    ("studio.select_in_cycle", "arrange.select", r#"{"what": "in_cycle"}"#),
    ("studio.select_muted", "arrange.select", r#"{"what": "muted"}"#),
    ("studio.select_overlapped", "arrange.select", r#"{"what": "overlapped"}"#),
    ("studio.select_empty", "arrange.select", r#"{"what": "empty"}"#),
    ("studio.select_same_colour", "arrange.select", r#"{"what": "same_colour"}"#),
    ("studio.select_invert", "arrange.select", r#"{"what": "invert"}"#),
    // Regions.
    ("studio.nudge_left", "arrange.nudge", r#"{"direction": -1, "step": "division"}"#),
    ("studio.nudge_right", "arrange.nudge", r#"{"direction": 1, "step": "division"}"#),
    ("studio.nudge_beat_left", "arrange.nudge", r#"{"direction": -1, "step": "beat"}"#),
    ("studio.nudge_beat_right", "arrange.nudge", r#"{"direction": 1, "step": "beat"}"#),
    ("studio.nudge_bar_left", "arrange.nudge", r#"{"direction": -1, "step": "bar"}"#),
    ("studio.nudge_bar_right", "arrange.nudge", r#"{"direction": 1, "step": "bar"}"#),
    ("studio.shorten", "studio.nudge_length", r#"{"direction": -1}"#),
    ("studio.lengthen", "studio.nudge_length", r#"{"direction": 1}"#),
    ("studio.transpose_up", "event.transpose", r#"{"semitones": 1}"#),
    ("studio.transpose_down", "event.transpose", r#"{"semitones": -1}"#),
    ("studio.transpose_octave_up", "event.transpose", r#"{"semitones": 12}"#),
    ("studio.transpose_octave_down", "event.transpose", r#"{"semitones": -12}"#),
    ("studio.repeat", "edit.repeat", r#"{"count": 1}"#),
    ("studio.start_to_playhead", "region.set_edge", r#"{"edge": "start"}"#),
    ("studio.end_to_playhead", "region.set_edge", r#"{"edge": "end"}"#),
    // Tracks.
    ("studio.tracks_taller", "studio.tracks_step", r#"{"by": 1}"#),
    ("studio.tracks_lower", "studio.tracks_step", r#"{"by": -1}"#),
    ("studio.waveforms_taller", "view.waveform_zoom", r#"{"factor": 2}"#),
    ("studio.waveforms_lower", "view.waveform_zoom", r#"{"factor": 0.5}"#),
    ("studio.new_audio_track", "studio.new_track", r#"{"kind": "audio"}"#),
    ("studio.new_instrument_track", "studio.new_track", r#"{"kind": "instrument"}"#),
    ("studio.new_midi_track", "studio.new_track", r#"{"kind": "midi"}"#),
    ("studio.duplicate_track", "studio.copy_track", r#"{"content": false}"#),
    ("studio.duplicate_track_content", "studio.copy_track", r#"{"content": true}"#),
];

/// The command and parameters an action stands for.
pub(crate) fn action(id: &str) -> Option<(&'static str, Value)> {
    ACTIONS.iter().find(|a| a.0 == id).map(|a| (a.1, serde_json::from_str(a.2).unwrap_or_default()))
}

pub(super) fn params_doc(id: &str) -> Option<&'static str> {
    Some(match id {
        "studio.cycle_move" => "{by: whole number} — moves the cycle range by that many times its own length. Reply as studio.cycle",
        "studio.select_track" => {
            "{track?: id, by?: whole number} — selects a track, or the one that many rows below (negative: above) the selected one, with its regions (those the cycle touches while it is on). Reply: {track}"
        }
        "studio.nudge_length" => "{direction: 1|-1} — makes the selected regions longer or shorter by a step of the grid",
        "studio.zoom_fit" => "{} — fits what is selected, or everything, into the window; run again it goes back to the zoom before",
        "studio.tracks_step" => "{by: whole number} — makes every track shown taller or lower by that many steps",
        "studio.new_track" => {
            "{kind?: \"audio\"|\"instrument\"|\"midi\"} — a new empty track below the selected one, selected; of its kind without `kind`"
        }
        "studio.copy_track" => "{content?: bool} — a track set up like the selected one below it, with its regions and automation when `content`",
        "studio.delete_unused_tracks" => "{} — deletes the audio, MIDI and instrument tracks without a region. Reply: {deleted}",
        "studio.rename_track" => "{} — opens the name of the selected track for typing",
        "studio.snap" => "{value?: bool} — edits snap to the grid, or not; toggles without `value`",
        _ if ACTIONS.iter().any(|a| a.0 == id) => "{}",
        _ => return None,
    })
}

pub(super) fn run(app: &mut SoundApp, id: &str, p: &Value) -> Option<Result<Value, String>> {
    Some(match id {
        "studio.cycle_move" => whole(p, "by").and_then(|by| cycle_move(app, by)),
        "studio.select_track" => select_track(app, p),
        "studio.nudge_length" => whole(p, "direction").and_then(|d| nudge_length(app, d.signum())),
        "studio.zoom_fit" => zoom_fit(app),
        "studio.tracks_step" => whole(p, "by").and_then(|by| tracks_step(app, by)),
        "studio.new_track" => new_track(app, p),
        "studio.copy_track" => copy_track(app, p.get("content").and_then(Value::as_bool).unwrap_or(false)),
        "studio.delete_unused_tracks" => delete_unused(app),
        "studio.rename_track" => rename_track(app),
        "studio.snap" => snap(app, p),
        _ => {
            let (command, params) = action(id)?;
            app.run(command, params)
        }
    })
}

fn whole(p: &Value, key: &str) -> Result<i64, String> {
    p.get(key).and_then(Value::as_i64).ok_or_else(|| format!("`{key}` must be a whole number"))
}

fn cycle_move(app: &mut SoundApp, by: i64) -> Result<Value, String> {
    let r = cycle::range(app.engine.session()).ok_or("there is no cycle range yet")?;
    let start = r.start.saturating_add(r.len().saturating_mul(by)).max(0);
    app.run("studio.cycle", json!({"start": start, "end": start.saturating_add(r.len())}))
}

fn shown(s: &Session) -> impl Iterator<Item = &Track> {
    s.tracks.iter().filter(|t| crate::edit_window::in_edit_window(s, t))
}

/// Select `tracks` and their regions: with cycle on, those the cycle touches.
pub(crate) fn select_tracks(app: &mut SoundApp, tracks: &[TrackId]) -> Result<(), String> {
    let s = app.engine.session();
    let cycle = cycle::active(s);
    let of = |t: &TrackId| s.track(*t).into_iter().flat_map(|t| t.clips()).filter(|c| cycle.is_none_or(|r| c.range().overlaps(&r)));
    let clips: Vec<u64> = tracks.iter().flat_map(of).map(|c| c.id.0).collect();
    let start = tracks.iter().flat_map(of).map(|c| c.start).min();
    let end = tracks.iter().flat_map(of).map(|c| c.end()).max();
    let tracks: Vec<u64> = tracks.iter().map(|t| t.0).collect();
    let params = match (start, end) {
        (Some(a), Some(b)) => json!({"tracks": tracks, "clips": clips, "start": a, "end": b, "exact": true}),
        _ => json!({"tracks": tracks, "clips": []}),
    };
    app.run("edit.select", params).map(drop)
}

fn select_track(app: &mut SoundApp, p: &Value) -> Result<Value, String> {
    let s = app.engine.session();
    let rows: Vec<TrackId> = shown(s).map(|t| t.id).collect();
    let track = match p.get("track") {
        Some(t) => t.as_u64().map(TrackId).filter(|t| s.track(*t).is_some()).ok_or("`track` must be a track's id")?,
        None => {
            let by = whole(p, "by")?;
            let at = s.edit.selected_tracks.iter().filter_map(|t| rows.iter().position(|r| r == t));
            let at = if by < 0 { at.min() } else { at.max() };
            let last = rows.len().checked_sub(1).ok_or("there is no track")?;
            let to = match at.and_then(|at| i64::try_from(at).ok()) {
                Some(at) => usize::try_from(at.saturating_add(by).max(0)).unwrap_or(0).min(last),
                None if by < 0 => last,
                None => 0,
            };
            *rows.get(to).ok_or("there is no track")?
        }
    };
    select_tracks(app, &[track])?;
    bring_into_view(app, track);
    Ok(json!({"track": track.0}))
}

/// Scroll the tracks just far enough for the row of `track` to be seen whole.
pub(crate) fn bring_into_view(app: &mut SoundApp, track: TrackId) {
    let s = app.engine.session();
    let rows = shown(s).map(|t| (t.id, crate::edit_window::track_height(&app.engine, t)));
    let mut top = 0.0;
    for (id, height) in rows {
        if id == track {
            let [_, y0, _, y1] = app.edit_layout.timeline;
            let view = y1 - y0;
            let scroll = app.edit_layout.scroll_y;
            let by = if top < scroll { top - scroll } else { (top + height - scroll - view).max(0.0).min(top - scroll) };
            if by != 0.0 {
                app.edit_layout.scroll_by(by, view);
            }
            return;
        }
        top += height;
    }
}

fn nudge_length(app: &mut SoundApp, by: i64) -> Result<Value, String> {
    let s = app.engine.session();
    let clips: Vec<ClipId> = s.edit.selected_clips.clone();
    let clip = *clips.first().ok_or("select a region first")?;
    let end = s.find_clip(clip).map(|(_, c)| c.end()).ok_or("the region is gone")?;
    let step = soundcraft_engine::arrange::step_at(s, s.grid_value(end), end).max(1);
    let ids: Vec<u64> = clips.iter().map(|c| c.0).collect();
    app.run("arrange.resize", json!({"clip": clip.0, "clips": ids, "edge": "end", "to": end.saturating_add(step.saturating_mul(by))}))
}

fn zoom_fit(app: &mut SoundApp) -> Result<Value, String> {
    let z = app.engine.session().edit.zoom;
    // The zoom it set is still there: back to the one before.
    if let Some((fitted, before)) = app.ui.studio.fitted.take()
        && fitted == (z.samples_per_px, z.scroll)
    {
        app.run("view.zoom_set", json!({"samples_per_px": before.0}))?;
        return app.run("view.scroll", json!({"to": before.1}));
    }
    let s = app.engine.session();
    let width = (app.edit_layout.timeline[2] - app.edit_layout.timeline[0]).max(100.0);
    let range = cycle::selected(s).unwrap_or_else(|| soundcraft_time::Range::new(0, s.content_end().max(1)));
    let room = (range.len() / 40).max(1);
    let samples_per_px = (range.len().saturating_add(room * 2)) as f64 / f64::from(width);
    let to = range.start.saturating_sub(room).max(0);
    let done = app.run("view.zoom_set", json!({"samples_per_px": samples_per_px}))?;
    app.run("view.scroll", json!({"to": to}))?;
    let now = app.engine.session().edit.zoom;
    app.ui.studio.fitted = Some(((now.samples_per_px, now.scroll), (z.samples_per_px, z.scroll)));
    Ok(done)
}

fn tracks_step(app: &mut SoundApp, by: i64) -> Result<Value, String> {
    let s = app.engine.session();
    let height = shown(s).map(|t| crate::edit_window::track_height(&app.engine, t)).fold(0.0_f32, f32::max);
    app.run("studio.track_zoom", json!({"height": height * 1.25_f32.powi(by.clamp(-8, 8) as i32)}))
}

/// The track new ones go below.
fn beside(s: &Session) -> Option<&Track> {
    let picked = |t: &&Track| s.edit.selected_tracks.contains(&t.id);
    s.tracks.iter().rfind(picked)
}

fn new_track(app: &mut SoundApp, p: &Value) -> Result<Value, String> {
    let like = match beside(app.engine.session()).map(|t| t.kind) {
        Some(TrackKind::Instrument) => "instrument",
        Some(TrackKind::Midi) => "midi",
        _ => "audio",
    };
    let kind = p.get("kind").and_then(Value::as_str).unwrap_or(like);
    if !matches!(kind, "audio" | "instrument" | "midi") {
        return Err("`kind` must be audio, instrument or midi".into());
    }
    let made = app.run("track.new", json!({"kind": kind, "count": 1}))?;
    if let Some(t) = app.engine.session().edit.selected_tracks.first().copied() {
        bring_into_view(app, t);
    }
    Ok(made)
}

fn copy_track(app: &mut SoundApp, content: bool) -> Result<Value, String> {
    let t = beside(app.engine.session()).ok_or("select a track first")?.id.0;
    app.run("track.duplicate", json!({"tracks": [t], "playlists": content, "automation": content}))
}

fn delete_unused(app: &mut SoundApp) -> Result<Value, String> {
    let s = app.engine.session();
    let holds = |t: &Track| matches!(t.kind, TrackKind::Audio | TrackKind::Midi | TrackKind::Instrument);
    let unused: Vec<u64> = s.tracks.iter().filter(|t| holds(t) && t.clips().is_empty()).map(|t| t.id.0).collect();
    if unused.is_empty() {
        app.ui.say(crate::localization::text("Every track has a region").to_owned());
    } else {
        app.run("track.delete", json!({"tracks": unused}))?;
    }
    Ok(json!({"deleted": unused}))
}

fn rename_track(app: &mut SoundApp) -> Result<Value, String> {
    let t = beside(app.engine.session()).ok_or("select a track first")?;
    let (id, name) = (t.id, t.name.clone());
    app.dialogs.open_rename_track(id, &name);
    Ok(json!({"track": id.0}))
}

/// Whether moves and edits go to the grid.
pub(super) fn snaps(s: &Session) -> bool {
    s.edit.edit_mode.is_grid() || s.edit.flag(soundcraft_engine::edit::SNAP_TO_GRID)
}

fn snap(app: &mut SoundApp, p: &Value) -> Result<Value, String> {
    let s = app.engine.session();
    let on = p.get("value").and_then(Value::as_bool).unwrap_or(!snaps(s));
    let relative = s.edit.flag(soundcraft_engine::edit::RELATIVE_GRID);
    let mode = match (on, relative) {
        (true, true) => "relative_grid",
        (true, false) => "grid",
        _ => "slip",
    };
    // Shuffle has a snapping of its own.
    if s.edit.edit_mode == soundcraft_model::EditMode::Shuffle {
        app.run("edit.mode", json!({"mode": "shuffle", "snap_to_grid": on}))
    } else {
        app.run("edit.mode", json!({"mode": mode}))
    }
}
