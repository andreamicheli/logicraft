//! The step sequencer in the Studio layout's editors: what the pointer and the keyboard do to a pattern.

use egui::{Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;
use soundcraft_model::{ClipContent, ClipId};
use soundcraft_ui_egui::studio::LayoutStyle;
use soundcraft_ui_egui::{Services, SoundApp};

fn open() -> (Harness<'static, SoundApp>, ClipId) {
    let mut app = SoundApp::new(soundcraft_engine::demo::demo_engine(), None, Services::default());
    app.ui.layout = LayoutStyle::Studio;
    let made = app.run("pattern.create", json!({"track": "Lead", "at": 0})).unwrap();
    let clip = made["clip"].as_u64().unwrap();
    app.run("edit.select", json!({"clips": [clip]})).unwrap();
    app.run("studio.toggle_pane", json!({"pane": "editors", "value": true})).unwrap();
    app.run("studio.pane_size", json!({"pane": "bottom", "size": 420})).unwrap();
    let mut h = Harness::builder().with_context_setup(soundcraft_ui_egui::framework::install_headless).with_size(vec2(1500.0, 950.0)).build_ui_state(
        |ui, app: &mut SoundApp| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(4);
    (h, ClipId(clip))
}

/// The starts, in ticks, of the region's notes.
fn starts(h: &Harness<SoundApp>, clip: ClipId) -> Vec<i64> {
    let (_, c) = h.state().engine.session().find_clip(clip).unwrap();
    let ClipContent::Midi { sequence } = &c.content else { panic!("not MIDI") };
    sequence.notes.iter().map(|n| n.start).collect()
}

fn press(h: &mut Harness<SoundApp>, key: Key) {
    h.key_press_modifiers(Modifiers::NONE, key);
    h.run_steps(3);
}

#[test]
fn a_drag_paints_steps_as_one_undo_step() {
    let (mut h, clip) = open();
    let from = h.get_by_label("Kick, step 1").rect().center();
    let to = h.get_by_label("Kick, step 4").rect().center();
    h.drag_at(from);
    h.run_steps(2);
    h.hover_at(to);
    h.run_steps(2);
    h.drop_at(to);
    h.run_steps(3);
    assert_eq!(starts(&h, clip), [0, 240, 480, 720]);
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert!(starts(&h, clip).is_empty());
}

#[test]
fn the_keyboard_moves_and_toggles_steps_while_space_still_plays() {
    let (mut h, clip) = open();
    h.get_by_label("Kick, step 1").focus();
    h.run_steps(2);
    press(&mut h, Key::ArrowRight);
    press(&mut h, Key::Enter);
    assert_eq!(starts(&h, clip), [240]);
    press(&mut h, Key::Space);
    assert!(h.state().is_playing());
    assert_eq!(starts(&h, clip), [240], "Space is the transport's, not the step's");
}

#[test]
fn keys_fill_and_rotate_the_cursors_row() {
    let (mut h, clip) = open();
    h.get_by_label("Kick, step 3").click();
    h.run_steps(3);
    press(&mut h, Key::Num8);
    assert_eq!(starts(&h, clip), [480, 2400]);
    h.key_press_modifiers(Modifiers::SHIFT, Key::ArrowLeft);
    h.run_steps(3);
    assert_eq!(starts(&h, clip), [240, 2160]);
    press(&mut h, Key::Num0);
    assert!(starts(&h, clip).is_empty());
}

#[test]
fn played_notes_light_the_cursors_step_and_move_it_on() {
    let (mut h, clip) = open();
    h.state_mut().run("studio.roll", json!({"record_steps": true})).unwrap();
    h.run_steps(2);
    for key in [Key::A, Key::S] {
        h.key_down(key);
        h.run_steps(2);
        h.key_up(key);
        h.run_steps(2);
    }
    assert_eq!(starts(&h, clip), [0, 240], "C and D, a step apart, in rows of their own");
    let named = format!("Row {}", soundcraft_midi::note_name(60));
    assert!(h.query_by_label(&named).is_some());
}

#[test]
fn an_automation_row_shows_the_values_it_writes() {
    let (mut h, clip) = open();
    let row =
        h.state_mut().run("pattern.row_add", json!({"clip": clip.0, "automation": "volume", "low": -20, "high": 0})).unwrap()["rows"][0].clone();
    h.state_mut().run("pattern.set_steps", json!({"clip": clip.0, "steps": [{"row": row, "step": 0, "on": true, "velocity": 64}]})).unwrap();
    h.run_steps(3);
    let cell = h.get_by_label("Volume, step 1");
    assert_eq!(cell.value().as_deref(), Some("-10.0 dB"));
}

#[test]
fn an_automation_row_of_a_grid_cell_says_it_does_not_play() {
    let (mut h, _) = open();
    let cell = h.state_mut().run("grid.cell_new", json!({"track": "Lead", "scene": 1, "kind": "pattern"})).unwrap()["clip"].clone();
    h.state_mut().run("pattern.row_add", json!({"clip": cell, "automation": "volume"})).unwrap();
    h.state_mut().run("edit.select", json!({"clips": [cell]})).unwrap();
    h.run_steps(4);
    assert!(h.query_by_label_contains("Row Volume. Automation rows don't play in a Clip Grid cell").is_some());
}
