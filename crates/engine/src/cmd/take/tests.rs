use std::path::PathBuf;

use craft_audio::{AudioBuffer, BitDepth, EncodeFormat, EncodeOptions};
use serde_json::{Value, json};
use soundcraft_model::{ClipId, TrackId};
use soundcraft_time::Range;

use crate::Engine;
use crate::takes;

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sc-takes-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A take file holding `level` throughout, so what plays says which take it is.
fn take_file(dir: &std::path::Path, name: &str, level: f32, frames: usize) -> PathBuf {
    let path = dir.join(format!("{name}.wav"));
    let buf = AudioBuffer { sample_rate: 48_000, channels: vec![vec![level; frames]] };
    let opts = EncodeOptions::new(EncodeFormat::Wav).with_bit_depth(BitDepth::Float32);
    std::fs::write(&path, craft_audio::encode(&buf, &opts).unwrap()).unwrap();
    path
}

/// An audio track that records into take folders, with no crossfade so levels are exact.
fn session() -> (Engine, TrackId) {
    let mut e = Engine::default();
    let t = e.execute("track.new", &json!({"name": "Vox", "kind": "audio", "format": "mono"})).unwrap()["tracks"][0].as_u64().unwrap();
    e.execute("take.preferences", &json!({"audio": "folder", "midi": "folder", "crossfade_ms": 0})).unwrap();
    (e, TrackId(t))
}

fn record(e: &mut Engine, t: TrackId, start: i64, file: PathBuf) {
    crate::io::add_recording(e, start, vec![(t, file)], None);
}

/// The level heard at each of `at`: the parts that cover it, summed with their fades.
fn heard(e: &Engine, t: TrackId, at: &[i64]) -> Vec<f32> {
    let s = e.session();
    at.iter()
        .map(|&x| {
            s.track(t)
                .unwrap()
                .clips()
                .iter()
                .filter(|c| !c.muted && c.range().contains(x))
                .map(|c| {
                    let audio = s.pool.get(c.source().unwrap()).unwrap();
                    let i = (c.source_offset() + x - c.start) as usize;
                    audio.channel(0).unwrap()[i] * c.gain_at(x - c.start)
                })
                .sum::<f32>()
        })
        .map(|v| (v * 100.0).round() / 100.0)
        .collect()
}

fn folder(e: &mut Engine) -> Value {
    let all = e.execute("take.get", &json!({})).unwrap();
    assert_eq!(all["folders"].as_array().unwrap().len(), 1, "{all}");
    all["folders"][0].clone()
}

fn clip(e: &mut Engine) -> u64 {
    folder(e)["clip"].as_u64().unwrap()
}

#[test]
fn recording_again_stacks_takes_and_a_swipe_comps_them() {
    let d = dir("swipe");
    let (mut e, t) = session();
    record(&mut e, t, 0, take_file(&d, "one", 0.2, 48_000));
    assert!(e.execute("take.get", &json!({})).unwrap()["folders"].as_array().unwrap().is_empty(), "one take is a region");
    record(&mut e, t, 0, take_file(&d, "two", 0.6, 48_000));
    assert_eq!(folder(&mut e)["takes"].as_array().unwrap().len(), 2);
    assert_eq!(heard(&e, t, &[100, 24_000]), [0.6, 0.6], "the newest take plays");

    let c = clip(&mut e);
    e.execute("comp.set", &json!({"clip": c, "take": 1, "from": 10_000, "to": 20_000})).unwrap();
    assert_eq!(heard(&e, t, &[100, 15_000, 24_000]), [0.6, 0.2, 0.6]);
    let c = clip(&mut e);
    e.execute("comp.save", &json!({"clip": c, "name": "Verse"})).unwrap();
    // The join moves, and the saved comp comes back.
    e.execute("comp.move_edge", &json!({"clip": c, "at": 20_000, "to": 30_000})).unwrap();
    assert_eq!(heard(&e, t, &[25_000]), [0.2]);
    let c = clip(&mut e);
    e.execute("comp.select", &json!({"clip": c, "name": "Verse"})).unwrap();
    assert_eq!(heard(&e, t, &[15_000, 25_000]), [0.2, 0.6]);

    // Muting a take silences its stretches and keeps the comp.
    let c = clip(&mut e);
    e.execute("take.mute", &json!({"clip": c, "take": 1})).unwrap();
    assert_eq!(heard(&e, t, &[15_000, 25_000]), [0.0, 0.6]);
    let c = clip(&mut e);
    e.execute("take.mute", &json!({"clip": c, "take": 1})).unwrap();
    assert_eq!(heard(&e, t, &[15_000]), [0.2]);
    // Deleting it hands its stretch to the take that is left.
    let c = clip(&mut e);
    e.execute("take.delete", &json!({"clip": c, "take": 1})).unwrap();
    assert_eq!(heard(&e, t, &[15_000, 25_000]), [0.6, 0.6]);
    // Each of those was one undo step.
    e.undo();
    assert_eq!(heard(&e, t, &[15_000]), [0.2]);
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn crossfaded_joins_play_the_same_in_a_bounce() {
    let d = dir("bounce");
    let (mut e, t) = session();
    e.execute("take.preferences", &json!({"crossfade_ms": 100})).unwrap();
    record(&mut e, t, 0, take_file(&d, "one", 0.2, 48_000));
    record(&mut e, t, 0, take_file(&d, "two", 0.6, 48_000));
    let c = clip(&mut e);
    e.execute("comp.set", &json!({"clip": c, "take": 1, "from": 24_000})).unwrap();
    let parts = e.session().track(t).unwrap().clips().to_vec();
    assert_eq!(parts.len(), 2);
    assert!(parts[0].end() > parts[1].start, "the takes overlap at the join");
    let points = [1_000, 23_000, 24_000, 25_000, 40_000];
    let want = heard(&e, t, &points);
    assert!(want[2] > 0.2 && want[2] < 0.9, "the join blends: {want:?}");
    let mix = soundcraft_mix::render_range(e.session(), Range::new(0, 48_000), 512);
    // Relative to a point of take 1 alone, whatever the mixer's gain.
    let at = |i: i64| mix[0][i as usize];
    let gain = at(1_000) / want[0];
    for (p, w) in points.iter().zip(&want) {
        assert!((at(*p) / gain - w).abs() < 0.02, "at {p}: {} not {w}", at(*p) / gain);
    }
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn a_folder_moves_splits_and_copies_like_a_region() {
    let d = dir("move");
    let (mut e, t) = session();
    record(&mut e, t, 0, take_file(&d, "one", 0.2, 48_000));
    record(&mut e, t, 0, take_file(&d, "two", 0.6, 48_000));
    let c = clip(&mut e);
    e.execute("comp.set", &json!({"clip": c, "take": 1, "from": 10_000, "to": 20_000})).unwrap();
    // Moving every region of it moves the folder; swiping it afterwards works where it now is.
    let ids: Vec<u64> = folder(&mut e)["clips"].as_array().unwrap().iter().filter_map(Value::as_u64).collect();
    e.execute("arrange.move", &json!({"clips": ids, "by": 96_000})).unwrap();
    assert_eq!(heard(&e, t, &[111_000, 120_000]), [0.2, 0.6]);
    assert_eq!(folder(&mut e)["start"], 96_000);
    // A copy is a folder of its own: comping it leaves the first alone.
    let moved = folder(&mut e)["clips"].clone();
    e.execute("arrange.move", &json!({"clips": moved, "by": 96_000, "copy": true})).unwrap();
    let all = e.execute("take.get", &json!({})).unwrap()["folders"].clone();
    assert_eq!(all.as_array().unwrap().len(), 2, "{all}");
    let copy = all[1]["clip"].as_u64().unwrap();
    e.execute("comp.use", &json!({"clip": copy, "take": 1})).unwrap();
    assert_eq!(heard(&e, t, &[120_000, 216_000]), [0.6, 0.2]);
    // Trimming the front of a region keeps it in its folder.
    let first = all[0]["clip"].as_u64().unwrap();
    e.execute("arrange.resize", &json!({"clip": first, "edge": "start", "to": 100_000})).unwrap();
    let after = takes::instances(e.session(), t);
    assert_eq!(after.len(), 2, "{after:?}");
    assert_eq!(after[0].origin, 96_000);
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn loop_passes_become_takes_and_flatten_merge_keeps_the_sound() {
    let d = dir("loop");
    let (mut e, t) = session();
    // Two passes of 24,000 samples, the first quiet and the second loud.
    let path = d.join("loop.wav");
    let data = [vec![0.2f32; 24_000], vec![0.6f32; 24_000]].concat();
    let buf = AudioBuffer { sample_rate: 48_000, channels: vec![data] };
    std::fs::write(&path, craft_audio::encode(&buf, &EncodeOptions::new(EncodeFormat::Wav).with_bit_depth(BitDepth::Float32)).unwrap()).unwrap();
    crate::io::add_recording(&mut e, 0, vec![(t, path)], Some(24_000));
    assert_eq!(folder(&mut e)["takes"].as_array().unwrap().len(), 2);
    assert_eq!(e.session().track(t).unwrap().playlists.len(), 1);
    let c = clip(&mut e);
    e.execute("comp.set", &json!({"clip": c, "take": 1, "to": 12_000})).unwrap();
    let want = heard(&e, t, &[100, 20_000]);
    assert_eq!(want, [0.2, 0.6]);
    let c = clip(&mut e);
    e.execute("take.flatten_merge", &json!({"clip": c})).unwrap();
    assert_eq!(e.session().track(t).unwrap().clips().len(), 1);
    assert_eq!(heard(&e, t, &[100, 20_000]), want);
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn packing_and_unpacking_regions() {
    let d = dir("pack");
    let (mut e, t) = session();
    e.execute("take.preferences", &json!({"audio": "playlists"})).unwrap();
    record(&mut e, t, 0, take_file(&d, "one", 0.2, 48_000));
    let first = e.session().track(t).unwrap().clips()[0].id;
    // A second region over the first, put there as a move would.
    let mut second = e.session().track(t).unwrap().clips()[0].clone();
    second.id = e.session_mut().new_clip_id();
    second.start = 24_000;
    let ids = [first, second.id];
    e.session_mut().track_mut(t).unwrap().playlist_mut().unwrap().clips.push(second);
    e.execute("take.pack", &json!({"clips": ids.map(|c: ClipId| c.0)})).unwrap();
    let f = folder(&mut e);
    assert_eq!(f["takes"].as_array().unwrap().len(), 2);
    assert_eq!((f["start"].as_i64(), f["end"].as_i64()), (Some(0), Some(72_000)));
    let c = clip(&mut e);
    let made = e.execute("take.unpack", &json!({"clip": c})).unwrap()["tracks"].as_array().unwrap().len();
    assert_eq!(made, 2);
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn splitting_a_folder_makes_two_and_deleting_takes_it_whole() {
    let d = dir("split");
    let (mut e, t) = session();
    record(&mut e, t, 0, take_file(&d, "one", 0.2, 48_000));
    record(&mut e, t, 0, take_file(&d, "two", 0.6, 48_000));
    let c = clip(&mut e);
    e.execute("comp.set", &json!({"clip": c, "take": 1, "from": 10_000, "to": 20_000})).unwrap();
    let c = clip(&mut e);
    e.execute("arrange.split", &json!({"clips": [c], "at": 15_000})).unwrap();
    let two = takes::instances(e.session(), t);
    assert_eq!(two.iter().map(|i| (i.range.start, i.range.end)).collect::<Vec<_>>(), [(0, 15_000), (15_000, 48_000)]);
    // Swiping the right one leaves the left one as it was.
    e.execute("comp.use", &json!({"clip": two[1].parts[0].0, "take": 1})).unwrap();
    assert_eq!(heard(&e, t, &[100, 12_000, 30_000]), [0.6, 0.2, 0.2]);
    let left = takes::instances(e.session(), t)[0].parts[0].0;
    e.execute("arrange.delete", &json!({"clips": [left]})).unwrap();
    assert_eq!(heard(&e, t, &[100, 12_000, 30_000]), [0.0, 0.0, 0.2]);
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn midi_over_midi_can_stack_merge_or_go_to_a_new_track() {
    use crate::io::{MidiTakeEvent, add_midi_recording};
    use soundcraft_model::ClipContent;
    let play = |e: &mut Engine, pitch: u8| {
        let ev = |at, status, velocity| MidiTakeEvent { at, device: 0, status, data1: pitch, data2: velocity };
        add_midi_recording(e, Range::new(0, 48_000), &[ev(1_000, 0x90, 100), ev(2_000, 0x80, 0)], &["Keys".into()], false);
    };
    let notes = |e: &Engine, t: TrackId| -> Vec<u8> {
        let clips = e.session().track(t).unwrap().clips();
        let mut all: Vec<u8> = clips
            .iter()
            .filter(|c| !c.muted)
            .flat_map(|c| match &c.content {
                ClipContent::Midi { sequence } => sequence.notes.iter().map(|n| n.pitch).collect::<Vec<_>>(),
                _ => Vec::new(),
            })
            .collect();
        all.sort_unstable();
        all
    };
    for (mode, heard_after, tracks) in [("folder", vec![62], 1), ("merge", vec![60, 62], 1), ("new_track", vec![60], 2), ("replace", vec![62], 1)] {
        let mut e = Engine::default();
        let t = e.execute("track.new", &json!({"name": "Keys", "kind": "instrument"})).unwrap()["tracks"][0].as_u64().unwrap();
        e.execute("mix.record_arm", &json!({"tracks": [t], "value": true})).unwrap();
        e.execute("take.preferences", &json!({"midi": mode})).unwrap();
        play(&mut e, 60);
        play(&mut e, 62);
        assert_eq!(notes(&e, TrackId(t)), heard_after, "{mode}");
        assert_eq!(e.session().tracks.len(), tracks, "{mode}");
        assert_eq!(takes::instances(e.session(), TrackId(t)).len(), usize::from(mode == "folder"), "{mode}");
    }
}

#[test]
fn repeating_a_comped_folder_copies_it_whole() {
    let d = dir("repeat");
    let (mut e, t) = session();
    record(&mut e, t, 0, take_file(&d, "one", 0.2, 48_000));
    record(&mut e, t, 0, take_file(&d, "two", 0.6, 48_000));
    let c = clip(&mut e);
    e.execute("comp.set", &json!({"clip": c, "take": 1, "from": 10_000, "to": 20_000})).unwrap();
    let c = clip(&mut e);
    e.execute("arrange.loop", &json!({"clips": [c], "until": 110_000})).unwrap();
    assert_eq!(heard(&e, t, &[15_000, 63_000, 80_000, 109_000, 111_000]), [0.2, 0.2, 0.6, 0.2, 0.0]);
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn regions_and_files_become_takes_without_recording() {
    let d = dir("add");
    let (mut e, t) = session();
    let files = [take_file(&d, "one", 0.2, 48_000), take_file(&d, "two", 0.6, 24_000)];
    // A region of another track, and a file.
    e.execute("file.import_audio", &json!({"path": files[0]})).unwrap();
    let from = e.session().tracks[1].clips()[0].clone();
    let takes = json!([{"clip": from.name, "name": "First"}, {"path": files[1], "name": "Second"}]);
    let was = e.session().clone();
    let made = e.execute("take.add", &json!({"takes": takes, "track": "Vox", "at": 10_000})).unwrap();
    assert_eq!(made["takes"].as_array().unwrap().iter().map(|x| x["name"].as_str().unwrap()).collect::<Vec<_>>(), ["First", "Second"]);
    assert_eq!(heard(&e, t, &[5_000, 20_000, 40_000]), [0.0, 0.6, 0.2], "the last take plays where it is");
    assert!(e.session().tracks[1].clips().is_empty(), "the region went into the folder");
    e.execute("comp.set", &json!({"clip": made["clip"], "take": "First"})).unwrap();
    assert_eq!(heard(&e, t, &[20_000, 40_000]), [0.2, 0.2]);
    // One more goes into the folder that is there.
    let more = e.execute("take.add", &json!({"takes": [{"path": files[1]}], "track": "Vox", "at": 10_000})).unwrap();
    assert_eq!((more["takes"].as_array().map(Vec::len), &more["folder"]), (Some(3), &made["folder"]));
    e.undo();
    e.undo();
    e.undo();
    assert_eq!(e.session().tracks, was.tracks);
    // One alone over nothing is no folder.
    assert!(e.execute("take.add", &json!({"takes": [{"path": files[1]}], "track": "Vox", "at": 200_000})).is_err());
    assert_eq!(e.session().tracks, was.tracks);
    // A sample more, as rounded bars have, is no stretch of its own.
    let even = json!([{"path": files[1]}, {"path": take_file(&d, "longer", 0.4, 24_001)}, {"path": files[1]}]);
    let made = e.execute("take.add", &json!({"takes": even, "track": "Vox", "at": 200_000})).unwrap();
    assert_eq!(made["comp"]["segments"].as_array().map(Vec::len), Some(1), "{made}");
    let _ = std::fs::remove_dir_all(d);
}
