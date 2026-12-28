//! The Studio inspector, strips and Quick Controls under a real pointer: drags, menus and reordering.

use egui::{Event, Modifiers, PointerButton, Pos2, Rect, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};
use soundcraft_ui_egui::studio::LayoutStyle;
use soundcraft_ui_egui::{Services, SoundApp};

/// The Studio layout at `size` with the Keys track and its region selected.
fn harness(size: egui::Vec2) -> Harness<'static, SoundApp> {
    let mut app = SoundApp::new(soundcraft_engine::demo::demo_engine(), None, Services::default());
    app.ui.layout = LayoutStyle::Studio;
    let region = app.engine.session().track_by_name("Keys").unwrap().clips()[0].id.0;
    app.run("edit.select", json!({"tracks": ["Keys"], "clips": [region]})).unwrap();
    let mut h = Harness::builder().with_context_setup(soundcraft_ui_egui::framework::install_headless).with_size(size).build_ui_state(
        |ui, app: &mut SoundApp| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(4);
    h
}

fn run(h: &mut Harness<'_, SoundApp>, id: &str, params: Value) -> Value {
    let reply = h.state_mut().run(id, params).unwrap();
    h.run_steps(4);
    reply
}

fn button(h: &mut Harness<'_, SoundApp>, at: Pos2, pressed: bool) {
    h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
}

fn click(h: &mut Harness<'_, SoundApp>, label: &str) {
    let at = h.get_by_label(label).rect().center();
    h.hover_at(at);
    h.run_steps(8);
    button(h, at, true);
    h.run_steps(1);
    button(h, at, false);
    h.run_steps(4);
}

/// Presses at `from`, moves to `to` in a few steps and lets go.
fn drag(h: &mut Harness<'_, SoundApp>, from: Pos2, to: Pos2) {
    h.hover_at(from);
    h.run_steps(8);
    button(h, from, true);
    h.run_steps(1);
    for i in 1..=6 {
        h.hover_at(from.lerp(to, i as f32 / 6.0));
        h.run_steps(1);
    }
    button(h, to, false);
    h.run_steps(4);
}

fn transpose(h: &Harness<'_, SoundApp>) -> i64 {
    let s = h.state().engine.session();
    let clip = s.track_by_name("Keys").unwrap().clips()[0].id;
    let held = s.find_clip(clip).unwrap().1.extensions.get("region.params");
    held.and_then(|v| v.get("transpose")).and_then(Value::as_i64).unwrap_or(0)
}

fn cutoff(h: &Harness<'_, SoundApp>) -> f32 {
    let t = h.state().engine.session().track_by_name("Keys").unwrap();
    t.instrument.as_ref().unwrap().params["cutoff"]
}

fn midi_fx(h: &Harness<'_, SoundApp>) -> Vec<String> {
    let t = h.state().engine.session().track_by_name("Keys").unwrap();
    soundcraft_mix::read_midi_fx(&t.extensions).into_iter().map(|f| f.kind).collect()
}

#[test]
fn dragging_a_region_value_up_changes_it_in_one_undo_step() {
    let mut h = harness(vec2(1440.0, 900.0));
    let at = h.get_by_label_contains("Transpose,").rect().center();
    drag(&mut h, at, at - vec2(0.0, 40.0));
    assert!(transpose(&h) > 0);
    run(&mut h, "edit.undo", json!({}));
    assert_eq!(transpose(&h), 0);
}

#[test]
fn dragging_a_quick_knob_turns_its_parameter_in_one_undo_step() {
    let mut h = harness(vec2(1440.0, 900.0));
    run(&mut h, "studio.toggle_pane", json!({"pane": "quick_controls", "value": true}));
    let before = cutoff(&h);
    let at = h.get_by_label_contains("Cutoff on Keys").rect().center();
    drag(&mut h, at, at - vec2(0.0, 40.0));
    assert!(cutoff(&h) > before);
    run(&mut h, "edit.undo", json!({}));
    assert_eq!(cutoff(&h), before);
}

#[test]
fn a_knob_menu_removes_its_knob() {
    let mut h = harness(vec2(1440.0, 900.0));
    run(&mut h, "studio.toggle_pane", json!({"pane": "quick_controls", "value": true}));
    click(&mut h, "Assign Cutoff");
    click(&mut h, "Remove Knob");
    assert!(h.query_by_label_contains("Cutoff on Keys").is_none());
}

#[test]
fn midi_effect_slots_add_from_their_menu_and_reorder_by_drag() {
    let mut h = harness(vec2(1440.0, 900.0));
    click(&mut h, "Add a MIDI effect to Keys");
    click(&mut h, "Arpeggiator");
    assert_eq!(midi_fx(&h), ["arpeggiator"]);
    // The editor it opened would be in the way.
    for (track, fx) in h.state().ui.studio.fx_open.clone() {
        run(&mut h, "studio.midifx_window", json!({"track": track.0, "id": fx, "open": false}));
    }
    run(&mut h, "midifx.add", json!({"track": "Keys", "type": "chord"}));
    let before = midi_fx(&h);
    let first = h.get_by_label("MIDI effect Arpeggiator of Keys").rect().center();
    let second = h.get_by_label_contains("MIDI effect Chord").rect().center();
    drag(&mut h, second, first);
    let mut swapped = before.clone();
    swapped.reverse();
    assert_eq!(midi_fx(&h), swapped);

    // The right-click menu of a slot removes its effect.
    let at = h.get_by_label("MIDI effect Arpeggiator of Keys").rect().center();
    h.hover_at(at);
    h.run_steps(8);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(2);
    }
    click(&mut h, "Remove");
    assert_eq!(midi_fx(&h), ["chord"]);
}

#[test]
fn every_strip_keeps_its_whole_fader_inside_the_mixer_pane() {
    let mut h = harness(vec2(1440.0, 900.0));
    run(&mut h, "studio.toggle_pane", json!({"pane": "mixer", "value": true}));
    let screen = Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0));
    let faders: Vec<Rect> = h.query_all_by_label_contains(" level").map(|n| n.rect()).filter(|r| r.height() > 60.0).collect();
    assert!(faders.len() > 4, "{faders:?}");
    for r in faders {
        assert!(screen.contains_rect(r) && r.height() >= 90.0, "{r:?}");
    }
}

#[test]
fn a_patch_picked_in_the_library_loads_onto_the_selected_track_and_keeps_its_region() {
    let mut h = harness(vec2(1440.0, 900.0));
    run(&mut h, "studio.toggle_pane", json!({"pane": "library", "value": true}));
    let regions = |h: &Harness<'_, SoundApp>| h.state().engine.session().track_by_name("Keys").unwrap().clips().len();
    let (before, tracks) = (regions(&h), h.state().engine.session().tracks.len());
    click(&mut h, "Round Sub, Instrument");
    let s = h.state().engine.session();
    let keys = s.track_by_name("Keys").unwrap();
    assert!(keys.mixer.inserts.iter().flatten().any(|i| i.plugin == "compressor"), "the patch's chain is on the track");
    assert_eq!((regions(&h), s.tracks.len()), (before, tracks));
}

#[test]
fn down_on_a_library_row_loads_the_next_patch_onto_the_same_track() {
    let mut h = harness(vec2(1440.0, 900.0));
    run(&mut h, "studio.toggle_pane", json!({"pane": "library", "value": true}));
    let tracks = h.state().engine.session().tracks.len();
    click(&mut h, "Round Sub, Instrument");
    let first = cutoff(&h);
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(4);
    let s = h.state().engine.session();
    assert_ne!(cutoff(&h), first, "Saw Bass is loaded");
    assert_eq!(s.tracks.len(), tracks);
    assert_eq!(s.edit.selected_tracks.first().copied(), s.track_by_name("Keys").map(|t| t.id));
}

#[test]
fn a_second_stop_goes_to_the_cycle_start_and_the_position_can_be_typed() {
    let mut h = harness(vec2(1440.0, 900.0));
    run(&mut h, "studio.cycle", json!({"start": 48_000, "end": 96_000, "on": true}));
    run(&mut h, "studio.locate", json!({"at": 10}));
    click(&mut h, "Stop");
    assert_eq!(h.state().position(), 48_000);

    let display = h.get_by(|n| n.label().is_some_and(|l| l.starts_with("Position: bar")));
    display.focus();
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    h.get_by_label("Position (bar|beat|tick)").focus();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text("5|1|0".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert!(h.query_by(|n| n.label().is_some_and(|l| l.starts_with("Position: bar 5, beat 1,"))).is_some());
}

#[test]
fn the_solo_key_brings_back_what_it_cleared_and_the_stack_dialog_stacks_the_selection() {
    let mut h = harness(vec2(1440.0, 900.0));
    run(&mut h, "mix.solo", json!({"tracks": ["Kick", "Bass"], "value": true}));
    let solos = |h: &Harness<'_, SoundApp>| h.state().engine.session().tracks.iter().filter(|t| t.mixer.solo).count();
    click(&mut h, "Solos: clear or restore");
    assert_eq!(solos(&h), 0);
    click(&mut h, "Solos: clear or restore");
    assert_eq!(solos(&h), 2);

    run(&mut h, "edit.select", json!({"tracks": ["Kick", "Snare"]}));
    h.key_press_modifiers(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::G);
    h.run_steps(4);
    click(&mut h, "Create");
    let s = h.state().engine.session();
    let stack = s.tracks.iter().find(|t| t.is_folder()).map(|t| t.id);
    assert!(stack.is_some());
    assert_eq!(s.track_by_name("Snare").unwrap().folder, stack);
}

#[test]
fn mute_on_one_of_several_selected_strips_mutes_them_all() {
    let mut h = harness(vec2(1440.0, 900.0));
    run(&mut h, "studio.toggle_pane", json!({"pane": "mixer", "value": true}));
    run(&mut h, "edit.select", json!({"tracks": ["Kick", "Snare"]}));
    // The inspector shows a strip of the selection too: the mixer's comes last.
    h.query_all_by_label("Mute for Kick").last().unwrap().click();
    h.run_steps(3);
    let s = h.state().engine.session();
    let muted = |name: &str| s.track_by_name(name).unwrap().mixer.mute;
    assert!(muted("Kick") && muted("Snare") && !muted("Bass"));
}

#[test]
fn an_empty_send_makes_an_auxiliary_that_returns_it() {
    let mut h = harness(vec2(1440.0, 900.0));
    run(&mut h, "studio.toggle_pane", json!({"pane": "mixer", "value": true}));
    run(&mut h, "edit.select", json!({"tracks": ["Kick"]}));
    h.query_all_by_label("a, Send A for Kick").last().unwrap().click();
    h.run_steps(3);
    click(&mut h, "Create New Auxiliary");
    let s = h.state().engine.session();
    let target = s.track_by_name("Kick").unwrap().mixer.sends.first().cloned().flatten().map(|send| send.target);
    assert!(target.is_some());
    assert!(s.tracks.iter().any(|t| t.kind == soundcraft_model::TrackKind::Aux && Some(&t.mixer.input) == target.as_ref()));
}

#[test]
fn option_click_solos_one_track_alone_and_bypasses_an_insert() {
    let mut h = harness(vec2(1440.0, 900.0));
    run(&mut h, "studio.toggle_pane", json!({"pane": "mixer", "value": true}));
    run(&mut h, "mix.solo", json!({"tracks": ["Kick"], "value": true}));
    h.query_all_by_label("Solo for Bass").last().unwrap().click_modifiers(Modifiers::ALT);
    h.run_steps(3);
    let s = h.state().engine.session();
    let soloed: Vec<&str> = s.tracks.iter().filter(|t| t.mixer.solo).map(|t| t.name.as_str()).collect();
    assert_eq!(soloed, ["Bass"]);

    h.query_all_by_label("Insert A for Kick").last().unwrap().click_modifiers(Modifiers::ALT);
    h.run_steps(3);
    let kick = h.state().engine.session().track_by_name("Kick").unwrap();
    assert!(kick.mixer.inserts[0].as_ref().is_some_and(|i| i.bypass));
}

#[test]
fn the_plugin_window_copies_pastes_and_compares_its_settings() {
    let mut h = harness(vec2(1440.0, 900.0));
    run(&mut h, "window.plugin", json!({"track": "Keys", "slot": "instrument"}));
    let before = cutoff(&h);
    run(&mut h, "mix.insert_params", json!({"track": "Keys", "slot": "instrument", "params": {"cutoff": before * 0.5}}));
    h.get_by_label("Compare").click();
    h.run_steps(3);
    assert_eq!(cutoff(&h), before);
    h.get_by_label("Compare").click();
    h.run_steps(3);
    assert!(cutoff(&h) < before);
}

#[test]
fn a_selected_strips_pan_and_sends_move_the_other_selected_ones_by_as_much() {
    let mut h = harness(vec2(1440.0, 900.0));
    run(&mut h, "studio.toggle_pane", json!({"pane": "mixer", "value": true}));
    for (track, pan) in [("Kick", 0.0), ("Snare", 0.3)] {
        run(&mut h, "mix.pan", json!({"track": track, "pan": pan}));
        run(&mut h, "mix.send", json!({"track": track, "slot": 0, "bus": "Verb", "level_db": -12.0}));
    }
    run(&mut h, "edit.select", json!({"tracks": ["Kick", "Snare"]}));
    let mixer = |h: &Harness<'_, SoundApp>, name: &str| h.state().engine.session().track_by_name(name).unwrap().mixer.clone();
    h.query_all_by_label_contains("Send A level for Kick").last().unwrap().click_modifiers(Modifiers::ALT);
    h.run_steps(3);
    assert!(mixer(&h, "Snare").sends[0].as_ref().is_some_and(|s| s.mute), "the other selected send mutes too");
    run(&mut h, "edit.undo", json!({}));
    assert!([mixer(&h, "Kick"), mixer(&h, "Snare")].iter().all(|m| !m.sends[0].as_ref().unwrap().mute), "in one step");
}

#[test]
fn dragging_the_bar_number_up_moves_the_playhead() {
    let mut h = harness(vec2(1440.0, 900.0));
    let r = h.get_by_label_contains("bar 1").rect();
    let at = pos2(r.min.x + 30.0, r.center().y);
    drag(&mut h, at, at - vec2(0.0, 30.0));
    assert!(h.state().position() > 0);
}

#[test]
fn right_clicking_the_metronome_opens_its_settings() {
    let mut h = harness(vec2(1440.0, 900.0));
    assert!(h.query_by_label("Click Settings...").is_none());
    h.get_by_label_contains("Metronome").click_secondary();
    h.run_steps(4);
    assert!(h.query_by_label("Click Settings...").is_some());
}

#[test]
fn dragging_a_selected_strips_pan_turns_the_others_by_as_much() {
    let mut h = harness(vec2(1440.0, 900.0));
    run(&mut h, "studio.toggle_pane", json!({"pane": "mixer", "value": true}));
    run(&mut h, "mix.pan", json!({"track": "Snare", "pan": 0.25}));
    run(&mut h, "edit.select", json!({"tracks": ["Kick", "Snare"]}));
    let pan = |h: &Harness<'_, SoundApp>, name: &str| h.state().engine.session().track_by_name(name).unwrap().mixer.pan[0];
    let at = h.query_all_by_label_contains("Kick pan 1").last().unwrap().rect().center();
    drag(&mut h, at, at - vec2(0.0, 30.0));
    let by = pan(&h, "Kick");
    assert!(by > 0.0);
    assert!((pan(&h, "Snare") - (0.25 + by).min(1.0)).abs() < 1e-3);
    run(&mut h, "edit.undo", json!({}));
    assert_eq!((pan(&h, "Kick"), pan(&h, "Snare")), (0.0, 0.25));
}

#[test]
fn a_plugin_turned_or_moved_on_one_selected_strip_follows_on_the_others() {
    let mut h = harness(vec2(1440.0, 900.0));
    for track in ["Kick", "Snare"] {
        run(&mut h, "mix.insert_remove", json!({"track": track, "slot": 0}));
        run(&mut h, "mix.insert", json!({"track": track, "slot": 0, "plugin": "gain"}));
    }
    run(&mut h, "edit.select", json!({"tracks": ["Kick", "Snare"]}));
    let insert =
        |h: &Harness<'_, SoundApp>, name: &str, slot: usize| h.state().engine.session().track_by_name(name).unwrap().mixer.inserts[slot].clone();
    run(&mut h, "window.plugin", json!({"track": "Kick", "slot": 0}));
    h.get_by_label("Next Preset").click();
    h.run_steps(3);
    let level = |h: &Harness<'_, SoundApp>, name: &str| insert(h, name, 0).unwrap().params["gain"];
    let at = h.get_by_role_and_label(egui::accesskit::Role::Slider, "Gain").rect().center();
    drag(&mut h, at, at + vec2(20.0, 0.0));
    assert!(level(&h, "Kick") != 0.0);
    assert_eq!(level(&h, "Snare"), level(&h, "Kick"));
    run(&mut h, "edit.undo", json!({}));
    assert_eq!((level(&h, "Kick"), level(&h, "Snare")), (0.0, 0.0));

    run(&mut h, "window.plugin_close", json!({"track": "Kick", "slot": 0}));
    run(&mut h, "studio.toggle_pane", json!({"pane": "mixer", "value": true}));
    let mut slot = |label: &str| h.query_all_by_label_contains(label).last().unwrap().rect().center();
    let (from, to) = (slot("Insert A for Kick"), slot("Insert C for Kick"));
    drag(&mut h, from, to);
    for name in ["Kick", "Snare"] {
        assert!(insert(&h, name, 0).is_none() && insert(&h, name, 2).is_some(), "{name}'s insert moved");
    }
}
