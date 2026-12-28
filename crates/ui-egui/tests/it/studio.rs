//! The Studio layout: the command that switches to it, its keys, its cycle strip, and what it shares with the engine.

use egui::{Key, Modifiers, PointerButton, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};
use soundcraft_ui_egui::studio::{LayoutStyle, Pane};
use soundcraft_ui_egui::{Services, SoundApp, UiState};

fn harness(layout: LayoutStyle) -> Harness<'static, SoundApp> {
    let mut app = SoundApp::new(soundcraft_engine::demo::demo_engine(), None, Services::default());
    app.ui.layout = layout;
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

fn run(h: &mut Harness<SoundApp>, id: &str, params: Value) -> Value {
    let r = h.state_mut().run(id, params).unwrap();
    h.run_steps(3);
    r
}

fn press(h: &mut Harness<SoundApp>, key: Key, mods: Modifiers) {
    h.key_press_modifiers(mods, key);
    h.run_steps(3);
}

fn shows(h: &Harness<SoundApp>, pane: &str) -> bool {
    h.state().ui.studio.shows(Pane::parse(pane).unwrap())
}

/// The cycle range, while cycle is on.
fn cycle(h: &Harness<SoundApp>) -> Option<(i64, i64)> {
    let e = &h.state().engine.session().edit;
    e.loop_playback.then_some((e.timeline_selection.start, e.timeline_selection.end))
}

#[test]
fn the_layout_command_switches_and_the_choice_is_saved() {
    let mut h = harness(LayoutStyle::Classic);
    assert!(h.query_by_label("Metronome").is_none(), "the Edit window has no Studio control bar");
    run(&mut h, "ui.layout", json!({"layout": "studio"}));
    assert!(h.query_by_label("Metronome").is_some());
    run(&mut h, "studio.toggle_pane", json!({"pane": "library", "value": true}));
    let saved = serde_json::to_value(&h.state().ui).unwrap();
    let back: UiState = serde_json::from_value(saved).unwrap();
    assert_eq!(back.layout, LayoutStyle::Studio);
    assert!(back.studio.library);
    run(&mut h, "ui.layout", json!({"layout": "classic"}));
    let classic: UiState = serde_json::from_value(serde_json::to_value(&h.state().ui).unwrap()).unwrap();
    assert_eq!(classic.layout, LayoutStyle::Classic);
    assert!(h.state_mut().run("ui.layout", json!({"layout": "sideways"})).is_err());
}

#[test]
fn a_drag_in_the_cycle_strip_sets_the_range_playback_goes_round_and_a_click_turns_it_off() {
    let mut h = harness(LayoutStyle::Studio);
    let selected = h.state().engine.session().edit.selection;
    let strip = h.get_by_label("Cycle: no range").rect();
    let drag = |h: &mut Harness<SoundApp>, from: f32, to: f32| {
        let y = strip.center().y;
        h.drag_at(pos2(from, y));
        h.run_steps(2);
        for x in [from + (to - from) * 0.5, to] {
            h.hover_at(pos2(x, y));
            h.run_steps(2);
        }
        h.drop_at(pos2(to, y));
        h.run_steps(3);
    };
    drag(&mut h, strip.min.x + 100.0, strip.min.x + 300.0);
    let first = cycle(&h).expect("dragging out a range turns cycle on");
    assert!(first.1 > first.0);
    assert_eq!(h.state().engine.session().edit.selection, selected, "what is selected on the tracks stays");
    // From its middle, the range moves as a whole.
    drag(&mut h, strip.min.x + 200.0, strip.min.x + 400.0);
    let moved = cycle(&h).unwrap();
    assert!(moved.0 > first.0);
    assert_eq!(moved.1 - moved.0, first.1 - first.0);
    // From its end, only that moves.
    drag(&mut h, strip.min.x + 498.0, strip.min.x + 600.0);
    let longer = cycle(&h).unwrap();
    assert_eq!(longer.0, moved.0);
    assert!(longer.1 > moved.1);
    let at = pos2(strip.min.x + 400.0, strip.center().y);
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(2);
    assert_eq!(cycle(&h), None);
}

#[test]
fn studio_keys_run_only_there_and_leave_text_alone() {
    let mut h = harness(LayoutStyle::Studio);
    press(&mut h, Key::X, Modifiers::NONE);
    assert!(shows(&h, "mixer"));
    // The panes that share an area replace each other, and the editors are the MIDI editor.
    press(&mut h, Key::P, Modifiers::NONE);
    assert!(shows(&h, "editors") && !shows(&h, "mixer") && h.state().ui.show_midi_editor);
    press(&mut h, Key::P, Modifiers::NONE);
    assert!(!shows(&h, "editors") && !h.state().ui.show_midi_editor);
    press(&mut h, Key::C, Modifiers::NONE);
    assert!(cycle(&h).is_some());
    press(&mut h, Key::D, Modifiers::NONE);
    assert!(shows(&h, "list_editors"));
    // Typed into a note, the same key is text.
    run(&mut h, "studio.toggle_pane", json!({"pane": "notes", "value": true}));
    h.get_by_label("Track notes").focus();
    h.run_steps(2);
    press(&mut h, Key::X, Modifiers::NONE);
    assert!(!shows(&h, "mixer"));

    let mut h = harness(LayoutStyle::Classic);
    press(&mut h, Key::X, Modifiers::NONE);
    press(&mut h, Key::C, Modifiers::NONE);
    assert!(!shows(&h, "mixer"));
    assert_eq!(cycle(&h), None);
}

/// A row with a typo would do nothing, or say so only when its key is pressed.
#[test]
fn every_studio_key_reads_and_names_a_command() {
    let mut seen = Vec::new();
    for (chord, id) in soundcraft_ui_egui::studio::keys::KEYS {
        let keys = soundcraft_ui_egui::shortcuts::parse(chord);
        assert!(keys.is_some() && !seen.contains(&keys), "{chord}");
        // Those take a modifier, or are missing, on an Italian keyboard.
        use egui::Key::{Backslash, Backtick, CloseBracket, OpenBracket, Slash};
        assert!(!matches!(keys, Some((_, OpenBracket | CloseBracket | Slash | Backslash | Backtick))), "{chord}");
        seen.push(keys);
        assert!(soundcraft_ui_egui::keymap::takes_keys(id), "{chord} runs {id}, which can be given other keys");
    }
}

#[test]
fn the_playhead_stays_while_regions_are_selected_and_a_split_goes_there() {
    let mut h = harness(LayoutStyle::Studio);
    let (track, clip) = {
        let s = h.state().engine.session();
        let t = s.track_by_name("Kick").unwrap();
        (t.id, t.clips()[0].clone())
    };
    let count = |h: &Harness<SoundApp>| h.state().engine.session().track(track).unwrap().clips().len();
    let before = count(&h);
    let at = clip.start + clip.length / 2;
    run(&mut h, "studio.locate", json!({"at": at}));
    run(&mut h, "edit.select", json!({"clips": [clip.id.0]}));
    assert_eq!(h.state().position(), at);
    press(&mut h, Key::T, Modifiers::COMMAND);
    assert_eq!(count(&h), before + 1);
    assert!(h.state().engine.session().track(track).unwrap().clips().iter().any(|c| c.start == at));
    press(&mut h, Key::Period, Modifiers::NONE);
    let next = h.state().position();
    assert!(next > at);
    press(&mut h, Key::Comma, Modifiers::NONE);
    assert!(h.state().position() < next);
}

/// Everything in the classic menus is somewhere in this layout's, and what the layout adds runs something.
#[test]
fn the_menus_lose_no_classic_item_and_their_own_items_run() {
    use soundcraft_ui_egui::menus::{self, MenuNode};
    fn leaves<'a>(nodes: &'a [MenuNode], out: &mut Vec<&'a str>) {
        for n in nodes {
            if n.children.is_empty() { out.push(&n.path) } else { leaves(&n.children, out) }
        }
    }
    let h = harness(LayoutStyle::Studio);
    let (classic, studio) = (menus::tree(), menus::tree_of(h.state()));
    let (mut want, mut got) = (Vec::new(), Vec::new());
    leaves(&classic, &mut want);
    leaves(&studio, &mut got);
    let lost: Vec<_> = want.iter().filter(|p| !got.contains(p)).collect();
    assert!(lost.is_empty(), "{lost:?}");
    let aliases = menus::ui_aliases();
    for own in got.iter().filter(|p| !want.contains(p)) {
        let id = menus::command_for_path(own, &aliases).unwrap_or_else(|| panic!("{own} runs nothing"));
        let known = soundcraft_engine::find_command(&id).is_some() || menus::UI_COMMANDS.iter().any(|c| c.0 == id);
        assert!(known, "{own} runs {id}");
    }
    let mut once = got.clone();
    once.sort_unstable();
    once.dedup();
    assert_eq!(once.len(), got.len(), "an item is in one place");
}
