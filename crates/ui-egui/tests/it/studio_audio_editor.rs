//! The Audio Track editor: Tune's bars with the pointer and the keys, and trimming on the waveform.

use egui::{Key, Modifiers, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};
use soundcraft_model::{ChannelFormat, Clip, FileFormat, Session, TrackKind};
use soundcraft_ui_egui::studio::LayoutStyle;
use soundcraft_ui_egui::{Services, SoundApp};

/// Two seconds of one voice: a second at 220 Hz, a second at 330 Hz.
fn app(show: &str) -> Harness<'static, SoundApp> {
    let mut s = Session::default();
    let t = s.add_track(TrackKind::Audio, ChannelFormat::Mono, Some("Voice"));
    let mut phase = 0.0f64;
    let x: Vec<f32> = (0..96_000)
        .map(|i| {
            phase += if i < 48_000 { 220.0 } else { 330.0 } / 48_000.0;
            (1..8).map(|k| (std::f64::consts::TAU * phase * f64::from(k)).sin() / f64::from(k)).sum::<f64>() as f32 * 0.2
        })
        .collect();
    let audio = craft_audio::AudioBuffer { sample_rate: 48_000, channels: vec![x] };
    let src = soundcraft_engine::io::add_source(&mut s, "voice", audio, None, FileFormat::Wav);
    let id = s.new_clip_id();
    s.track_mut(t).unwrap().playlist_mut().unwrap().clips.push(Clip::audio(id, "Voice", src, 0, 0, 96_000));
    s.edit.selected_clips = vec![id];
    let mut app = SoundApp::new(soundcraft_engine::Engine::new(s), None, Services::default());
    app.ui.layout = LayoutStyle::Studio;
    let mut h = Harness::builder().with_context_setup(soundcraft_ui_egui::framework::install_headless).with_size(vec2(1500.0, 950.0)).build_ui_state(
        |ui, app: &mut SoundApp| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(3);
    run(&mut h, "studio.toggle_pane", json!({"pane": "editors"}));
    run(&mut h, "studio.audio_editor", json!({"show": show}));
    h
}

fn run(h: &mut Harness<SoundApp>, id: &str, params: Value) -> Value {
    settle(h);
    let r = h.state_mut().run(id, params).unwrap();
    settle(h);
    r
}

/// Goes on until no edit waits for its audio.
fn settle(h: &mut Harness<SoundApp>) {
    h.run_steps(3);
    while h.state().engine.pending_render().is_some() {
        std::thread::sleep(std::time::Duration::from_millis(2));
        h.run_steps(1);
    }
    h.run_steps(2);
}

fn clip(h: &Harness<SoundApp>) -> Clip {
    h.state().engine.session().all_clips().next().unwrap().clone()
}

fn pitches(h: &mut Harness<SoundApp>) -> Vec<f64> {
    let id = clip(h).id.0;
    let got = run(h, "tune.get", json!({"clip": id}));
    got["notes"].as_array().unwrap().iter().map(|n| (n["pitch"].as_f64().unwrap() * 100.0).round() / 100.0).collect()
}

fn drag(h: &mut Harness<SoundApp>, from: Pos2, to: Pos2) {
    h.drag_at(from);
    h.run_steps(2);
    h.hover_at((from + to.to_vec2()) * 0.5);
    h.run_steps(2);
    h.hover_at(to);
    h.run_steps(2);
    h.drop_at(to);
    h.run_steps(3);
}

/// The view of the notes once the recording has been listened to.
fn grid(h: &mut Harness<SoundApp>) -> egui::Rect {
    for _ in 0..500 {
        if let Some(n) = h.query_by_label_contains("Notes of Voice: 2 notes") {
            return n.rect();
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
        h.run_steps(1);
    }
    panic!("no notes");
}

#[test]
fn dragging_a_bar_up_changes_that_note_only() {
    let mut h = app("tune");
    let r = grid(&mut h);
    assert_eq!(pitches(&mut h), [57.0, 64.02]);
    // The bars of 57 and 64 lie as far from the middle.
    let row = (r.height() / 12.0).clamp(9.0, 20.0);
    let bar = egui::pos2(r.min.x + r.width() * 0.25, r.center().y + 3.5 * row);
    drag(&mut h, bar, bar - vec2(0.0, 2.0 * row));
    assert_eq!(pitches(&mut h), [59.0, 64.02]);
    run(&mut h, "edit.undo", json!({}));
    assert_eq!(pitches(&mut h), [57.0, 64.02], "one drag is one step");
}

#[test]
fn the_keys_pick_tune_and_revert_a_note() {
    let mut h = app("tune");
    grid(&mut h);
    h.get_by_label_contains("Notes of Voice: 2 notes").focus();
    h.run_steps(2);
    let mut key = |mods: Modifiers, k: Key, want: [f64; 2]| {
        h.key_press_modifiers(mods, k);
        h.run_steps(4);
        assert_eq!(pitches(&mut h), want, "{k:?}");
    };
    key(Modifiers::NONE, Key::ArrowRight, [57.0, 64.02]);
    key(Modifiers::NONE, Key::ArrowRight, [57.0, 64.02]);
    key(Modifiers::NONE, Key::ArrowUp, [57.0, 65.02]);
    key(Modifiers::SHIFT, Key::ArrowDown, [57.0, 64.92]);
    key(Modifiers::NONE, Key::Q, [57.0, 64.0]);
    key(Modifiers::NONE, Key::Delete, [57.0, 64.02]);
}

#[test]
fn dragging_an_edge_trims_and_a_knob_fades() {
    let mut h = app("region");
    let r = h.get_by_label_contains("Waveform of Voice").rect();
    let per_px = 96_000.0 / (r.width() - 28.0);
    let (left, y) = (r.min.x + 14.0, r.center().y);
    drag(&mut h, egui::pos2(left, y), egui::pos2(left + 100.0, y));
    let c = clip(&h);
    assert!((c.start as f32 - 100.0 * per_px).abs() < 3.0 * per_px && c.end() == 96_000, "{} {}", c.start, c.end());
    let x = left;
    drag(&mut h, egui::pos2(x, r.min.y + 6.0), egui::pos2(x + 80.0, r.min.y + 6.0));
    let c = clip(&h);
    assert!(c.fade_in.len > 0 && c.fade_out.len == 0 && c.end() == 96_000);
}

#[test]
fn a_part_of_the_file_is_selected_and_silenced() {
    let mut h = app("region");
    run(&mut h, "studio.audio_editor", json!({"tab": "file"}));
    let r = h.get_by_label("File voice, nothing selected").rect();
    let at = |x: f32| egui::pos2(r.min.x + r.width() * x, r.center().y);
    drag(&mut h, at(0.4), at(0.6));
    h.get_by_label("Silence").click();
    h.run_steps(4);
    let x = soundcraft_mix::render_range(h.state().engine.session(), soundcraft_time::Range::new(0, 96_000), 512).swap_remove(0);
    let peak = |a: usize, b: usize| x[a..b].iter().fold(0.0f32, |m, v| m.max(v.abs()));
    assert!(peak(42_000, 54_000) == 0.0 && peak(10_000, 30_000) > 0.05 && peak(66_000, 90_000) > 0.05);
}

#[test]
fn a_trim_follows_snap_and_a_fade_bends_and_goes_with_option() {
    let mut h = app("region");
    run(&mut h, "edit.mode", json!({"mode": "grid"}));
    run(&mut h, "view.grid", json!({"value": "1/8"}));
    let r = h.get_by_label_contains("Waveform of Voice").rect();
    let (left, y) = (r.min.x + 14.0, r.center().y);
    drag(&mut h, egui::pos2(left, y), egui::pos2(left + 170.0, y));
    let start = clip(&h).start;
    assert!(start > 0 && h.state().engine.session().snap_to_grid(start) == start, "{start}");
    run(&mut h, "edit.undo", json!({}));
    let id = clip(&h).id.0;
    run(&mut h, "arrange.fade", json!({"clips": [id], "side": "in", "length": 48_000}));
    let inside = egui::pos2(r.min.x + r.width() * 0.25, y);
    drag(&mut h, inside, inside - vec2(0.0, 30.0));
    let bent = clip(&h).fade_in;
    assert!(bent.curvature > 0.0 && bent.len == 48_000, "{bent:?}");
    h.event(egui::Event::ModifiersChanged(Modifiers::ALT));
    h.hover_at(inside);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: inside, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::ALT });
        h.run_steps(1);
    }
    h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
    settle(&mut h);
    assert_eq!(clip(&h).fade_in.len, 0);
}
