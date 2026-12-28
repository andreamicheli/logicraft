//! The Loop Browser: its commands, its keys and the drag onto the tracks. Every loop here is made by the test.

use egui::{Key, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};
use soundcraft_model::TrackKind;
use soundcraft_ui_egui::studio::LayoutStyle;
use soundcraft_ui_egui::{Services, SoundApp};

/// A folder with two one-bar audio loops and a MIDI file.
fn loops() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let buf = craft_audio::AudioBuffer { sample_rate: 48_000, channels: vec![vec![0.25; 96_000]] };
    let wav = craft_audio::encode(&buf, &craft_audio::EncodeOptions::default()).unwrap();
    for name in ["Bass Am 120bpm.wav", "Kick 120bpm.wav"] {
        std::fs::write(dir.path().join(name), &wav).unwrap();
    }
    let note = soundcraft_midi::Note { pitch: 60, velocity: 100, release_velocity: 64, channel: 0, start: 0, length: 960 };
    let sequence = soundcraft_midi::Sequence { notes: vec![note], ..Default::default() };
    let smf = soundcraft_midi::Smf { tracks: vec![soundcraft_midi::SmfTrack { name: "Line".into(), sequence }], ..Default::default() };
    std::fs::write(dir.path().join("Line.mid"), soundcraft_midi::write_smf(&smf).unwrap()).unwrap();
    dir
}

/// The app with the browser open and the folder scanned.
fn browser(dir: &std::path::Path) -> Harness<'static, SoundApp> {
    let mut app = SoundApp::new(soundcraft_engine::Engine::default(), None, Services::default());
    app.ui.layout = LayoutStyle::Studio;
    let mut h = Harness::builder().with_context_setup(soundcraft_ui_egui::framework::install_headless).with_size(vec2(1500.0, 950.0)).build_ui_state(
        |ui, app: &mut SoundApp| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(3);
    run(&mut h, "studio.toggle_pane", json!({"pane": "loop_browser"}));
    run(&mut h, "studio.loops_add_folder", json!({"path": dir.to_str().unwrap()}));
    // The scan runs on a thread of its own.
    for _ in 0..500 {
        h.run_steps(2);
        if run(&mut h, "studio.loops", json!({}))["total"] == 3 {
            return h;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("the scan never finished");
}

fn run(h: &mut Harness<SoundApp>, id: &str, params: Value) -> Value {
    let r = h.state_mut().run(id, params).unwrap();
    h.run_steps(3);
    r
}

fn kinds(h: &Harness<SoundApp>) -> Vec<TrackKind> {
    h.state().engine.session().tracks.iter().map(|t| t.kind).collect()
}

/// Press on the row of `name`, move to `to` and let go.
fn drag_row(h: &mut Harness<SoundApp>, name: &str, to: egui::Pos2) {
    let from = h.get_by_label_contains(&format!("{name}, ")).rect().center();
    h.drag_at(from);
    h.run_steps(2);
    for p in [from.lerp(to, 0.5), to] {
        h.hover_at(p);
        h.run_steps(2);
    }
    h.drop_at(to);
    h.run_steps(3);
}

#[test]
fn filters_narrow_the_list_and_arrows_and_return_work_from_the_keyboard() {
    let dir = loops();
    let mut h = browser(dir.path());
    assert_eq!(run(&mut h, "studio.loops", json!({"kind": "midi"}))["total"], 1);
    let narrowed = run(&mut h, "studio.loops", json!({"reset": true, "toggle_tag": "bass"}));
    assert_eq!(narrowed["total"], 1);
    assert_eq!(narrowed["facets"]["instrument"]["kick"], Value::Null, "a tag no listed loop has is counted as none");
    run(&mut h, "studio.loops", json!({"reset": true}));
    assert!(h.state_mut().run("studio.loops", json!({"sort": "colour"})).is_err());

    // A click selects, the arrows move the selection, Return inserts on a new track.
    h.get_by_label_contains("Bass Am 120bpm, ").click();
    h.run_steps(3);
    let selected = |h: &mut Harness<SoundApp>| run(h, "studio.loops", json!({}))["selected"].as_str().unwrap().to_owned();
    assert!(selected(&mut h).ends_with("Bass Am 120bpm.wav"));
    h.key_press(Key::ArrowDown);
    h.run_steps(4);
    assert!(selected(&mut h).ends_with("Kick 120bpm.wav"));
    assert!(kinds(&h).is_empty(), "listening changes nothing");
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert_eq!(kinds(&h), [TrackKind::Audio]);
    run(&mut h, "edit.undo", json!({}));
    assert!(kinds(&h).is_empty(), "one step");
}

#[test]
fn a_row_dragged_onto_the_tracks_lands_on_a_bar_and_only_on_a_track_that_takes_it() {
    let dir = loops();
    let mut h = browser(dir.path());
    let lanes = h.state().edit_layout.timeline;
    let inside = pos2(lanes[0] + 260.0, lanes[1] + 30.0);
    drag_row(&mut h, "Kick 120bpm", inside);
    assert_eq!(kinds(&h), [TrackKind::Audio], "below the last track, a new one");
    let s = h.state().engine.session();
    let start = s.tracks[0].clips()[0].start;
    assert!(start > 0, "where it was dropped, not at the start");
    assert_eq!(s.tempo.bar_beat_at(start, s.sample_rate).beat, 1);

    let row = h.state().edit_layout.rows[0].1;
    let on_it = pos2(lanes[0] + 500.0, (row[1] + row[3]) * 0.5);
    drag_row(&mut h, "Line", on_it);
    assert_eq!(kinds(&h), [TrackKind::Audio], "MIDI does not go on an audio track");
    drag_row(&mut h, "Bass Am 120bpm", on_it);
    assert_eq!(h.state().engine.session().tracks[0].clips().len(), 2);

    let below = pos2(inside.x, row[3] + 40.0);
    drag_row(&mut h, "Line", below);
    assert_eq!(kinds(&h), [TrackKind::Audio, TrackKind::Instrument]);
}

#[test]
fn a_loop_let_go_in_the_sampler_zone_makes_a_sampler_track() {
    let dir = loops();
    let mut h = browser(dir.path());
    let lanes = h.state().edit_layout.timeline;
    drag_row(&mut h, "Kick 120bpm", pos2(lanes[0] + 260.0, lanes[3] - 20.0));
    assert_eq!(kinds(&h), [TrackKind::Instrument]);
    assert!(h.state().engine.session().tracks[0].instrument.as_ref().is_some_and(|i| i.plugin == "sampler"));
}
