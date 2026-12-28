//! Warp on real sessions: hits whose places are known, heard through the same mix that plays and bounces.

use craft_audio::AudioBuffer;
use serde_json::{Value, json};
use soundcraft_engine::{Engine, io::add_source};
use soundcraft_model::{Clip, ClipId, FileFormat, Session, TrackKind};
use soundcraft_time::{Range, Samples};

/// A second; half of it is a beat at 120.
const SR: usize = 48_000;

fn hits(at: &[usize], len: usize) -> Vec<f32> {
    let mut x = vec![0.0f32; len];
    let mut seed = 5u32;
    for a in at {
        for i in 0..4_000 {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            if let Some(v) = x.get_mut(a + i) {
                *v += 0.5 * (seed as f32 / u32::MAX as f32 * 2.0 - 1.0) * (-(i as f32) / 600.0).exp();
            }
        }
    }
    x
}

/// A region at `start` on a track of its own that plays hits at `at`, four seconds long.
fn session(at: &[usize], start: Samples) -> (Engine, ClipId) {
    let mut s = Session::default();
    s.tempo.set_tempo(0, 120.0).unwrap();
    let t = s.add_track(TrackKind::Audio, soundcraft_model::ChannelFormat::Mono, Some("Drums"));
    let len = 4 * SR;
    let src = add_source(&mut s, "hits", AudioBuffer { sample_rate: SR as u32, channels: vec![hits(at, len)] }, None, FileFormat::Wav);
    let id = s.new_clip_id();
    s.track_mut(t).unwrap().playlist_mut().unwrap().clips.push(Clip::audio(id, "hits", src, 0, start, len as i64));
    s.edit.selected_tracks = vec![t];
    s.edit.selected_clips = vec![id];
    (Engine::new(s), id)
}

fn run(e: &mut Engine, id: &str, p: Value) -> Value {
    let v = e.execute(id, &p).unwrap_or_else(|err| panic!("{id} {p}: {err}"));
    let told = e.messages_since(0);
    assert!(told.iter().all(|m| !m.contains("Warp")), "{told:?}");
    v
}

fn heard(e: &Engine, range: Range) -> Vec<f32> {
    soundcraft_mix::render_range(e.session(), range, 512).swap_remove(0)
}

/// Where the sound rises from silence, over `secs` seconds.
fn onsets(e: &Engine, secs: usize) -> Vec<i64> {
    let x = heard(e, Range::new(0, (secs * SR) as i64));
    let mut found: Vec<i64> = Vec::new();
    let mut quiet = 2_000;
    for (i, v) in x.iter().enumerate() {
        if v.abs() > 0.02 {
            if quiet >= 1_500 {
                found.push(i as i64);
            }
            quiet = 0;
        } else {
            quiet += 1;
        }
    }
    found
}

#[track_caller]
fn at(found: &[i64], want: &[i64]) {
    assert!(found.len() == want.len() && found.iter().zip(want).all(|(f, w)| (f - w).abs() <= 48), "heard {found:?}, want {want:?}");
}

const BEATS: [usize; 7] = [0, 24_000, 48_000, 72_000, 96_000, 120_000, 144_000];

#[test]
fn warped_regions_stay_on_the_beat_when_the_tempo_changes() {
    for algorithm in ["slicing", "rhythmic", "monophonic", "polyphonic", "speed"] {
        let (mut e, id) = session(&BEATS, 48_000);
        let before = heard(&e, Range::new(0, 300_000));
        run(&mut e, "warp.track", json!({"algorithm": algorithm}));
        assert!(heard(&e, Range::new(0, 300_000)) == before, "{algorithm}: turning Warp on changes nothing");
        run(&mut e, "event.tempo", json!({"bpm": 100.0}));
        // A beat is 28 800 samples now, and the region began on the third one.
        let want: Vec<i64> = (2..9).map(|b| b * 28_800).collect();
        at(&onsets(&e, 6), &want);
        let c = e.session().find_clip(id).unwrap().1.clone();
        assert_eq!((c.start, c.length), (57_600, 230_400), "{algorithm}");
        run(&mut e, "event.tempo", json!({"bpm": 120.0}));
        assert!(heard(&e, Range::new(0, 300_000)) == before, "{algorithm}: back at the first tempo it is the recording again");
        run(&mut e, "edit.undo", json!({}));
        at(&onsets(&e, 6), &want);
        assert_eq!(e.session().sources.len(), 2, "{algorithm}: files no region plays are let go of");
    }
}

#[test]
fn a_tempo_change_inside_a_region_bends_it_there() {
    let (mut e, _) = session(&BEATS, 0);
    run(&mut e, "warp.track", json!({"on": true}));
    run(&mut e, "event.tempo", json!({"bpm": 90.0, "at": 48_000}));
    at(&onsets(&e, 6), &[0, 24_000, 48_000, 80_000, 112_000, 144_000, 176_000]);
}

#[test]
fn a_marker_moves_its_moment_and_leaves_the_rest() {
    let (mut e, id) = session(&BEATS, 0);
    run(&mut e, "warp.track", json!({"algorithm": "rhythmic"}));
    run(&mut e, "warp.marker_move", json!({"clip": id.0, "from": 48_000, "to": 52_000, "neighbours": true}));
    at(&onsets(&e, 4), &[0, 24_000, 52_000, 72_000, 96_000, 120_000, 144_000]);
    // Without neighbours the audio stretches as far as the markers there are: the ones just made.
    run(&mut e, "warp.marker_move", json!({"clip": id.0, "marker": 120_000, "to": 126_000}));
    let found = onsets(&e, 4);
    at(&found[..4], &[0, 24_000, 52_000, 72_000]);
    at(&found[5..6], &[126_000]);
    // Neither a cut nor a trim changes what is heard of it.
    let was = heard(&e, Range::new(0, 192_000));
    run(&mut e, "edit.separate", json!({"start": 60_000, "end": 60_000}));
    assert!(e.session().tracks[0].clips().len() > 1);
    let now = heard(&e, Range::new(0, 192_000));
    assert!(was == now, "first difference at {:?}", was.iter().zip(&now).position(|(a, b)| a != b));
    let second = e.session().tracks[0].clips()[1].id;
    run(&mut e, "warp.reset", json!({"clips": [second.0]}));
    let c = e.session().find_clip(second).unwrap().1;
    assert_eq!(c.start, 60_000, "a region without its markers begins where it did");
}

#[test]
fn quantizing_moves_the_hits_to_the_grid_and_can_be_taken_back() {
    let late = [0, 24_900, 47_100, 72_800, 95_000, 121_000, 144_600];
    let (mut e, id) = session(&late, 0);
    let refused = e.execute("region.set_params", &json!({"clip": id.0, "grid": "1/4"})).unwrap_err().to_string();
    assert!(refused.contains("warp.track"), "{refused}");
    run(&mut e, "warp.track", json!({"algorithm": "slicing"}));
    let before = heard(&e, Range::new(0, 192_000));
    run(&mut e, "region.set_params", json!({"clip": id.0, "grid": "1/4"}));
    at(&onsets(&e, 4), &BEATS.map(|b| b as i64));
    run(&mut e, "region.set_params", json!({"clip": id.0, "strength": 50}));
    at(&onsets(&e, 4), &[0, 24_450, 47_550, 72_400, 95_500, 120_500, 144_300]);
    assert!(e.execute("region.set_params", &json!({"clip": id.0, "transpose": 2})).is_err());
    run(&mut e, "region.set_params", json!({"clip": id.0, "grid": null, "strength": null}));
    assert!(heard(&e, Range::new(0, 192_000)) == before);
}

#[test]
fn slices_of_a_quantized_region_sound_like_it() {
    let (mut e, id) = session(&[0, 24_900, 47_100, 72_800, 95_000], 0);
    run(&mut e, "warp.track", json!({"algorithm": "rhythmic"}));
    run(&mut e, "region.set_params", json!({"clip": id.0, "grid": "1/4"}));
    let want = onsets(&e, 4);
    run(&mut e, "warp.slice", json!({"clip": id.0}));
    let clips = e.session().tracks[0].clips();
    assert_eq!(clips.len(), 5);
    assert!(clips.windows(2).all(|w| w[0].end() == w[1].start), "no gaps between them");
    at(&onsets(&e, 4), &want);
    // Each goes with the beat it is on.
    run(&mut e, "event.tempo", json!({"bpm": 60.0}));
    at(&onsets(&e, 6), &[0, 48_000, 96_000, 144_000, 192_000]);
}

#[test]
fn warp_off_plays_the_recording_and_keeps_the_markers() {
    let (mut e, id) = session(&BEATS, 0);
    let before = heard(&e, Range::new(0, 192_000));
    run(&mut e, "warp.track", json!({"on": true}));
    run(&mut e, "warp.marker_move", json!({"clip": id.0, "from": 48_000, "to": 52_000, "neighbours": true}));
    let warped = heard(&e, Range::new(0, 192_000));
    for (command, off, on) in [
        ("warp.track", json!({"on": false}), json!({"on": true})),
        ("warp.region", json!({"clip": id.0, "on": false}), json!({"clip": id.0, "on": true})),
    ] {
        run(&mut e, command, off);
        assert!(heard(&e, Range::new(0, 192_000)) == before, "{command}");
        run(&mut e, command, on);
        assert!(heard(&e, Range::new(0, 192_000)) == warped, "{command}");
    }
    // A process that writes the region's audio anew takes the markers with it: the new file has them in it.
    run(&mut e, "audiosuite.process", json!({"process": "reverse", "clips": [id.0]}));
    let region = run(&mut e, "warp.get", json!({"clip": id.0}))["regions"][0].clone();
    assert_eq!((region["markers"].as_array().map(Vec::len), region["rendered"].as_bool()), (Some(0), Some(false)), "{region}");
}

#[test]
fn edited_transients_are_what_quantizing_moves() {
    let (mut e, id) = session(&[0, 24_900, 60_000], 0);
    run(&mut e, "warp.track", json!({"algorithm": "slicing"}));
    let found = run(&mut e, "warp.get", json!({"clip": id.0}))["regions"][0]["transients"].clone();
    let second = found.as_array().unwrap().iter().map(|t| t["source"].as_i64().unwrap()).find(|t| (t - 24_900).abs() < 100).unwrap();
    run(&mut e, "warp.transient_remove", json!({"clip": id.0, "transient": second}));
    run(&mut e, "region.set_params", json!({"clip": id.0, "grid": "1/4"}));
    assert_eq!(onsets(&e, 2)[1], 24_900, "it is no transient any more");
    // Without the grid the hit plays where the recording has it again.
    run(&mut e, "region.set_params", json!({"clip": id.0, "grid": null}));
    run(&mut e, "warp.transient_add", json!({"clip": id.0, "at": 24_900}));
    run(&mut e, "region.set_params", json!({"clip": id.0, "grid": "1/4"}));
    at(&onsets(&e, 2)[..2], &[0, 24_000]);
}

#[test]
fn a_warped_region_takes_its_recording_along() {
    let (mut e, _) = session(&BEATS, 48_000);
    run(&mut e, "warp.track", json!({"on": true}));
    run(&mut e, "event.tempo", json!({"bpm": 100.0}));
    let slow: Vec<i64> = (2..9).map(|b| b * 28_800).collect();
    let fast: Vec<i64> = (2..9).map(|b| b * 24_000).collect();

    // Through a saved file.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("warped.scraft").to_string_lossy().into_owned();
    run(&mut e, "session.save_as", json!({"path": path}));
    let mut opened = Engine::new(Session::default());
    run(&mut opened, "session.open", json!({"path": path}));
    at(&onsets(&opened, 6), &slow);
    run(&mut opened, "event.tempo", json!({"bpm": 120.0}));
    at(&onsets(&opened, 6), &fast);

    // Into a session at the first tempo, by the clipboard and by a track import.
    run(&mut e, "edit.copy", json!({"start": 57_600, "end": 288_000}));
    let mut pasted = Engine::new(Session::default());
    pasted.clipboard = e.clipboard.clone();
    run(&mut pasted, "event.tempo", json!({"bpm": 120.0}));
    run(&mut pasted, "track.new", json!({"kind": "audio", "format": "mono"}));
    run(&mut pasted, "warp.track", json!({"on": true}));
    run(&mut pasted, "edit.paste", json!({"at": 48_000}));
    at(&onsets(&pasted, 6), &fast);
    let mut imported = Engine::new(Session::default());
    run(&mut imported, "event.tempo", json!({"bpm": 120.0}));
    run(&mut imported, "file.import_session_data", json!({"path": path}));
    let found = onsets(&imported, 6);
    let beats: Vec<i64> = found.windows(2).map(|w| w[1] - w[0]).collect();
    at(&beats, &[24_000; 6]);
}

#[test]
fn regions_of_a_take_folder_keep_their_sound_until_it_is_flattened() {
    let (mut e, a) = session(&[SR / 2, 2 * SR], 0);
    run(&mut e, "warp.track", json!({"on": true}));
    run(&mut e, "warp.marker_move", json!({"clip": a.0, "marker": SR / 2, "to": SR}));
    let (t, was) = e.session().find_clip(a).map(|(t, c)| (t, c.clone())).unwrap();
    let b = e.session_mut().new_clip_id();
    let raw = soundcraft_engine::warp::WarpClip::of(e.session(), &was).unwrap().source;
    e.session_mut().track_mut(t).unwrap().playlist_mut().unwrap().clips.push(Clip::audio(b, "two", soundcraft_model::SourceId(raw), 0, 0, SR as i64));
    let warped = was.source().unwrap();
    run(&mut e, "take.pack", json!({"clips": [a.0, b.0]}));
    // Whatever the comp plays now, the takes' files stay, and tempo changes and Warp leave the parts as they are.
    run(&mut e, "event.tempo", json!({"bpm": 90}));
    let part = e.session().all_clips().next().unwrap().clone();
    assert!(soundcraft_engine::warp::in_folder(&part) && e.session().source(warped).is_some());
    let refused = e.execute("warp.marker_move", &json!({"clip": part.id.0, "marker": SR, "to": 2 * SR})).unwrap_err();
    assert!(refused.to_string().contains("take folder"), "{refused}");
    let ids: Vec<u64> = e.session().all_clips().map(|c| c.id.0).collect();
    let before: Vec<_> = e.session().all_clips().map(|c| (c.start, c.length, c.source())).collect();
    run(&mut e, "event.tempo", json!({"bpm": 100}));
    assert_eq!(e.session().all_clips().map(|c| (c.start, c.length, c.source())).collect::<Vec<_>>(), before);
    run(&mut e, "take.flatten", json!({"clip": ids[0]}));
    let flat = e.session().all_clips().next().unwrap().id.0;
    run(&mut e, "warp.marker_move", json!({"clip": flat, "marker": SR / 2, "to": SR * 5 / 8}));
}

/// Dragged by its end or its start, a region plays all of its audio in the new time, and again when it is dragged back.
#[test]
fn a_region_stretched_by_an_edge_keeps_all_of_its_audio() {
    let (mut e, id) = session(&[SR, 2 * SR, 3 * SR], 0);
    let sr = SR as i64;
    let v = run(&mut e, "arrange.stretch", json!({"clip": id.0, "edge": "end", "to": 6 * sr}));
    assert_eq!((v["end"].as_i64(), v["ratio"].as_f64()), (Some(6 * sr), Some(1.5)));
    let near = |found: &[i64], want: &[f64]| {
        assert_eq!(found.len(), want.len(), "{found:?}");
        assert!(found.iter().zip(want).all(|(a, b)| (*a as f64 - b * SR as f64).abs() < 100.0), "{found:?} {want:?}");
    };
    near(&onsets(&e, 8), &[1.5, 3.0, 4.5]);
    run(&mut e, "arrange.stretch", json!({"clip": id.0, "edge": "start", "to": 3 * sr}));
    near(&onsets(&e, 8), &[3.75, 4.5, 5.25]);
    run(&mut e, "arrange.stretch", json!({"clip": id.0, "edge": "end", "to": 7 * sr}));
    let c = e.session().find_clip(id).unwrap().1.clone();
    assert_eq!(c.range(), Range::new(3 * sr, 7 * sr));
    assert_eq!(e.session().source(c.source().unwrap()).unwrap().name, "hits", "at its own speed the recording itself plays");
    // As far as the audio allows, and back in one step.
    run(&mut e, "arrange.stretch", json!({"clip": id.0, "edge": "end", "to": 60 * sr}));
    assert_eq!(e.session().find_clip(id).unwrap().1.length, 16 * sr);
    run(&mut e, "edit.undo", json!({}));
    assert_eq!(e.session().find_clip(id).unwrap().1, &c);
}
