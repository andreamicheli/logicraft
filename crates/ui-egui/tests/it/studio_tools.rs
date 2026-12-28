//! The Solo and Automation Select tools, with a pointer.

use egui::{Event, Key, Modifiers, PointerButton, Pos2, pos2, vec2};
use egui_kittest::Harness;
use serde_json::{Value, json};
use soundcraft_model::{AutoParam, TrackId};
use soundcraft_ui_egui::edit_window::{rect, x_of};
use soundcraft_ui_egui::studio::{ArrangeTool, LayoutStyle};
use soundcraft_ui_egui::{Services, SoundApp};

type H = Harness<'static, SoundApp>;

fn run(h: &mut H, id: &str, params: Value) {
    h.state_mut().run(id, params).unwrap_or_else(|e| panic!("{id}: {e}"));
    h.run_steps(3);
}

/// The demo song with the Kick's volume line shown, four points on it.
fn set_up() -> (H, TrackId) {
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
    let kick = h.state().engine.session().track_by_name("Kick").unwrap().id;
    let rate = h.state().engine.session().sample_rate.as_f64() as i64;
    run(&mut h, "edit.mode", json!({"mode": "slip"}));
    run(&mut h, "track.height", json!({"tracks": [kick.0], "height": 120}));
    run(&mut h, "view.zoom_set", json!({"samples_per_px": rate as f64 / 150.0}));
    for (i, db) in [(1, -6.0), (2, -12.0), (3, -6.0), (4, -12.0)] {
        run(&mut h, "automation.set_point", json!({"track": kick.0, "param": "volume", "at": i * rate, "value": db}));
    }
    run(&mut h, "edit.select", json!({"tracks": [kick.0], "clips": []}));
    run(&mut h, "studio.automation_view", json!({"value": true}));
    (h, kick)
}

fn points(h: &H, track: TrackId) -> Vec<(i64, f32)> {
    let s = h.state().engine.session();
    s.track(track).unwrap().lane(&AutoParam::Volume).unwrap().points.iter().map(|p| (p.at, p.value)).collect()
}

/// The point of the track's lane at `at`, `down` of the way from its top.
fn spot(h: &H, track: TrackId, at: i64, down: f32) -> Pos2 {
    let app = h.state();
    let tl = rect(app.edit_layout.timeline);
    let row = rect(app.edit_layout.rows.iter().find(|(id, _)| *id == track.0).unwrap().1);
    pos2(x_of(app.engine.session(), tl, at), row.min.y + row.height() * down)
}

fn button(h: &mut H, pos: Pos2, pressed: bool) {
    h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    h.run_steps(1);
}

fn drag(h: &mut H, from: Pos2, to: Pos2) {
    h.hover_at(from);
    h.run_steps(2);
    button(h, from, true);
    for k in [0.3, 0.7, 1.0] {
        h.hover_at(from + (to - from) * k);
        h.run_steps(1);
    }
    button(h, to, false);
    h.run_steps(3);
}

#[test]
fn a_rubber_band_picks_points_that_move_and_go_together() {
    let (mut h, kick) = set_up();
    run(&mut h, "studio.tool", json!({"tool": ArrangeTool::AutomationSelect.id()}));
    let before = points(&h, kick);
    let (second, third) = (before[1].0, before[2].0);
    let from = spot(&h, kick, second - 12_000, 0.3);
    let to = spot(&h, kick, third + 12_000, 0.99);
    drag(&mut h, from, to);
    assert_eq!(points(&h, kick), before, "picking changes nothing");
    let steps = h.state().engine.undo_history().len();
    h.key_press(Key::ArrowUp);
    h.run_steps(3);
    let nudged = points(&h, kick);
    assert_eq!(h.state().engine.undo_history().len(), steps + 1);
    assert!(nudged[1].1 > before[1].1 && nudged[2].1 > before[2].1);
    assert_eq!((nudged[0], nudged[3]), (before[0], before[3]));
    h.key_press(Key::Delete);
    h.run_steps(3);
    assert_eq!(points(&h, kick), vec![before[0], before[3]]);
}

#[test]
fn a_held_region_is_heard_alone_until_it_is_let_go() {
    let (mut h, kick) = set_up();
    run(&mut h, "studio.automation_view", json!({"value": false}));
    run(&mut h, "studio.tool", json!({"tool": ArrangeTool::Solo.id()}));
    let clip = h.state().engine.session().track(kick).unwrap().clips()[0].clone();
    run(&mut h, "view.scroll", json!({"to": clip.start}));
    let at = spot(&h, kick, clip.start + 24_000, 0.6);
    h.hover_at(at);
    h.run_steps(2);
    button(&mut h, at, true);
    assert_eq!(h.state().engine.region_solo.map(|s| s.clip), Some(clip.id));
    button(&mut h, at, false);
    h.run_steps(3);
    assert_eq!(h.state().engine.region_solo, None);
}

#[test]
fn a_dragged_region_lands_on_the_smart_grid_and_control_goes_finer() {
    let (mut h, kick) = set_up();
    run(&mut h, "studio.automation_view", json!({"value": false}));
    run(&mut h, "edit.mode", json!({"mode": "grid"}));
    run(&mut h, "view.grid", json!({"value": "smart"}));
    let rate = h.state().engine.session().sample_rate.as_f64();
    // Far enough out that sixteenths are too close together, so Smart snaps to beats.
    run(&mut h, "view.zoom_set", json!({"samples_per_px": rate / 50.0}));
    let beat = h.state().engine.session().grid_value(0).step_samples(
        0,
        h.state().engine.session().sample_rate,
        &h.state().engine.session().tempo,
        h.state().engine.session().frame_rate,
    );
    let clip = |h: &H| h.state().engine.session().track(kick).unwrap().clips()[0].clone();
    let start = clip(&h).start;
    let from = spot(&h, kick, start + beat / 2, 0.6);
    drag(&mut h, from, from + vec2(45.0, 0.0));
    let moved = clip(&h).start;
    assert_ne!(moved, start);
    assert_eq!(h.state().engine.session().snap_to_grid(moved), moved, "on a Smart grid line");
    run(&mut h, "edit.undo", json!({}));
    h.event(Event::ModifiersChanged(Modifiers::CTRL));
    drag(&mut h, from, from + vec2(38.0, 0.0));
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    assert_ne!(h.state().engine.session().snap_to_grid(clip(&h).start), clip(&h).start, "between the Smart lines");
}

fn with(h: &mut H, m: Modifiers, act: impl FnOnce(&mut H)) {
    h.event(Event::ModifiersChanged(m));
    act(h);
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(1);
}

/// Where the point at `at` is drawn: the place where a hand shows on the line.
fn on_point(h: &mut H, track: TrackId, at: i64) -> Pos2 {
    let places: Vec<Pos2> = (10..100).map(|k| spot(h, track, at, k as f32 / 100.0)).collect();
    let on: Vec<Pos2> = places
        .into_iter()
        .filter(|p| {
            h.hover_at(*p);
            h.run_steps(1);
            h.output().platform_output.cursor_icon == egui::CursorIcon::PointingHand
        })
        .collect();
    on[on.len() / 2]
}

fn double_click(h: &mut H, at: Pos2) {
    h.hover_at(at);
    h.run_steps(60);
    for pressed in [true, false, true, false] {
        button(h, at, pressed);
    }
    h.run_steps(60);
}

#[test]
fn the_pointer_picks_points_with_shift_and_drags_them_together() {
    let (mut h, kick) = set_up();
    let before = points(&h, kick);
    let (second, third) = (before[1].0, before[2].0);
    let (from, to) = (spot(&h, kick, second - 12_000, 0.3), spot(&h, kick, third + 12_000, 0.99));
    with(&mut h, Modifiers::SHIFT, |h| drag(h, from, to));
    assert_eq!(points(&h, kick), before, "picking changes nothing");
    let steps = h.state().engine.undo_history().len();
    let p = on_point(&mut h, kick, second);
    drag(&mut h, p, p + vec2(20.0, 0.0));
    let moved = points(&h, kick);
    assert_eq!(h.state().engine.undo_history().len(), steps + 1);
    assert_eq!((moved[0], moved[3]), (before[0], before[3]));
    assert!(moved[1].0 > second && moved[2].0 - third == moved[1].0 - second);
    // They stay picked where they are now.
    h.key_press(Key::Delete);
    h.run_steps(3);
    assert_eq!(points(&h, kick), vec![before[0], before[3]]);
}

#[test]
fn a_double_click_or_the_eraser_deletes_points_and_the_line_keeps_the_one_a_double_click_makes() {
    let (mut h, kick) = set_up();
    let before = points(&h, kick);
    let p = on_point(&mut h, kick, before[1].0);
    double_click(&mut h, p);
    assert_eq!(points(&h, kick), vec![before[0], before[2], before[3]]);
    run(&mut h, "edit.undo", json!({}));
    // Right of the last point the line is level.
    let line = on_point(&mut h, kick, before[3].0) + vec2(60.0, 0.0);
    double_click(&mut h, line);
    assert_eq!(points(&h, kick).len(), 5);
    run(&mut h, "edit.undo", json!({}));
    run(&mut h, "studio.tool", json!({"tool": "pointer"}));
    let (from, to) = (on_point(&mut h, kick, before[1].0), on_point(&mut h, kick, before[2].0));
    run(&mut h, "studio.tool", json!({"tool": ArrangeTool::Eraser.id()}));
    let regions = h.state().engine.session().track(kick).unwrap().clips().len();
    drag(&mut h, from - vec2(8.0, 0.0), to);
    assert_eq!(points(&h, kick), vec![before[0], before[3]]);
    assert_eq!(h.state().engine.session().track(kick).unwrap().clips().len(), regions, "the region under the line stays");
}

#[test]
fn the_header_trims_a_line_in_one_step_and_option_opens_every_automated_lane() {
    use egui_kittest::kittest::Queryable;
    let (mut h, kick) = set_up();
    let before = points(&h, kick);
    let steps = h.state().engine.undo_history().len();
    let trim = h.get_by_label("Trim: moves all of the volume automation of Kick").rect().center();
    drag(&mut h, trim, trim - vec2(30.0, 0.0));
    let after = points(&h, kick);
    let by = after[0].1 - before[0].1;
    assert!(by < 0.0 && after.iter().zip(&before).all(|(a, b)| a.0 == b.0 && (a.1 - b.1 - by).abs() < 1e-3));
    assert_eq!(h.state().engine.undo_history().len(), steps + 1);
    for param in ["pan", "mute"] {
        run(&mut h, "automation.set_point", json!({"track": kick.0, "param": param, "at": 0, "value": 0.0}));
    }
    let at = h.get_by_label("Automation lanes of Kick").rect().center();
    with(&mut h, Modifiers::ALT, |h| {
        h.hover_at(at);
        button(h, at, true);
        button(h, at, false);
        h.run_steps(2);
    });
    assert_eq!(soundcraft_engine::arrange::open_lanes(h.state().engine.session(), kick), ["mute", "pan"]);
}

#[test]
fn command_v_pastes_at_the_playhead_and_leaves_it_after_the_paste() {
    let (mut h, kick) = set_up();
    run(&mut h, "studio.automation_view", json!({"value": false}));
    let clip = h.state().engine.session().track(kick).unwrap().clips()[0].clone();
    run(&mut h, "edit.select", json!({"tracks": [kick.0], "clips": [clip.id.0]}));
    let count = h.state().engine.session().track(kick).unwrap().clips().len();
    h.key_press_modifiers(Modifiers::COMMAND, Key::C);
    h.run_steps(3);
    let at = h.state().engine.session().content_end() + 48_000;
    run(&mut h, "transport.locate", json!({"at": at}));
    h.key_press_modifiers(Modifiers::COMMAND, Key::V);
    h.run_steps(4);
    let s = h.state().engine.session();
    let clips = s.track(kick).unwrap().clips();
    assert_eq!(clips.len(), count + 1, "{:?}", h.state().ui.status);
    assert!(clips.iter().any(|c| c.start == at));
    assert_eq!(h.state().position(), at + clip.length);
}

#[test]
fn the_pointer_fades_from_a_regions_upper_corners_and_loops_below_them() {
    let (mut h, kick) = set_up();
    run(&mut h, "studio.automation_view", json!({"value": false}));
    let clip = |h: &H| h.state().engine.session().track(kick).unwrap().clips()[0].clone();
    let c = clip(&h);
    let others: Vec<u64> = h.state().engine.session().track(kick).unwrap().clips().iter().skip(1).map(|c| c.id.0).collect();
    run(&mut h, "arrange.delete", json!({"clips": others}));
    run(&mut h, "view.scroll", json!({"to": (c.start - 48_000).max(0)}));
    let top = 4.0 / 120.0;
    let from = spot(&h, kick, c.start, top) + vec2(3.0, 0.0);
    drag(&mut h, from, from + vec2(60.0, 0.0));
    let faded = clip(&h);
    assert!(faded.fade_in.len > 0, "{:?}", h.state().ui.status);
    assert_eq!((faded.start, faded.length), (c.start, c.length));
    run(&mut h, "view.scroll", json!({"to": c.end() - 96_000}));
    let from = spot(&h, kick, c.end(), top) - vec2(3.0, 0.0);
    drag(&mut h, from, from - vec2(60.0, 0.0));
    assert!(clip(&h).fade_out.len > 0);
    // The right edge between the corner and the middle still loops.
    let count = |h: &H| h.state().engine.session().track(kick).unwrap().clips().len();
    let was = count(&h);
    let from = spot(&h, kick, c.end(), 0.3) - vec2(2.0, 0.0);
    let beyond = spot(&h, kick, c.end() + 2 * 96_000, 0.3);
    drag(&mut h, from, beyond);
    assert!(count(&h) > was, "{:?}", h.state().ui.status);
}

#[test]
fn option_zooms_to_a_box_and_back_and_shift_places_the_playhead_and_cycle_edges() {
    let (mut h, kick) = set_up();
    run(&mut h, "studio.automation_view", json!({"value": false}));
    let zoom = |h: &H| h.state().engine.session().edit.zoom.samples_per_px;
    let was = zoom(&h);
    let held = |h: &mut H, m: Modifiers| {
        h.event(Event::ModifiersChanged(m));
        h.run_steps(1);
    };
    // Before the first Kick region: empty lane.
    let from = spot(&h, kick, 48_000, 0.6);
    held(&mut h, Modifiers::ALT);
    drag(&mut h, from, from + vec2(150.0, 0.0));
    assert!(zoom(&h) < was, "zoomed to the box");
    let at = spot(&h, kick, h.state().engine.session().edit.zoom.scroll + 4_800, 0.6);
    h.hover_at(at);
    button(&mut h, at, true);
    button(&mut h, at, false);
    h.run_steps(3);
    assert!((zoom(&h) - was).abs() < 1e-6, "back");
    held(&mut h, Modifiers::SHIFT);
    h.run_steps(40);
    let at = spot(&h, kick, 96_000, 0.6);
    h.hover_at(at);
    button(&mut h, at, true);
    button(&mut h, at, false);
    h.run_steps(3);
    assert!((h.state().position() - 96_000).abs() < 4_800);
    held(&mut h, Modifiers::NONE);
    run(&mut h, "studio.cycle", json!({"start": 48_000, "end": 192_000}));
    held(&mut h, Modifiers::SHIFT);
    let tl = rect(h.state().edit_layout.timeline);
    let x = x_of(h.state().engine.session(), tl, 240_000);
    let ruler = pos2(x, tl.min.y - 6.0);
    h.hover_at(ruler);
    button(&mut h, ruler, true);
    button(&mut h, ruler, false);
    h.run_steps(3);
    let cycle = h.state().engine.session().edit.timeline_selection;
    assert_eq!(cycle.start, 48_000);
    assert!(cycle.end > 192_000, "the nearer edge moved");
}

#[test]
fn a_bracket_trims_to_the_playhead_and_repeat_multiple_is_answered_by_key() {
    let (mut h, kick) = set_up();
    run(&mut h, "studio.automation_view", json!({"value": false}));
    let clips = |h: &H| h.state().engine.session().track(kick).unwrap().clips().to_vec();
    let others: Vec<u64> = clips(&h).iter().skip(1).map(|c| c.id.0).collect();
    run(&mut h, "arrange.delete", json!({"clips": others}));
    let c = clips(&h)[0].clone();
    run(&mut h, "edit.select", json!({"tracks": [kick.0], "clips": [c.id.0]}));
    run(&mut h, "transport.locate", json!({"at": c.start + 96_000}));
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::ALT, Key::ArrowRight);
    h.run_steps(3);
    assert_eq!(clips(&h)[0].range().end, c.start + 96_000, "{:?}", h.state().ui.status);
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::ALT, Key::R);
    h.run_steps(3);
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert_eq!(clips(&h).len(), 3, "{:?}", h.state().ui.status);
}

#[test]
fn the_empty_lanes_menu_makes_regions_and_a_tracks_height_follows_its_edge_and_key() {
    use egui_kittest::kittest::Queryable;
    let (mut h, _) = set_up();
    run(&mut h, "studio.automation_view", json!({"value": false}));
    let keys = h.state().engine.session().track_by_name("Keys").unwrap().id;
    run(&mut h, "track.height", json!({"tracks": [keys.0], "height": 80}));
    let count = |h: &H| h.state().engine.session().track(keys).unwrap().clips().len();
    let height = |h: &H| h.state().edit_layout.rows.iter().find(|(id, _)| *id == keys.0).unwrap().1;
    let at = h.state().engine.session().content_end() + 48_000;
    run(&mut h, "view.scroll", json!({"to": at - 96_000}));
    let was = count(&h);
    let p = spot(&h, keys, at, 0.6);
    h.hover_at(p);
    h.run_steps(2);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: p, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(2);
    }
    assert!(h.query_by_label("Select All in Track").is_some());
    h.get_by_label("Create MIDI Region").click();
    h.run_steps(3);
    assert_eq!(count(&h), was + 1, "{:?}", h.state().ui.status);
    let row = height(&h);
    let edge = pos2(rect(h.state().edit_layout.timeline).min.x - 40.0, row[3] - 1.0);
    drag(&mut h, edge, edge + vec2(0.0, 60.0));
    let taller = height(&h);
    assert!(taller[3] - taller[1] > row[3] - row[1], "the header's lower edge drags the height");
    run(&mut h, "edit.select", json!({"tracks": [keys.0]}));
    h.key_press_modifiers(Modifiers::CTRL, Key::Z);
    h.run_steps(3);
    assert!(height(&h)[3] - height(&h)[1] > 200.0, "{:?}", h.state().ui.status);
}

#[test]
fn trim_loop_split_playhead_and_cycle_all_land_on_the_smart_grid() {
    let (mut h, kick) = set_up();
    run(&mut h, "studio.automation_view", json!({"value": false}));
    let clips = |h: &H| h.state().engine.session().track(kick).unwrap().clips().to_vec();
    let others: Vec<u64> = clips(&h).iter().skip(1).map(|c| c.id.0).collect();
    run(&mut h, "arrange.delete", json!({"clips": others}));
    run(&mut h, "edit.mode", json!({"mode": "grid"}));
    run(&mut h, "view.grid", json!({"value": "smart"}));
    let rate = h.state().engine.session().sample_rate.as_f64();
    run(&mut h, "view.zoom_set", json!({"samples_per_px": rate / 50.0}));
    let on_grid = |h: &H, at: i64| (h.state().engine.session().snap_to_grid(at) - at).abs() <= 1;
    let c = clips(&h)[0].clone();
    run(&mut h, "view.scroll", json!({"to": (c.start - 48_000).max(0)}));

    // Trim the start, from its lower edge.
    let from = spot(&h, kick, c.start, 0.8) + vec2(2.0, 0.0);
    drag(&mut h, from, from + vec2(47.0, 0.0));
    let trimmed = clips(&h)[0].clone();
    assert!(trimmed.start > c.start && on_grid(&h, trimmed.start), "trim {}", trimmed.start);

    // Loop from the upper right edge.
    run(&mut h, "view.scroll", json!({"to": c.end() - 2 * 96_000}));
    let from = spot(&h, kick, c.end(), 0.3) - vec2(2.0, 0.0);
    let to = spot(&h, kick, c.end() + 137_000, 0.3);
    drag(&mut h, from, to);
    let end = clips(&h).iter().map(|c| c.end()).max().unwrap();
    assert!(end > c.end() && on_grid(&h, end), "loop {end}");
    run(&mut h, "edit.undo", json!({}));

    // Split with the Scissors.
    run(&mut h, "studio.tool", json!({"tool": "scissors"}));
    let p = spot(&h, kick, c.end() - 100_000, 0.6);
    h.hover_at(p);
    h.run_steps(2);
    button(&mut h, p, true);
    button(&mut h, p, false);
    h.run_steps(3);
    let after = clips(&h);
    assert_eq!(after.len(), 2, "{:?}", h.state().ui.status);
    assert!(on_grid(&h, after[1].start), "split {}", after[1].start);
    run(&mut h, "studio.tool", json!({"tool": "pointer"}));

    // The playhead from the bar ruler, then a cycle drawn in its strip.
    let tl = rect(h.state().edit_layout.timeline);
    let x = |h: &H, at| x_of(h.state().engine.session(), tl, at);
    let p = pos2(x(&h, c.end() - 61_000), tl.min.y - 6.0);
    h.hover_at(p);
    button(&mut h, p, true);
    button(&mut h, p, false);
    h.run_steps(3);
    let head = h.state().position();
    assert!(head > 0 && on_grid(&h, head), "playhead {head}");
    let strip = tl.min.y - 24.0;
    let (a, b) = (pos2(x(&h, c.end() - 131_000), strip), pos2(x(&h, c.end() + 61_000), strip));
    drag(&mut h, a, b);
    let cycle = h.state().engine.session().edit.timeline_selection;
    assert!(!cycle.is_empty() && on_grid(&h, cycle.start) && on_grid(&h, cycle.end), "cycle {cycle:?}");
}

#[test]
fn global_tracks_add_and_move_sections_and_points_by_pointer_and_hide_by_row() {
    let (mut h, _) = set_up();
    run(&mut h, "studio.global_tracks", json!({}));
    run(&mut h, "edit.mode", json!({"mode": "slip"}));
    run(&mut h, "view.scroll", json!({"to": 0}));
    let rate = h.state().engine.session().sample_rate.as_f64();
    run(&mut h, "view.zoom_set", json!({"samples_per_px": rate / 25.0}));
    run(&mut h, "arrangement.add", json!({"at": 0, "name": "Intro"}));
    run(&mut h, "arrangement.add", json!({"name": "Verse"}));
    let names = |h: &H| {
        let parts = soundcraft_engine::cmd::arrangement::parts(h.state().engine.session());
        parts.into_iter().map(|p| (p.name, p.start)).collect::<Vec<_>>()
    };
    let tl = rect(h.state().edit_layout.timeline);
    let at = |h: &H, sample: i64, y: f32| pos2(x_of(h.state().engine.session(), tl, sample), y);
    // The rows end where the lanes begin: arrangement, markers, tempo, signature, key.
    let row = |h: &H, label: &str| {
        use egui_kittest::kittest::Queryable;
        h.get_by_label(label).rect().center().y
    };
    let (sections, tempo) = (row(&h, "Arrangement track"), row(&h, "Tempo track"));
    let starts: Vec<i64> = names(&h).iter().map(|n| n.1).collect();
    let bar = starts[1] / 8;
    // Drag the second section onto the first half of the first.
    let (from, to) = (at(&h, starts[1] + 2 * bar, sections), at(&h, bar, sections));
    drag(&mut h, from, to);
    assert_eq!(names(&h)[0].0, "Verse", "{:?} {:?}", names(&h), h.state().ui.status);
    // A double-click adds a tempo point, and dragging it up raises its tempo.
    let p = at(&h, 4 * bar, tempo);
    h.hover_at(p);
    h.run_steps(2);
    for _ in 0..2 {
        button(&mut h, p, true);
        button(&mut h, p, false);
    }
    h.run_steps(3);
    let tempos = |h: &H| h.state().engine.session().tempo.tempos().to_vec();
    assert_eq!(tempos(&h).len(), 2, "a double-click adds a point: {:?}", h.state().ui.status);
    let point = {
        use egui_kittest::kittest::Queryable;
        h.get_by_label("Tempo 104 at bar 5").rect().center()
    };
    drag(&mut h, point, point - vec2(0.0, 20.0));
    assert!(tempos(&h).last().unwrap().bpm > 110.0, "{:?} {:?}", tempos(&h), h.state().ui.status);
    run(&mut h, "studio.global_row", json!({"row": "tempo", "visible": false}));
    use egui_kittest::kittest::Queryable;
    assert!(h.query_by_label("Tempo track").is_none());
    let markers = h.state().engine.session().markers.len();
    h.key_press_modifiers(Modifiers::ALT, Key::Quote);
    h.run_steps(3);
    assert_eq!(h.state().engine.session().markers.len(), markers + 1, "{:?}", h.state().ui.status);
}

#[test]
fn new_tracks_and_bounce_in_place_are_answered_by_key() {
    let (mut h, kick) = set_up();
    let tracks = |h: &H| h.state().engine.session().tracks.len();
    let was = tracks(&h);
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::ALT, Key::N);
    h.run_steps(3);
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert_eq!(tracks(&h), was + 1, "{:?}", h.state().ui.status);
    let c = h.state().engine.session().track(kick).unwrap().clips()[0].id;
    run(&mut h, "edit.select", json!({"tracks": [kick.0], "clips": [c.0]}));
    h.key_press_modifiers(Modifiers::CTRL, Key::B);
    h.run_steps(3);
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert_eq!(tracks(&h), was + 2, "{:?}", h.state().ui.status);
    assert!(h.state().engine.session().find_clip(c).unwrap().1.muted, "the source is muted");
}

#[test]
fn new_from_template_starts_the_chosen_project() {
    use egui_kittest::kittest::Queryable;
    let mut app = SoundApp::new(soundcraft_engine::Engine::default(), None, Services::default());
    app.ui.layout = LayoutStyle::Studio;
    let mut h = Harness::builder().with_context_setup(soundcraft_ui_egui::framework::install_headless).with_size(vec2(1500.0, 950.0)).build_ui_state(
        |ui, app: &mut SoundApp| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(4);
    run(&mut h, "studio.new_from_template", json!({}));
    h.run_steps(3);
    h.get_by_label("Songwriter").click();
    h.run_steps(3);
    let s = h.state().engine.session();
    assert!(s.track_by_name("Vocal").is_some(), "{:?}", h.state().ui.status);
}

#[test]
fn new_from_template_asks_before_dropping_unsaved_changes() {
    use egui_kittest::kittest::Queryable;
    let (mut h, _) = set_up();
    let was = h.state().engine.session().tracks.len();
    run(&mut h, "studio.new_from_template", json!({}));
    h.run_steps(3);
    h.get_by_label("Songwriter").click();
    h.run_steps(5);
    assert_eq!(h.state().engine.session().tracks.len(), was, "nothing is dropped yet");
    assert!(h.query_by_label("Cancel").is_some(), "{:?}", h.state().ui.status);
}

#[test]
fn record_arms_the_selected_track_when_none_is_armed() {
    let (mut h, kick) = set_up();
    run(&mut h, "edit.select", json!({"tracks": [kick.0]}));
    h.key_press(Key::R);
    h.run_steps(3);
    assert!(h.state().engine.session().track(kick).unwrap().mixer.record_arm, "{:?}", h.state().ui.status);
}
