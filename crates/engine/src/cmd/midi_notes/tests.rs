use super::*;
use soundcraft_model::ClipContent;

fn region(e: &mut Engine, start: i64, notes: &[(u8, i64, i64)]) -> u64 {
    let track = match e.session().tracks.iter().find(|t| t.kind.is_midi()) {
        Some(t) => t.id.0,
        None => e.execute("track.new", &json!({"kind": "instrument"})).unwrap()["tracks"][0].as_u64().unwrap(),
    };
    let clip = e.execute("midi.new_clip", &json!({"track": track, "start": start, "length": 96_000})).unwrap()["clip"].as_u64().unwrap();
    let notes: Vec<Value> = notes.iter().map(|(p, s, l)| json!({"pitch": p, "start_ticks": s, "length_ticks": l})).collect();
    e.execute("midi.notes_add", &json!({"clip": clip, "notes": notes})).unwrap();
    clip
}

fn notes(e: &Engine, clip: u64) -> Vec<Note> {
    match &e.session().find_clip(ClipId(clip)).unwrap().1.content {
        ClipContent::Midi { sequence } => sequence.notes.clone(),
        _ => panic!("not MIDI"),
    }
}

fn heard(e: &Engine) -> f32 {
    let r = soundcraft_mix::render_range(e.session(), soundcraft_time::Range::new(0, 96_000), 512);
    r.iter().flatten().fold(0.0_f32, |m, x| m.max(x.abs()))
}

#[test]
fn a_muted_note_is_silent_everywhere_and_keeps_its_mark_through_edits_and_files() {
    let mut e = Engine::default();
    let clip = region(&mut e, 0, &[(60, 0, 960)]);
    assert!(heard(&e) > 0.0);
    let r = e.execute("midi.notes_mute", &json!({"clip": clip, "indices": [0]})).unwrap();
    assert_eq!(r["muted"], true);
    assert!(heard(&e) == 0.0, "a muted note plays");
    let file = soundcraft_midi::read_smf(&crate::io::export_midi(&e, None).unwrap()).unwrap();
    assert!(file.tracks.iter().all(|t| t.sequence.notes.is_empty()), "a muted note is exported");

    // Moved, given another release velocity, cut in two and copied, it stays muted.
    e.execute("midi.notes_move", &json!({"clip": clip, "indices": [0], "ticks": 240, "semitones": 2})).unwrap();
    e.execute("midi.notes_set", &json!({"clip": clip, "indices": [0], "release_velocity": 20})).unwrap();
    e.execute("midi.notes_split", &json!({"clip": clip, "indices": [0], "at_ticks": 480})).unwrap();
    e.execute("midi.notes_duplicate", &json!({"clip": clip, "indices": [0, 1], "ticks": 1920})).unwrap();
    let all = notes(&e, clip);
    assert_eq!(all.len(), 4);
    assert!(all.iter().all(is_muted));
    let told = e.execute("midi.notes", &json!({"clip": clip})).unwrap();
    assert_eq!((&told["notes"][0]["muted"], &told["notes"][0]["release_velocity"]), (&json!(true), &json!(20)));

    // Without `muted` it unmutes only when all of them are muted.
    e.execute("midi.notes_mute", &json!({"clip": clip, "indices": [0], "muted": false})).unwrap();
    e.execute("midi.notes_mute", &json!({"clip": clip, "indices": [0, 1]})).unwrap();
    assert!(notes(&e, clip).iter().all(is_muted));
    e.execute("midi.notes_mute", &json!({"clip": clip, "indices": [0, 1, 2, 3]})).unwrap();
    assert!(!notes(&e, clip).iter().any(is_muted));
    assert!(heard(&e) > 0.0);
}

#[test]
fn legato_closes_gaps_and_only_with_force_cuts_overlaps() {
    let mut e = Engine::default();
    // A chord with a gap after it, then a note that runs into the next one.
    let clip = region(&mut e, 0, &[(60, 0, 240), (64, 0, 480), (67, 960, 1440), (72, 1920, 240)]);
    let lengths = |e: &Engine| notes(e, clip).iter().map(|n| n.length).collect::<Vec<_>>();
    e.execute("midi.notes_legato", &json!({"clip": clip, "indices": [0, 1, 2, 3]})).unwrap();
    assert_eq!(lengths(&e), [960, 960, 1440, 240]);
    e.execute("midi.notes_legato", &json!({"clip": clip, "indices": [0, 1, 2, 3], "force": true})).unwrap();
    assert_eq!(lengths(&e), [960, 960, 960, 240]);
}

#[test]
fn one_command_edits_several_regions_in_one_undo_step() {
    let mut e = Engine::default();
    let (a, b) = (region(&mut e, 0, &[(60, 0, 240)]), region(&mut e, 96_000, &[(62, 0, 240), (65, 480, 240)]));
    let pitches = |e: &Engine| [a, b].map(|c| notes(e, c).iter().map(|n| n.pitch).collect::<Vec<_>>());
    let go = |e: &mut Engine, second: Value| {
        e.execute(
            "midi.notes_each",
            &json!({"command": "midi.notes_move", "params": {"semitones": 12}, "clips": [{"clip": a, "indices": [0]}, {"clip": b, "indices": second}]}),
        )
    };
    go(&mut e, json!([1])).unwrap();
    assert_eq!(pitches(&e), [vec![72], vec![62, 77]]);
    e.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(pitches(&e), [vec![60], vec![62, 65]]);
    // One region that can't be edited leaves them all alone.
    let bad = json!({"command": "midi.notes_mute", "clips": [{"clip": a, "indices": [0]}, {"clip": b, "indices": [9]}]});
    assert!(e.execute("midi.notes_each", &bad).is_err());
    assert!(!notes(&e, a).iter().any(is_muted));
}

#[test]
fn notes_added_over_held_ones_can_be_left_out() {
    let mut e = Engine::default();
    let clip = region(&mut e, 0, &[(60, 0, 480)]);
    let brush = json!([{"pitch": 60, "start_ticks": 240, "length_ticks": 240}, {"pitch": 60, "start_ticks": 480, "length_ticks": 240}]);
    let r = e.execute("midi.notes_add", &json!({"clip": clip, "notes": brush, "skip_taken": true})).unwrap();
    assert_eq!((&r["added"], &r["indices"]), (&json!(1), &json!([1])));
}
