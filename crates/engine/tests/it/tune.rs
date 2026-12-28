//! Tune on real sessions, measured in what plays and bounces.

use craft_audio::AudioBuffer;
use serde_json::{Value, json};
use soundcraft_dsp::pitch_track::{midi, track};
use soundcraft_engine::{Engine, io::add_source};
use soundcraft_model::{ChannelFormat, Clip, ClipId, FileFormat, Session, TrackKind};
use soundcraft_time::Range;

/// Half a second is a beat at 120.
const SR: usize = 48_000;
const HALF: usize = SR / 2;

/// Half a second of a voice at each of `notes`.
fn voice(notes: &[f64]) -> Vec<f32> {
    let mut phase = 0.0f64;
    (0..notes.len() * HALF)
        .map(|i| {
            phase += 440.0 * 2f64.powf((notes[i / HALF] - 69.0) / 12.0) / SR as f64;
            (1..12).map(|k| (std::f64::consts::TAU * phase * f64::from(k)).sin() / f64::from(k)).sum::<f64>() as f32 * 0.2
        })
        .collect()
}

fn session(notes: &[f64]) -> (Engine, Value) {
    let mut s = Session::default();
    s.tempo.set_tempo(0, 120.0).unwrap();
    let t = s.add_track(TrackKind::Audio, ChannelFormat::Mono, Some("Voice"));
    let x = voice(notes);
    let len = x.len() as i64;
    let src = add_source(&mut s, "voice", AudioBuffer { sample_rate: SR as u32, channels: vec![x] }, None, FileFormat::Wav);
    let id = s.new_clip_id();
    s.track_mut(t).unwrap().playlist_mut().unwrap().clips.push(Clip::audio(id, "voice", src, 0, 0, len));
    s.edit.selected_tracks = vec![t];
    (Engine::new(s), json!(id.0))
}

#[track_caller]
fn run(e: &mut Engine, id: &str, p: Value) -> Value {
    e.execute(id, &p).unwrap_or_else(|err| panic!("{id} {p}: {err}"))
}

fn heard(e: &Engine, halves: usize) -> Vec<f32> {
    soundcraft_mix::render_range(e.session(), Range::new(0, (halves * HALF) as i64), 512).swap_remove(0)
}

/// The pitch in the middle of each half second.
fn pitches(e: &Engine, halves: usize) -> Vec<f64> {
    let t = track(&heard(e, halves), SR as f32);
    (0..halves).map(|i| t.at((i * HALF + HALF / 2) as f64).map_or(0.0, midi)).collect()
}

#[track_caller]
fn near(got: &[f64], want: &[f64]) {
    assert!(got.len() == want.len() && got.iter().zip(want).all(|(g, w)| (g - w).abs() < 0.04), "got {got:?}, want {want:?}");
}

fn names(e: &mut Engine, clip: &Value) -> Vec<Value> {
    run(e, "tune.get", json!({"clip": clip}))["notes"].as_array().unwrap().clone()
}

const SUNG: [f64; 4] = [57.3, 60.8, 64.2, 58.6];

#[test]
fn notes_are_put_in_tune_and_back() {
    let (mut e, clip) = session(&SUNG);
    let before = heard(&e, 4);
    let found = names(&mut e, &clip);
    near(&found.iter().map(|n| n["sung"].as_f64().unwrap()).collect::<Vec<_>>(), &SUNG);

    run(&mut e, "tune.perfect", json!({"clip": clip}));
    near(&pitches(&e, 4), &[57.0, 61.0, 64.0, 59.0]);
    // C major has neither C sharp nor, at half the amount, a full step.
    run(&mut e, "tune.quantize", json!({"clip": clip, "scale": "major", "root": 0, "amount": 50}));
    near(&pitches(&e, 4), &[57.15, 60.4, 64.1, 58.8]);
    run(&mut e, "tune.set", json!({"clip": clip, "notes": [found[3]["note"]], "by": 3}));
    near(&pitches(&e, 4), &[57.15, 60.4, 64.1, 61.8]);
    run(&mut e, "edit.undo", json!({}));
    near(&pitches(&e, 4), &[57.15, 60.4, 64.1, 58.8]);

    run(&mut e, "tune.revert", json!({"clip": clip, "notes": [found[0]["note"]]}));
    near(&pitches(&e, 4), &[57.3, 60.4, 64.1, 58.8]);
    run(&mut e, "tune.revert", json!({"clip": clip}));
    assert!(heard(&e, 4) == before, "reverted, the region is the recording again");
}

#[test]
fn a_note_moves_and_its_neighbours_make_room() {
    let (mut e, clip) = session(&SUNG);
    let found = names(&mut e, &clip);
    let at = found[1]["start"].as_i64().unwrap();
    let moved = run(&mut e, "tune.move", json!({"clip": clip, "note": found[1]["note"], "start": at + 9_600}));
    assert_eq!(moved["start"], json!(at + 9_600));
    let now = names(&mut e, &clip);
    assert_eq!((&now[1]["end"], &now[0]["start"], &now[3]["start"]), (&found[1]["end"], &found[0]["start"], &found[3]["start"]));
    // What was the second note's first 200 ms belongs to the first one now, at its pitch.
    let t = track(&heard(&e, 4), SR as f32);
    let sung = |at: i64| midi(t.at(at as f64).unwrap());
    near(&[sung(at + 7_000), sung(at + 12_000)], &SUNG[..2]);
}

#[test]
fn notes_are_split_and_merged() {
    let (mut e, clip) = session(&SUNG);
    let found = names(&mut e, &clip);
    let parts = run(&mut e, "tune.split", json!({"clip": clip, "at": 12_000}));
    run(&mut e, "tune.set", json!({"clip": clip, "notes": [parts["notes"][1]], "pitch": 60}));
    let t = track(&heard(&e, 4), SR as f32);
    near(&[midi(t.at(6_000.0).unwrap()), midi(t.at(18_000.0).unwrap())], &[57.3, 60.0]);
    run(&mut e, "tune.merge", json!({"clip": clip, "notes": parts["notes"]}));
    let now = names(&mut e, &clip);
    assert_eq!(now.len(), found.len());
    near(&[now[0]["sung"].as_f64().unwrap()], &[57.3]);
    assert!(e.execute("tune.merge", &json!({"clip": clip, "notes": [now[0]["note"], now[2]["note"]]})).is_err(), "only neighbours merge");
}

#[test]
fn the_notes_become_a_midi_region_in_the_same_place() {
    let (mut e, clip) = session(&SUNG);
    run(&mut e, "tune.set", json!({"clip": clip, "by": 12}));
    let made = run(&mut e, "tune.to_midi", json!({"clip": clip}));
    let s = e.session();
    let c = s.find_clip(ClipId(made["clip"].as_u64().unwrap())).unwrap().1;
    let audio = s.find_clip(ClipId(clip.as_u64().unwrap())).unwrap().1;
    assert_eq!((c.start, c.length), (audio.start, audio.length));
    let soundcraft_model::ClipContent::Midi { sequence: seq, .. } = &c.content else { panic!("not MIDI") };
    assert_eq!(seq.notes.iter().map(|n| n.pitch).collect::<Vec<_>>(), [69, 73, 76, 71]);
    let beat = s.tempo.samples_to_ticks(HALF as i64, s.sample_rate);
    assert!(seq.notes.iter().zip(0..).all(|(n, i)| (n.start - i * beat).abs() < beat / 10), "{:?}", seq.notes);
}

#[test]
fn a_zero_crossing_is_found_next_to_a_place() {
    let (mut e, clip) = session(&[69.0]);
    let found = run(&mut e, "file.zero_crossing", json!({"clip": clip, "at": 5_020}))["at"].as_i64().unwrap() as usize;
    let x = heard(&e, 1);
    let loudest = x[4_900..5_100].iter().fold(0.0f32, |m, v| m.max(v.abs()));
    assert!((4_900..5_100).contains(&found) && x[found].abs() < 0.2 * loudest, "{found}: {} of {loudest}", x[found]);
}
