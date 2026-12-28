//! Swiping across take lanes in the Studio layout, with the pointer.

use egui::{Event, Modifiers, PointerButton, Pos2, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};
use soundcraft_engine::takes;
use soundcraft_model::TrackId;
use soundcraft_ui_egui::edit_window::{rect, x_of};
use soundcraft_ui_egui::studio::LayoutStyle;
use soundcraft_ui_egui::{Services, SoundApp};

const RATE: i64 = 48_000;

struct Hand {
    h: Harness<'static, SoundApp>,
    track: TrackId,
}

impl Hand {
    /// A song with one empty track that has been recorded twice over the same four seconds.
    fn new(dir: &std::path::Path) -> Self {
        let mut app = SoundApp::new(soundcraft_engine::Engine::default(), None, Services::default());
        app.ui.layout = LayoutStyle::Studio;
        let mut h = Harness::builder()
            .with_context_setup(soundcraft_ui_egui::framework::install_headless)
            .with_size(vec2(1400.0, 800.0))
            .with_step_dt(1.0 / 60.0)
            .build_ui_state(
                |ui, app: &mut SoundApp| {
                    app.logic(&ui.ctx().clone());
                    app.ui(ui);
                },
                app,
            );
        h.run_steps(4);
        let made = h.state_mut().run("track.new", json!({"name": "Vox", "kind": "audio", "format": "mono"})).unwrap();
        let track = TrackId(made["tracks"][0].as_u64().unwrap());
        let mut hand = Self { h, track };
        hand.run("edit.mode", json!({"mode": "slip"}));
        for (n, freq) in [(1, 220.0f32), (2, 330.0)] {
            let path = dir.join(format!("take{n}.wav"));
            let data: Vec<f32> = (0..4 * RATE)
                .map(|i| 0.6 * (i as f32 * freq * std::f32::consts::TAU / RATE as f32).sin() * ((i % RATE) as f32 / -16_000.0).exp())
                .collect();
            let buf = craft_audio::AudioBuffer { sample_rate: RATE as u32, channels: vec![data] };
            std::fs::write(&path, craft_audio::encode(&buf, &craft_audio::EncodeOptions::new(craft_audio::EncodeFormat::Wav)).unwrap()).unwrap();
            soundcraft_engine::io::add_recording(&mut hand.h.state_mut().engine, 0, vec![(track, path)], None);
        }
        hand.run("view.zoom_set", json!({"samples_per_px": RATE as f64 / 150.0}));
        hand.run("view.scroll", json!({"to": 0}));
        hand.run("edit.select_none", json!({}));
        hand
    }

    fn run(&mut self, id: &str, params: Value) -> Value {
        let r = self.h.state_mut().run(id, params).unwrap_or_else(|e| panic!("{id}: {e}"));
        self.h.run_steps(3);
        r
    }

    /// The comp as (from, to, take) in seconds.
    fn comp(&self) -> Vec<(i64, i64, u32)> {
        let s = self.h.state().engine.session();
        let inst = takes::instances(s, self.track).remove(0);
        let secs = |x: i64| (x + RATE / 2) / RATE;
        takes::segments(s, &inst).iter().map(|g| (secs(g.from), secs(g.to), g.take)).collect()
    }

    /// The point at `secs` in the middle of the lane of take `n` (1 is the first).
    fn lane(&self, n: u32, secs: f64) -> Pos2 {
        let app = self.h.state();
        let tl = rect(app.edit_layout.timeline);
        let row = rect(app.edit_layout.rows.iter().find(|(id, _)| *id == self.track.0).unwrap().1);
        let takes = 2.0;
        pos2(x_of(app.engine.session(), tl, (secs * RATE as f64) as i64), row.max.y - (takes - n as f32) * 40.0 - 20.0)
    }

    fn button(&mut self, pos: Pos2, pressed: bool) {
        self.h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        self.h.run_steps(1);
    }

    fn drag(&mut self, from: Pos2, to: Pos2) {
        self.h.hover_at(from);
        self.h.run_steps(2);
        self.button(from, true);
        for k in [0.3, 0.7, 1.0] {
            self.h.hover_at(from + (to - from) * k);
            self.h.run_steps(1);
        }
        self.button(to, false);
        self.h.run_steps(3);
    }
}

#[test]
fn swiping_take_lanes_comps_and_the_edges_drag() {
    let dir = std::env::temp_dir().join(format!("sc-ui-takes-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut hand = Hand::new(&dir);
    assert_eq!(hand.comp(), [(0, 4, 2)], "the newest take plays");
    // The triangle on the folder opens its takes.
    let takes_of = "Takes of Vox";
    hand.h.get_by_label(takes_of).click();
    hand.h.run_steps(4);

    let (from, to) = (hand.lane(1, 1.0), hand.lane(1, 2.0));
    hand.drag(from, to);
    assert_eq!(hand.comp(), [(0, 1, 2), (1, 2, 1), (2, 4, 2)]);
    // The join at two seconds drags to three.
    let (from, to) = (hand.lane(1, 2.0), hand.lane(1, 3.0));
    hand.drag(from, to);
    assert_eq!(hand.comp(), [(0, 1, 2), (1, 3, 1), (3, 4, 2)]);
    // A click on a take uses all of it, and it is one undo step.
    let at = hand.lane(1, 3.5);
    hand.h.hover_at(at);
    hand.h.run_steps(2);
    hand.button(at, true);
    hand.button(at, false);
    hand.h.run_steps(3);
    assert_eq!(hand.comp(), [(0, 4, 1)]);
    hand.run("edit.undo", json!({}));
    assert_eq!(hand.comp(), [(0, 1, 2), (1, 3, 1), (3, 4, 2)]);
    // With Edit Takes on, a drag moves the take's material and leaves the comp's joins.
    hand.h.get_by_label_contains("2 takes").click();
    hand.h.run_steps(4);
    hand.h.get_by_label("Edit Takes (move and trim)").click();
    hand.h.run_steps(4);
    let (from, to) = (hand.lane(1, 1.5), hand.lane(1, 2.0));
    hand.drag(from, to);
    let s = hand.h.state().engine.session();
    let folder = takes::folder(s, takes::instances(s, hand.track)[0].folder).unwrap();
    let start = folder.take(1).unwrap().span().unwrap().start;
    assert!((start - RATE / 2).abs() < RATE / 20, "the take starts half a second later: {start}");
    assert_eq!(hand.comp(), [(0, 1, 2), (1, 3, 1), (3, 4, 2)]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_double_click_and_control_f_open_and_close_a_take_folder() {
    let dir = std::env::temp_dir().join(format!("sc-ui-takes-open-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut hand = Hand::new(&dir);
    let shown = |hand: &Hand| {
        let s = hand.h.state().engine.session();
        s.edit.flag(&takes::open_flag(takes::instances(s, hand.track)[0].folder))
    };
    let app = hand.h.state();
    let tl = rect(app.edit_layout.timeline);
    let row = rect(app.edit_layout.rows.iter().find(|(id, _)| *id == hand.track.0).unwrap().1);
    let at = pos2(x_of(app.engine.session(), tl, 2 * RATE), row.center().y);
    hand.h.hover_at(at);
    hand.h.run_steps(2);
    for _ in 0..2 {
        hand.button(at, true);
        hand.button(at, false);
    }
    assert!(shown(&hand), "a double-click opens the folder");
    hand.h.key_press_modifiers(Modifiers { ctrl: true, ..Modifiers::NONE }, egui::Key::F);
    hand.h.run_steps(3);
    assert!(!shown(&hand), "Control-F closes it again");
    let _ = std::fs::remove_dir_all(&dir);
}
