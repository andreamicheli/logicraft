//! Note commands of the piano roll: quantize that can be taken back, and choosing, clearing and stretching notes.
use serde_json::{Value, json};
use soundcraft_engine::Engine;
use soundcraft_midi::{Note, Sequence};
use soundcraft_model::{ChannelFormat, Clip, ClipContent, ClipId, Session, TrackKind};

/// A region of four beats with notes at `(pitch, start, length)`.
fn engine(notes: &[(u8, i64, i64)]) -> (Engine, ClipId) {
    let mut s = Session::default();
    s.tempo.set_tempo(0, 120.0).unwrap();
    let t = s.add_track(TrackKind::Instrument, ChannelFormat::Stereo, Some("Keys"));
    let note = |&(pitch, start, length): &(u8, i64, i64)| Note { pitch, velocity: 100, release_velocity: 64, channel: 0, start, length };
    let sequence = Sequence { notes: notes.iter().map(note).collect(), ..Default::default() };
    let id = s.new_clip_id();
    s.track_mut(t).unwrap().playlist_mut().unwrap().clips.push(Clip::midi(id, "Keys", 0, 96_000, sequence));
    (Engine::new(s), id)
}

fn run(e: &mut Engine, id: &str, clip: ClipId, mut p: Value) -> Value {
    p["clip"] = json!(clip.0);
    e.execute(id, &p).unwrap_or_else(|err| panic!("{id}: {err}"))
}

fn starts(e: &Engine, clip: ClipId) -> Vec<(u8, i64)> {
    let ClipContent::Midi { sequence } = &e.session().find_clip(clip).unwrap().1.content else { panic!("not MIDI") };
    sequence.notes.iter().map(|n| (n.pitch, n.start)).collect()
}

#[test]
fn quantize_starts_from_what_was_played_and_off_puts_the_notes_back() {
    let played = [(60, 100, 200), (64, 910, 200), (67, 1000, 200)];
    let (mut e, clip) = engine(&played);
    let all = json!([0, 1, 2]);
    run(&mut e, "midi.notes_quantize", clip, json!({"indices": all, "grid": "1/4"}));
    assert_eq!(starts(&e, clip), [(60, 0), (64, 960), (67, 960)]);
    // From 100, not from 0 where the first pass left it.
    run(&mut e, "midi.notes_quantize", clip, json!({"indices": [0], "grid": 120}));
    assert_eq!(starts(&e, clip)[0], (60, 120));
    // Edits in between: one note goes up and past another, one is deleted, and the region is cut in two.
    run(&mut e, "midi.notes_move", clip, json!({"indices": [1], "semitones": 12}));
    run(&mut e, "midi.note_add", clip, json!({"pitch": 40, "start_ticks": 0, "length_ticks": 50}));
    e.execute("arrange.split", &json!({"clips": [clip.0], "at": 12_000})).unwrap();
    let right = e.session().all_clips().find(|c| c.id != clip).unwrap().id;
    let n = starts(&e, right).len();
    assert_eq!(starts(&e, right), [(67, 480), (76, 480)], "the cut lies half a beat in");
    run(&mut e, "midi.notes_quantize", right, json!({"indices": (0..n).collect::<Vec<_>>(), "grid": "off"}));
    assert_eq!(starts(&e, right), [(76, 910 - 480), (67, 1000 - 480)]);
    run(&mut e, "midi.notes_quantize", clip, json!({"indices": [0, 1], "grid": "off"}));
    assert_eq!(starts(&e, clip), [(40, 0), (60, 100)]);
}

#[test]
fn notes_are_picked_by_what_they_are_to_the_chosen_ones() {
    // A held bass under two chords, and a melody note over the second one.
    let (mut e, clip) = engine(&[(36, 0, 1920), (60, 0, 480), (64, 0, 480), (48, 960, 480), (60, 960, 480), (72, 1200, 240)]);
    let mut pick = |what: &str, from: &[usize]| {
        let r = run(&mut e, "midi.notes_pick", clip, json!({"what": what, "indices": from}));
        serde_json::from_value::<Vec<usize>>(r["indices"].clone()).unwrap()
    };
    assert_eq!(pick("following", &[3]), [3, 4, 5]);
    assert_eq!(pick("equal", &[1]), [1, 4]);
    assert_eq!(pick("similar", &[1]), [0, 1, 3, 4, 5]);
    assert_eq!(pick("highest", &[]), [2, 4, 5]);
    assert_eq!(pick("lowest", &[]), [0], "nothing goes under the held note");
    assert_eq!(pick("invert", &[0, 1]), [2, 3, 4, 5]);
}

#[test]
fn doubles_and_notes_outside_go_and_nothing_to_delete_is_no_step() {
    let (mut e, clip) = engine(&[(60, 0, 100), (60, 0, 300), (62, 0, 100), (64, 3840, 100), (65, 9000, 100)]);
    assert_eq!(run(&mut e, "midi.notes_delete_duplicates", clip, json!({}))["deleted"], 1);
    assert_eq!(run(&mut e, "midi.notes_delete_outside", clip, json!({}))["deleted"], 2, "the region is four beats long");
    assert_eq!(starts(&e, clip), [(60, 0), (62, 0)]);
    let steps = e.undo_history().len();
    run(&mut e, "midi.notes_delete_duplicates", clip, json!({}));
    assert_eq!(e.undo_history().len(), steps);
}
