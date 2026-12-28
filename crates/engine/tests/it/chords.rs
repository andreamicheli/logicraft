use serde_json::{Value, json};
use soundcraft_engine::Engine;

fn run(e: &mut Engine, id: &str, p: Value) -> Value {
    e.execute(id, &p).unwrap_or_else(|err| panic!("{id}: {err}"))
}

fn symbols(e: &mut Engine) -> Vec<String> {
    run(e, "chords.get", json!({}))["chords"].as_array().unwrap().iter().map(|c| c["symbol"].as_str().unwrap().to_string()).collect()
}

fn pitches(e: &mut Engine, clip: &Value) -> Vec<u64> {
    run(e, "midi.notes", json!({"clip": clip}))["notes"].as_array().unwrap().iter().map(|n| n["pitch"].as_u64().unwrap()).collect()
}

#[test]
fn chords_are_read_from_notes_and_a_region_follows_the_track() {
    let mut e = Engine::new(soundcraft_model::Session::default());
    run(&mut e, "track.new", json!({"name": "Keys", "kind": "instrument"}));
    let clip = run(&mut e, "midi.new_clip", json!({"track": "Keys", "start": 0, "length": 96_000 * 2}))["clip"].clone();
    // One bar of F major, one of G7.
    for (start, pitch) in [(0, 53), (0, 57), (0, 60), (3840, 55), (3840, 59), (3840, 62), (3840, 65)] {
        run(&mut e, "midi.note_add", json!({"clip": clip, "pitch": pitch, "start_ticks": start, "length_ticks": 3840}));
    }
    run(&mut e, "chords.from_midi", json!({"clip": clip}));
    assert_eq!(symbols(&mut e), ["F", "G7"]);

    // A new chord takes its place; what it covered gives way.
    run(&mut e, "chords.add", json!({"symbol": "Am", "bar": 1.5, "bars": 1}));
    assert_eq!(symbols(&mut e), ["F", "Am", "G7"]);
    run(&mut e, "edit.undo", json!({}));

    // Following changes what plays, not what is written; writing it in puts what played into the notes.
    run(&mut e, "chords.delete", json!({"ids": [1, 2]}));
    run(&mut e, "chords.add", json!({"symbol": "Dm", "bar": 1, "bars": 2}));
    run(&mut e, "region.set_params", json!({"clips": [clip], "follow": "chords"}));
    let written = pitches(&mut e, &clip);
    run(&mut e, "region.normalize_params", json!({"clips": [clip]}));
    let played = pitches(&mut e, &clip);
    assert_ne!(written, played);
    assert!(played.iter().all(|p| [2, 5, 9].contains(&(p % 12))), "{played:?}");
}

#[test]
fn a_pattern_region_follows_the_chord_track_and_stays_a_pattern() {
    let mut e = Engine::new(soundcraft_model::Session::default());
    run(&mut e, "track.new", json!({"name": "Keys", "kind": "instrument"}));
    let clip = run(&mut e, "pattern.create", json!({"track": "Keys", "at": 1}))["clip"].clone();
    let row = run(&mut e, "pattern.get", json!({"clip": clip}))["rows"][0]["id"].clone();
    run(&mut e, "pattern.set_steps", json!({"clip": clip, "steps": [{"row": row, "step": 0, "on": true}]}));
    run(&mut e, "chords.add", json!({"symbol": "Db", "bar": 1}));
    run(&mut e, "region.set_params", json!({"clips": [clip], "follow": "chords"}));
    run(&mut e, "region.normalize_params", json!({"clips": [clip]}));
    let played = pitches(&mut e, &clip);
    assert!(!played.is_empty() && played.iter().all(|p| [1, 5, 8].contains(&(p % 12))), "{played:?}");
}

#[test]
fn the_chord_track_is_written_out_as_a_bass_line_and_a_pad_in_one_step() {
    let mut e = Engine::new(soundcraft_model::Session::default());
    run(&mut e, "chords.add", json!({"symbol": "C", "bar": 1}));
    run(&mut e, "chords.add", json!({"symbol": "G/B", "bar": 2}));
    let ideas = run(&mut e, "chords.next", json!({}));
    assert!(ideas["chords"].as_array().unwrap().iter().any(|c| c == "C"), "the dominant leads home: {ideas}");

    let made = run(&mut e, "chords.write_parts", json!({}));
    let (bass, pad) = (made["clips"][0].clone(), made["clips"][1].clone());
    let bass = pitches(&mut e, &bass);
    assert!(bass.iter().all(|p| *p < 48), "{bass:?}");
    assert_eq!((bass[0] % 12, bass[4] % 12), (0, 11), "C, then the B under the G");
    let pad = pitches(&mut e, &pad);
    assert!(pad.len() == 6 && pad.iter().all(|p| [0, 4, 7, 11, 2].contains(&(p % 12))), "{pad:?}");
    let tracks = e.session().tracks.len();
    // Written again, the parts are replaced where they are.
    run(&mut e, "chords.write_parts", json!({}));
    assert_eq!(e.session().tracks.len(), tracks);
    run(&mut e, "edit.undo", json!({}));
    run(&mut e, "edit.undo", json!({}));
    assert!(e.session().tracks.is_empty(), "one step each");
}

#[test]
fn chords_move_with_the_songs_sections() {
    let mut e = Engine::new(soundcraft_model::Session::default());
    for (bar, symbol) in ["C", "F", "G"].into_iter().enumerate() {
        run(&mut e, "chords.add", json!({"symbol": symbol, "bar": bar + 1}));
    }
    run(&mut e, "track.new", json!({"type": "audio"}));
    let bar = |e: &Engine, n: i64| e.session().tempo.tick_to_samples(e.session().tempo.bar_start_tick(n), e.session().sample_rate);
    let track = |e: &mut Engine| {
        let got = run(e, "chords.get", json!({}));
        let chords = got["chords"].as_array().unwrap().clone();
        chords
            .iter()
            .map(|c| format!("{}@{}+{}", c["symbol"].as_str().unwrap(), c["bar"].as_f64().unwrap(), c["bars"].as_f64().unwrap()))
            .collect::<Vec<_>>()
    };
    let (two, three) = (bar(&e, 2), bar(&e, 3));
    run(&mut e, "section.repeat", json!({"start": two, "end": three, "count": 1}));
    assert_eq!(track(&mut e), ["C@1+1", "F@2+1", "F@3+1", "G@4+1"]);
    run(&mut e, "section.cut", json!({"start": two, "end": three}));
    assert_eq!(track(&mut e), ["C@1+1", "F@2+1", "G@3+1"]);
    // Time put into the middle of a chord splits it.
    let half = (two + three) / 2;
    run(&mut e, "event.insert_time", json!({"start": half, "length": three - two}));
    assert_eq!(track(&mut e), ["C@1+1", "F@2+0.5", "F@3.5+0.5", "G@4+1"]);
    run(&mut e, "edit.undo", json!({}));
    assert_eq!(track(&mut e), ["C@1+1", "F@2+1", "G@3+1"]);
}
