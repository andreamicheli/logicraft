//! Edits that wait for audio rendered on another thread come out as those that don't.

use serde_json::{Value, json};
use soundcraft_dsp::watch::Watch;
use soundcraft_engine::Engine;
use soundcraft_model::{ChannelFormat, Clip, FileFormat, Session, TrackKind};
use std::sync::Arc;

fn engine() -> Engine {
    let mut s = Session::default();
    let t = s.add_track(TrackKind::Audio, ChannelFormat::Mono, Some("Drums"));
    let mut x = vec![0.0f32; 192_000];
    for a in [24_000, 72_000, 120_000, 168_000] {
        x[a..a + 4_000].iter_mut().enumerate().for_each(|(i, v)| *v = if i % 7 < 3 { 0.6 } else { -0.5 } * (-(i as f32) / 700.0).exp());
    }
    let audio = craft_audio::AudioBuffer { sample_rate: 48_000, channels: vec![x] };
    let src = soundcraft_engine::io::add_source(&mut s, "drums", audio, None, FileFormat::Wav);
    let id = s.new_clip_id();
    s.track_mut(t).unwrap().playlist_mut().unwrap().clips.push(Clip::audio(id, "Drums", src, 0, 0, 192_000));
    let mut e = Engine::new(s);
    e.execute("warp.track", &json!({"tracks": [t.0], "algorithm": "rhythmic"})).unwrap();
    e
}

fn clip(e: &Engine) -> Clip {
    e.session().all_clips().next().unwrap().clone()
}

fn moved(e: &Engine, to: i64) -> Value {
    json!({"clip": clip(e).id.0, "marker": 72_000, "to": to})
}

/// Does the work of everything that waits, on another thread. Returns how often there was some.
fn finish(e: &mut Engine) -> usize {
    let mut goes = 0;
    while let Some(p) = e.pending_render() {
        let (serial, work) = (p.serial(), p.work());
        let done = std::thread::spawn(move || work.run(&Arc::new(Watch::default()))).join().unwrap().unwrap();
        e.finish_render(serial, done);
        goes += 1;
    }
    assert!(e.made_renders().iter().all(|(_, _, made)| made.is_ok()));
    goes
}

fn sound(e: &Engine) -> Vec<f32> {
    soundcraft_mix::render_range(e.session(), soundcraft_time::Range::new(0, 200_000), 512).swap_remove(0)
}

#[test]
fn an_edit_that_waits_ends_as_one_that_does_not() {
    let (mut now, mut later) = (engine(), engine());
    later.defer_renders(true);
    let (steps, before) = (later.undo_history().len(), later.session_arc());
    now.execute("warp.marker_move", &moved(&now, 80_000)).unwrap();
    later.execute("warp.marker_move", &moved(&later, 80_000)).unwrap();
    assert!(!later.edited_since(&before) && later.undo_history().len() == steps, "nothing changes until the audio is there");
    // Looking elsewhere meanwhile is no reason to do it over, and stays.
    later.execute("view.zoom_in", &json!({})).unwrap();
    let zoom = later.session().edit.zoom.samples_per_px;
    assert_eq!(finish(&mut later), 1);
    assert_eq!(later.session().edit.zoom.samples_per_px, zoom);
    assert_eq!(later.undo_history().len(), steps + 1);
    assert_eq!(clip(&later), clip(&now));
    assert!(sound(&later) == sound(&now));
    assert!(later.undo() && !later.edited_since(&before));
}

#[test]
fn edits_meanwhile_go_on_and_later_ones_wait_in_line() {
    let mut e = engine();
    e.defer_renders(true);
    e.execute("warp.marker_move", &moved(&e, 80_000)).unwrap();
    let second = json!({"clip": clip(&e).id.0, "marker": 120_000, "to": 130_000});
    e.execute("warp.marker_move", &second).unwrap();
    e.execute("clip.gain", &json!({"clips": [clip(&e).id.0], "db": -6.0})).unwrap();
    assert_eq!((clip(&e).gain_db, e.renders_waiting().count()), (-6.0, 2));
    finish(&mut e);
    let got = e.execute("warp.get", &json!({"clip": clip(&e).id.0})).unwrap();
    let markers: Vec<i64> = got["regions"][0]["markers"].as_array().unwrap().iter().filter_map(|m| m["at"].as_i64()).collect();
    assert!(
        clip(&e).gain_db == -6.0 && markers.iter().any(|m| (m - 80_000).abs() < 3) && markers.iter().any(|m| (m - 130_000).abs() < 3),
        "{markers:?}"
    );
}

#[test]
fn undo_and_stopping_leave_everything_as_it_was() {
    let mut e = engine();
    e.defer_renders(true);
    let before = e.session_arc();
    e.execute("warp.marker_move", &moved(&e, 80_000)).unwrap();
    let work = e.pending_render().unwrap().work();
    let watch = Arc::new(Watch::default());
    watch.stop();
    assert!(work.run(&watch).is_none());
    assert!(e.undo() && e.pending_render().is_none() && !e.edited_since(&before));
}

#[test]
fn the_ticks_of_a_drag_are_one_step_however_long_they_wait() {
    let mut e = engine();
    e.defer_renders(true);
    let steps = e.undo_history().len();
    let tick = |e: &mut Engine, to: i64| e.execute_merged("warp.marker_move", &moved(e, to), "drag").unwrap();
    tick(&mut e, 76_000);
    finish(&mut e);
    tick(&mut e, 80_000);
    tick(&mut e, 82_000);
    assert_eq!(e.renders_waiting().count(), 1, "the last tick is the one that counts");
    tick(&mut e, 76_000);
    assert_eq!(e.renders_waiting().count(), 0, "nor does one wait that was taken back");
    tick(&mut e, 84_000);
    e.end_merge();
    finish(&mut e);
    assert_eq!(e.undo_history().len(), steps + 1);
    let mut now = engine();
    now.execute("warp.marker_move", &moved(&now, 84_000)).unwrap();
    assert!(sound(&e) == sound(&now));
}

#[test]
fn file_changes_and_transients_wait_too_and_come_out_the_same() {
    let (mut now, mut later) = (engine(), engine());
    later.defer_renders(true);
    let id = clip(&now).id.0;
    for (cmd, p) in [
        ("file.process", json!({"clip": id, "op": "gain", "db": -6.0, "start": 20_000, "end": 90_000})),
        ("warp.detect", json!({"clip": id, "sensitivity": 0.9})),
    ] {
        let before = later.session_arc();
        now.execute(cmd, &p).unwrap();
        later.execute(cmd, &p).unwrap();
        assert!(!later.edited_since(&before) && later.pending_render().is_some(), "{cmd} waits");
        finish(&mut later);
        assert_eq!(later.undo_history().len(), now.undo_history().len(), "{cmd}");
        assert_eq!(clip(&later), clip(&now));
    }
    assert!(sound(&later) == sound(&now));
    // Cancelled, nothing happened.
    let before = later.session_arc();
    later.execute("file.process", &json!({"clip": id, "op": "gain", "db": 3.0})).unwrap();
    assert!(later.cancel_renders() && !later.edited_since(&before));
}

/// A stereo track with `seconds` of audio on it.
fn long(seconds: usize) -> (Engine, u64, u64) {
    let mut s = Session::default();
    let t = s.add_track(TrackKind::Audio, ChannelFormat::Stereo, Some("Take"));
    let ramp = |k: f32| (0..48_000 * seconds).map(|i| (i as f32 / 900.0 * k).sin() * 0.5).collect::<Vec<f32>>();
    let audio = craft_audio::AudioBuffer { sample_rate: 48_000, channels: vec![ramp(1.0), ramp(1.3)] };
    let src = soundcraft_engine::io::add_source(&mut s, "take", audio, None, FileFormat::Wav);
    let id = s.new_clip_id();
    s.track_mut(t).unwrap().playlist_mut().unwrap().clips.push(Clip::audio(id, "Take", src, 0, 0, 48_000 * seconds as i64));
    (Engine::new(s), t.0, id.0)
}

#[test]
fn a_long_command_done_elsewhere_ends_as_one_done_here() {
    // More than is worked through at once: of what is only copied, that is a lot.
    const LONG: usize = 90;
    let (_, t, c) = long(1);
    for (seconds, id, params) in [
        (LONG, "clip.reverse", json!({"clip": c})),
        (15, "audiosuite.process", json!({"clips": [c], "process": "normalize"})),
        (LONG, "edit.consolidate", json!({"tracks": [t], "start": 0, "end": 48_000 * LONG})),
        (LONG, "track.split_into_mono", json!({"tracks": [t]})),
        (15, "track.freeze", json!({"tracks": [t], "value": true})),
    ] {
        let (mut now, mut later) = (long(seconds).0, long(seconds).0);
        later.defer_renders(true);
        let (before, steps) = (later.session_arc(), later.undo_history().len());
        let answer = now.execute(id, &params).unwrap();
        assert!(later.execute(id, &params).unwrap().is_null(), "{id} is not made yet");
        assert!(!later.edited_since(&before));
        later.execute("view.zoom_in", &json!({})).unwrap();
        let zoom = later.session().edit.zoom.samples_per_px;
        let (serial, work) = later.pending_render().map(|p| (p.serial(), p.work())).unwrap();
        let done = std::thread::spawn(move || work.run(&Arc::new(Watch::default()))).join().unwrap().unwrap();
        later.finish_render(serial, done);
        let made = later.made_renders();
        assert!(matches!(&made[..], [(_, _, Ok(v))] if *v == answer), "{id} answers the same: {made:?} and {answer}");
        assert_eq!(later.session().tracks, now.session().tracks, "{id}");
        assert_eq!(later.session().edit.zoom.samples_per_px, zoom, "the view stays where it was moved to");
        assert_eq!(later.undo_history().len(), steps + 1);
        later.execute("edit.undo", &json!({})).unwrap();
        assert!(!later.edited_since(&before), "{id} is one step to undo");
    }
}

#[test]
fn a_long_command_works_on_what_was_selected_when_it_was_asked_for() {
    let (mut e, t, c) = long(90);
    e.defer_renders(true);
    e.execute("edit.select", &json!({"clips": [c]})).unwrap();
    assert!(e.execute("clip.reverse", &json!({})).unwrap().is_null());
    // The document changes and something else is selected before it is done.
    e.execute("track.rename", &json!({"track": t, "name": "Other"})).unwrap();
    e.execute("edit.select", &json!({"clips": []})).unwrap();
    assert!(finish(&mut e) > 1, "it is done again on the document as it is now");
    assert!(soundcraft_engine::cmd::reverse::reversed(&clip(&e)));
    assert_eq!(e.session().tracks[0].name, "Other");
    assert!(e.session().edit.selected_clips.is_empty(), "the selection stays as it was made since");
}
