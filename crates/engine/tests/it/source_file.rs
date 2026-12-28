//! Changing the file behind a region: what plays, and that the original stays.

use craft_audio::AudioBuffer;
use serde_json::{Value, json};
use soundcraft_engine::{Engine, io::add_source};
use soundcraft_model::{ChannelFormat, Clip, ClipId, FileFormat, Session, TrackKind};
use soundcraft_time::Range;

/// A second of a slow ramp-like tone, and two regions that play its first and second half.
fn session() -> (Engine, [u64; 2]) {
    let mut s = Session::default();
    let t = s.add_track(TrackKind::Audio, ChannelFormat::Mono, Some("A"));
    let x: Vec<f32> = (0..48_000).map(|i| 0.1 + 0.25 * (i as f32 * 0.02).sin() * (1.0 + i as f32 / 48_000.0)).collect();
    let src = add_source(&mut s, "a", AudioBuffer { sample_rate: 48_000, channels: vec![x] }, None, FileFormat::Wav);
    let ids = [0, 1].map(|i| {
        let id = s.new_clip_id();
        s.track_mut(t).unwrap().playlist_mut().unwrap().clips.push(Clip::audio(id, format!("a{i}"), src, i * 24_000, i * 24_000, 24_000));
        id.0
    });
    s.edit.selected_tracks = vec![t];
    (Engine::new(s), ids)
}

#[track_caller]
fn run(e: &mut Engine, id: &str, p: Value) -> Value {
    e.execute(id, &p).unwrap_or_else(|err| panic!("{id} {p}: {err}"))
}

fn heard(e: &Engine) -> Vec<f32> {
    soundcraft_mix::render_range(e.session(), Range::new(0, 48_000), 512).swap_remove(0)
}

fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0, |m, v| m.max(v.abs()))
}

#[test]
fn a_change_to_the_file_is_heard_in_every_region_and_undone() {
    let (mut e, ids) = session();
    let before = heard(&e);
    // What the track makes of a full-scale file.
    let level = before[100] / (0.1 + 0.25 * 2.0f32.sin() * (1.0 + 100.0 / 48_000.0));
    let mut change = |op: Value| {
        let mut p = op;
        p["clip"] = json!(ids[0]);
        assert_eq!(run(&mut e, "file.process", p)["regions"], 2);
        let x = heard(&e);
        assert_eq!(e.session().sources.len(), 2, "the original is still there");
        run(&mut e, "edit.undo", json!({}));
        assert!(heard(&e) == before);
        x
    };
    let x = change(json!({"op": "normalize", "db": -6}));
    assert!((peak(&x) - 0.5012 * level).abs() < 1e-3, "{}", peak(&x));
    let x = change(json!({"op": "gain", "db": -20, "start": 10_000, "end": 40_000}));
    assert!((x[24_010] - before[24_010] * 0.1).abs() < 1e-3 && x[5_000] == before[5_000] && x[45_000] == before[45_000]);
    let x = change(json!({"op": "silence", "start": 30_000, "end": 40_000}));
    assert!(peak(&x[30_200..39_800]) == 0.0 && x[29_000] == before[29_000]);
    // No step where the changed part begins and ends.
    let step = |x: &[f32]| x.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
    assert!(step(&x) < 2.0 * step(&before), "{} {}", step(&x), step(&before));
    let x = change(json!({"op": "reverse"}));
    assert!((x[1_000] - before[46_999]).abs() < 1e-4);
    let x = change(json!({"op": "remove_dc"}));
    assert!((x.iter().sum::<f32>() / 48_000.0).abs() < 1e-3);
    let x = change(json!({"op": "fade_in", "end": 20_000}));
    assert!(x[100].abs() < 0.01 && x[30_000] == before[30_000]);
}

#[test]
fn trimming_the_file_keeps_what_plays_where_it_was() {
    let (mut e, ids) = session();
    let before = heard(&e);
    assert!(
        e.execute("file.process", &json!({"clip": ids[0], "op": "trim", "start": 5_000, "end": 40_000})).is_err(),
        "the other region plays the rest"
    );
    run(&mut e, "file.process", json!({"clip": ids[0], "op": "trim", "start": 5_000, "end": 48_000}));
    let x = heard(&e);
    assert!(peak(&x[..4_990]) == 0.0 && x[5_100..] == before[5_100..]);
}

#[test]
fn a_tuned_region_keeps_its_notes_when_the_file_changes() {
    let mut s = Session::default();
    let t = s.add_track(TrackKind::Audio, ChannelFormat::Mono, None);
    let x: Vec<f32> = (0..48_000).map(|i| (i as f32 * 220.0 * std::f32::consts::TAU / 48_000.0).sin() * 0.3).collect();
    let src = add_source(&mut s, "v", AudioBuffer { sample_rate: 48_000, channels: vec![x] }, None, FileFormat::Wav);
    let id: ClipId = s.new_clip_id();
    s.track_mut(t).unwrap().playlist_mut().unwrap().clips.push(Clip::audio(id, "v", src, 0, 0, 48_000));
    let mut e = Engine::new(s);
    run(&mut e, "tune.set", json!({"clip": id.0, "by": 2}));
    run(&mut e, "file.process", json!({"clip": id.0, "op": "gain", "db": -12}));
    let x = heard(&e);
    let hz = soundcraft_dsp::pitch_track::track(&x, 48_000.0).at(24_000.0).unwrap();
    assert!((hz - 246.94).abs() < 0.5 && peak(&x[4_800..43_000]) < 0.12, "{hz} Hz, {}", peak(&x));
    assert!(e.execute("file.process", &json!({"clip": id.0, "op": "reverse"})).is_err());
}
