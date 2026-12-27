//! Warp in the tracks: a drag on the waveform and the keys on a focused region.

use egui::{Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};
use soundcraft_model::{ChannelFormat, Clip, FileFormat, Session, TrackKind};
use soundcraft_ui_egui::studio::LayoutStyle;
use soundcraft_ui_egui::{Services, SoundApp};

fn app() -> Harness<'static, SoundApp> {
    let mut s = Session::default();
    let t = s.add_track(TrackKind::Audio, ChannelFormat::Mono, Some("Drums"));
    let mut x = vec![0.0f32; 192_000];
    for a in [24_000, 72_000, 120_000, 168_000] {
        x[a..a + 4_000].iter_mut().enumerate().for_each(|(i, v)| *v = if i % 7 < 3 { 0.6 } else { -0.5 } * (-(i as f32) / 700.0).exp());
    }
    let audio = craft_audio::AudioBuffer { sample_rate: 48_000, channels: vec![x] };
    let src = soundcraft_engine::io::add_source(&mut s, "drums", audio, None, FileFormat::Wav);
    let id = s.new_clip_id();
    s.track_mut(t).unwrap().playlist_mut().unwrap().clips.push(Clip::audio(id, "Drums", src, 0, 0, 192_000));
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
    run(&mut h, "warp.track", json!({"tracks": [t.0], "algorithm": "rhythmic"}));
    run(&mut h, "edit.mode", json!({"mode": "slip"}));
    run(&mut h, "studio.warp_view", json!({"value": true}));
    h
}

fn run(h: &mut Harness<SoundApp>, id: &str, params: Value) -> Value {
    let r = h.state_mut().run(id, params).unwrap();
    h.run_steps(3);
    r
}

/// Source sample and time of each line of `kind`.
fn lines(h: &mut Harness<SoundApp>, kind: &str) -> Vec<(i64, i64)> {
    let id = h.state().engine.session().all_clips().next().unwrap().id.0;
    let got = run(h, "warp.get", json!({"clip": id}));
    let list = got["regions"][0][kind].as_array().unwrap();
    list.iter().map(|p| (p["source"].as_i64().unwrap(), p["at"].as_i64().unwrap())).collect()
}

#[test]
fn dragging_between_transients_moves_that_moment_and_holds_the_transients() {
    let mut h = app();
    let hits = lines(&mut h, "transients");
    assert_eq!(hits.len(), 4, "{hits:?}");
    let zone = h.get_by_label("Warp of Drums: 0 markers, 4 transients").rect();
    let per_px = h.state().engine.session().edit.zoom.samples_per_px;
    let x = |at: i64| zone.min.x - 7.0 + (at as f64 / per_px) as f32;
    let (from, to) = (egui::pos2(x(96_000), zone.center().y), egui::pos2(x(106_000), zone.center().y));
    h.drag_at(from);
    h.run_steps(2);
    h.hover_at((from + to.to_vec2()) * 0.5);
    h.run_steps(2);
    h.hover_at(to);
    h.run_steps(2);
    assert_eq!(lines(&mut h, "markers"), [], "nothing is rendered before the release");
    h.drop_at(to);
    h.run_steps(3);
    let markers = lines(&mut h, "markers");
    let near = |a: i64, b: i64| (a - b).abs() as f64 <= 2.0 * per_px;
    let [(_, held), (src, at), (_, held_too)] = markers[..] else { panic!("{markers:?}") };
    assert!(near(held, 72_000) && near(src, 96_000) && near(at, 106_000) && near(held_too, 120_000), "{markers:?}");
}

#[test]
fn the_keys_pick_and_move_a_transient() {
    let mut h = app();
    h.get_by_label("Warp of Drums: 0 markers, 4 transients").focus();
    h.run_steps(2);
    for _ in 0..2 {
        h.key_press(Key::ArrowRight);
        h.run_steps(2);
    }
    assert!(h.query_all_by_label_contains("Transient 2 of 4 at").count() > 0);
    h.key_press_modifiers(Modifiers::SHIFT, Key::ArrowRight);
    h.run_steps(3);
    let moved: Vec<(i64, i64)> = lines(&mut h, "markers").into_iter().filter(|(src, at)| src != at).collect();
    assert!(matches!(moved[..], [(src, at)] if (src - 72_000).abs() < 480 && at > src), "{moved:?}");
    h.key_press(Key::Delete);
    h.run_steps(3);
    assert!(lines(&mut h, "markers").iter().all(|(src, at)| src == at), "Delete takes the marker away");
}

#[test]
fn a_drag_is_of_a_marker_only_while_warp_shows() {
    let mut h = app();
    let zone = h.get_by_label("Warp of Drums: 0 markers, 4 transients").rect();
    let start = |h: &Harness<SoundApp>| h.state().engine.session().all_clips().next().unwrap().start;
    let by = |h: &mut Harness<SoundApp>, y: f32| {
        let (from, to) = (egui::pos2(zone.min.x + 40.0, y), egui::pos2(zone.min.x + 54.0, y));
        h.drag_at(from);
        h.run_steps(2);
        h.hover_at(egui::pos2(from.x + 7.0, y));
        h.run_steps(2);
        h.hover_at(to);
        h.run_steps(2);
        h.drop_at(to);
        h.run_steps(3);
    };
    by(&mut h, zone.center().y);
    assert!(start(&h) == 0 && !lines(&mut h, "markers").is_empty(), "the waveform is Warp's");
    by(&mut h, zone.min.y - 6.0);
    let moved = start(&h);
    assert!(moved > 0, "the name still moves the region");
    let markers = lines(&mut h, "markers").len();
    run(&mut h, "studio.warp_view", json!({"value": false}));
    by(&mut h, zone.center().y);
    assert!(start(&h) > moved && lines(&mut h, "markers").len() == markers, "without the view all of it does");
}

#[test]
fn quantize_in_the_inspector_is_for_audio_with_warp_on() {
    let mut h = app();
    let id = h.state().engine.session().all_clips().next().unwrap().id.0;
    run(&mut h, "edit.select", json!({"clips": [id]}));
    let shown = |h: &Harness<SoundApp>| h.query_all_by_label("Quantize, Off").count() > 0;
    assert!(shown(&h));
    h.get_by_label("Follow bars").click();
    h.run_steps(3);
    assert!(!shown(&h));
}
