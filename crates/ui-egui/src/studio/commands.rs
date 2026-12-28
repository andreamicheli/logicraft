//! The `studio.*` commands and `ui.layout`: what the Studio layout's panes, keys and agents change it with. Session
//! changes go on to the engine's own commands.

use super::cycle;
use super::state::{Edge, LayoutStyle, Pane};
use super::tools::ArrangeTool;
use crate::SoundApp;
use serde_json::{Value, json};
use soundcraft_engine::TransportRequest;
use soundcraft_model::Track;
use soundcraft_time::{BarBeat, Samples};

/// The parameters of the commands here, as `engine.commands` lists them; `None` for other ids.
pub(crate) fn params_doc(id: &str) -> Option<&'static str> {
    Some(match id {
        "ui.layout" => "{layout?: \"studio\"|\"classic\"} — which interface the main window draws; without `layout` it reads. Reply: {layout}",
        "studio.toggle_pane" => concat!(
            "{pane: \"library\"|\"inspector\"|\"toolbar\"|\"global_tracks\"|\"quick_controls\"|\"mixer\"|\"editors\"|\"list_editors\"|\"notes\"",
            "|\"loop_browser\"|\"file_browser\", value?: bool} — toggles without `value`; panes that share an area replace each other. Reply: {pane, value}"
        ),
        "studio.pane_size" => {
            "{pane: \"library\"|\"inspector\"|\"bottom\"|\"right\"|\"headers\"|\"grid\", size: points} Reply: {pane, size} as kept in range"
        }
        "studio.locate" => "{at: samples} — moves the playhead and leaves the selection alone",
        "studio.step" => "{bars?: whole number (1)} — to the start of a bar before (negative) or after the playhead. Reply: {at}",
        "studio.cycle" => concat!(
            "{start?: samples, end?: samples, on?: bool} — sets the cycle range, or turns cycle on or off; `{}` toggles it, over the ",
            "selection or four bars when there is no range yet. Reply: {on, start, end}"
        ),
        "studio.repeat_dialog" => "{} — asks how often to repeat the selected regions, as copies or aliases, and how far apart",
        "studio.zoom_focused_track" => "{} — the selected tracks tall, or back to the height they had",
        "studio.global_row" => "{row: arrangement|markers|tempo|meter|key, visible?: bool, height?: points} — one global track",
        "studio.new_marker" => "{name?} — a marker at the playhead",
        "midi.output_ports" => "{} — the names of the MIDI outputs an External MIDI track can send to. Reply: {supported, ports}",
        "studio.new_tracks_dialog" => "{} — asks what new tracks to make: kind, number, input, output and a patch",
        "studio.bounce_in_place" => "{tracks?} — asks how to bounce those tracks, or the selected regions, to audio",
        "studio.export_loop" => "{} — asks for the name, tags and folder of a loop made of the selected regions",
        "studio.new_from_template" => "{} — lists the project templates to start from",
        "studio.backups" => "{} — lists the backups of the saved session",
        "studio.tool" => {
            "{tool: \"pointer\"|\"pencil\"|\"eraser\"|\"text\"|\"scissors\"|\"glue\"|\"mute\"|\"zoom\"|\"fade\"|\"automation_curve\"|\"marquee\"|\"gain\", alternate?: bool} — `alternate` sets the Command-click tool"
        }
        "studio.automation_view" => "{value?: bool} — every track shows its volume automation, or its regions; toggles without `value`",
        "studio.warp_view" => "{value?: bool} — the tracks show the Warp switch, transients and markers; toggles without `value`. Reply: {value}",
        "studio.control_bar" => "{capture?: bool} — whether the control bar has a Capture Recording key; `{}` reads it. Reply: {capture}",
        "studio.new_stack" => "{kind?: summing|folder} — the dialog that makes a stack of the selected tracks",
        "studio.add_plugin" => "{track?} — the plug-in search for the first free insert of the track, else of the selected one",
        "studio.solos" => "{} — clears every solo, or brings the cleared ones back. Reply: {soloed}",
        "studio.track_zoom" => "{height: points} — of every track shown",
        "studio.editor" => "{view?: \"piano_roll\"|\"step_grid\"|\"fretboard\"} — opens the editors on that view, or closes them when they show it",
        "studio.mixer_filter" => {
            "{all?: bool, kind?: \"audio\"|\"instrument\"|\"midi\"|\"aux\"|\"master\"|\"other\", value?: bool} — what the mixer pane shows"
        }
        "studio.midifx_window" => "{track, id, open?: true} — the editor window of a MIDI effect",
        "studio.roll" => concat!(
            "{tab?: \"piano_roll\"|\"step_sequencer\"|\"score\", tool?, command_tool?: \"pointer\"|\"pencil\"|\"eraser\"|\"scissors\"|\"glue\"|\"velocity\"|\"mute\"|\"brush\"|\"time_range\", ",
            "snap?: \"smart\"|\"bar\"|\"beat\"|\"division\"|\"ticks\"|\"off\", zoom_x?, zoom_y?, inspector?, lane?, lane_open?, chord_tones?, quantize_grid?, strength?, swing?, ",
            "root?, scale?, drum_view?: bool, others?: \"edit\"|\"ghost\"|\"hide\", step_input?: bool, step_length?, record_steps?: bool (into a pattern region)} — the editors under the tracks; `{}` reads them. Reply: the settings"
        ),
        "studio.audio_editor" => super::audio_editor::PARAMS,
        "studio.musical_typing" => super::typing::PARAMS,
        "studio.cycle_selection" | "studio.tool_menu" | "studio.split" | "studio.loop_regions" => "{}",
        _ => return super::actions::params_doc(id).or_else(|| super::loop_browser::params_doc(id)).or_else(|| super::clip_grid::params_doc(id)),
    })
}

/// Run `id` when it is one of the commands here.
pub(crate) fn run(app: &mut SoundApp, id: &str, p: &Value) -> Option<Result<Value, String>> {
    Some(match id {
        "ui.layout" => layout(app, p),
        "studio.toggle_pane" => toggle_pane(app, p),
        "studio.pane_size" => pane_size(app, p),
        "studio.locate" => whole(p, "at").map(|at| locate(app, at)),
        "studio.step" => step(app, p),
        "studio.cycle" => cycle::command(app, p),
        "studio.audio_editor" => super::audio_editor::command(app, p),
        "studio.musical_typing" => super::typing::command(app, p),
        "studio.cycle_selection" => cycle::from_selection(app),
        "studio.tool" => tool(app, p),
        "studio.new_from_template" => super::project::templates(app),
        "studio.backups" => super::project::backups(app),
        "studio.bounce_in_place" => super::bounce::open(app, p),
        "studio.export_loop" => super::bounce::open_loop(app),
        "studio.new_tracks_dialog" => super::new_tracks::open(app),
        "midi.output_ports" => Ok(crate::external_midi::ports()),
        "studio.global_row" => super::global::set_row(app, p),
        "studio.new_marker" => {
            let mut params = p.clone();
            params["at"] = json!(app.position());
            app.run("markers.add", params)
        }
        "studio.zoom_focused_track" => super::lane_menu::zoom_focused(app),
        "studio.repeat_dialog" => super::repeat::open(app),
        "studio.tool_menu" => {
            app.ui.studio.tool_menu = true;
            Ok(json!({}))
        }
        "studio.split" => split(app),
        "studio.loop_regions" => loop_regions(app),
        "studio.automation_view" => automation_view(app, p),
        "studio.warp_view" => super::warp::view_command(app, p),
        "studio.control_bar" => {
            app.ui.studio.capture_key = p.get("capture").and_then(Value::as_bool).unwrap_or(app.ui.studio.capture_key);
            Ok(json!({"capture": app.ui.studio.capture_key}))
        }
        "studio.new_stack" => super::stack_dialog::open(app, p),
        "studio.solos" => solos(app),
        "studio.add_plugin" => add_plugin(app, p),
        "studio.track_zoom" => track_zoom(app, p),
        "studio.midifx_window" => midifx_window(app, p),
        "studio.mixer_filter" => mixer_filter(app, p),
        "studio.editor" => editor(app, p),
        "studio.roll" => super::editors::command(app, p),
        _ => {
            return super::actions::run(app, id, p)
                .or_else(|| super::loop_browser::run(app, id, p))
                .or_else(|| super::clip_grid::command(app, id, p));
        }
    })
}

fn layout(app: &mut SoundApp, p: &Value) -> Result<Value, String> {
    if let Some(layout) = p.get("layout") {
        let next = layout.as_str().and_then(LayoutStyle::parse).ok_or("`layout` must be \"studio\" or \"classic\"")?;
        if next == LayoutStyle::Studio && app.ui.layout != next {
            // The playhead starts at the insertion point, which is what the other layout shows and plays from.
            app.engine.transport.position = app.position();
        }
        app.ui.layout = next;
    }
    Ok(json!({"layout": app.ui.layout.id()}))
}

fn toggle_pane(app: &mut SoundApp, p: &Value) -> Result<Value, String> {
    let pane = p.get("pane").and_then(Value::as_str).and_then(Pane::parse).ok_or_else(|| {
        let names: Vec<&str> = Pane::ALL.iter().map(|p| p.id()).collect();
        format!("`pane` must be one of {}", names.join(", "))
    })?;
    let on = p.get("value").and_then(Value::as_bool).unwrap_or(!app.ui.studio.shows(pane));
    app.ui.studio.set_shown(pane, on);
    super::hand_midi_editor_over(app);
    Ok(json!({"pane": pane.id(), "value": on}))
}

fn pane_size(app: &mut SoundApp, p: &Value) -> Result<Value, String> {
    let edge = p.get("pane").and_then(Value::as_str).and_then(Edge::parse).ok_or_else(|| {
        let names: Vec<&str> = Edge::ALL.iter().map(|e| e.id()).collect();
        format!("`pane` must be one of {}", names.join(", "))
    })?;
    let size = p.get("size").and_then(Value::as_f64).ok_or("`size` in points is required")?;
    app.ui.studio.set_size(edge, size as f32);
    Ok(json!({"pane": edge.id(), "size": app.ui.studio.size(edge)}))
}

fn whole(p: &Value, key: &str) -> Result<i64, String> {
    p.get(key).and_then(Value::as_i64).ok_or_else(|| format!("`{key}` must be a whole number of samples"))
}

fn locate(app: &mut SoundApp, at: Samples) -> Value {
    let at = at.max(0);
    app.engine.transport_requests.push(TransportRequest::Locate(at));
    json!({"at": at})
}

fn step(app: &mut SoundApp, p: &Value) -> Result<Value, String> {
    let bars = p.get("bars").map_or(Some(1), Value::as_i64).ok_or("`bars` must be a whole number")?;
    let s = app.engine.session();
    let at = app.position();
    let here = s.tempo.bar_beat_at(at, s.sample_rate).bar;
    let start_of = |bar| s.tempo.samples_at_bar_beat(BarBeat { bar, beat: 1, tick: 0 }, s.sample_rate);
    // Backwards from inside a bar, its own start is the first one.
    let inside = i64::from(bars < 0 && at > start_of(here));
    let to = start_of(here.saturating_add(bars).saturating_add(inside)).max(0);
    Ok(locate(app, to))
}

fn tool(app: &mut SoundApp, p: &Value) -> Result<Value, String> {
    let tool = p.get("tool").and_then(Value::as_str).and_then(ArrangeTool::parse).ok_or_else(|| {
        let names: Vec<&str> = ArrangeTool::ALL.iter().map(|t| t.id()).collect();
        format!("`tool` must be one of {}", names.join(", "))
    })?;
    if p.get("alternate").and_then(Value::as_bool).unwrap_or(false) {
        app.ui.studio.command_tool = tool;
    } else {
        if app.engine.session().edit.tool != tool.engine() {
            app.run("edit.tool", json!({"tool": tool.engine().id()}))?;
        }
        app.ui.studio.tool = tool;
        // The shell takes a tool that changes for one chosen elsewhere.
        app.ui.studio.tool_seen = Some((app.doc_epoch, tool.engine()));
    }
    Ok(json!({"tool": tool.id()}))
}

/// Split at the playhead: the selected regions it runs through, or with none selected those of the selected tracks.
fn split(app: &mut SoundApp) -> Result<Value, String> {
    let at = app.position();
    let s = app.engine.session();
    let through = |t: &Track| {
        t.clips().iter().any(|c| c.start < at && at < c.end() && (s.edit.selected_clips.is_empty() || s.edit.selected_clips.contains(&c.id)))
    };
    let picked = |t: &Track| !s.edit.selected_clips.is_empty() || s.edit.selected_tracks.contains(&t.id);
    let tracks: Vec<u64> = s.tracks.iter().filter(|t| picked(t) && through(t)).map(|t| t.id.0).collect();
    if tracks.is_empty() {
        return Err("no selected region lies under the playhead".into());
    }
    app.run("edit.separate", json!({"tracks": tracks, "at": at}))
}

/// Loop the selected regions up to the next one, or take the loops of a looped one away again.
fn loop_regions(app: &mut SoundApp) -> Result<Value, String> {
    let s = app.engine.session();
    let ids: Vec<u64> = s.edit.selected_clips.iter().map(|c| c.0).collect();
    if ids.is_empty() {
        return Err("select a region to loop first".into());
    }
    let looped = s.edit.selected_clips.iter().any(|id| s.find_clip(*id).is_some_and(|(_, c)| c.loop_id.is_some()));
    if looped {
        return app.run("clip.unloop", json!({"clips": ids}));
    }
    let made = app.run("arrange.loop", json!({"clips": ids}))?;
    let repeats = |r: &Value| r.get("repeats").and_then(Value::as_u64).unwrap_or(0);
    if made.get("regions").and_then(Value::as_array).is_some_and(|r| r.iter().map(repeats).sum::<u64>() == 0) {
        app.ui.say(crate::localization::text("Nothing to loop up to: another region follows, or the session ends here").to_owned());
    }
    Ok(made)
}

fn mixer_filter(app: &mut SoundApp, p: &Value) -> Result<Value, String> {
    if let Some(all) = p.get("all").and_then(Value::as_bool) {
        app.ui.studio.mixer_all = all;
    }
    if let Some(kind) = p.get("kind") {
        let id = kind
            .as_str()
            .filter(|k| super::mixer::KINDS.iter().any(|(id, _)| id == k))
            .ok_or("`kind` must be audio, instrument, midi, aux, master or other")?;
        let on = p.get("value").and_then(Value::as_bool).unwrap_or_else(|| app.ui.studio.mixer_hidden.iter().any(|h| h == id));
        app.ui.studio.mixer_hidden.retain(|h| h != id);
        if !on {
            app.ui.studio.mixer_hidden.push(id.to_owned());
        }
    }
    Ok(json!({"all": app.ui.studio.mixer_all, "hidden": app.ui.studio.mixer_hidden}))
}

fn midifx_window(app: &mut SoundApp, p: &Value) -> Result<Value, String> {
    let track = p.get("track").and_then(Value::as_u64).map(soundcraft_model::TrackId).ok_or("`track` must be a track id")?;
    let id = p.get("id").and_then(Value::as_u64).ok_or("`id` of an effect is required")?;
    let open = p.get("open").and_then(Value::as_bool).unwrap_or(true);
    app.ui.studio.fx_open.retain(|w| *w != (track, id));
    if open {
        app.ui.studio.fx_open.push((track, id));
    }
    Ok(json!({"open": open}))
}

/// The tracks the arrange pane shows.
fn shown(app: &SoundApp) -> Vec<&Track> {
    let s = app.engine.session();
    s.tracks.iter().filter(|t| crate::edit_window::in_edit_window(s, t)).collect()
}

/// Whether some track that has regions shows automation in place of its regions.
pub(crate) fn shows_automation(app: &SoundApp) -> bool {
    app.engine.session().tracks.iter().any(|t| t.kind.has_playlist() && soundcraft_model::parse_auto_param(&t.view).is_some())
}

fn automation_view(app: &mut SoundApp, p: &Value) -> Result<Value, String> {
    let on = p.get("value").and_then(Value::as_bool).unwrap_or(!shows_automation(app));
    app.ui.studio.warp_view &= !on;
    let of = |midi: bool| -> Vec<u64> { shown(app).into_iter().filter(|t| t.kind.is_midi() == midi).map(|t| t.id.0).collect() };
    let groups = if on { vec![(shown(app).iter().map(|t| t.id.0).collect(), "volume")] } else { vec![(of(false), "waveform"), (of(true), "notes")] };
    for (tracks, view) in groups {
        if !tracks.is_empty() {
            app.engine.execute_merged("track.view", &json!({"tracks": tracks, "view": view}), "studio:automation").map_err(|e| e.to_string())?;
        }
    }
    Ok(json!({"value": on}))
}

fn track_zoom(app: &mut SoundApp, p: &Value) -> Result<Value, String> {
    let height = p.get("height").and_then(Value::as_f64).ok_or("`height` in points is required")?;
    let tracks: Vec<u64> = shown(app).iter().map(|t| t.id.0).collect();
    let height = height.clamp(24.0, 260.0).round();
    if !tracks.is_empty() {
        app.engine.execute_merged("track.height", &json!({"tracks": tracks, "height": height}), "studio:track_zoom").map_err(|e| e.to_string())?;
    }
    Ok(json!({"height": height}))
}

fn editor(app: &mut SoundApp, p: &Value) -> Result<Value, String> {
    let editors = Pane::Bottom(super::state::Bottom::Editors);
    let open = app.ui.studio.shows(editors);
    let now = app.run("midi.editor_view", json!({}))?;
    // A tab over the views (Score) is another view: asking for one from it shows that one.
    let same = p.get("view").is_none_or(|v| now.get("view") == Some(v)) && !(p.get("view").is_some() && app.ui.studio.editor.score);
    if p.get("view").is_some() {
        app.ui.studio.editor.score = false;
    }
    if let Some(view) = p.get("view").filter(|_| !same) {
        app.run("midi.editor_view", json!({"view": view}))?;
    }
    app.ui.studio.set_shown(editors, !(open && same));
    super::hand_midi_editor_over(app);
    Ok(json!({"value": !(open && same)}))
}

/// Clears all solos, keeping which tracks had them; with none soloed, brings those back.
fn solos(app: &mut SoundApp) -> Result<Value, String> {
    let soloed: Vec<soundcraft_model::TrackId> = app.engine.session().tracks.iter().filter(|t| t.mixer.solo).map(|t| t.id).collect();
    if soloed.is_empty() {
        let back: Vec<u64> = app.ui.studio.solos_before.iter().filter(|id| app.engine.session().track(**id).is_some()).map(|id| id.0).collect();
        if !back.is_empty() {
            app.run("mix.solo", json!({"tracks": back, "value": true, "follow_groups": false}))?;
        }
        return Ok(json!({"soloed": back.len()}));
    }
    app.run("mix.clear_solos", json!({}))?;
    app.ui.studio.solos_before = soloed;
    Ok(json!({"soloed": 0}))
}

/// Asks for the plug-in search, aimed at the first free insert slot; the next frame opens it.
fn add_plugin(app: &mut SoundApp, p: &Value) -> Result<Value, String> {
    let s = app.engine.session();
    let id = p.get("track").and_then(Value::as_u64).map(soundcraft_model::TrackId).or_else(|| s.edit.selected_tracks.first().copied());
    let track = id.and_then(|id| s.track(id)).ok_or("select a track first")?;
    let free = track.mixer.inserts.iter().position(Option::is_none).ok_or("the track has no free insert")?;
    let (track, slot) = (track.id, free);
    app.ui.studio.add_plugin = Some((track, slot));
    Ok(json!({"track": track.0, "slot": slot}))
}
