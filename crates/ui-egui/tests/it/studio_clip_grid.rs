//! The Clip Grid in the Studio layout: by keyboard, by pointer, and what it says of itself.

use egui::{Event, Key, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};
use soundcraft_engine::grid::cell_in;
use soundcraft_model::{ClipId, TrackId};
use soundcraft_ui_egui::studio::LayoutStyle;
use soundcraft_ui_egui::{Services, SoundApp};

type Hand = Harness<'static, SoundApp>;

/// The demo song with the grid beside its tracks, and the first region of Kick in the first scene.
fn grid() -> (Hand, TrackId, ClipId) {
    let mut app = SoundApp::new(soundcraft_engine::demo::demo_engine(), None, Services::default());
    app.ui.layout = LayoutStyle::Studio;
    let mut h = Harness::builder()
        .with_context_setup(soundcraft_ui_egui::framework::install_headless)
        .with_size(vec2(1500.0, 950.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(
            |ui, app: &mut SoundApp| {
                app.logic(&ui.ctx().clone());
                app.ui(ui);
            },
            app,
        );
    h.run_steps(4);
    run(&mut h, "studio.clip_grid", json!({"value": true}));
    let kick = h.state().engine.session().tracks.iter().find(|t| t.name == "Kick").unwrap();
    let (track, region) = (kick.id, kick.clips()[0].id);
    let made = run(&mut h, "grid.cell_from_region", json!({"clip": region.0, "scene": 1}));
    let cell = ClipId(made["cells"][0].as_u64().unwrap());
    (h, track, cell)
}

fn run(h: &mut Hand, id: &str, params: Value) -> Value {
    let done = h.state_mut().run(id, params).unwrap();
    h.run_steps(3);
    done
}

fn at(h: &Hand, label: &str) -> Pos2 {
    h.get_by_label(label).rect().center()
}

/// The scene the Kick cell `id` is in.
fn scene(h: &Hand, track: TrackId, id: ClipId) -> Option<u64> {
    soundcraft_engine::grid::cell(h.state().engine.session(), id).filter(|(t, ..)| *t == track).map(|(.., cell)| cell.scene)
}

fn button(h: &mut Hand, pos: Pos2, pressed: bool, modifiers: Modifiers) {
    h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers });
    h.run_steps(1);
}

fn drag(h: &mut Hand, from: Pos2, to: Pos2, modifiers: Modifiers) {
    h.event(Event::ModifiersChanged(modifiers));
    h.event(Event::PointerMoved(from));
    h.run_steps(1);
    button(h, from, true, modifiers);
    for i in 1..=6 {
        h.event(Event::PointerMoved(from + (to - from) * i as f32 / 6.0));
        h.run_steps(1);
    }
    button(h, to, false, modifiers);
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(3);
}

#[test]
fn the_grid_is_used_by_keyboard() {
    let (mut h, track, cell) = grid();
    h.get_by_label("Kick, stopped, Kick, scene 1").focus();
    h.run_steps(3);
    h.key_press(Key::ArrowRight);
    h.run_steps(3);
    assert!(h.get_by_label("Empty cell, Kick, scene 2").is_focused(), "one press is one cell");
    h.key_press(Key::ArrowLeft);
    h.run_steps(3);
    assert!(h.get_by_label("Kick, stopped, Kick, scene 1").is_focused());
    // Tab leaves the cells in one step.
    h.key_press(Key::Tab);
    h.run_steps(3);
    assert!(!h.get_by_label("Kick, stopped, Kick, scene 1").is_focused());
    assert!(!h.get_by_label("Empty cell, Kick, scene 2").is_focused());
    h.get_by_label("Kick, stopped, Kick, scene 1").focus();
    h.run_steps(3);
    h.key_press(Key::Delete);
    h.run_steps(3);
    assert_eq!(scene(&h, track, cell), None);
    let regions = h.state().engine.session().track(track).unwrap().clips().len();
    assert!(regions > 0, "Delete took the cell and no region");
}

#[test]
fn cells_are_moved_copied_and_put_on_the_tracks_by_dragging() {
    let (mut h, track, cell) = grid();
    // By the name, as the middle of a cell starts it.
    let name = |h: &Hand, label: &str| h.get_by_label(label).rect().left_top() + vec2(14.0, 9.0);
    let (from, to) = (name(&h, "Kick, stopped, Kick, scene 1"), at(&h, "Empty cell, Kick, scene 3"));
    drag(&mut h, from, to, Modifiers::NONE);
    assert_eq!(scene(&h, track, cell), Some(3));
    let (from, to) = (name(&h, "Kick, stopped, Kick, scene 3"), at(&h, "Empty cell, Snare, scene 2"));
    drag(&mut h, from, to, Modifiers::ALT);
    assert_eq!(scene(&h, track, cell), Some(3), "Option copies");
    let snare = h.state().engine.session().tracks.iter().find(|t| t.name == "Snare").unwrap();
    assert!(cell_in(snare, 2).is_some());
    let to = at(&h, "Empty cell, Keys, scene 1");
    let from = name(&h, "Kick, stopped, Kick, scene 3");
    drag(&mut h, from, to, Modifiers::NONE);
    assert_eq!(scene(&h, track, cell), Some(3), "audio doesn't go on an instrument track");
    // Into the lane of its own track, left of the first region.
    let count = |h: &Hand| h.state().engine.session().track(track).unwrap().clips().len();
    let before = count(&h);
    let lanes = h.state().edit_layout.timeline;
    let from = name(&h, "Kick, stopped, Kick, scene 3");
    drag(&mut h, from, Pos2::new(lanes[0] + 60.0, from.y + 20.0), Modifiers::NONE);
    assert_eq!((count(&h), scene(&h, track, cell)), (before + 1, Some(3)));
}

#[test]
fn a_scene_is_copied_to_the_tracks_from_its_menu() {
    let (mut h, track, cell) = grid();
    let regions = |h: &Hand| h.state().engine.session().track(track).unwrap().clips().iter().map(|c| c.start).collect::<Vec<_>>();
    let before = regions(&h);
    run(&mut h, "grid.cell_set", json!({"cell": cell.0, "bars": 1}));
    h.get_by_label("Start scene 1").click_secondary();
    h.run_steps(4);
    h.get_by_label("Copy Scene to the Tracks at the Playhead").click();
    h.run_steps(4);
    let after = regions(&h);
    assert!(!before.contains(&0) && after.contains(&0), "one region at the playhead: {before:?} {after:?}");
    assert_eq!(after.len(), before.len() + 1);
}

#[test]
fn a_pad_is_assigned_from_a_scene_s_menu_and_then_plays() {
    let (mut h, track, cell) = grid();
    h.state_mut().midi_inputs = Some(soundcraft_playback::midi::MidiInputs::with_port_names(Vec::new(), vec!["Pads".to_owned()]));
    let hit = |h: &mut Hand| {
        h.state().midi_inputs.as_ref().unwrap().feed().receive(0, &[0x99, 40, 90]);
        h.run_steps(2);
    };
    h.get_by_label("Start scene 1").click_secondary();
    h.run_steps(4);
    h.get_by_label("Assign MIDI Pad...").click();
    h.run_steps(4);
    hit(&mut h);
    let pads = soundcraft_engine::grid::pads(h.state().engine.session());
    assert_eq!(pads.iter().map(|p| (p.note, p.track, p.scene)).collect::<Vec<_>>(), [(40, None, Some(1))]);
    let feed = std::sync::Arc::clone(h.state().engine.grid_feed());
    feed.attach(true);
    let mut player = soundcraft_mix::MixEngine::new(48_000.0, 512);
    player.set_grid(std::sync::Arc::clone(&feed));
    let mut starts = |h: &Hand| {
        let s = h.state().engine.session();
        let n = player.grid_ahead(s, 1000, 512, true);
        player.render(s, 1000, n, &mut vec![vec![0.0; 512]; 2]);
        feed.track(track).and_then(|t| t.queued.or(t.playing))
    };
    assert_eq!(starts(&h), None, "assigning starts nothing");
    hit(&mut h);
    assert_eq!(starts(&h), Some(cell));
}

#[test]
fn a_new_cell_opens_in_its_editor() {
    let (mut h, ..) = grid();
    let place = at(&h, "Empty cell, Keys, scene 2");
    for _ in 0..2 {
        button(&mut h, place, true, Modifiers::NONE);
        button(&mut h, place, false, Modifiers::NONE);
    }
    h.run_steps(4);
    let s = h.state().engine.session();
    let keys = s.tracks.iter().find(|t| t.name == "Keys").unwrap();
    let made = cell_in(keys, 2).unwrap().0.id;
    assert_eq!(s.edit.selected_clips, [made]);
    h.get_by_label("Piano Roll");
}

#[test]
fn return_starts_the_selected_cells_and_an_empty_one_stops_its_track() {
    let (mut h, track, cell) = grid();
    let below = h.state().engine.session().tracks.iter().find(|t| t.name == "Snare").map(|t| (t.id, t.clips()[0].id)).unwrap();
    run(&mut h, "grid.cell_from_region", json!({"clip": below.1.0, "scene": 1}));
    let feed = std::sync::Arc::clone(h.state().engine.grid_feed());
    feed.attach(true);
    let mut player = soundcraft_mix::MixEngine::new(48_000.0, 512);
    player.set_grid(std::sync::Arc::clone(&feed));
    let mut at = 1000;
    let mut play = |h: &Hand, blocks: usize| {
        let s = h.state().engine.session();
        for _ in 0..blocks {
            let n = player.grid_ahead(s, at, 512, true);
            player.render(s, at, n, &mut vec![vec![0.0; 512]; 2]);
            at += n as i64;
        }
        [track, below.0].map(|t| feed.track(t).unwrap_or_default())
    };
    h.get_by_label("Kick, stopped, Kick, scene 1").focus();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::SHIFT, Key::ArrowDown);
    h.run_steps(3);
    h.key_press(Key::Enter);
    h.run_steps(3);
    // The player's first block takes the session up.
    let [kick, snare] = play(&h, 3);
    assert!(kick.playing == Some(cell) && snare.playing.is_some(), "both");
    let empty = h.get_by_label("Empty cell, Kick, scene 2").rect().center();
    drag(&mut h, empty, empty, Modifiers::NONE);
    let [kick, snare] = play(&h, 1);
    assert!(kick.stopping || kick.playing.is_none());
    assert!(snare.playing.is_some() && !snare.stopping, "only its own track");
}

#[test]
fn option_queues_cells_for_play() {
    let (mut h, track, cell) = grid();
    let feed = std::sync::Arc::clone(h.state().engine.grid_feed());
    feed.attach(true);
    let mut player = soundcraft_mix::MixEngine::new(48_000.0, 512);
    player.set_grid(std::sync::Arc::clone(&feed));
    // The output runs while the transport stands.
    let mut wait = |h: &mut Hand| {
        for _ in 0..3 {
            player.grid_ahead(h.state().engine.session(), 0, 512, false);
            player.render(h.state().engine.session(), 0, 512, &mut vec![vec![0.0; 512]; 2]);
        }
        h.run_steps(2);
        feed.track(track).unwrap_or_default()
    };
    h.get_by_label("Kick, stopped, Kick, scene 1").focus();
    h.run_steps(3);
    h.key_press_modifiers(Modifiers::ALT, Key::Enter);
    h.run_steps(3);
    let state = wait(&mut h);
    assert_eq!((state.held, state.playing), (Some(cell), None), "it waits, and nothing plays");
    let middle = at(&h, "Kick, starts with Play, Kick, scene 1");
    // The same by pointer takes it back.
    drag(&mut h, middle, middle, Modifiers::ALT);
    assert_eq!(wait(&mut h).held, None);
}

#[test]
fn a_scene_is_made_from_the_cycle_range() {
    let (mut h, track, _) = grid();
    run(&mut h, "studio.cycle", json!({"start": 0, "end": 480_000, "on": true}));
    let scenes = |h: &Hand| soundcraft_engine::grid::scenes(h.state().engine.session()).len();
    let before = scenes(&h);
    h.get_by_label("Start scene 1").click_secondary();
    h.run_steps(4);
    h.get_by_label("New Scene from the Cycle Range").click();
    h.run_steps(4);
    assert_eq!(scenes(&h), before + 1);
    let s = h.state().engine.session();
    assert!(s.track(track).is_some_and(|t| t.clips().len() > 1), "the regions stay on the tracks");
}

#[test]
fn a_cell_dropped_under_the_tracks_gets_one_of_its_own() {
    let (mut h, track, cell) = grid();
    // Fold the song down so that there is room under its last track.
    run(&mut h, "studio.track_zoom", json!({"height": 24}));
    let tracks = h.state().engine.session().tracks.len();
    let layout = &h.state().edit_layout;
    let last = layout.rows.iter().map(|(_, r)| r[3]).fold(0.0, f32::max);
    let [left, _, _, bottom] = layout.timeline;
    assert!(last + 40.0 < bottom, "there is room: {last} {bottom}");
    let from = h.get_by_label("Kick, stopped, Kick, scene 1").rect().left_top() + vec2(14.0, 9.0);
    drag(&mut h, from, Pos2::new(left + 80.0, last + 30.0), Modifiers::NONE);
    let s = h.state().engine.session();
    assert_eq!(s.tracks.len(), tracks + 1);
    assert_eq!(s.tracks.last().unwrap().clips().len(), 1);
    assert_eq!(scene(&h, track, cell), Some(1), "the cell stays");
}

#[test]
fn the_end_of_a_cell_is_moved_in_its_editor() {
    let (mut h, _, cell) = grid();
    run(&mut h, "grid.cell_set", json!({"cell": cell.0, "bars": 1}));
    let open = at(&h, "Kick, stopped, Kick, scene 1");
    // Beside the middle, which starts it.
    let open = open + vec2(-22.0, 0.0);
    for _ in 0..2 {
        button(&mut h, open, true, Modifiers::NONE);
        button(&mut h, open, false, Modifiers::NONE);
    }
    h.run_steps(6);
    let length = |h: &Hand| soundcraft_engine::grid::cell(h.state().engine.session(), cell).unwrap().2.length;
    let before = length(&h);
    let end = |h: &Hand| h.get_by_label_contains("End of Kick: ").rect().center();
    h.get_by_label_contains("End of Kick: ").focus();
    h.run_steps(3);
    h.key_press(Key::ArrowLeft);
    h.run_steps(3);
    let shorter = length(&h);
    assert!(shorter < before);
    let from = end(&h);
    drag(&mut h, from, from - vec2(60.0, 0.0), Modifiers::NONE);
    assert!(length(&h) < shorter, "and by dragging");
}

#[test]
fn a_file_is_dragged_from_all_files_to_a_cell() {
    let (mut h, track, _) = grid();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("Clap.wav");
    let header = soundcraft_engine::io::take_header(&file, 48_000, 1, 24_000).unwrap();
    std::fs::write(&file, [header, vec![0; 24_000 * 4]].concat()).unwrap();
    let folder = dir.path().to_str().unwrap();
    run(&mut h, "studio.all_files", json!({"folder": folder, "favorite": true}));
    for _ in 0..200 {
        if h.query_by_label("Clap.wav").is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
        h.run_steps(1);
    }
    let name = dir.path().file_name().unwrap().to_str().unwrap();
    assert!(h.query_by_label(&format!("{name}, favorite folder")).is_some());
    let (from, to) = (at(&h, "Clap.wav"), at(&h, "Empty cell, Kick, scene 2"));
    drag(&mut h, from, to, Modifiers::NONE);
    let made = cell_in(h.state().engine.session().track(track).unwrap(), 2).map(|(c, _)| c.name.clone());
    assert_eq!(made.as_deref(), Some("Clap"));
}
