//! Two fingers on a trackpad over the tracks: along and down, and with Option held, zooming around the pointer.

use egui::{Event, Modifiers, MouseWheelSource, MouseWheelUnit, TouchPhase, Vec2, pos2, vec2};
use egui_kittest::Harness;
use soundcraft_ui_egui::studio::LayoutStyle;
use soundcraft_ui_egui::{Services, SoundApp};

type App = Harness<'static, SoundApp>;

fn studio() -> App {
    let mut app = SoundApp::new(soundcraft_engine::demo::demo_engine(), None, Services::default());
    app.ui.layout = LayoutStyle::Studio;
    let mut h = Harness::builder()
        .with_context_setup(soundcraft_ui_egui::framework::install_headless)
        .with_size(vec2(1600.0, 700.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(
            |ui, app: &mut SoundApp| {
                app.logic(&ui.ctx().clone());
                app.ui(ui);
            },
            app,
        );
    h.run_steps(4);
    h
}

/// Two fingers move by `step`, ten times. With `option`, the key is let go before the momentum after them.
fn swipe(h: &mut App, step: Vec2, option: bool) {
    let held = if option { Modifiers::ALT } else { Modifiers::NONE };
    let mut send = |phase, delta, modifiers: Modifiers| {
        h.event(Event::ModifiersChanged(modifiers));
        h.event(Event::MouseWheel { unit: MouseWheelUnit::Point, delta, phase, source: MouseWheelSource::Trackpad, modifiers });
        h.step();
    };
    send(TouchPhase::Start, Vec2::ZERO, held);
    (0..10).for_each(|_| send(TouchPhase::Move, step, held));
    (0..5).for_each(|_| send(TouchPhase::Move, step * 0.2, Modifiers::NONE));
    send(TouchPhase::End, Vec2::ZERO, Modifiers::NONE);
    h.run_steps(3);
}

/// The track under `y` and how far down its row that is, with the height of the row.
fn under(h: &App, y: f32) -> (u64, f32, f32) {
    let rows = &h.state().edit_layout.rows;
    let (id, r) = rows.iter().find(|(_, r)| r[1] <= y && y < r[3]).unwrap();
    (*id, (y - r[1]) / (r[3] - r[1]), r[3] - r[1])
}

#[test]
fn option_and_two_fingers_zoom_what_is_under_the_pointer() {
    let mut h = studio();
    let [x0, y0, x1, y1] = h.state().edit_layout.timeline;
    let p = pos2((x0 + x1) * 0.5, y0 + (y1 - y0) * 0.6);
    h.hover_at(p);
    h.run_steps(2);
    let zoom = |h: &App| h.state().engine.session().edit.zoom;
    let at = |h: &App| zoom(h).scroll as f64 + f64::from(p.x - x0) * zoom(h).samples_per_px;

    swipe(&mut h, vec2(-8.0, 0.0), false);
    assert!(zoom(&h).scroll > 0, "two fingers along move the time");
    let (track, along, height) = under(&h, p.y);
    let (time, spp) = (at(&h), zoom(&h).samples_per_px);

    swipe(&mut h, vec2(0.0, 6.0), true);
    let (after, now, taller) = under(&h, p.y);
    assert!(taller > height * 1.1, "{height} -> {taller}");
    assert_eq!(after, track, "the track under the pointer stays there");
    assert!((now - along).abs() < 0.1, "{along} -> {now}");
    assert_eq!(zoom(&h).samples_per_px, spp, "only the rows");

    swipe(&mut h, vec2(6.0, 0.0), true);
    assert!(zoom(&h).samples_per_px < spp * 0.9, "along, the time zooms in");
    assert!((at(&h) - time).abs() < 3.0 * spp, "around the pointer");
    assert_eq!(under(&h, p.y).2, taller, "and the rows stay");
}
