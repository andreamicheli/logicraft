//! The tracks area's region commands: moves, resizes and splits under each drag mode.
use serde_json::{Value, json};
use soundcraft_engine::Engine;
use soundcraft_model::{ChannelFormat, Clip, ClipId, Session, TrackId, TrackKind};

const LEN: i64 = 1_000;

/// Audio regions at `at`, each `LEN` long with as much file before and after it.
fn engine(at: &[i64]) -> (Engine, TrackId, Vec<ClipId>) {
    let mut s = Session::default();
    let t = s.add_track(TrackKind::Audio, ChannelFormat::Mono, None);
    let buffer = craft_audio::AudioBuffer::new(48_000, 1, 3 * LEN as usize);
    let source = soundcraft_engine::io::add_source(&mut s, "file", buffer, None, soundcraft_model::FileFormat::Wav);
    let ids: Vec<ClipId> = at
        .iter()
        .map(|at| {
            let id = s.new_clip_id();
            let clip = Clip::audio(id, "r", source, LEN, *at, LEN);
            s.track_mut(t).unwrap().playlist_mut().unwrap().clips.push(clip);
            id
        })
        .collect();
    (Engine::new(s), t, ids)
}

fn span(e: &Engine, id: ClipId) -> (i64, i64) {
    let (_, c) = e.session().find_clip(id).unwrap();
    (c.start, c.end())
}

fn run(e: &mut Engine, id: &str, p: Value) -> Value {
    e.execute(id, &p).unwrap_or_else(|err| panic!("{id}: {err}"))
}

#[test]
fn a_region_dropped_on_another_shortens_or_crossfades_it_as_the_mode_says() {
    for mode in ["overlap", "no_overlap", "x_fade"] {
        let (mut e, _, ids) = engine(&[0, 3_000]);
        let before = e.session_arc();
        run(&mut e, "arrange.move", json!({"clips": [ids[1].0], "by": -2_400, "mode": mode}));
        let (a, b) = (span(&e, ids[0]), span(&e, ids[1]));
        assert_eq!(b.0, 600, "{mode}");
        if mode == "x_fade" {
            assert!(a.1 > b.0, "they overlap");
            let fades = (e.session().find_clip(ids[0]).unwrap().1.fade_out.len, e.session().find_clip(ids[1]).unwrap().1.fade_in.len);
            assert_eq!(fades, (a.1 - b.0, a.1 - b.0));
        } else {
            assert_eq!(a.1, b.0, "{mode}: the earlier one ends where the later one starts");
        }
        // The whole gesture is one step back.
        run(&mut e, "edit.undo", json!({}));
        assert_eq!(e.session().tracks, before.tracks);
    }
}

#[test]
fn shuffle_changes_places_and_closes_gaps() {
    let (mut e, _, ids) = engine(&[0, 1_000, 2_000]);
    run(&mut e, "arrange.drag_mode", json!({"mode": "shuffle_left"}));
    // Dragged past the middle of the second one.
    run(&mut e, "arrange.move", json!({"clips": [ids[0].0], "by": 700}));
    assert_eq!([span(&e, ids[1]).0, span(&e, ids[0]).0, span(&e, ids[2]).0], [0, 1_000, 2_000]);
    run(&mut e, "arrange.delete", json!({"clips": [ids[0].0]}));
    assert_eq!([span(&e, ids[1]).0, span(&e, ids[2]).0], [0, 1_000]);
    // A right edge takes what follows with it.
    run(&mut e, "arrange.resize", json!({"clip": ids[1].0, "edge": "end", "to": 700}));
    assert_eq!(span(&e, ids[2]).0, span(&e, ids[1]).1);
}

#[test]
fn a_copy_leaves_the_region_and_what_it_lands_beside() {
    let (mut e, t, ids) = engine(&[0, 3_000]);
    let made = run(&mut e, "arrange.move", json!({"clips": [ids[0].0], "by": 1_500, "copy": true}));
    let copy = ClipId(made["clips"][0].as_u64().unwrap());
    assert_eq!((span(&e, ids[0]), span(&e, copy), span(&e, ids[1])), ((0, 1_000), (1_500, 2_500), (3_000, 4_000)));
    assert_eq!(e.session().edit.selected_clips, vec![copy]);
    assert_eq!(e.session().track(t).unwrap().clips().len(), 3);
}

#[test]
fn several_regions_resize_by_the_same_or_to_the_same_length() {
    let (mut e, _, ids) = engine(&[0, 3_000]);
    run(&mut e, "arrange.resize", json!({"clip": ids[0].0, "edge": "end", "to": 600}));
    let both = [ids[0].0, ids[1].0];
    run(&mut e, "arrange.resize", json!({"clip": ids[0].0, "clips": both, "edge": "end", "to": 800}));
    assert_eq!((span(&e, ids[0]), span(&e, ids[1])), ((0, 800), (3_000, 4_200)));
    run(&mut e, "arrange.resize", json!({"clip": ids[0].0, "clips": both, "edge": "end", "to": 500, "same_length": true}));
    assert_eq!((span(&e, ids[0]), span(&e, ids[1])), ((0, 500), (3_000, 3_500)));
}

#[test]
fn a_junction_moves_both_edges_and_stops_where_the_material_does() {
    let (mut e, _, ids) = engine(&[0, 1_000]);
    run(&mut e, "arrange.junction", json!({"left": ids[0].0, "right": ids[1].0, "to": 1_300}));
    assert_eq!((span(&e, ids[0]).1, span(&e, ids[1]).0), (1_300, 1_300));
    run(&mut e, "arrange.junction", json!({"left": ids[0].0, "right": ids[1].0, "to": -50}));
    let (a, b) = (span(&e, ids[0]), span(&e, ids[1]));
    assert_eq!(a.1, b.0, "they still meet");
    assert!(a.1 > a.0);
}

#[test]
fn a_repeated_split_cuts_equal_pieces() {
    let (mut e, t, ids) = engine(&[500]);
    run(&mut e, "arrange.split", json!({"clips": [ids[0].0], "at": 750, "repeat": true}));
    let clips = e.session().track(t).unwrap().clips();
    assert_eq!(clips.len(), 4);
    assert!(clips.iter().all(|c| c.length == 250));
}

#[test]
fn part_of_regions_moves_alone() {
    let (mut e, t, ids) = engine(&[0]);
    run(&mut e, "arrange.move", json!({"clips": [ids[0].0], "by": 2_000, "start": 250, "end": 500}));
    let spans: Vec<(i64, i64)> = e.session().track(t).unwrap().clips().iter().map(|c| (c.start, c.end())).collect();
    assert_eq!(spans, vec![(0, 250), (500, 1_000), (2_250, 2_500)]);
}

#[test]
fn a_loop_stops_at_the_next_region_and_comes_off_when_dragged_back() {
    let (mut e, t, ids) = engine(&[0, 2_500]);
    run(&mut e, "arrange.loop", json!({"clip": ids[0].0, "until": 9_000}));
    let last = e.session().track(t).unwrap().clips().iter().filter(|c| c.id != ids[1]).map(Clip::end).max().unwrap();
    assert_eq!(last, 2_500);
    // Dragged back by its last repeat, the loop gets shorter and stays.
    let repeat = e.session().track(t).unwrap().clips().iter().find(|c| c.end() == 2_500).unwrap().id;
    run(&mut e, "arrange.loop", json!({"clip": repeat.0, "until": 1_500}));
    let last = e.session().track(t).unwrap().clips().iter().filter(|c| c.id != ids[1]).map(Clip::end).max().unwrap();
    assert_eq!(last, 1_500);
    run(&mut e, "arrange.loop", json!({"clip": ids[0].0, "until": 900}));
    assert_eq!(e.session().track(t).unwrap().clips().len(), 2);
}

#[test]
fn arrow_selection_goes_to_the_next_region_and_stops_at_the_last() {
    let (mut e, _, ids) = engine(&[0, 2_000]);
    run(&mut e, "edit.select", json!({"clips": [ids[0].0]}));
    for _ in 0..2 {
        run(&mut e, "arrange.select", json!({"what": "next"}));
        assert_eq!(e.session().edit.selected_clips, vec![ids[1]]);
    }
}

#[test]
fn shaped_automation_replaces_only_its_range() {
    let (mut e, t, _) = engine(&[0]);
    for (at, value) in [(0, 0.0), (500, -10.0), (2_000, -3.0)] {
        run(&mut e, "automation.set_point", json!({"track": t.0, "param": "volume", "at": at, "value": value}));
    }
    run(&mut e, "arrange.automation", json!({"track": t.0, "param": "volume", "start": 400, "end": 600, "points": [[450, -20.0], [550, -5.0]]}));
    let lane = e.session().track(t).unwrap().lane(&soundcraft_model::AutoParam::Volume).unwrap();
    assert_eq!(lane.points.iter().map(|p| p.at).collect::<Vec<_>>(), vec![0, 450, 550, 2_000]);
}

/// Every note keeps its place and share of the region, and touching notes still touch.
#[test]
fn a_stretched_midi_region_takes_its_notes_along() {
    use soundcraft_midi::{Note, Sequence};
    use soundcraft_model::ClipContent;
    let mut s = Session::default();
    let t = s.add_track(TrackKind::Instrument, soundcraft_model::ChannelFormat::Stereo, Some("Keys"));
    let note = |start, length| Note { start, length, pitch: 60, velocity: 100, channel: 0, release_velocity: 64 };
    let sequence = Sequence { notes: vec![note(0, 960), note(960, 960), note(2880, 480)], ..Default::default() };
    let id = s.new_clip_id();
    let clip = Clip::midi(id, "Keys", 96_000, 96_000, sequence);
    s.track_mut(t).unwrap().playlist_mut().unwrap().clips.push(clip);
    let mut e = Engine::new(s);
    e.execute("arrange.stretch", &json!({"clip": id.0, "edge": "start", "to": 48_000})).unwrap();
    let (_, c) = e.session().find_clip(id).unwrap();
    let ClipContent::Midi { sequence } = &c.content else { panic!() };
    assert_eq!((c.start, c.end()), (48_000, 192_000));
    let places: Vec<_> = sequence.notes.iter().map(|n| (n.start, n.length)).collect();
    assert_eq!(places, [(0, 1440), (1440, 1440), (4320, 720)]);
}
