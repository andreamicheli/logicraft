//! What an agent reads of a session it can't see, and of audio it can't hear.

use craft_audio::{AudioBuffer, BitDepth, EncodeFormat, EncodeOptions};
use serde_json::{Value, json};
use soundcraft_engine::Engine;

fn run(e: &mut Engine, id: &str, params: Value) -> Value {
    e.execute(id, &params).unwrap_or_else(|why| panic!("{id}: {why}"))
}

fn names(list: &Value, key: &str) -> Vec<String> {
    list.as_array().unwrap().iter().map(|x| x[key].as_str().unwrap_or("").to_owned()).collect()
}

#[test]
fn a_session_is_described_by_its_sections_tracks_and_harmony() {
    let mut e = Engine::default();
    run(&mut e, "event.add_key_change", json!({"key": "Amin", "at": 0}));
    run(&mut e, "chords.add", json!({"symbol": "Am7", "bar": 1, "bars": 2}));
    run(&mut e, "markers.add", json!({"name": "Verse", "at": "1|1|000"}));
    run(&mut e, "markers.add", json!({"name": "Hook", "at": "5|1|000"}));
    run(&mut e, "track.new", json!({"kind": "instrument", "name": "Low", "instrument": "subtractive_synth"}));
    run(&mut e, "track.new", json!({"kind": "instrument", "name": "Snare Top"}));
    run(
        &mut e,
        "midi.new_clip",
        json!({"track": "Low", "start": 0, "end": "9|1|000", "notes": [{"pitch": 33, "length_ticks": 3840}, {"pitch": 40}]}),
    );
    run(&mut e, "midi.new_clip", json!({"track": "Snare Top", "start": "5|1|000", "end": "9|1|000", "notes": [{"pitch": 61}]}));
    let was = e.session_arc();
    let all = run(&mut e, "session.describe", json!({}));
    assert!(std::sync::Arc::ptr_eq(&was, &e.session_arc()), "it only reads");
    assert_eq!((all["bars"].as_f64(), all["key"]["set"].as_bool()), (Some(8.0), Some(true)));
    assert_eq!(names(&all["sections"], "name"), ["Verse", "Hook"]);
    assert_eq!(all["sections"][0]["tracks"], json!(["Low"]));
    assert_eq!(all["sections"][1]["tracks"], json!(["Low", "Snare Top"]));
    assert_eq!((all["sections"][1]["bar"].as_f64(), all["sections"][1]["bars"].as_f64()), (Some(5.0), Some(4.0)));
    assert_eq!(names(&all["chords"], "symbol"), ["Am7"]);
    assert_eq!(all["pitch_classes"], json!(["A", "E"]), "by length, without the drums");
    let roles: Vec<_> = all["tracks"].as_array().unwrap().iter().map(|t| (t["role"].clone(), t["role_from"].clone())).collect();
    assert_eq!(roles, [(json!("bass"), json!("notes")), (json!("drums"), json!("name"))]);
    // An arrangement says more than markers.
    run(&mut e, "arrangement.add", json!({"name": "Drop", "at": "3|1|000"}));
    assert_eq!(names(&run(&mut e, "session.describe", json!({}))["sections"], "name"), ["Drop"]);
    // A page of one, then the rest.
    let first = run(&mut e, "session.describe", json!({"limit": 1}));
    let second = run(&mut e, "session.describe", json!({"limit": 1, "offset": first["next_offset"]}));
    assert_eq!((&first["tracks"][0], &second["tracks"][0]), (&all["tracks"][0], &all["tracks"][1]));
    assert!(second["next_offset"].is_null());
}

fn band(v: &Value, name: &str) -> f64 {
    let all = v["bands"].as_array().unwrap();
    all.iter().find(|b| b["band"] == name).and_then(|b| b["share_db"].as_f64()).unwrap_or(-144.0)
}

#[test]
fn an_analysis_tells_a_clipped_file_from_a_clean_one_and_low_from_high() {
    let dir = tempfile::tempdir().unwrap();
    let wave = |name: &str, hz: f32, gain: f32, right: f32| {
        let left: Vec<f32> = (0..96_000).map(|i| ((i as f32 * hz * std::f32::consts::TAU / 48_000.0).sin() * gain).clamp(-1.0, 1.0)).collect();
        let buf = AudioBuffer { sample_rate: 48_000, channels: vec![left.clone(), left.iter().map(|x| x * right).collect()] };
        let path = dir.path().join(name);
        std::fs::write(&path, craft_audio::encode(&buf, &EncodeOptions::new(EncodeFormat::Wav).with_bit_depth(BitDepth::Int24)).unwrap()).unwrap();
        path
    };
    let mut e = Engine::default();
    let mut of = |path: &std::path::Path| run(&mut e, "audio.analyze", json!({"path": path}));
    let clean = of(&wave("clean.wav", 100.0, 0.25, 1.0));
    let clipped = of(&wave("clipped.wav", 5000.0, 4.0, -1.0));
    assert_eq!((clean["clipping"]["runs"].as_u64(), &clean["findings"]), (Some(0), &json!([])));
    assert!(clipped["clipping"]["runs"].as_u64() > Some(100));
    assert!(clipped["lufs"].as_f64() > clean["lufs"].as_f64());
    assert!(band(&clean, "bass") > -1.0 && band(&clean, "high") < -30.0, "{clean}");
    assert!(band(&clipped, "high") > band(&clipped, "bass"));
    assert_eq!((clean["stereo"]["correlation"].as_f64(), clipped["stereo"]["correlation"].as_f64()), (Some(1.0), Some(-1.0)));
    let words = clipped["findings"].to_string();
    assert!(words.contains("clips") && words.contains("mono"), "{words}");
    assert!(clean["sections"].as_array().is_some_and(|parts| parts.len() > 1));
}

#[test]
fn a_mix_is_measured_as_its_bounce_and_by_section_and_track() {
    let dir = tempfile::tempdir().unwrap();
    let mut e = Engine::default();
    for (name, pitch, db) in [("Low", 36, 0), ("High", 84, -12)] {
        run(&mut e, "track.new", json!({"kind": "instrument", "name": name, "format": "stereo", "instrument": "subtractive_synth"}));
        run(&mut e, "midi.new_clip", json!({"track": name, "start": 0, "end": "3|1|000", "notes": [{"pitch": pitch, "length_ticks": 3840}]}));
        run(&mut e, "mix.volume", json!({"track": name, "db": db}));
    }
    run(&mut e, "markers.add", json!({"name": "On", "at": 0}));
    run(&mut e, "markers.add", json!({"name": "Off", "at": "2|3|000"}));
    let path = dir.path().join("mix.wav");
    let bounced = run(&mut e, "file.bounce_mix", json!({"path": path, "bit_depth": "32f", "start": 0, "end": "3|1|000"}));
    let file = run(&mut e, "audio.analyze", json!({"path": path}));
    let was = e.session_arc();
    let mix = run(&mut e, "audio.analyze", json!({"tracks": ["Low", "High"]}));
    assert!(std::sync::Arc::ptr_eq(&was, &e.session_arc()), "it only reads");
    let near = |a: &Value, b: &Value| (a.as_f64().unwrap() - b.as_f64().unwrap()).abs() < 0.11;
    assert!(near(&mix["lufs"], &bounced["lufs"]) && near(&file["lufs"], &bounced["lufs"]), "{mix} {bounced}");
    assert_eq!(names(&mix["sections"], "name"), ["On", "Off"]);
    // Sections can overlap: a selection over all of it is as loud as the whole.
    run(&mut e, "markers.add", json!({"name": "All", "kind": "selection", "start": 0, "end": "3|1|000"}));
    let again = run(&mut e, "audio.analyze", json!({}));
    let all = again["sections"].as_array().unwrap().iter().find(|x| x["name"] == "All").unwrap();
    assert!(near(&all["lufs"], &mix["lufs"]), "{again}");
    assert!(mix["sections"][0]["lufs"].as_f64() > Some(mix["sections"][1]["lufs"].as_f64().unwrap_or(-144.0)));
    let [low, high] = mix["tracks"].as_array().unwrap().as_slice() else { panic!("{mix}") };
    assert!(low["lufs"].as_f64() > high["lufs"].as_f64());
    assert!(band(low, "bass") > band(high, "bass"));
    assert!(e.execute("audio.analyze", &json!({"path": path, "tracks": ["Low"]})).is_err());
    assert!(e.execute("audio.analyze", &json!({"start": 100, "end": 100})).is_err());
}
