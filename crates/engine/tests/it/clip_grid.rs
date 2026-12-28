//! The Clip Grid through its commands, without an audio device.

use craft_audio::AudioBuffer;
use serde_json::{Value, json};
use soundcraft_engine::Engine;
use soundcraft_engine::grid::{cell, scenes};
use soundcraft_midi::{Note, Sequence};
use soundcraft_model::{ClipId, Session, TrackId};
use soundcraft_time::Range;

/// A bar of 4/4 at 120 and 48 kHz.
const BAR: i64 = 96_000;

fn run(e: &mut Engine, id: &str, p: Value) -> Value {
    e.execute(id, &p).unwrap_or_else(|err| panic!("{id} {p}: {err}"))
}

fn id(v: &Value, key: &str) -> u64 {
    v[key].as_u64().unwrap_or_else(|| panic!("no {key} in {v}"))
}

/// A file with one bar of audio.
fn wav(dir: &std::path::Path) -> String {
    let wave = |f: f32| (0..BAR).map(|i| 0.3 * (i as f32 * f).sin()).collect::<Vec<f32>>();
    let buf = AudioBuffer { sample_rate: 48_000, channels: vec![wave(0.013), wave(0.017)] };
    let path = dir.join("bar 120bpm.wav");
    std::fs::write(&path, craft_audio::encode(&buf, &craft_audio::EncodeOptions::default()).unwrap()).unwrap();
    path.to_string_lossy().into_owned()
}

/// An engine with an audio track and an instrument track, each with a cell in the first scene: ids of track and cell.
fn grid(dir: &std::path::Path) -> (Engine, [(u64, u64); 2]) {
    let mut e = Engine::default();
    let audio = run(&mut e, "grid.cell_from_file", json!({"path": wav(dir), "scene": 1}));
    let keys = id(&run(&mut e, "loops.insert", json!({"path": midi(dir)})), "track");
    let region = e.session().track(TrackId(keys)).unwrap().clips()[0].id;
    let made = run(&mut e, "grid.cell_from_region", json!({"clip": region, "scene": 1, "move": true}));
    (e, [(id(&audio, "track"), id(&audio, "clip")), (keys, made["cells"][0].as_u64().unwrap())])
}

/// A MIDI file of one bar with two notes.
fn midi(dir: &std::path::Path) -> String {
    let note = |pitch, start, length| Note { pitch, velocity: 100, release_velocity: 64, channel: 0, start, length };
    let sequence = Sequence { notes: vec![note(60, 0, 480), note(64, 1920, 960)], ..Default::default() };
    let smf = soundcraft_midi::Smf { tracks: vec![soundcraft_midi::SmfTrack { name: "Keys".into(), sequence }], ..Default::default() };
    let bytes = soundcraft_midi::write_smf(&smf).unwrap();
    let path = dir.join("notes.mid");
    std::fs::write(&path, bytes).unwrap();
    path.to_string_lossy().into_owned()
}

fn sound(s: &Session, end: i64) -> Vec<Vec<f32>> {
    soundcraft_mix::render_range(s, Range::new(0, end), 512)
}

#[test]
fn a_performance_written_to_the_tracks_sounds_as_it_was_played() {
    let dir = tempfile::tempdir().unwrap();
    let (mut e, [(audio, loop_), (keys, notes)]) = grid(dir.path());
    let launches = json!([
        {"at": BAR / 2, "scene": 1},
        {"at": 2 * BAR + 7, "track": keys, "action": "stop", "quantize": "1/4"},
        {"at": 3 * BAR + 11, "cell": notes, "quantize": "1/8"},
        {"at": 4 * BAR + 100, "track": audio, "action": "stop", "quantize": "1/2"},
    ]);
    let out = dir.path().join("grid.wav").to_string_lossy().into_owned();
    let played = run(&mut e, "grid.render", json!({"path": out, "start": 0, "end": 6 * BAR, "launches": launches}));
    let starts: Vec<&Value> = played["events"].as_array().unwrap().iter().filter(|x| x["event"] == "start").collect();
    assert_eq!(starts.iter().filter(|x| x["cell"] == loop_).map(|x| x["at"].as_i64().unwrap()).collect::<Vec<_>>(), [BAR], "on the next bar");
    let (_, grid) = craft_audio::decode(&std::fs::read(&out).unwrap(), Some("wav")).unwrap();
    assert!(sound(e.session(), 6 * BAR).iter().flatten().all(|x| *x == 0.0), "cells are not in the tracks area");

    let made = run(&mut e, "grid.perform", json!({"start": 0, "end": 6 * BAR, "launches": launches}));
    assert!(made["clips"].as_array().unwrap().len() > 4, "a region for each round: {made}");
    let tracks = sound(e.session(), 6 * BAR);
    // Where cells start and stop they fade for 4 ms, and the regions don't.
    let stops: Vec<i64> = played["events"].as_array().unwrap().iter().map(|x| x["at"].as_i64().unwrap()).collect();
    let near = |i: i64| stops.iter().any(|at| (at - 1..at + 400).contains(&i));
    for (a, b) in grid.channels.iter().zip(&tracks) {
        let differs = (0i64..).zip(a.iter().zip(b)).find(|(i, (a, b))| (**a - **b).abs() > 1e-4 && !near(*i));
        assert_eq!(differs, None);
        assert!(b.iter().any(|x| x.abs() > 0.05));
    }
    run(&mut e, "edit.undo", json!({}));
    assert!(e.session().track(TrackId(audio)).unwrap().clips().is_empty(), "one step");
}

#[test]
fn cells_are_saved_undone_and_edited_as_regions_are() {
    let dir = tempfile::tempdir().unwrap();
    let (mut e, [(audio, loop_), (keys, notes)]) = grid(dir.path());
    let copy = id(&run(&mut e, "grid.cell_move", json!({"cell": notes, "scene": 3, "copy": true})), "clip");
    run(&mut e, "grid.cell_set", json!({"cell": copy, "loop": false, "mode": "momentary", "quantize": "1/4", "bars": 2}));
    run(&mut e, "clip.rename", json!({"clip": copy, "name": "Fill"}));
    assert!(e.execute("grid.cell_move", &json!({"cell": copy, "scene": 1, "track": audio})).is_err(), "no notes on an audio track");
    // No way to mistake the playlist of the cells for one of the user's.
    assert!(e.execute("track.playlist_select", &json!({"track": keys, "index": 1})).is_err());
    run(&mut e, "track.playlist_delete_unused", json!({"tracks": [keys, audio]}));

    let saved = Session::from_json(&e.session().to_json().unwrap()).unwrap();
    let (track, clip, settings) = cell(&saved, ClipId(copy)).unwrap();
    assert_eq!((track.0, clip.name.as_str(), settings.scene, settings.looped), (keys, "Fill", 3, false));
    let source = cell(&saved, ClipId(loop_)).unwrap().1.source().unwrap();
    assert!(saved.source(source).is_some() && saved.clips_using(source).next().is_some(), "its audio stays in use");

    // Commands on the timeline leave them where they are; the ones on what is selected take them too.
    run(&mut e, "event.insert_time", json!({"start": 0, "length": BAR}));
    run(&mut e, "event.cut_time", json!({"start": 0, "end": BAR}));
    assert_eq!(cell(e.session(), ClipId(copy)).unwrap().1.start, 0);
    run(&mut e, "edit.select", json!({"clips": [copy]}));
    run(&mut e, "edit.clear", json!({"clips": [copy]}));
    assert!(cell(e.session(), ClipId(copy)).is_none());
    run(&mut e, "edit.undo", json!({}));

    let scene = id(&run(&mut e, "grid.scene_duplicate", json!({"scene": 3})), "scene");
    assert_eq!(scenes(e.session()).iter().position(|x| x.id == scene), Some(3), "next to the one it copies");
    run(&mut e, "grid.scene_remove", json!({"scene": 3}));
    assert!(cell(e.session(), ClipId(copy)).is_none());
    run(&mut e, "edit.undo", json!({}));
    assert!(cell(e.session(), ClipId(copy)).is_some());
    run(&mut e, "grid.cell_clear", json!({"cell": loop_}));
    assert_eq!(e.session().track(TrackId(audio)).unwrap().playlists.len(), 1, "no empty playlist stays behind");
}

#[test]
fn a_pattern_cell_plays_its_steps() {
    let dir = tempfile::tempdir().unwrap();
    let mut e = Engine::default();
    let track = id(&run(&mut e, "loops.insert", json!({"path": midi(dir.path())})), "track");
    let clip = id(&run(&mut e, "grid.cell_new", json!({"track": track, "scene": 2, "kind": "pattern"})), "clip");
    assert_eq!(e.session().tracks.len(), 1);
    let row = run(&mut e, "pattern.get", json!({"clip": clip}))["rows"][0]["id"].clone();
    run(&mut e, "pattern.set_steps", json!({"clip": clip, "steps": [{"row": row, "step": 0, "on": true}]}));
    let made = run(&mut e, "grid.perform", json!({"start": 0, "end": 2 * BAR, "launches": [{"scene": 2}]}));
    assert_eq!(made["clips"].as_array().unwrap().len(), 2);
    assert!(sound(e.session(), BAR).iter().flatten().any(|x| x.abs() > 0.01));
    // Without the app nothing plays, and the command says so.
    let before = e.session_arc();
    assert!(e.execute("grid.launch", &json!({"cell": clip})).is_err());
    assert!(e.transport_requests.is_empty() && *before == *e.session());
}

#[test]
fn an_automation_row_in_a_cell_says_it_is_silent_and_writes_once_the_cell_is_on_the_tracks() {
    let dir = tempfile::tempdir().unwrap();
    let mut e = Engine::default();
    let track = id(&run(&mut e, "loops.insert", json!({"path": midi(dir.path())})), "track");
    let clip = id(&run(&mut e, "grid.cell_new", json!({"track": track, "scene": 2, "kind": "pattern"})), "clip");
    assert!(run(&mut e, "pattern.get", json!({"clip": clip}))["warning"].is_null());
    let made = run(&mut e, "pattern.row_add", json!({"clip": clip, "automation": "volume", "low": -40, "high": 0}));
    assert!(made["warning"].is_string() && run(&mut e, "pattern.get", json!({"clip": clip}))["warning"].is_string());
    run(&mut e, "pattern.set_steps", json!({"clip": clip, "steps": [{"row": made["rows"][0], "step": 0, "on": true, "velocity": 64}]}));
    let written = |e: &Engine| e.session().tracks[0].automation.iter().any(|l| !l.points.is_empty());
    assert!(!written(&e));
    run(&mut e, "grid.cell_to_tracks", json!({"cell": clip, "at": 0}));
    assert!(written(&e));
}

/// What the host does around its record pass: the take ends up in the cell alone, and Undo takes it back whole.
#[test]
fn a_take_recorded_into_a_cell_is_cut_at_the_lines_and_leaves_the_regions() {
    let dir = tempfile::tempdir().unwrap();
    let mut e = Engine::default();
    let path = wav(dir.path());
    let track = TrackId(id(&run(&mut e, "loops.insert", json!({"path": path})), "track"));
    let regions = |e: &Engine| e.session().track(track).unwrap().clips().iter().map(|c| (c.id, c.start, c.length)).collect::<Vec<_>>();
    let before = regions(&e);
    let press = json!({"track": track.0, "scene": 3, "quantize": "1/4"});
    assert!(e.execute("grid.record_cell", &press).is_err(), "nothing records here");
    e.grid_feed().attach(true);
    assert!(e.execute("grid.record_cell", &press).is_err(), "the track isn't record-enabled");
    run(&mut e, "mix.record_arm", json!({"track": track.0, "value": true}));
    run(&mut e, "grid.record_cell", press.clone());

    // The pass runs from a bit before beat 2 to a bit after beat 4, and the second press comes in beat 3.
    let beat = BAR / 4;
    e.cell_take_begun(beat - 500, false);
    assert_eq!(e.cell_take_end(2 * beat + 10), None, "until pressed again");
    run(&mut e, "grid.record_cell", press);
    assert_eq!(e.cell_take_end(2 * beat + 10), Some(3 * beat));
    let made = soundcraft_engine::io::add_recording(&mut e, beat - 500, vec![(track, path.into())], None);
    assert!(!made.is_empty() && regions(&e) != before, "the pass covers the region");
    let cell_id = e.finish_cell_take(3 * beat + 900)[0];
    assert_eq!(regions(&e), before, "the regions are back");
    let (on, clip, of) = cell(e.session(), cell_id).unwrap();
    assert_eq!((on, of.scene, of.looped, of.length), (track, 3, true, 2 * 960));
    assert!((clip.length - 2 * beat).abs() <= 1 && (clip.source_offset() - 500).abs() <= 1, "from beat 2 to beat 4");
    run(&mut e, "edit.undo", json!({}));
    assert!(cell(e.session(), cell_id).is_none() && regions(&e) == before);
}

#[test]
fn cells_follow_the_tempo_from_the_file_they_were_made_of() {
    let dir = tempfile::tempdir().unwrap();
    let (mut e, [(audio, loop_), (keys, notes)]) = grid(dir.path());
    let effect = format!("clip_fx.{loop_}.gain");
    e.session_mut().edit.values.insert(effect, -3.0);
    let of = |e: &Engine, id: u64| cell(e.session(), ClipId(id)).map(|(_, c, _)| (c.source(), c.length)).unwrap();
    let original = of(&e, loop_);
    assert_eq!(original.1, BAR, "at its own tempo it plays as it is");
    let slower = BAR * 4 / 3;
    run(&mut e, "event.tempo", json!({"at": 0, "bpm": 90}));
    let (rendered, length) = of(&e, loop_);
    assert!(rendered != original.0 && (length - slower).abs() <= 1, "a bar at the new tempo: {length}");
    assert!((of(&e, notes).1 - slower).abs() <= 1, "notes, too");

    // Written into the tracks area, on a track without Warp, it sounds the same.
    let launches = json!([{"scene": 1}]);
    let out = dir.path().join("slow.wav").to_string_lossy().into_owned();
    run(&mut e, "grid.render", json!({"path": out, "start": 0, "end": 2 * slower, "launches": launches}));
    let (_, played) = craft_audio::decode(&std::fs::read(&out).unwrap(), Some("wav")).unwrap();
    run(&mut e, "grid.perform", json!({"start": 0, "end": 2 * slower, "launches": launches}));
    assert_eq!(e.session().track(TrackId(audio)).unwrap().clips()[0].source(), rendered);
    let tracks = sound(e.session(), 2 * slower);
    let near = |i: i64| [0, slower, 2 * slower].iter().any(|at| (at - 2..at + 400).contains(&i));
    for (a, b) in played.channels.iter().zip(&tracks) {
        assert_eq!((0i64..).zip(a.iter().zip(b)).find(|(i, (a, b))| (**a - **b).abs() > 1e-4 && !near(*i)), None);
    }
    assert_eq!(e.session().track(TrackId(keys)).unwrap().clips().len(), 2);
    run(&mut e, "edit.undo", json!({}));

    // Back at its tempo it is the file again; without the setting it stays that.
    run(&mut e, "event.tempo", json!({"at": 0, "bpm": 120}));
    assert_eq!(of(&e, loop_), original);
    run(&mut e, "grid.cell_set", json!({"cell": loop_, "follow_tempo": false}));
    run(&mut e, "event.tempo", json!({"at": 0, "bpm": 90}));
    assert_eq!(of(&e, loop_), original);
}

#[test]
fn a_bounce_plays_the_grid_along_in_both_of_its_passes() {
    let dir = tempfile::tempdir().unwrap();
    let (mut e, _) = grid(dir.path());
    let path = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
    let of = |name: &str| craft_audio::decode(&std::fs::read(path(name)).unwrap(), Some("wav")).unwrap().1.channels;
    let p = json!({"start": 0, "end": 2 * BAR, "launches": [{"at": BAR, "scene": 1}]});
    let with = |name: &str, more: Value| {
        let mut p = p.clone();
        p["path"] = json!(path(name));
        p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        p
    };
    run(&mut e, "grid.render", with("grid.wav", json!({})));
    let peak = run(&mut e, "file.bounce_mix", with("mix.wav", json!({"bit_depth": "32f", "normalize": true})))["peak_db"].as_f64().unwrap();
    assert!((peak + 0.1).abs() < 0.01, "normalized: {peak}");
    let (plain, loud) = (of("grid.wav"), of("mix.wav"));
    let top = plain.iter().flatten().fold(0.0f32, |p, x| p.max(x.abs()));
    let gain = 10f32.powf(-0.1 / 20.0) / top;
    assert!(plain.iter().flatten().zip(loud.iter().flatten()).all(|(a, b)| (a * gain - b).abs() < 1e-4));
}

#[test]
fn a_pad_starts_what_its_place_holds_and_what_plays_becomes_a_scene() {
    let dir = tempfile::tempdir().unwrap();
    let (mut e, [(audio, loop_), (keys, notes)]) = grid(dir.path());
    e.grid_feed().attach(true);
    assert_eq!(run(&mut e, "grid.pads_fill", json!({"first": 36, "columns": 2, "rows": 4}))["pads"], 4);
    // A note of its own for the scene; the cells of the second track are a row up.
    run(&mut e, "grid.pad_set", json!({"note": 50, "channel": 10, "scene": 1}));
    let mut player = soundcraft_mix::MixEngine::new(48_000.0, 512);
    player.set_grid(std::sync::Arc::clone(e.grid_feed()));
    let mut now = 0;
    let mut play = |e: &mut Engine, bars: i64| {
        let s = e.session().clone();
        let mut out = vec![vec![0.0; 512]; 2];
        let to = now + bars * BAR;
        while now < to {
            let n = usize::try_from(to - now).unwrap().min(512);
            let n = player.grid_ahead(&s, now, n, true);
            player.render(&s, now, n, &mut out);
            now += n as i64;
        }
        e.grid_poll();
        [audio, keys].map(|t| e.grid_feed().track(TrackId(t)).unwrap().playing.map(|c| c.0))
    };
    assert_eq!(run(&mut e, "grid.pad", json!({"note": 38}))["does"], "cell");
    assert_eq!(play(&mut e, 1), [None, Some(notes)]);
    assert_eq!(run(&mut e, "grid.pad", json!({"note": 37}))["does"], "nothing", "an empty cell");
    assert_eq!(run(&mut e, "grid.pad", json!({"note": 50}))["does"], "nothing", "another channel");
    assert_eq!(run(&mut e, "grid.pad", json!({"note": 50, "channel": 10}))["does"], "scene");
    assert_eq!(play(&mut e, 2), [Some(loop_), Some(notes)]);

    let made = run(&mut e, "grid.scene_capture", json!({"name": "Kept"}));
    let s = e.session();
    for t in [audio, keys] {
        let t = s.track(TrackId(t)).unwrap();
        let [first, kept] = [1, id(&made, "scene")].map(|x| soundcraft_engine::grid::cell_in(t, x).unwrap().0);
        assert_ne!(first.id, kept.id);
        assert_eq!(first.length, kept.length);
    }
}

#[test]
fn several_loops_fill_a_scene_with_a_track_for_each() {
    let dir = tempfile::tempdir().unwrap();
    let (mut e, [(audio, _), (keys, _)]) = grid(dir.path());
    // One the stereo loops don't fit on is passed over.
    run(&mut e, "track.new", json!({"name": "Mono", "kind": "audio", "format": "mono"}));
    let before = e.session().tracks.len();
    let files = [wav(dir.path()), midi(dir.path()), wav(dir.path())];
    let made = run(&mut e, "grid.scene_fill", json!({"paths": files, "scene": 2}));
    let tracks: Vec<u64> = made["cells"].as_array().unwrap().iter().map(|c| id(c, "track")).collect();
    assert_eq!(tracks[..2], [audio, keys]);
    assert!(e.session().tracks.len() == before + 1 && !tracks[..2].contains(&tracks[2]));
    run(&mut e, "edit.undo", json!({}));
    assert_eq!(e.session().tracks.len(), before, "one step");
}

#[test]
fn a_cell_pastes_as_a_region_and_a_region_as_a_cell() {
    let dir = tempfile::tempdir().unwrap();
    let (mut e, [(audio, cell), (keys, notes)]) = grid(dir.path());
    let track = |e: &Engine, t: u64| e.session().track(soundcraft_model::TrackId(t)).unwrap().clone();
    // A cell, cut, comes back with its settings.
    run(&mut e, "grid.cell_set", json!({"cell": cell, "mode": "retrigger"}));
    run(&mut e, "grid.cut", json!({"cell": cell}));
    assert!(soundcraft_engine::grid::cell_in(&track(&e, audio), 1).is_none());
    run(&mut e, "grid.paste", json!({"track": audio, "scene": 3}));
    let put = soundcraft_engine::grid::cell_in(&track(&e, audio), 3).map(|(_, cell)| cell).unwrap();
    assert_eq!(put.mode, soundcraft_mix::PlayMode::Retrigger);
    // It is a region of one round in the tracks area, in another session, too.
    let mut other = Engine::default();
    let there = other.execute("track.new", &json!({"kind": "audio", "format": "stereo"})).unwrap()["tracks"][0].as_u64().unwrap();
    other.clipboard = e.clipboard.clone();
    for (e, t) in [(&mut e, audio), (&mut other, there)] {
        let before = track(e, t).clips().len();
        run(e, "edit.paste", json!({"tracks": [t], "at": 4 * BAR}));
        let made = track(e, t);
        assert_eq!(made.clips().len(), before + 1);
        let region = made.clips().iter().find(|c| c.start == 4 * BAR).unwrap();
        assert!((region.length - put.length * 25).abs() <= 1, "as long as the cell: {}", region.length);
        assert!(soundcraft_mix::Cell::of(&region.extensions).is_none());
    }
    // Two regions go into two scenes, and what a track can't play is refused.
    run(&mut e, "grid.copy", json!({"cell": notes}));
    let (free, end) = (20 * BAR, 24 * BAR);
    for at in [free, free + 2 * BAR] {
        run(&mut e, "edit.paste", json!({"tracks": [keys], "at": at}));
    }
    run(&mut e, "edit.copy", json!({"tracks": [keys], "start": free, "end": end}));
    let made = run(&mut e, "grid.paste", json!({"track": keys, "scene": 4}));
    assert_eq!(made["cells"].as_array().unwrap().len(), 2);
    assert!([4, 5].iter().all(|scene| soundcraft_engine::grid::cell_in(&track(&e, keys), *scene).is_some()));
    assert!(e.execute("grid.paste", &json!({"track": audio, "scene": 4})).is_err());
}

#[test]
fn a_frozen_track_starts_no_cells_and_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let (mut e, [(audio, cell), (keys, _)]) = grid(dir.path());
    e.grid_feed().attach(true);
    run(&mut e, "grid.cell_to_tracks", json!({"cell": cell, "at": 0}));
    // A track with cells can't be frozen any more; an older session can hold one that was.
    let cells = e.session().track(TrackId(audio)).unwrap().playlists.clone();
    run(&mut e, "grid.cell_clear", json!({"cell": cell}));
    run(&mut e, "track.freeze", json!({"tracks": [audio], "value": true}));
    e.session_mut().track_mut(TrackId(audio)).unwrap().playlists = cells;
    let refused = e.execute("grid.launch", &json!({"cell": cell})).unwrap_err().to_string();
    assert!(refused.contains("frozen"), "{refused}");
    // A scene starts the others.
    let made = run(&mut e, "grid.launch_scene", json!({"scene": 1}));
    assert!(made["started"] == 1 && made["frozen"].as_array().unwrap().len() == 1, "{made}, {keys}");
    let path = dir.path().join("out.wav");
    let offline = json!({"path": path, "start": 0, "end": BAR, "launches": [{"cell": cell}]});
    assert!(e.execute("grid.render", &offline).is_err());
}

#[test]
fn a_range_of_the_song_becomes_a_scene_and_a_scene_goes_back_into_the_song() {
    let dir = tempfile::tempdir().unwrap();
    let mut e = Engine::default();
    let path = wav(dir.path());
    let audio = id(&run(&mut e, "loops.insert", json!({"path": path, "at": 0})), "track");
    run(&mut e, "loops.insert", json!({"path": path, "track": audio, "at": 3 * BAR / 2}));
    let keys = id(&run(&mut e, "loops.insert", json!({"path": midi(dir.path()), "at": BAR})), "track");
    // Half a bar of the first region, a gap and half of the second one; the notes begin in the middle.
    let r = json!({"start": BAR / 2, "end": 5 * BAR / 2});
    run(&mut e, "edit.select", json!({"tracks": [audio, keys], "start": r["start"], "end": r["end"]}));
    let made = run(&mut e, "grid.scene_from_range", json!({"name": "Verse", "index": 0}));
    assert_eq!(made["cells"].as_array().unwrap().len(), 2);
    assert_eq!((scenes(e.session())[0].id, e.session().tracks.len()), (id(&made, "scene"), 2), "nothing is left on the side");
    let (_, _, of) = cell(e.session(), ClipId(made["cells"][0].as_u64().unwrap())).unwrap();
    assert!(of.looped && of.length == 2 * 3840);

    let before = e.session().tracks[0].clips().iter().map(|c| c.start).max().unwrap();
    let put = run(&mut e, "grid.scene_to_tracks", json!({"scene": "Verse", "at": BAR + 5}));
    assert_eq!((put["start"].as_i64(), put["end"].as_i64()), (Some(BAR), Some(3 * BAR)));
    assert_eq!(e.session().tracks[0].clips().iter().map(|c| c.start).max(), Some(before + 2 * BAR), "the rest moved later");
    run(&mut e, "edit.undo", json!({}));
    run(&mut e, "mix.mute", json!({"track": keys, "value": true}));
    let song = sound(e.session(), 4 * BAR);
    run(&mut e, "grid.scene_to_tracks", json!({"scene": "Verse", "at": 4 * BAR}));
    let now = sound(e.session(), 6 * BAR);
    let far = |i: i64| (now[0][(4 * BAR + i) as usize] - song[0][(BAR / 2 + i) as usize]).abs();
    assert!((0..2 * BAR).map(far).fold(0.0, f32::max) < 0.02, "it sounds as the song did");
    assert!(e.execute("grid.scene_from_range", &json!({"start": 40 * BAR, "end": 41 * BAR})).is_err(), "nothing there");
}

#[test]
fn a_drop_where_no_track_is_makes_one_that_sounds_the_same() {
    let dir = tempfile::tempdir().unwrap();
    let (mut e, [_, (keys, notes)]) = grid(dir.path());
    run(&mut e, "mix.instrument", json!({"track": keys, "plugin": "sampler"}));
    let made = run(&mut e, "grid.cell_to_tracks", json!({"cell": notes, "new_track": true, "at": 0}))["clips"][0].as_u64().unwrap();
    let (t, _) = e.session().find_clip(ClipId(made)).unwrap();
    let track = e.session().track(t).unwrap();
    assert!(t.0 != keys && e.session().tracks.last().unwrap().id == t);
    assert_eq!(track.instrument.as_ref().map(|i| i.plugin.clone()), Some("sampler".into()));
    assert_eq!((track.clips().len(), track.playlists.len()), (1, 1), "without what the other one has");
    let back = run(&mut e, "grid.cell_from_region", json!({"clip": made, "scene": 2, "new_track": true}));
    let (on, _, of) = cell(e.session(), ClipId(back["cells"][0].as_u64().unwrap())).unwrap();
    assert!(on != t && of.scene == 2);
}
