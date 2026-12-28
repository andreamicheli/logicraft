//! Missing audio that a person finds again.

use craft_audio::AudioBuffer;
use serde_json::{Value, json};
use soundcraft_engine::{Engine, io};
use soundcraft_model::{ChannelFormat, Clip, FileFormat, SourceId, TrackKind};
use std::path::Path;

fn tone(level: f32, frames: usize) -> AudioBuffer {
    AudioBuffer { sample_rate: 48_000, channels: vec![vec![level; frames]] }
}

/// A session saved in `dir/Song` with two clips, opened after its audio folder went to `dir/Old Drive/Takes`.
fn moved(dir: &Path) -> (Engine, [SourceId; 2]) {
    let mut e = Engine::default();
    let s = e.session_mut();
    let track = s.add_track(TrackKind::Audio, ChannelFormat::Mono, Some("Vox"));
    let ids = [("Verse", 0.25), ("Chorus", 0.5)].map(|(name, level)| {
        let source = io::add_source(s, name, tone(level, 4_800), None, FileFormat::Wav);
        let (id, at) = (s.new_clip_id(), i64::from(name == "Chorus") * 4_800);
        soundcraft_engine::edit::place_clip(s, track, Clip::audio(id, name, source, 0, at, 4_800));
        source
    });
    std::fs::create_dir_all(dir.join("Song")).unwrap();
    let path = dir.join("Song/Song.scraft");
    io::save_session(&mut e, &path.to_string_lossy()).unwrap();
    std::fs::create_dir_all(dir.join("Old Drive")).unwrap();
    std::fs::rename(dir.join("Song/Audio Files"), dir.join("Old Drive/Takes")).unwrap();
    let mut e = Engine::default();
    assert_eq!(io::open_session(&mut e, &path).unwrap().len(), 2);
    (e, ids)
}

fn relink(e: &mut Engine, path: &Path, source: Option<SourceId>) -> Result<Value, String> {
    e.execute("media.relink", &json!({"path": path, "source": source})).map_err(|e| e.to_string())
}

fn level(e: &Engine, id: SourceId) -> Option<f32> {
    e.session().pool.get(id).map(|a| a.buffer.channels[0][100])
}

#[test]
fn a_folder_search_brings_moved_audio_back_and_the_next_save_keeps_it() {
    let dir = tempfile::tempdir().unwrap();
    let (mut e, [verse, chorus]) = moved(dir.path());
    // An edit made without the audio: undoing it must not lose the audio again.
    e.execute("track.new", &json!({"name": "Later"})).unwrap();
    let done = relink(&mut e, &dir.path().join("Old Drive"), None).unwrap();
    assert_eq!((&done["brought_online"], &done["still_missing"]), (&json!([verse, chorus]), &json!(0)), "{done}");
    e.execute("edit.undo", &json!({})).unwrap();
    assert_eq!([level(&e, verse), level(&e, chorus)], [Some(0.25), Some(0.5)]);
    assert!(e.is_dirty(), "only a save keeps where the audio is");

    let path = dir.path().join("Song/Song.scraft");
    io::save_session(&mut e, &path.to_string_lossy()).unwrap();
    std::fs::remove_dir_all(dir.path().join("Old Drive")).unwrap();
    let mut again = Engine::default();
    assert_eq!(io::open_session(&mut again, &path).unwrap(), Vec::<String>::new());
    assert_eq!([level(&again, verse), level(&again, chorus)], [Some(0.25), Some(0.5)]);
}

#[test]
fn audio_that_is_not_what_the_session_used_is_not_taken() {
    let dir = tempfile::tempdir().unwrap();
    let (mut e, [verse, _]) = moved(dir.path());
    let wav = |name: &str, frames: usize| {
        let opts = craft_audio::EncodeOptions::new(craft_audio::EncodeFormat::Wav);
        let path = dir.path().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, craft_audio::encode(&tone(0.1, frames), &opts).unwrap()).unwrap();
        path
    };
    let short = wav("short.wav", 1_000);
    let done = relink(&mut e, &short, Some(verse)).unwrap();
    assert!(done["failed"][0]["why"].as_str().is_some_and(|why| why.contains("length or channels")), "{done}");
    assert_eq!(level(&e, verse), None);
    assert!(!e.is_dirty(), "nothing changed");

    // Two different files that would both fit: guessing could play the wrong take.
    let (a, b) = (wav("Search/A/Verse.wav", 4_800), wav("Search/B/Verse.wav", 4_800));
    let done = relink(&mut e, &dir.path().join("Search"), None).unwrap();
    assert_eq!(done["brought_online"], json!([]), "{done}");
    std::fs::remove_file(b).unwrap();
    let done = relink(&mut e, &a, Some(verse)).unwrap();
    assert_eq!((&done["brought_online"], &done["still_missing"]), (&json!([verse]), &json!(1)), "{done}");
}
