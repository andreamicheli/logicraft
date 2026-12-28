//! Bounces and stems as MP3 files, alone and beside another format, read back with a decoder that
//! shares no code with the encoder.
use serde_json::{Value, json};
use soundcraft_engine::Engine;
use soundcraft_model::{ChannelFormat, Clip, FileFormat, TrackKind};
use std::path::Path;

/// A session at `rate` with one track per name, each a chord of its own, `frames` long.
fn session(rate: u32, frames: usize, tracks: &[&str]) -> Engine {
    let mut e = Engine::default();
    e.execute("session.new", &json!({"name": "Harbour Lights", "sample_rate": rate})).unwrap();
    let s = e.session_mut();
    for (t, name) in tracks.iter().enumerate() {
        let tone = |hz: f64| -> Vec<f32> {
            (0..frames).map(|i| ((i as f64 * hz * (t + 1) as f64 / f64::from(rate) * std::f64::consts::TAU).sin() * 0.3) as f32).collect()
        };
        let audio = craft_audio::AudioBuffer { sample_rate: rate, channels: vec![tone(330.0), tone(440.0)] };
        let track = s.add_track(TrackKind::Audio, ChannelFormat::Stereo, Some(name));
        let source = soundcraft_engine::io::add_source(s, name, audio, None, FileFormat::Wav);
        let clip = Clip::audio(s.new_clip_id(), *name, source, 0, 0, frames as i64);
        soundcraft_engine::edit::place_clip(s, track, clip);
    }
    e
}

fn read(path: &Path) -> craft_audio::AudioBuffer {
    craft_audio::decode(&std::fs::read(path).unwrap(), None).unwrap().1
}

/// How far the difference between two files is under the first, dB.
fn closeness(a: &craft_audio::AudioBuffer, b: &craft_audio::AudioBuffer) -> f64 {
    assert_eq!((a.sample_rate, a.channels.len(), a.frames()), (b.sample_rate, b.channels.len(), b.frames()));
    let energy = |x: &mut dyn Iterator<Item = f32>| x.map(|v| f64::from(v).powi(2)).sum::<f64>();
    let noise = energy(&mut a.channels.iter().flatten().zip(b.channels.iter().flatten()).map(|(a, b)| a - b));
    10.0 * (energy(&mut a.channels.iter().flatten().copied()) / noise.max(1e-30)).log10()
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir).unwrap().map(|f| f.unwrap().file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names
}

fn has(bytes: &[u8], text: &str) -> bool {
    bytes.windows(text.len()).any(|w| w == text.as_bytes())
}

/// What `params` adds to a bounce of the whole session to `path`.
fn params(path: &Path, more: Value) -> Value {
    let mut p = json!({"path": path, "start": 0, "end": 60_000});
    p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    p
}

#[test]
fn an_mp3_beside_a_wav_leaves_the_wav_alone_and_sounds_the_same() {
    let mut e = session(44_100, 60_000, &["Keys"]);
    let tmp = tempfile::tempdir().unwrap();
    let (alone, both) = (tmp.path().join("Alone.wav"), tmp.path().join("Both.wav"));
    e.execute("file.bounce_mix", &params(&alone, json!({"dither": false}))).unwrap();
    let reply = e.execute("file.bounce_mix", &params(&both, json!({"dither": false, "also_mp3": true, "tags": {"artist": "The Pier"}}))).unwrap();
    assert_eq!(std::fs::read(&alone).unwrap(), std::fs::read(&both).unwrap());
    let mp3 = tmp.path().join("Both.mp3");
    assert_eq!(reply["mp3"]["path"].as_str().map(Path::new), Some(mp3.as_path()));
    let bytes = std::fs::read(&mp3).unwrap();
    assert_eq!(reply["mp3"]["bytes"], bytes.len());
    assert!(closeness(&read(&both), &read(&mp3)) > 30.0);
    // What the session knows goes into the tags.
    assert!(has(&bytes, "Harbour Lights") && has(&bytes, "The Pier") && has(&bytes, "TBPM"));
    assert_eq!(names(tmp.path()), ["Alone.wav", "Both.mp3", "Both.wav"]);
}

#[test]
fn an_mp3_alone_has_the_settings_that_were_asked_for() {
    let mut e = session(48_000, 60_000, &["Keys", "Bass"]);
    let tmp = tempfile::tempdir().unwrap();
    let mut bounce = |name: &str, more: Value| {
        let path = tmp.path().join(name);
        let reply = e.execute("file.bounce_mix", &params(&path, more)).unwrap();
        assert_eq!(reply["bytes"], std::fs::metadata(&path).unwrap().len());
        assert_eq!(reply["mp3"], Value::Null);
        let audio = read(&path);
        assert_eq!((reply["sample_rate"].as_u64(), reply["frames"].as_u64()), (Some(audio.sample_rate.into()), Some(audio.frames() as u64)));
        (reply["bytes"].as_u64().unwrap(), audio)
    };
    let (default, audio) = bounce("a.mp3", json!({}));
    assert_eq!((audio.sample_rate, audio.frames()), (48_000, 60_000));
    let (small, _) = bounce("b.mp3", json!({"mp3_bitrate": 128}));
    let (best, _) = bounce("c.mp3", json!({"mp3_quality": 0}));
    let (worst, _) = bounce("d.mp3", json!({"mp3_quality": 9, "mp3_joint_stereo": false}));
    assert!(small < default && worst < best);
    // The format counts, not the name; and an MP3 can have only some rates.
    assert_eq!(bounce("e.bin", json!({"format": "MP3", "sample_rate": 32_000})).1.sample_rate, 32_000);
    let wav = tmp.path().join("a.wav");
    e.execute("file.bounce_mix", &params(&wav, json!({}))).unwrap();
    assert!(closeness(&read(&wav), &audio) > 30.0);
}

#[test]
fn a_session_at_a_rate_an_mp3_cannot_have_is_converted() {
    let mut e = session(96_000, 60_000, &["Keys"]);
    let tmp = tempfile::tempdir().unwrap();
    let (converted, wide) = (tmp.path().join("48.wav"), tmp.path().join("96.wav"));
    e.execute("file.bounce_mix", &params(&converted, json!({"sample_rate": 48_000}))).unwrap();
    e.execute("file.bounce_mix", &params(&wide, json!({"also_mp3": true}))).unwrap();
    let only = tmp.path().join("only.mp3");
    let reply = e.execute("file.bounce_mix", &params(&only, json!({}))).unwrap();
    assert_eq!(reply["sample_rate"], 48_000);
    assert_eq!(read(&wide).sample_rate, 96_000);
    for mp3 in [tmp.path().join("96.mp3"), only] {
        assert!(closeness(&read(&converted), &read(&mp3)) > 30.0, "{}", mp3.display());
    }
}

#[test]
fn a_surround_mix_becomes_the_stereo_that_a_fold_down_makes() {
    let mut e = session(44_100, 60_000, &["Keys"]);
    e.execute("setup.main_format", &json!({"format": "5.1"})).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let (stereo, wide) = (tmp.path().join("stereo.wav"), tmp.path().join("wide.wav"));
    e.execute("file.bounce_mix", &params(&stereo, json!({"fold_down": "stereo"}))).unwrap();
    e.execute("file.bounce_mix", &params(&wide, json!({"also_mp3": true}))).unwrap();
    let only = tmp.path().join("only.mp3");
    e.execute("file.bounce_mix", &params(&only, json!({}))).unwrap();
    assert_eq!(read(&wide).channels.len(), 6);
    for mp3 in [tmp.path().join("wide.mp3"), only] {
        assert!(closeness(&read(&stereo), &read(&mp3)) > 30.0, "{}", mp3.display());
    }
}

#[test]
fn an_mp3_that_is_there_is_replaced_only_when_asked() {
    let mut e = session(44_100, 60_000, &["Keys"]);
    let tmp = tempfile::tempdir().unwrap();
    let (wav, mp3) = (tmp.path().join("Mix.wav"), tmp.path().join("Mix.mp3"));
    std::fs::write(&mp3, "mine").unwrap();
    for (path, more) in [(&wav, json!({"also_mp3": true})), (&mp3, json!({}))] {
        assert!(e.execute("file.bounce_mix", &params(path, more)).is_err());
        assert_eq!((names(tmp.path()), std::fs::read(&mp3).unwrap()), (vec!["Mix.mp3".to_owned()], b"mine".to_vec()));
    }
    e.execute("file.bounce_mix", &params(&wav, json!({"also_mp3": true, "replace": true}))).unwrap();
    assert_eq!(read(&mp3).frames(), 60_000);
    // The WAV would be the MP3.
    assert!(e.execute("file.bounce_mix", &params(&mp3, json!({"format": "wav", "also_mp3": true, "replace": true}))).is_err());
    assert_eq!(read(&mp3).frames(), 60_000);
}

#[test]
fn a_bounce_in_slices_writes_the_same_mp3_and_a_cancelled_one_nothing() {
    let e = session(44_100, 400_000, &["Keys"]);
    let tmp = tempfile::tempdir().unwrap();
    let job = |name: &str| {
        let p = json!({"path": tmp.path().join(name), "start": 0, "end": 400_000, "also_mp3": true});
        soundcraft_engine::cmd::bounce_job(&e, &p).unwrap().with_background_publication()
    };
    let mut cancelled = job("Cancelled.wav");
    for _ in 0..20 {
        assert!(cancelled.step(|| false).unwrap().is_none());
    }
    drop(cancelled);
    assert!(names(tmp.path()).is_empty());
    let mut sliced = job("Sliced.wav");
    assert_eq!(sliced.mp3_path(), Some(tmp.path().join("Sliced.mp3").as_path()));
    // Never waits for the encoder, but has nothing to do now and then.
    let done = loop {
        if let Some(done) = sliced.step(|| true).unwrap() {
            break done;
        }
        std::thread::yield_now();
    };
    let (path, bytes) = done.mp3.unwrap();
    assert_eq!(std::fs::metadata(&path).unwrap().len(), bytes);
    job("Whole.wav").run().unwrap();
    let whole = read(&tmp.path().join("Whole.mp3"));
    assert_eq!(read(&path).channels, whole.channels);
}

#[test]
fn stems_come_as_mp3s_or_with_them() {
    let mut e = session(44_100, 60_000, &["Keys", "Bass"]);
    let tmp = tempfile::tempdir().unwrap();
    let mut stems = |dir: &str, more: Value| {
        let mut p = json!({"dir": tmp.path().join(dir), "start": 0, "end": 60_000});
        p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        // Twice: the stems of an earlier bounce are replaced.
        e.execute("file.bounce_stems", &p).unwrap();
        let reply = e.execute("file.bounce_stems", &p).unwrap();
        let mut files: Vec<_> = reply["files"].as_array().unwrap().iter().map(|f| std::path::PathBuf::from(f.as_str().unwrap())).collect();
        files.sort();
        assert_eq!(names(&tmp.path().join(dir)).len(), files.len());
        files
    };
    let both = stems("both", json!({"also_mp3": true, "mp3_bitrate": 192}));
    let only = stems("only", json!({"format": "mp3"}));
    assert_eq!((both.len(), only.len()), (4, 2));
    for (pair, only) in both.chunks(2).zip(&only) {
        assert_eq!((pair[0].extension().unwrap(), pair[1].extension().unwrap()), ("mp3".as_ref(), "wav".as_ref()));
        for mp3 in [&pair[0], only] {
            assert!(closeness(&read(&pair[1]), &read(mp3)) > 30.0, "{}", mp3.display());
        }
    }
    // Each is titled after its track.
    let bytes = std::fs::read(&only[0]).unwrap();
    assert!(has(&bytes, "TIT2") && has(&bytes, "Bass") && !has(&bytes, "Keys"));
}

#[test]
fn mp3_settings_that_make_no_sense_are_refused_and_nothing_is_written() {
    let mut e = session(44_100, 60_000, &["Keys"]);
    let tmp = tempfile::tempdir().unwrap();
    for (name, more, says) in [
        ("m.mp3", json!({"mp3_bitrate": 200}), "mp3_bitrate"),
        ("m.mp3", json!({"mp3_bitrate": "320"}), "mp3_bitrate"),
        ("m.mp3", json!({"mp3_quality": 10}), "mp3_quality"),
        ("m.mp3", json!({"mp3_quality": 2, "mp3_bitrate": 320}), "together"),
        ("m.mp3", json!({"sample_rate": 96_000}), "96000"),
        ("m.mp3", json!({"also_mp3": true}), "also_mp3"),
        ("m.wav", json!({"also_mp3": 1}), "also_mp3"),
        ("m.wav", json!({"mp3_bitrate": 320}), "also_mp3"),
        ("m.wav", json!({"tags": {"title": "x"}}), "also_mp3"),
        ("m.mp3", json!({"tags": {"titel": "x"}}), "titel"),
        ("m.mp3", json!({"tags": {"year": 20_000}}), "year"),
        ("m.mp3", json!({"tags": {"tempo": -3}}), "tempo"),
        ("m.mp3", json!({"tags": []}), "tags"),
    ] {
        let error = e.execute("file.bounce_mix", &params(&tmp.path().join(name), more.clone())).unwrap_err().to_string();
        assert!(error.contains(says), "{more}: {error}");
        let mut stems = json!({"dir": tmp.path(), "format": name.strip_prefix("m.")});
        stems.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        // The stems have the session's rate.
        assert!(says == "96000" || e.execute("file.bounce_stems", &stems).is_err(), "{more}");
    }
    let left = names(tmp.path());
    assert!(left.iter().all(|f| f.contains("Keys")), "{left:?}");
}
