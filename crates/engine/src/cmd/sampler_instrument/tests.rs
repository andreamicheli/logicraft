use std::path::PathBuf;

use craft_audio::{AudioBuffer, BitDepth, EncodeFormat, EncodeOptions};
use serde_json::{Value, json};
use soundcraft_model::ClipContent;
use soundcraft_time::Range;

use super::note_in_name;
use crate::Engine;

/// A scratch folder for one test.
fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sc-sampler2-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Writes generated audio (nothing recorded or third-party) as a 16-bit WAV.
fn wav(path: &std::path::Path, data: Vec<f32>) {
    let buf = AudioBuffer { sample_rate: 48_000, channels: vec![data] };
    let opts = EncodeOptions::new(EncodeFormat::Wav).with_bit_depth(BitDepth::Int16);
    std::fs::write(path, craft_audio::encode(&buf, &opts).unwrap()).unwrap();
}

fn tone(freq: f32, len: usize) -> Vec<f32> {
    (0..len).map(|i| 0.5 * (std::f32::consts::TAU * freq * i as f32 / 48_000.0).sin()).collect()
}

/// Four decaying tone bursts, one every half second, as of a two-bar loop's hits at 120 bpm.
fn hits() -> Vec<f32> {
    (0..96_000).map(|i| 0.8 * (-((i % 24_000) as f32) / 2000.0).exp() * (i as f32 * 0.07 * (1 + i / 24_000) as f32).sin()).collect()
}

fn id(v: &Value, key: &str) -> u64 {
    v[key].as_u64().unwrap()
}

fn render(e: &Engine, frames: i64) -> Vec<f32> {
    soundcraft_mix::render_range(e.session(), Range::new(0, frames), 512).swap_remove(0)
}

fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0f32, |m, v| m.max(v.abs()))
}

#[test]
fn a_sliced_loop_turns_into_a_region_that_replays_it_and_survives_a_save() {
    let d = dir("slice");
    let file = d.join("loop.wav");
    wav(&file, hits());
    let mut e = Engine::default();
    let r = e.execute("sampler.create_track", &json!({"path": file.to_string_lossy()})).unwrap();
    let t = id(&r, "track");
    let found = e.execute("sampler.slice", &json!({"track": t, "by": "transients"})).unwrap();
    assert_eq!(found["slices"].as_array().unwrap().len(), 4, "{found}");
    let r = e.execute("sampler.slices_to_region", &json!({"track": t, "at": 0})).unwrap();
    assert_eq!(r["notes"], 4);
    let loud = |out: &[f32]| {
        for beat in 0..4 {
            let at = beat * 24_000;
            assert!(peak(&out[at..at + 2000]) > 0.2, "hit {beat}");
        }
    };
    loud(&render(&e, 96_000));
    // Saved and opened again, the session plays the same from its own copy of the audio.
    let session = d.join("s").join("S.scraft");
    std::fs::create_dir_all(d.join("s")).unwrap();
    e.execute("session.save_as", &json!({"path": session.to_string_lossy()})).unwrap();
    std::fs::remove_file(&file).unwrap();
    let mut again = Engine::default();
    again.execute("session.open", &json!({"path": session.to_string_lossy()})).unwrap();
    loud(&render(&again, 96_000));
    // Fitted to four bars, the hits spread a bar apart.
    let r = again.execute("sampler.slices_to_region", &json!({"track": t, "at": 0, "bars": 4})).unwrap();
    let clip = again.session().all_clips().find(|c| c.id.0 == id(&r, "clip")).unwrap();
    let ClipContent::Midi { sequence } = &clip.content else { panic!("a MIDI region") };
    let q = soundcraft_time::TICKS_PER_QUARTER;
    assert!((sequence.notes[1].start - 4 * q).abs() < q / 4, "{}", sequence.notes[1].start);
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn a_folder_maps_by_note_name_and_pitch_and_each_key_plays_its_file() {
    let d = dir("map");
    // Named in the app's way (C3 is key 60); the second has no name and is found by its pitch.
    wav(&d.join("pad C3.wav"), tone(261.63, 48_000));
    wav(&d.join("lead.wav"), tone(523.25, 48_000));
    let mut e = Engine::default();
    let r = e.execute("sampler.auto_map", &json!({"folder": d.to_string_lossy()})).unwrap();
    assert_eq!((r["zones"].as_u64(), r["unpitched"].as_array().map(Vec::len)), (Some(2), Some(0)), "{r}");
    let t = id(&r, "track");
    let got = e.execute("sampler.get", &json!({"track": t})).unwrap();
    let zones = got["zones"].as_array().unwrap();
    assert_eq!((zones[0]["root"].as_u64(), zones[1]["root"].as_u64()), (Some(60), Some(72)), "{got}");
    assert_eq!(zones[0]["key_high"].as_u64().unwrap() + 1, zones[1]["key_low"].as_u64().unwrap(), "no key left out");
    // Removing a zone takes its keys' sound; undo brings it back.
    let low = zones[0]["id"].as_u64().unwrap();
    e.execute("sampler.remove_zone", &json!({"track": t, "zone": low})).unwrap();
    assert_eq!(e.execute("sampler.get", &json!({"track": t})).unwrap()["zones"].as_array().unwrap().len(), 1);
    e.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(e.execute("sampler.get", &json!({"track": t})).unwrap()["zones"].as_array().unwrap().len(), 2);
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn a_clip_becomes_a_sampler_of_just_its_part_in_one_step() {
    let mut e = Engine::default();
    e.execute("track.new", &json!({"kind": "audio", "format": "mono"})).unwrap();
    let audio = e.session().tracks.last().unwrap().id;
    let s = e.session_mut();
    let source = crate::io::add_source(
        s,
        "take",
        AudioBuffer { sample_rate: 48_000, channels: vec![tone(200.0, 48_000)] },
        None,
        soundcraft_model::FileFormat::Wav,
    );
    let clip = s.new_clip_id();
    crate::edit::place_clip(s, audio, soundcraft_model::Clip::audio(clip, "half", source, 24_000, 0, 24_000));
    let tracks = e.session().tracks.len();
    let r = e.execute("sampler.create_track", &json!({"clip": clip.0})).unwrap();
    let got = e.execute("sampler.get", &json!({"track": id(&r, "track")})).unwrap();
    assert_eq!((got["params"]["start"].as_f64(), got["params"]["end"].as_f64()), (Some(50.0), Some(100.0)), "{got}");
    assert_eq!(got["sample"]["source"].as_u64(), Some(source.0), "the clip's own audio, not a copy");
    e.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(e.session().tracks.len(), tracks, "one undo takes the whole track back");
}

#[test]
fn notes_are_read_from_names() {
    for (name, key) in [("C3", 60), ("Piano_F#2_soft", 54), ("bass-Bb1", 46), ("x C-2", 0), ("kick 808", 255), ("Stab3", 255), ("A2 take C4", 72)] {
        assert_eq!(note_in_name(name, 3), (key != 255).then_some(key), "{name}");
    }
    assert_eq!(note_in_name("C4", 4), Some(60));
}

#[test]
fn a_sample_that_follows_the_tempo_keeps_its_slices_and_its_pitch() {
    let d = dir("follow");
    wav(&d.join("loop.wav"), hits());
    let mut e = Engine::default();
    e.execute("event.tempo", &json!({"bpm": 120})).unwrap();
    let made = e.execute("sampler.create_track", &json!({"path": d.join("loop.wav"), "mode": "slice"})).unwrap();
    let t = id(&made, "track");
    let slices = e.execute("sampler.slice", &json!({"track": t, "by": "transients"})).unwrap()["slices"].clone();
    let on = e.execute("sampler.follow_tempo", &json!({"track": t})).unwrap();
    assert_eq!(on["follow_tempo"]["bpm"], 120.0, "four hits half a second apart");
    let get = |e: &mut Engine| e.execute("sampler.get", &json!({"track": t})).unwrap();
    assert_eq!(get(&mut e)["sample"]["source"], made["source"], "at its own tempo the sample plays as it is");

    let files = e.session().sources.len();
    e.execute("event.tempo", &json!({"bpm": 60})).unwrap();
    let slow = get(&mut e);
    assert_eq!((id(&slow["sample"], "frames"), &slow["slices"]), (192_000, &slices));
    // The second hit still sounds where its slice begins, as high as before.
    let audio = |e: &Engine, source: &Value| {
        let all = e.session().pool.get(soundcraft_model::SourceId(source.as_u64().unwrap())).unwrap().channel(0).unwrap().to_vec();
        let from = (slices[1].as_f64().unwrap() * all.len() as f64) as usize;
        all[from..from + 4000].to_vec()
    };
    let crossings = |a: &[f32]| a.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count() as i64;
    let (as_was, stretched) = (audio(&e, &made["source"]), audio(&e, &slow["sample"]["source"]));
    assert!(stretched.iter().fold(0.0f32, |a, x| a.max(x.abs())) > 0.4);
    assert!((crossings(&as_was) - crossings(&stretched)).abs() <= 3, "{} {}", crossings(&as_was), crossings(&stretched));

    // Other tempos leave no files behind, and one undo step has both the tempo and the sample.
    e.execute("event.tempo", &json!({"bpm": 90})).unwrap();
    assert_eq!(e.session().sources.len(), files + 1);
    e.undo();
    assert_eq!(get(&mut e)["sample"], slow["sample"]);
    // A preset holds the sample as it was loaded, and how it follows.
    let preset = d.join("loop.json").to_string_lossy().into_owned();
    e.execute("track.save_preset", &json!({"path": preset, "track": t})).unwrap();
    let other = id(&e.execute("sampler.create_track", &json!({})).unwrap(), "track");
    e.execute("track.load_preset", &json!({"path": preset, "tracks": [other]})).unwrap();
    let copy = e.execute("sampler.get", &json!({"track": other})).unwrap();
    assert_eq!((&copy["follow_tempo"]["bpm"], &copy["sample"]["frames"]), (&json!(120.0), &slow["sample"]["frames"]));
    e.execute("track.delete", &json!({"tracks": [other]})).unwrap();
    e.execute("sampler.follow_tempo", &json!({"track": t, "on": false})).unwrap();
    assert_eq!((get(&mut e)["sample"]["source"].clone(), e.session().sources.len()), (made["source"].clone(), files));

    // A new sample in its place does not follow, and takes the old one's audio with it.
    e.execute("sampler.follow_tempo", &json!({"track": t, "bpm": 120})).unwrap();
    let new = e.execute("sampler.load", &json!({"track": t, "source": made["source"]})).unwrap();
    let now = get(&mut e);
    assert_eq!((&now["sample"]["source"], &now["follow_tempo"], e.session().sources.len()), (&new["source"], &Value::Null, files));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_track_preset_keeps_the_sampler_zones_and_slices() {
    let d = dir("preset");
    let file = d.join("loop.wav");
    wav(&file, hits());
    let mut e = Engine::default();
    let t = id(&e.execute("sampler.create_track", &json!({"path": file.to_string_lossy()})).unwrap(), "track");
    e.execute("sampler.add_zone", &json!({"track": t, "path": file.to_string_lossy(), "root": 40, "key_low": 36, "key_high": 47})).unwrap();
    e.execute("sampler.slice", &json!({"track": t, "by": "transients"})).unwrap();
    let want = e.execute("sampler.get", &json!({"track": t})).unwrap();
    let preset = d.join("kit.json").to_string_lossy().into_owned();
    let saved = e.execute("track.save_preset", &json!({"path": preset, "track": t})).unwrap();
    assert!(saved.get("warning").is_none(), "{saved}");
    let other = id(&e.execute("sampler.create_track", &json!({})).unwrap(), "track");
    e.execute("track.load_preset", &json!({"path": preset, "tracks": [other]})).unwrap();
    let got = e.execute("sampler.get", &json!({"track": other})).unwrap();
    // The same audio may be in the session twice; the zone may come back on either copy.
    let zones = |v: &Value| {
        let mut zones = v["zones"].as_array().unwrap().clone();
        zones.iter_mut().for_each(|z| z["source"] = Value::Null);
        (zones, v["slices"].clone())
    };
    assert_eq!(zones(&got), zones(&want));
    assert!(got["zones"][0]["source"].as_u64().is_some());
}

#[test]
fn several_files_make_one_track_with_a_key_each() {
    let d = dir("kit");
    let paths: Vec<String> = ["a", "b"]
        .iter()
        .enumerate()
        .map(|(i, n)| {
            let file = d.join(format!("{n}.wav"));
            wav(&file, tone(220.0 * (i + 1) as f32, 4_800));
            file.to_string_lossy().into_owned()
        })
        .collect();
    let mut e = Engine::default();
    let t = id(&e.execute("sampler.create_track", &json!({"paths": paths})).unwrap(), "track");
    let zones = e.execute("sampler.get", &json!({"track": t})).unwrap()["zones"].clone();
    let keys: Vec<u64> = zones.as_array().unwrap().iter().map(|z| z["root"].as_u64().unwrap()).collect();
    assert_eq!(keys, [36, 37]);
    e.undo();
    assert!(e.session().tracks.is_empty(), "one step");
}
