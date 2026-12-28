//! The Studio piano roll: what its clicks and keys do to the notes, each as one undo step.

use egui::{Event, Key, Modifiers, PointerButton, Pos2, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};
use soundcraft_midi::Note;
use soundcraft_model::ClipContent;
use soundcraft_ui_egui::studio::LayoutStyle;
use soundcraft_ui_egui::{Services, SoundApp};

/// The Studio layout with the Keys track's MIDI region in the piano roll.
fn harness() -> Harness<'static, SoundApp> {
    let mut app = SoundApp::new(soundcraft_engine::demo::demo_engine(), None, Services::default());
    app.ui.layout = LayoutStyle::Studio;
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

fn notes(h: &Harness<'_, SoundApp>) -> Vec<Note> {
    let app = h.state();
    let (_, clip) = app.engine.session().find_clip(app.midi.clip.unwrap()).unwrap();
    match &clip.content {
        ClipContent::Midi { sequence } => sequence.notes.clone(),
        _ => panic!("not MIDI"),
    }
}

/// A point of the grid well above the demo's notes.
fn empty(h: &Harness<'_, SoundApp>) -> Pos2 {
    let grid = h.get_by_label_contains("Notes of").rect();
    pos2(grid.center().x, grid.min.y + 8.0)
}

fn button(h: &mut Harness<'_, SoundApp>, at: Pos2, pressed: bool, modifiers: Modifiers) {
    h.event(Event::ModifiersChanged(modifiers));
    h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers });
}

fn click(h: &mut Harness<'_, SoundApp>, at: Pos2, modifiers: Modifiers) {
    h.hover_at(at);
    // Long enough that this click and the one before are not a double click.
    h.run_steps(8);
    button(h, at, true, modifiers);
    h.run_steps(1);
    button(h, at, false, modifiers);
    h.run_steps(2);
    h.event(Event::ModifiersChanged(Modifiers::NONE));
}

/// Two taps, each pressed and released within one frame, as a quick trackpad tap arrives.
fn double_click(h: &mut Harness<'_, SoundApp>, at: Pos2) {
    h.hover_at(at);
    h.run_steps(8);
    for _ in 0..2 {
        for pressed in [true, false] {
            let tap = Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            h.input_mut().events.push(tap);
        }
        h.step();
    }
    h.run_steps(2);
}

fn press(h: &mut Harness<'_, SoundApp>, key: Key, modifiers: Modifiers) {
    h.key_press_modifiers(modifiers, key);
    h.run_steps(3);
}

fn roll(h: &mut Harness<'_, SoundApp>, params: Value) -> Value {
    let r = h.state_mut().run("studio.roll", params).unwrap();
    h.run_steps(3);
    r
}

fn undo(h: &mut Harness<'_, SoundApp>) {
    h.state_mut().run("edit.undo", json!({})).unwrap();
    h.run_steps(3);
}

#[test]
fn double_click_makes_a_note_and_removes_it_and_command_click_uses_the_pencil() {
    let mut h = harness();
    let before = notes(&h).len();
    let at = empty(&h);
    double_click(&mut h, at);
    assert_eq!(notes(&h).len(), before + 1);
    double_click(&mut h, at + vec2(1.0, 0.0));
    assert_eq!(notes(&h).len(), before);
    undo(&mut h);
    assert_eq!(notes(&h).len(), before + 1, "removing it was one step");
    undo(&mut h);
    click(&mut h, at, Modifiers::COMMAND);
    assert_eq!(notes(&h).len(), before + 1);
}

#[test]
fn the_arrows_select_and_option_and_delete_edit_the_selected_note() {
    let mut h = harness();
    let at = empty(&h);
    h.hover_at(at);
    h.run_steps(2);
    let before = notes(&h);
    press(&mut h, Key::ArrowRight, Modifiers::NONE);
    assert_eq!(h.state().midi.selected, vec![0]);
    press(&mut h, Key::ArrowRight, Modifiers::NONE);
    assert_eq!(h.state().midi.selected, vec![1]);
    let pitch = before[1].pitch;
    press(&mut h, Key::ArrowUp, Modifiers::ALT);
    assert_eq!(notes(&h)[h.state().midi.selected[0]].pitch, pitch + 1);
    press(&mut h, Key::ArrowDown, Modifiers::ALT | Modifiers::SHIFT);
    assert_eq!(notes(&h)[h.state().midi.selected[0]].pitch, pitch - 11);
    let start = notes(&h)[h.state().midi.selected[0]].start;
    press(&mut h, Key::ArrowRight, Modifiers::ALT);
    assert!(notes(&h)[h.state().midi.selected[0]].start > start);
    press(&mut h, Key::Delete, Modifiers::NONE);
    assert_eq!(notes(&h).len(), before.len() - 1);
    for _ in 0..4 {
        undo(&mut h);
    }
    assert_eq!(notes(&h), before, "each key was one step");
}

#[test]
fn t_opens_the_tools_a_letter_picks_one_and_escape_twice_returns_the_pointer() {
    let mut h = harness();
    let at = empty(&h);
    h.hover_at(at);
    h.run_steps(2);
    press(&mut h, Key::T, Modifiers::NONE);
    press(&mut h, Key::E, Modifiers::NONE);
    assert_eq!(roll(&mut h, json!({}))["tool"], "eraser");
    assert!(h.state().ui.studio.shows(soundcraft_ui_egui::studio::Pane::parse("editors").unwrap()), "E picked the tool, not the pane");
    press(&mut h, Key::Escape, Modifiers::NONE);
    press(&mut h, Key::Escape, Modifiers::NONE);
    assert_eq!(roll(&mut h, json!({}))["tool"], "pointer");
}

#[test]
fn copy_and_paste_act_on_the_notes_and_cut_takes_them() {
    let mut h = harness();
    let at = empty(&h);
    h.hover_at(at);
    h.run_steps(2);
    let before = notes(&h).len();
    press(&mut h, Key::ArrowRight, Modifiers::NONE);
    press(&mut h, Key::C, Modifiers::COMMAND);
    press(&mut h, Key::V, Modifiers::COMMAND);
    assert_eq!(notes(&h).len(), before + 1);
    press(&mut h, Key::D, Modifiers::COMMAND);
    assert_eq!(notes(&h).len(), before + 2);
    press(&mut h, Key::X, Modifiers::COMMAND);
    assert_eq!(notes(&h).len(), before + 1);
}

#[test]
fn the_scissors_cut_a_note_where_it_is_clicked_and_glue_joins_it_again() {
    let mut h = harness();
    let at = empty(&h);
    let before = notes(&h).len();
    // A long note, drawn with the pencil.
    h.hover_at(at);
    h.run_steps(8);
    button(&mut h, at, true, Modifiers::COMMAND);
    h.run_steps(1);
    h.hover_at(at + vec2(120.0, 0.0));
    h.run_steps(2);
    button(&mut h, at + vec2(120.0, 0.0), false, Modifiers::COMMAND);
    h.run_steps(3);
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    assert_eq!(notes(&h).len(), before + 1);
    roll(&mut h, json!({"tool": "scissors"}));
    click(&mut h, at + vec2(60.0, 0.0), Modifiers::NONE);
    assert_eq!(notes(&h).len(), before + 2);
    roll(&mut h, json!({"tool": "glue"}));
    click(&mut h, at + vec2(20.0, 0.0), Modifiers::NONE);
    assert_eq!(notes(&h).len(), before + 1);
}

#[test]
fn a_drag_in_the_sustain_lane_writes_the_pedal() {
    let mut h = harness();
    roll(&mut h, json!({"lane": "sustain", "lane_open": true}));
    let lane = h.get_by_label_contains("Controller lane:").rect();
    let pedal = |h: &Harness<'_, SoundApp>| {
        let app = h.state();
        let (_, clip) = app.engine.session().find_clip(app.midi.clip.unwrap()).unwrap();
        match &clip.content {
            ClipContent::Midi { sequence } => sequence.ctrls.iter().filter(|e| e.kind == soundcraft_midi::CtrlKind::Cc(64)).count(),
            _ => 0,
        }
    };
    assert_eq!(pedal(&h), 0);
    let from = pos2(lane.min.x + 100.0, lane.min.y + 10.0);
    h.drag_at(from);
    h.run_steps(2);
    h.hover_at(from + vec2(80.0, 0.0));
    h.run_steps(2);
    h.drop_at(from + vec2(80.0, 0.0));
    h.run_steps(3);
    assert!(pedal(&h) > 0);
    undo(&mut h);
    assert_eq!(pedal(&h), 0, "the drag was one step");
}

#[test]
fn double_clicking_a_region_in_the_tracks_opens_its_notes() {
    let mut h = harness();
    h.state_mut().run("studio.toggle_pane", json!({"pane": "editors", "value": false})).unwrap();
    h.run_steps(3);
    let at = {
        let app = h.state();
        let s = app.engine.session();
        let track = s.track_by_name("Keys").unwrap();
        let clip = &track.clips()[0];
        let timeline = soundcraft_ui_egui::edit_window::rect(app.edit_layout.timeline);
        let row = app.edit_layout.rows.iter().find(|(id, _)| *id == track.id.0).unwrap().1;
        let from = soundcraft_ui_egui::edit_window::x_of(s, timeline, clip.start).max(timeline.min.x);
        let to = soundcraft_ui_egui::edit_window::x_of(s, timeline, clip.end()).min(timeline.max.x);
        // Below the region's name strip.
        pos2((from + to) * 0.5, row[1] + track.height.points() * 0.6)
    };
    double_click(&mut h, at);
    assert!(h.query_by_label_contains("Notes of").is_some());
}

#[test]
fn an_audio_region_shows_its_own_tab() {
    let mut h = harness();
    let id = h.state().engine.session().track_by_name("Bass").unwrap().clips()[0].id.0;
    h.state_mut().run("edit.select", json!({"clips": [id]})).unwrap();
    h.run_steps(3);
    assert_eq!(roll(&mut h, json!({}))["tab"], "audio_track");
    assert!(h.query_by_label_contains("Waveform of Bass").is_some());
}

/// Drag with the button from `from` over `via`.
fn drag(h: &mut Harness<'_, SoundApp>, from: Pos2, via: &[Pos2]) {
    h.hover_at(from);
    h.run_steps(8);
    button(h, from, true, Modifiers::NONE);
    h.run_steps(1);
    for p in via {
        h.hover_at(*p);
        h.run_steps(2);
    }
    button(h, *via.last().unwrap_or(&from), false, Modifiers::NONE);
    h.run_steps(3);
}

fn muted(h: &Harness<'_, SoundApp>) -> usize {
    notes(h).iter().filter(|n| soundcraft_midi::is_muted(n)).count()
}

#[test]
fn m_mutes_the_chosen_notes_and_the_mute_tool_the_one_it_clicks() {
    let mut h = harness();
    let at = empty(&h);
    h.hover_at(at);
    h.run_steps(2);
    press(&mut h, Key::A, Modifiers::COMMAND);
    press(&mut h, Key::M, Modifiers::NONE);
    assert_eq!(muted(&h), notes(&h).len());
    undo(&mut h);
    assert_eq!(muted(&h), 0, "one step");
    double_click(&mut h, at);
    let made = notes(&h).len();
    roll(&mut h, json!({"tool": "mute"}));
    click(&mut h, at, Modifiers::NONE);
    assert_eq!((muted(&h), notes(&h).len()), (1, made));
    click(&mut h, at, Modifiers::NONE);
    assert_eq!(muted(&h), 0);
}

#[test]
fn the_brush_paints_a_note_in_each_grid_step_it_crosses_in_one_undo_step() {
    let mut h = harness();
    let before = notes(&h);
    roll(&mut h, json!({"tool": "brush", "quantize_grid": "1/16"}));
    let at = empty(&h);
    let quarter = roll(&mut h, json!({}))["zoom_x"].as_f64().unwrap() as f32;
    drag(&mut h, at, &[at + vec2(quarter, 0.0)]);
    let now = notes(&h);
    let new: Vec<&Note> = now.iter().filter(|n| !before.contains(n)).collect();
    assert!((4..=5).contains(&new.len()), "{}", new.len());
    assert!(new.windows(2).all(|w| w[1].start - w[0].start == w[0].length && w[0].pitch == w[1].pitch));
    // Painting over them again adds none.
    drag(&mut h, at, &[at + vec2(quarter, 0.0)]);
    assert_eq!(notes(&h).len(), now.len());
    undo(&mut h);
    assert_eq!(notes(&h), before);
}

#[test]
fn a_time_range_chooses_what_sounds_in_it_and_delete_empties_it() {
    let mut h = harness();
    roll(&mut h, json!({"tool": "time_range", "snap": "beat"}));
    let grid = h.get_by_label_contains("Notes of").rect();
    let quarter = roll(&mut h, json!({}))["zoom_x"].as_f64().unwrap() as f32;
    let from = pos2(grid.min.x + 10.0, grid.min.y + 8.0);
    drag(&mut h, from, &[from + vec2(quarter * 4.0, 0.0)]);
    let before = notes(&h);
    let chosen = h.state().midi.selected.clone();
    assert!(!chosen.is_empty() && chosen.len() < before.len());
    press(&mut h, Key::Delete, Modifiers::NONE);
    assert!(notes(&h).len() < before.len());
    undo(&mut h);
    assert_eq!(notes(&h), before);
}

#[test]
fn a_key_of_the_keyboard_chooses_every_note_of_its_pitch() {
    let mut h = harness();
    let wanted = notes(&h)[0].pitch;
    h.get_by_label_contains("Keyboard, ").focus();
    h.run_steps(2);
    // The keyboard starts at middle C.
    for _ in 0..wanted.abs_diff(60) {
        press(&mut h, if wanted > 60 { Key::ArrowUp } else { Key::ArrowDown }, Modifiers::NONE);
    }
    press(&mut h, Key::Enter, Modifiers::NONE);
    let all = notes(&h);
    let same: Vec<usize> = (0..all.len()).filter(|&i| all[i].pitch == wanted).collect();
    assert_eq!(h.state().midi.selected, same);
}

/// The edited region and a copy of it on another track, both selected. Returns the copy.
fn with_another_region(h: &mut Harness<'_, SoundApp>) -> u64 {
    let app = h.state_mut();
    let main = app.midi.clip.unwrap().0;
    let track = app.run("studio.new_track", json!({"kind": "instrument"})).unwrap();
    let _ = track;
    let id = app.engine.session().edit.selected_tracks[0].0;
    let other = app.run("midi.new_clip", json!({"track": id})).unwrap()["clip"].as_u64().unwrap();
    app.run("midi.note_add", json!({"clip": other, "pitch": 100, "start_ticks": 0, "length_ticks": 240})).unwrap();
    app.run("edit.select", json!({"clips": [main, other]})).unwrap();
    h.run_steps(4);
    other
}

fn notes_of(h: &Harness<'_, SoundApp>, clip: u64) -> Vec<Note> {
    match &h.state().engine.session().find_clip(soundcraft_model::ClipId(clip)).unwrap().1.content {
        ClipContent::Midi { sequence } => sequence.notes.clone(),
        _ => panic!("not MIDI"),
    }
}

#[test]
fn select_all_and_transpose_edit_every_selected_region_in_one_undo_step() {
    let mut h = harness();
    let other = with_another_region(&mut h);
    let main = h.state().midi.clip.unwrap().0;
    let before = (notes_of(&h, main), notes_of(&h, other));
    let at = empty(&h);
    h.hover_at(at);
    h.run_steps(2);
    press(&mut h, Key::A, Modifiers::COMMAND);
    press(&mut h, Key::ArrowUp, Modifiers::ALT);
    assert_eq!(notes_of(&h, other)[0].pitch, 101);
    assert_eq!(notes_of(&h, main)[0].pitch, before.0[0].pitch + 1);
    undo(&mut h);
    assert_eq!((notes_of(&h, main), notes_of(&h, other)), before);
    // Dimmed regions are only looked at.
    roll(&mut h, json!({"others": "ghost"}));
    press(&mut h, Key::A, Modifiers::COMMAND);
    press(&mut h, Key::ArrowUp, Modifiers::ALT);
    assert_eq!(notes_of(&h, other), before.1);
}

#[test]
fn the_drum_view_shows_the_instruments_sounds_and_the_pitches_with_notes() {
    let mut h = harness();
    let track = h.state().engine.session().track_by_name("Keys").unwrap().id.0;
    h.state_mut().run("mix.instrument", json!({"track": track, "plugin": "drum_synth"})).unwrap();
    roll(&mut h, json!({"drum_view": true, "tool": "pencil"}));
    h.get_by_label_contains("Keyboard, ").focus();
    h.run_steps(2);
    let named = |h: &Harness<'_, SoundApp>| h.query_by_label_contains("Keyboard, Bass Drum 1").is_some();
    for _ in 0..60 {
        if !named(&h) {
            press(&mut h, Key::ArrowDown, Modifiers::NONE);
        }
    }
    assert!(named(&h), "the rows go down to the kick");
    // The top row is the highest pitch with a sound or a note, not the top of the MIDI range.
    let top = notes(&h).iter().map(|n| n.pitch).max().unwrap().max(59);
    let grid = h.get_by_label_contains("Notes of").rect();
    h.state_mut().run("studio.roll", json!({"zoom_y": 7.0})).unwrap();
    h.run_steps(3);
    let before = notes(&h);
    click(&mut h, pos2(grid.max.x - 30.0, grid.min.y + 3.0), Modifiers::NONE);
    let new = notes(&h).into_iter().find(|n| !before.contains(n)).unwrap();
    assert!(new.pitch <= top, "{} {top}", new.pitch);
}

/// A new note of a quarter, and where it is drawn.
fn long_note(h: &mut Harness<'_, SoundApp>) -> (Note, egui::Rect) {
    let at = empty(h);
    let quarter = roll(h, json!({"tool": "pencil", "snap": "ticks"}))["zoom_x"].as_f64().unwrap() as f32;
    let before = notes(h);
    drag(h, at, &[at + vec2(quarter * 0.9, 0.0)]);
    roll(h, json!({"tool": "pointer"}));
    let note = notes(h).into_iter().find(|n| !before.contains(n)).unwrap();
    // The first place where the pointer would resize is its left edge.
    let mut left = at.x - quarter;
    loop {
        h.hover_at(pos2(left, at.y));
        h.run_steps(1);
        if h.output().platform_output.cursor_icon == egui::CursorIcon::ResizeHorizontal {
            break;
        }
        left += 1.0;
        assert!(left < at.x + quarter, "the note has a left edge");
    }
    let width = quarter * note.length as f32 / 960.0;
    (note, egui::Rect::from_min_size(pos2(left, at.y - 2.0), vec2(width, 4.0)))
}

#[test]
fn a_notes_left_edge_moves_its_start_and_keeps_its_end() {
    let mut h = harness();
    let (note, r) = long_note(&mut h);
    let from = pos2(r.min.x + 1.0, r.center().y);
    drag(&mut h, from, &[from + vec2(r.width() * 0.5, 0.0)]);
    let now = notes(&h).into_iter().find(|n| n.pitch == note.pitch).unwrap();
    assert!(now.start > note.start && now.start + now.length == note.start + note.length, "{note:?} {now:?}");
    undo(&mut h);
    assert!(notes(&h).contains(&note), "one step");
}

#[test]
fn control_and_command_drag_a_notes_velocity_and_its_menu_opens_its_values() {
    let mut h = harness();
    let (note, r) = long_note(&mut h);
    let mac = Modifiers { ctrl: true, mac_cmd: true, command: true, ..Modifiers::NONE };
    let from = r.center();
    h.hover_at(from);
    h.run_steps(8);
    button(&mut h, from, true, mac);
    h.run_steps(1);
    h.hover_at(from + vec2(0.0, 20.0));
    h.run_steps(2);
    button(&mut h, from + vec2(0.0, 20.0), false, mac);
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(3);
    let now = notes(&h).into_iter().find(|n| n.pitch == note.pitch).unwrap();
    assert!(now.velocity < note.velocity && (now.start, now.length) == (note.start, note.length));
    h.hover_at(from);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: from, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(2);
    }
    h.get_by_label_contains("Note Properties…").click();
    h.run_steps(3);
    assert!(h.query_all_by_label("Length (ticks)").count() > 0);
}
