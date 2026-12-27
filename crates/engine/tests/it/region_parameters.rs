//! Region parameters, looped regions and MIDI effects through their commands.

use serde_json::{Value, json};
use soundcraft_engine::{Engine, edit};
use soundcraft_midi::{Note, Sequence};
use soundcraft_mix::render_range;
use soundcraft_model::{ChannelFormat, Clip, ClipContent, ClipId, Insert, Session, SourceId, TrackId, TrackKind};
use soundcraft_time::Range;

const BEAT: i64 = 24_000;

/// Two instrument tracks: a region of one beat on the first, and one that ends the session after `beats` on the other.
fn engine(beats: i64) -> (Engine, TrackId, ClipId, ClipId) {
    let mut s = Session::default();
    let mut put = |at: i64, length: i64| {
        let t = s.add_track(TrackKind::Instrument, ChannelFormat::Stereo, None);
        s.track_mut(t).unwrap().instrument = Some(Insert::new("subtractive_synth"));
        let note = |start, pitch, velocity| Note { pitch, velocity, release_velocity: 64, channel: 0, start, length: 200 };
        let sequence = Sequence { notes: vec![note(10, 60, 100), note(250, 64, 50), note(500, 67, 90)], ..Sequence::default() };
        let id = s.new_clip_id();
        edit::place_clip(&mut s, t, Clip::midi(id, "Riff", at, length, sequence));
        (t, id)
    };
    let (t, id) = put(0, BEAT);
    let (_, last) = put((beats - 1) * BEAT, BEAT);
    (Engine::new(s), t, id, last)
}

fn run(e: &mut Engine, id: &str, p: Value) -> Value {
    e.execute(id, &p).unwrap_or_else(|err| panic!("{id} {p}: {err}"))
}

fn refused(e: &mut Engine, id: &str, p: Value) -> String {
    let before = e.session().clone();
    let err = e.execute(id, &p).expect_err(id).to_string();
    assert!(*e.session() == before, "{id} {p}");
    err
}

fn delete(e: &mut Engine, clip: ClipId) {
    run(e, "edit.select", json!({"clips": [clip.0]}));
    run(e, "edit.clear", json!({}));
}

fn clips(e: &Engine, t: TrackId) -> Vec<Clip> {
    e.session().track(t).unwrap().clips().to_vec()
}

/// Start and end of the clips on `t`, in beats.
fn spans(e: &Engine, t: TrackId) -> Vec<(f64, f64)> {
    clips(e, t).iter().map(|c| (c.start as f64 / BEAT as f64, c.end() as f64 / BEAT as f64)).collect()
}

fn whole_beats(n: i64) -> Vec<(f64, f64)> {
    (0..n).map(|i| (i as f64, (i + 1) as f64)).collect()
}

fn pitches(c: &Clip) -> Vec<u8> {
    let ClipContent::Midi { sequence } = &c.content else { panic!("not MIDI") };
    sequence.notes.iter().map(|n| n.pitch).collect()
}

fn sound(e: &Engine) -> Vec<Vec<f32>> {
    render_range(e.session(), Range::new(0, 4 * BEAT), 512)
}

#[test]
fn region_parameters_are_set_undone_split_saved_and_written_into_the_notes() {
    let (mut e, t, clip, other) = engine(2);
    let plain = sound(&e);
    let notes = clips(&e, t)[0].content.clone();
    let set = json!({"clips": [clip.0, other.0], "grid": "1/16", "transpose": 5, "dynamics": 50, "gate": 60, "delay": 30});
    let reply = run(&mut e, "region.set_params", set);
    assert_eq!(reply["regions"][0]["params"]["grid"], "1/16");
    assert_eq!(reply["regions"][1]["params"]["transpose"], 5);
    assert!(clips(&e, t)[0].content == notes);
    let shaped = sound(&e);
    assert_ne!(shaped, plain);

    // One step for both.
    run(&mut e, "edit.undo", json!({}));
    assert_eq!(sound(&e), plain);
    run(&mut e, "edit.redo", json!({}));
    assert_eq!(sound(&e), shaped);

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("regions.scraft");
    run(&mut e, "session.save", json!({"path": path}));
    let mut opened = Engine::default();
    run(&mut opened, "session.open", json!({"path": path}));
    assert_eq!(sound(&opened), shaped);

    // Written into the notes, it sounds the same.
    let reply = run(&mut opened, "region.normalize_params", json!({"clips": [clip.0, other.0]}));
    assert_eq!(reply["normalized"], 2);
    assert_eq!(sound(&opened), shaped);
    assert!(clips(&opened, t)[0].content != notes && clips(&opened, t)[0].extensions.is_empty());

    run(&mut e, "edit.separate", json!({"tracks": [t.0], "at": BEAT / 2}));
    let pieces = clips(&e, t);
    assert_eq!(pieces.len(), 2);
    assert_eq!(pieces[0].extensions, pieces[1].extensions);
    // Back to the defaults, nothing is kept.
    run(&mut e, "region.set_params", json!({"clip": pieces[0].id.0, "grid": null, "transpose": 0, "dynamics": 100, "gate": null, "delay": 0}));
    assert!(clips(&e, t)[0].extensions.is_empty());
}

#[test]
fn what_region_parameters_cannot_do_is_refused() {
    let (mut e, _, clip, _) = engine(2);
    for bad in [json!({"grid": "1/7"}), json!({"transpose": 200}), json!({"gate": 0}), json!({"velocity": 1.5}), json!({"colour": 1}), json!({})] {
        let mut p = bad;
        p["clip"] = clip.0.into();
        refused(&mut e, "region.set_params", p);
    }
    let s = e.session_mut();
    let t = s.add_track(TrackKind::Audio, ChannelFormat::Mono, None);
    let id = s.new_clip_id();
    edit::place_clip(s, t, Clip::audio(id, "Voice", SourceId(1), 0, 0, 100));
    // Also when only one of the regions is audio.
    let why = refused(&mut e, "region.set_params", json!({"clips": [clip.0, id.0], "transpose": 2}));
    assert!(why.contains("Voice") && why.contains("pitch shift"), "{why}");
    assert!(run(&mut e, "region.params", json!({"clip": id.0}))["regions"][0].get("params").is_none());
}

#[test]
fn a_looped_region_fills_the_space_it_has_and_follows_every_edit() {
    let (mut e, t, clip, last) = engine(8);
    let reply = run(&mut e, "region.loop", json!({"clip": clip.0}));
    assert_eq!((&reply["regions"][0]["repeats"], &reply["regions"][0]["stopped_by"]), (&json!(7), &json!("session_end")));
    assert_eq!(spans(&e, t), whole_beats(8));

    // The source: its notes, parameters and Clip Effects.
    run(&mut e, "event.transpose", json!({"clip": clip.0, "semitones": 2}));
    assert!(clips(&e, t).iter().all(|c| pitches(c) == [62, 66, 69]));
    run(&mut e, "region.set_params", json!({"clip": clip.0, "transpose": -2}));
    assert!(clips(&e, t).iter().all(|c| c.extensions["region.params"] == json!({"transpose": -2})));
    run(&mut e, "clip.effects_set", json!({"clip": clip.0, "params": {"gain": -3.0}}));
    assert!(clips(&e, t).iter().all(|c| e.session().edit.values.contains_key(&format!("clip_fx.{}.gain", c.id.0))));

    // The end of the session, its tempo, and the region's length and place.
    run(&mut e, "edit.trim_clip", json!({"clip": last.0, "end": 7 * BEAT + BEAT / 2}));
    assert_eq!(*spans(&e, t).last().unwrap(), (7.0, 7.5));
    run(&mut e, "edit.trim_clip", json!({"clip": clip.0, "end": BEAT / 2}));
    assert_eq!(clips(&e, t).len(), 15);
    run(&mut e, "edit.undo", json!({}));
    assert_eq!(*spans(&e, t).last().unwrap(), (7.0, 7.5));

    // A region put into the loop ends it, and nothing is left behind that region.
    let before = clips(&e, t);
    let id = e.session_mut().new_clip_id();
    let was = std::sync::Arc::new(e.session().clone());
    edit::place_clip(e.session_mut(), t, Clip::midi(id, "Fill", 3 * BEAT + BEAT / 4, BEAT, Sequence::default()));
    e.push_undo("Place", was);
    assert_eq!(spans(&e, t), [(0.0, 1.0), (1.0, 2.0), (2.0, 3.0), (3.0, 3.25), (3.25, 4.25)]);
    assert_eq!(run(&mut e, "region.params", json!({"clip": clip.0}))["regions"][0]["loop"]["stopped_by"], "next_region");
    // Out of the way again, the loop goes on, in the same step.
    delete(&mut e, id);
    let spans_of = |c: &[Clip]| c.iter().map(|c| (c.start, c.length)).collect::<Vec<_>>();
    assert_eq!(spans_of(&clips(&e, t)), spans_of(&before));
    run(&mut e, "edit.undo", json!({}));
    assert_eq!(clips(&e, t).len(), 5);
    run(&mut e, "edit.undo", json!({}));
    assert_eq!(clips(&e, t), before);

    run(&mut e, "region.loop", json!({"clip": clip.0, "on": false}));
    assert_eq!(spans(&e, t), whole_beats(1));
    refused(&mut e, "region.loop", json!({"clip": clip.0, "length": BEAT}));
    run(&mut e, "region.loop", json!({"clip": clip.0, "length": 2 * BEAT + BEAT / 2}));
    assert_eq!(spans(&e, t), [(0.0, 1.0), (1.0, 2.0), (2.0, 2.5)]);
}

#[test]
fn an_edited_repeat_becomes_a_region_and_the_loop_ends_before_it() {
    let (mut e, t, clip, _) = engine(6);
    run(&mut e, "region.loop", json!({"clip": clip.0}));
    let looped = clips(&e, t);
    let sounds = sound(&e);
    run(&mut e, "region.set_params", json!({"clip": looped[3].id.0, "transpose": 7}));
    assert_eq!(spans(&e, t), whole_beats(6));
    run(&mut e, "event.transpose", json!({"clip": clip.0, "semitones": 1}));
    let now = clips(&e, t);
    assert!(now[..3].iter().all(|c| pitches(c) == [61, 65, 68]) && now[3..].iter().all(|c| pitches(c) == [60, 64, 67]));

    // Deleting one keeps those before and after it.
    (0..2).for_each(|_| _ = run(&mut e, "edit.undo", json!({})));
    assert_eq!(clips(&e, t), looped);
    delete(&mut e, looped[2].id);
    assert_eq!(spans(&e, t), [(0.0, 1.0), (1.0, 2.0), (3.0, 4.0), (4.0, 5.0), (5.0, 6.0)]);
    run(&mut e, "edit.undo", json!({}));

    // An edit of the whole loop at once leaves it a loop.
    let all: Vec<u64> = looped.iter().map(|c| c.id.0).collect();
    run(&mut e, "event.transpose", json!({"clips": all, "semitones": 1}));
    assert_eq!(run(&mut e, "region.params", json!({"clip": clip.0}))["regions"][0]["loop"]["repeats"], 5);
    run(&mut e, "edit.undo", json!({}));

    // Split, a repeat is no repeat any more; nothing goes missing.
    run(&mut e, "edit.separate", json!({"tracks": [t.0], "at": 2 * BEAT + BEAT / 2}));
    assert_eq!(spans(&e, t)[2..4], [(2.0, 2.5), (2.5, 3.0)]);
    assert_eq!(clips(&e, t).len(), 7);
    run(&mut e, "edit.undo", json!({}));

    // A copy of the track loops by itself.
    let copy = run(&mut e, "track.duplicate", json!({"track": t.0}));
    let t2 = e.session().tracks.iter().find(|x| x.id != t && x.clips().len() == 6).unwrap_or_else(|| panic!("{copy}")).id;
    let own = clips(&e, t2)[0].id;
    run(&mut e, "event.transpose", json!({"clip": own.0, "semitones": 1}));
    assert!(clips(&e, t2).len() == 6 && clips(&e, t2).iter().all(|c| pitches(c) == [61, 65, 68]));
    assert_eq!(clips(&e, t), looped);
    (0..2).for_each(|_| _ = run(&mut e, "edit.undo", json!({})));

    // As copies they sound the same, and go their own ways.
    assert_eq!(run(&mut e, "region.loop_to_copies", json!({"clip": looped[2].id.0}))["copies"], 5);
    assert_eq!(sound(&e), sounds);
    run(&mut e, "event.transpose", json!({"clip": clip.0, "semitones": 1}));
    assert!(clips(&e, t)[1..].iter().all(|c| pitches(c) == [60, 64, 67]));
    refused(&mut e, "region.loop_to_copies", json!({"clip": clip.0}));
}

#[test]
fn a_loop_survives_tempo_changes_and_the_loop_commands_that_make_copies() {
    let (mut e, t, clip, _) = engine(6);
    run(&mut e, "region.loop", json!({"clip": clip.0}));
    run(&mut e, "event.tempo_constant", json!({"bpm": 97.3, "start": 0, "end": 60 * BEAT}));
    let after = clips(&e, t);
    assert!(after.len() >= 6, "{:?}", spans(&e, t));
    assert!(after.windows(2).all(|w| w[0].end() == w[1].start));
    assert!(after[1..].iter().all(|c| c.extensions.contains_key("region.loop_of")));
    run(&mut e, "clip.unloop", json!({"clip": clip.0, "mode": "flatten"}));
    assert!(clips(&e, t).len() == after.len() && clips(&e, t).iter().all(|c| c.extensions.is_empty()));
    run(&mut e, "edit.undo", json!({}));
    run(&mut e, "clip.loop", json!({"clip": clip.0, "count": 3}));
    assert!(clips(&e, t).len() == 3 && clips(&e, t).iter().all(|c| c.extensions.is_empty()));
}

#[test]
fn midi_effects_are_edited_undone_and_saved() {
    let (mut e, t, _, _) = engine(2);
    let types = run(&mut e, "midifx.list_types", json!({}));
    for ty in types["types"].as_array().unwrap() {
        run(&mut e, "midifx.add", json!({"track": t.0, "type": ty["type"]}));
        run(&mut e, "edit.undo", json!({}));
    }
    let plain = sound(&e);
    let arp = run(&mut e, "midifx.add", json!({"track": t.0, "type": "arpeggiator", "params": {"rate": "1/16", "octaves": 2}}))["id"].clone();
    let one = sound(&e);
    assert_ne!(one, plain);
    let chord = run(&mut e, "midifx.add", json!({"track": t.0, "type": "chord", "index": 0}))["id"].clone();
    let ids = |v: &Value| v["effects"].as_array().unwrap().iter().map(|fx| fx["id"].clone()).collect::<Vec<_>>();
    let two = sound(&e);
    let moved = run(&mut e, "midifx.move", json!({"track": t.0, "id": chord, "index": 1}));
    assert_eq!(ids(&moved), [arp.clone(), chord.clone()]);
    assert_ne!(sound(&e), two, "the order counts");
    run(&mut e, "edit.undo", json!({}));
    assert_eq!(sound(&e), two);

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fx.scraft");
    run(&mut e, "session.save", json!({"path": path}));
    let mut opened = Engine::default();
    run(&mut opened, "session.open", json!({"path": path}));
    assert_eq!(sound(&opened), two);

    run(&mut e, "midifx.bypass", json!({"track": t.0, "id": chord}));
    assert_eq!(sound(&e), one);
    run(&mut e, "midifx.set_params", json!({"track": t.0, "id": arp, "params": {"octaves": null, "order": "down"}}));
    let got = run(&mut e, "midifx.get", json!({"track": t.0}));
    assert_eq!((&got["effects"][1]["params"]["octaves"], &got["effects"][1]["params"]["order"]), (&json!(1), &json!("down")));
    run(&mut e, "midifx.remove", json!({"track": t.0, "id": arp}));
    assert_eq!(sound(&e), plain);

    refused(&mut e, "midifx.add", json!({"track": t.0, "type": "echo"}));
    refused(&mut e, "midifx.set_params", json!({"track": t.0, "id": chord, "params": {"mode": "scale", "scale": "x"}}));
    refused(&mut e, "midifx.set_params", json!({"track": t.0, "id": arp, "params": {}}));
    (1..8).for_each(|_| _ = run(&mut e, "midifx.add", json!({"track": t.0, "type": "velocity"})));
    refused(&mut e, "midifx.add", json!({"track": t.0, "type": "velocity"}));
    let audio = e.session_mut().add_track(TrackKind::Audio, ChannelFormat::Mono, None);
    refused(&mut e, "midifx.add", json!({"track": audio.0, "type": "velocity"}));
}
