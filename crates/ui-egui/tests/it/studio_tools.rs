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
