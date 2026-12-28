//! Musical typing and step input: the computer keyboard as a MIDI input, by the places of its keys.

use egui::{Event, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;
use soundcraft_midi::Note;
use soundcraft_model::ClipContent;
use soundcraft_playback::midi::MidiInputs;
use soundcraft_ui_egui::studio::LayoutStyle;
use soundcraft_ui_egui::{Services, SoundApp};

fn harness() -> Harness<'static, SoundApp> {
    let mut app = SoundApp::new(soundcraft_engine::demo::demo_engine(), None, Services::default());
    app.ui.layout = LayoutStyle::Studio;
    app.midi_inputs = Some(MidiInputs::with_port_names(Vec::new(), Vec::new()));
    app.run("edit.select", json!({"tracks": ["Keys"]})).unwrap();
    app.run("studio.toggle_pane", json!({"pane": "editors", "value": true})).unwrap();
    let mut h = Harness::builder().with_context_setup(soundcraft_ui_egui::framework::install_headless).with_size(vec2(1500.0, 950.0)).build_ui_state(
        |ui, app: &mut SoundApp| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(4);
    h
}
use egui::vec2;

/// A key at `place`, which this keyboard's layout calls `named` and which types `text`.
fn key(h: &mut Harness<'_, SoundApp>, named: Key, place: Key, text: &str, pressed: bool) {
    h.event(Event::Key { key: named, physical_key: Some(place), pressed, repeat: false, modifiers: Modifiers::NONE });
    if pressed {
        h.event(Event::Text(text.to_owned()));
    }
    h.run_steps(2);
}

fn last_message(h: &Harness<'_, SoundApp>) -> (u32, Option<(u8, u8)>) {
    let (count, last) = h.state().midi_inputs.as_ref().unwrap().feed().activity();
    (count, last.map(|m| (m.status & 0xF0, m.data1)))
}

#[test]
fn keys_play_by_their_place_whatever_the_layout_prints_on_them() {
    let mut h = harness();
    h.state_mut().run("studio.musical_typing", json!({"open": true})).unwrap();
    h.run_steps(3);
    assert_eq!(h.state().midi_inputs.as_ref().unwrap().feed().connected(), 1, "it counts as an input, so Record takes it");
    key(&mut h, Key::A, Key::A, "a", true);
    assert_eq!(last_message(&h).1, Some((0x90, 60)));
    key(&mut h, Key::A, Key::A, "a", false);
    assert_eq!(last_message(&h).1, Some((0x80, 60)));
    // An Italian keyboard: ò is where a US one has the semicolon.
    key(&mut h, Key::Semicolon, Key::Semicolon, "ò", true);
    assert_eq!(last_message(&h).1, Some((0x90, 76)));
    // A layout that swaps letters: what counts is the place.
    key(&mut h, Key::Q, Key::A, "q", true);
    assert_eq!(last_message(&h).1, Some((0x90, 60)));
    // Closing the window lets go of what is held.
    h.state_mut().run("studio.musical_typing", json!({"open": false})).unwrap();
    h.run_steps(2);
    assert_eq!(h.state().midi_inputs.as_ref().unwrap().feed().connected(), 0);
    let before = last_message(&h).0;
    key(&mut h, Key::S, Key::S, "s", true);
    assert_eq!(last_message(&h).0, before, "closed: the key is a shortcut again");
}

#[test]
fn a_text_field_and_command_chords_keep_their_keys() {
    let mut h = harness();
    h.state_mut().run("studio.musical_typing", json!({"open": true})).unwrap();
    h.run_steps(3);
    let before = last_message(&h).0;
    let notes = h.state().engine.session_arc();
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run_steps(3);
    assert!(h.query_by_label_contains("Piano from").is_none(), "the chord that opens the window closes it");
    assert_eq!(last_message(&h).0, before);
    assert!(std::sync::Arc::ptr_eq(&notes, &h.state().engine.session_arc()));
}

fn notes(h: &Harness<'_, SoundApp>) -> Vec<Note> {
    let app = h.state();
    match &app.engine.session().find_clip(app.midi.clip.unwrap()).unwrap().1.content {
        ClipContent::Midi { sequence } => sequence.notes.clone(),
        _ => panic!("not MIDI"),
    }
}

#[test]
fn step_input_writes_chords_and_rests_one_step_after_another() {
    let mut h = harness();
    let before = notes(&h);
    let start = {
        let app = h.state();
        app.engine.session().find_clip(app.midi.clip.unwrap()).unwrap().1.start
    };
    h.state_mut().run("studio.locate", json!({"at": start})).unwrap();
    h.state_mut().run("studio.roll", json!({"step_input": true, "step_length": "1/8"})).unwrap();
    let grid = h.get_by_label_contains("Notes of").rect();
    h.hover_at(grid.center());
    h.run_steps(3);
    let new = |h: &Harness<'_, SoundApp>| -> Vec<(i64, u8, i64)> {
        let mut new: Vec<_> = notes(h).iter().filter(|n| !before.contains(n)).map(|n| (n.start, n.pitch, n.length)).collect();
        new.sort_unstable();
        new
    };
    // A chord is written when its last key comes up.
    key(&mut h, Key::A, Key::A, "a", true);
    key(&mut h, Key::D, Key::D, "d", true);
    key(&mut h, Key::A, Key::A, "a", false);
    assert!(new(&h).is_empty());
    key(&mut h, Key::D, Key::D, "d", false);
    assert_eq!(new(&h), [(0, 60, 480), (0, 64, 480)]);
    // A rest, then a note from a MIDI keyboard.
    h.key_press(Key::ArrowRight);
    h.run_steps(2);
    let feed = std::sync::Arc::clone(h.state().midi_inputs.as_ref().unwrap().feed());
    let port = feed.ports().assign("Stage Piano");
    feed.receive(port, &[0x90, 67, 80]);
    feed.receive(port, &[0x80, 67, 0]);
    h.run_steps(3);
    assert_eq!(new(&h).last(), Some(&(960, 67, 480)));
    // Backspace takes it back and stands where it was.
    h.key_press(Key::Backspace);
    h.run_steps(2);
    assert_eq!(new(&h).len(), 2);
    key(&mut h, Key::S, Key::S, "s", true);
    key(&mut h, Key::S, Key::S, "s", false);
    assert_eq!(new(&h).last(), Some(&(960, 62, 480)));
}
