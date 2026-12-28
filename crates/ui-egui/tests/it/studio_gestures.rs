//! What the pointer does in the Studio layout's tracks area, as a person does it: press, move, let go.

use egui::{Event, Modifiers, PointerButton, Pos2, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};
use soundcraft_model::{Clip, ClipId, Session, Track, TrackId};
use soundcraft_ui_egui::edit_window::{rect, x_of};
use soundcraft_ui_egui::studio::{ArrangeTool, LayoutStyle};
use soundcraft_ui_egui::{Services, SoundApp};

struct Hand {
    h: Harness<'static, SoundApp>,
}

const OPTION: Modifiers = Modifiers::ALT;
const SHIFT: Modifiers = Modifiers::SHIFT;

impl Hand {
    /// The demo song with free placement, two regions on the Kick far enough apart, and nothing selected.
    fn new() -> Self {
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
        let mut hand = Self { h };
        hand.run("edit.mode", json!({"mode": "slip"}));
        let kick = hand.track("Kick").id;
        let first = hand.track("Kick").clips()[0].id;
        let others: Vec<u64> = hand.track("Kick").clips().iter().skip(1).map(|c| c.id.0).collect();
        if !others.is_empty() {
            hand.run("arrange.delete", json!({"clips": others}));
        }
        // One second, with recording left on both sides.
        let rate = hand.session().sample_rate.as_f64() as i64;
        hand.run("arrange.resize", json!({"clip": first.0, "edge": "end", "to": hand.clip(first).start + 2 * rate}));
        hand.run("arrange.resize", json!({"clip": first.0, "edge": "start", "to": hand.clip(first).start + rate}));
        hand.run("track.height", json!({"tracks": [kick.0], "height": 90}));
        hand.run("view.zoom_set", json!({"samples_per_px": rate as f64 / 150.0}));
        let from = hand.clip(first).start - rate / 2;
        hand.run("view.scroll", json!({"to": from}));
        hand.run("edit.select_none", json!({}));
        hand
    }

    fn run(&mut self, id: &str, params: Value) -> Value {
        let r = self.h.state_mut().run(id, params).unwrap_or_else(|e| panic!("{id}: {e}"));
        self.h.run_steps(3);
        r
    }

    fn session(&self) -> &Session {
        self.h.state().engine.session()
    }

    fn track(&self, name: &str) -> &Track {
        self.session().track_by_name(name).unwrap()
    }

    fn clip(&self, id: ClipId) -> Clip {
        self.session().find_clip(id).unwrap().1.clone()
    }

    fn selected(&self) -> Vec<ClipId> {
        self.session().edit.selected_clips.clone()
    }

    fn undo_steps(&self) -> usize {
        self.h.state().engine.undo_history().len()
    }

    /// The point of a track's lane at `at`, `down` of the way from its top.
    fn point(&self, track: TrackId, at: i64, down: f32) -> Pos2 {
        let app = self.h.state();
        let tl = rect(app.edit_layout.timeline);
        let row = rect(app.edit_layout.rows.iter().find(|(id, _)| *id == track.0).unwrap().1);
        pos2(x_of(app.engine.session(), tl, at), row.min.y + row.height() * down)
    }

    fn button(&mut self, pos: Pos2, pressed: bool, modifiers: Modifiers) {
        self.h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers });
        self.h.run_steps(1);
    }

    fn hold(&mut self, m: Modifiers) {
        self.h.event(Event::ModifiersChanged(m));
    }

    fn drag(&mut self, from: Pos2, to: Pos2, m: Modifiers) {
        self.hold(m);
        self.h.hover_at(from);
        self.h.run_steps(2);
        self.button(from, true, m);
        for k in [0.3, 0.7, 1.0] {
            self.h.hover_at(from + (to - from) * k);
            self.h.run_steps(1);
        }
        self.button(to, false, m);
        self.hold(Modifiers::NONE);
        self.h.run_steps(3);
    }

    fn click(&mut self, at: Pos2, m: Modifiers) {
        self.hold(m);
        self.h.hover_at(at);
        self.h.run_steps(1);
        self.button(at, true, m);
        self.button(at, false, m);
        self.hold(Modifiers::NONE);
        // Longer than a double-click takes.
        for _ in 0..40 {
            self.h.step();
        }
    }

    fn tool(&mut self, tool: ArrangeTool) {
        self.run("studio.tool", json!({"tool": tool.id()}));
    }

    fn kick(&self) -> (TrackId, Clip) {
        let t = self.track("Kick");
        (t.id, t.clips()[0].clone())
    }
}

#[test]
fn a_click_selects_a_region_and_its_track_and_the_empty_lane_lets_go() {
    let mut u = Hand::new();
    let (track, clip) = u.kick();
    let middle = clip.start + clip.length / 2;
    u.click(u.point(track, middle, 0.6), Modifiers::NONE);
    assert_eq!(u.selected(), vec![clip.id]);
    assert_eq!(u.session().edit.selected_tracks, vec![track]);
    // Shift takes one more in, and out again.
    let snare = u.track("Snare").id;
    let other = u.track("Snare").clips().iter().find(|c| c.range().contains(middle)).unwrap().clone();
    let there = u.point(snare, middle, 0.6);
    u.click(there, SHIFT);
    assert_eq!(u.selected(), vec![clip.id, other.id]);
    u.click(there, SHIFT);
    assert_eq!(u.selected(), vec![clip.id]);
    u.click(u.point(track, clip.end() + clip.length, 0.6), Modifiers::NONE);
    assert!(u.selected().is_empty());
    assert_eq!(u.session().edit.selected_tracks, vec![track]);
}

#[test]
fn a_box_from_empty_space_selects_what_it_covers() {
    let mut u = Hand::new();
    let (track, clip) = u.kick();
    u.drag(u.point(track, clip.end() + clip.length, 0.8), u.point(track, clip.end() - clip.length / 4, 0.2), Modifiers::NONE);
    assert_eq!(u.selected(), vec![clip.id]);
}

#[test]
fn a_drag_moves_and_with_option_copies_in_one_undo_step() {
    let mut u = Hand::new();
    let (track, clip) = u.kick();
    let from = u.point(track, clip.start + clip.length / 2, 0.6);
    let steps = u.undo_steps();
    u.drag(from, from + vec2(120.0, 0.0), Modifiers::NONE);
    let moved = u.clip(clip.id);
    assert!(moved.start > clip.start && moved.length == clip.length);
    assert_eq!(u.undo_steps(), steps + 1);
    u.run("edit.undo", json!({}));
    assert_eq!(u.clip(clip.id).start, clip.start);
    u.drag(from, from + vec2(300.0, 0.0), OPTION);
    let clips = u.track("Kick").clips();
    assert_eq!(clips.len(), 2);
    assert!(clips.iter().any(|c| c.id == clip.id && c.start == clip.start));
}

#[test]
fn shift_keeps_a_drag_to_one_direction_and_escape_lets_go_of_it() {
    let mut u = Hand::new();
    let (track, clip) = u.kick();
    let snare = u.track("Snare").id;
    let from = u.point(track, clip.start + clip.length / 2, 0.6);
    let down = u.point(snare, 0, 0.6).y - from.y;
    u.click(from, Modifiers::NONE);
    u.drag(from, from + vec2(20.0, down), SHIFT);
    let (on, there) = u.session().find_clip(clip.id).map(|(t, c)| (t, c.start)).unwrap();
    assert_eq!((on, there), (snare, clip.start), "it goes down only");
    u.run("edit.undo", json!({}));
    u.button(from, true, Modifiers::NONE);
    u.h.hover_at(from + vec2(90.0, 0.0));
    u.h.run_steps(2);
    u.h.key_press(egui::Key::Escape);
    u.h.run_steps(2);
    u.button(from + vec2(90.0, 0.0), false, Modifiers::NONE);
    u.h.run_steps(2);
    assert_eq!(u.clip(clip.id), clip);
}

#[test]
fn edges_trim_below_and_loop_above() {
    let mut u = Hand::new();
    let (track, clip) = u.kick();
    let at_end = |u: &Hand, down: f32| u.point(track, u.clip(clip.id).end(), down) - vec2(3.0, 0.0);
    u.drag(at_end(&u, 0.8), at_end(&u, 0.8) - vec2(40.0, 0.0), Modifiers::NONE);
    let shorter = u.clip(clip.id);
    assert!(shorter.start == clip.start && shorter.length < clip.length);
    let start = u.point(track, clip.start, 0.8) + vec2(3.0, 0.0);
    u.drag(start, start + vec2(20.0, 0.0), Modifiers::NONE);
    assert!(u.clip(clip.id).start > clip.start && u.clip(clip.id).end() == shorter.end());
    // Two and a half times round from the upper corner.
    let now = u.clip(clip.id);
    u.drag(at_end(&u, 0.2), u.point(track, now.end() + now.length * 3 / 2, 0.2), Modifiers::NONE);
    let end = u.track("Kick").clips().iter().map(Clip::end).max().unwrap();
    assert!(u.track("Kick").clips().len() > 2 && end > now.end() + now.length);
    assert_eq!(u.clip(clip.id).range(), now.range(), "the region itself stays");
}

#[test]
fn option_on_an_edge_stretches_the_region_in_one_undo_step() {
    let mut u = Hand::new();
    let (track, clip) = u.kick();
    let steps = u.undo_steps();
    let end = u.point(track, clip.end(), 0.75) - vec2(2.0, 0.0);
    let to = u.point(track, clip.end() + clip.length / 2, 0.75) - vec2(2.0, 0.0);
    u.drag(end, to, OPTION);
    for _ in 0..600 {
        if u.h.state().engine.pending_render().is_none() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
        u.h.run_steps(1);
    }
    let now = u.clip(clip.id);
    assert_eq!((now.start, u.undo_steps()), (clip.start, steps + 1));
    assert!((now.length * 2 - clip.length * 3).abs() < clip.length / 20, "{} -> {}", clip.length, now.length);
    assert_ne!(now.source(), clip.source(), "it plays the stretched audio");
}

#[test]
fn the_junction_moves_both_regions_edges() {
    let mut u = Hand::new();
    let (track, clip) = u.kick();
    let middle = clip.start + clip.length / 2;
    u.run("arrange.split", json!({"clips": [clip.id.0], "at": middle}));
    let seam = u.point(track, middle, 0.2) + vec2(2.0, 0.0);
    u.drag(seam, seam + vec2(25.0, 0.0), Modifiers::NONE);
    let clips = u.track("Kick").clips();
    assert_eq!(clips.len(), 2);
    assert_eq!(clips[0].end(), clips[1].start);
    assert!(clips[1].start > middle);
}

#[test]
fn a_drop_on_another_region_obeys_the_drag_mode() {
    for (mode, crossfades) in [("no_overlap", false), ("x_fade", true)] {
        let mut u = Hand::new();
        let (track, clip) = u.kick();
        let made = u.run("arrange.move", json!({"clips": [clip.id.0], "by": clip.length * 2, "copy": true}));
        let later = ClipId(made["clips"][0].as_u64().unwrap());
        u.run("arrange.drag_mode", json!({"mode": mode}));
        let from = u.point(track, u.clip(later).start + clip.length / 2, 0.6);
        let to = u.point(track, clip.end() + clip.length / 4, 0.6);
        u.drag(from, to, Modifiers::NONE);
        let (a, b) = (u.clip(clip.id), u.clip(later));
        assert!(b.start < clip.end());
        assert_eq!(a.end() > b.start, crossfades, "{mode}");
        assert_eq!(b.fade_in.len > 0, crossfades, "{mode}");
    }
}

#[test]
fn the_tools_erase_split_mute_and_fade() {
    let mut u = Hand::new();
    let (track, clip) = u.kick();
    let middle = u.point(track, clip.start + clip.length / 2, 0.6);
    u.tool(ArrangeTool::Mute);
    u.click(middle, Modifiers::NONE);
    assert!(u.clip(clip.id).muted);
    u.tool(ArrangeTool::Fade);
    u.drag(u.point(track, clip.start, 0.6) + vec2(2.0, 0.0), middle, Modifiers::NONE);
    assert!(u.clip(clip.id).fade_in.len > 0);
    u.tool(ArrangeTool::Scissors);
    u.click(u.point(track, clip.start + clip.length / 4, 0.6), OPTION);
    assert!(u.track("Kick").clips().len() >= 4, "Option goes on cutting equal pieces");
    u.tool(ArrangeTool::Eraser);
    let before = u.track("Kick").clips().len();
    u.click(middle + vec2(5.0, 0.0), Modifiers::NONE);
    assert_eq!(u.track("Kick").clips().len(), before - 1);
}

#[test]
fn the_marquee_takes_part_of_a_region_and_moves_it() {
    let mut u = Hand::new();
    let (track, clip) = u.kick();
    u.tool(ArrangeTool::Marquee);
    let at = |u: &Hand, part: i64| u.point(track, clip.start + clip.length * part / 8, 0.6);
    u.drag(at(&u, 2), at(&u, 4), Modifiers::NONE);
    assert!(u.selected().is_empty());
    let part = u.session().edit.selection;
    assert!(part.start > clip.start && part.end < clip.end());
    u.drag(at(&u, 3), at(&u, 19), Modifiers::NONE);
    let clips = u.track("Kick").clips();
    assert_eq!(clips.len(), 3);
    assert_eq!(clips[2].length, part.len());
    assert!(clips[2].start > clip.end());
}

#[test]
fn automation_points_come_with_a_click_move_with_a_drag_and_go_with_option() {
    let mut u = Hand::new();
    let (track, clip) = u.kick();
    u.run("track.view", json!({"track": track.0, "view": "volume"}));
    let count = |u: &Hand| u.track("Kick").lane(&soundcraft_model::AutoParam::Volume).map_or(0, |l| l.points.len());
    let points = |u: &Hand| u.track("Kick").lane(&soundcraft_model::AutoParam::Volume).unwrap().points.clone();
    let value = |v: f64, at: i64| json!({"track": track.0, "param": "volume", "at": at, "value": v});
    u.run("automation.clear", json!({"track": track.0, "param": "volume"}));
    for (v, at) in [(-10.0, 0), (-10.0, clip.end() + clip.length * 3)] {
        u.run("automation.set_point", value(v, at));
    }
    // The line is level, so it is where one of its values is drawn.
    let y = (0..100)
        .map(|k| k as f32 / 100.0)
        .find(|k| {
            let p = u.point(track, clip.start, *k);
            u.h.hover_at(p);
            u.h.run_steps(1);
            u.h.output().platform_output.cursor_icon == egui::CursorIcon::ResizeVertical
        })
        .expect("the line can be grabbed somewhere")
        + 0.05;
    u.click(u.point(track, clip.end(), y), Modifiers::NONE);
    assert_eq!(count(&u), 3);
    let steps = u.undo_steps();
    let from = u.point(track, clip.end(), y);
    u.drag(from, from + vec2(30.0, 25.0), Modifiers::NONE);
    let p = points(&u)[1];
    assert!(p.at > clip.end() && p.value < -10.0, "it goes later and down");
    assert_eq!(u.undo_steps(), steps + 1);
    // The line on from it takes both its ends down.
    let last = points(&u)[2];
    let half = u.point(track, (p.at + last.at) / 2, y) + vec2(0.0, 12.0);
    u.drag(half, half + vec2(0.0, 12.0), Modifiers::NONE);
    assert!(points(&u)[1].value < p.value && points(&u)[2].value < last.value);
    assert!((points(&u)[0].value + 10.0).abs() < 0.01);
    let left = count(&u);
    u.click(u.point(track, last.at, y) + vec2(0.0, 12.0), OPTION);
    assert_eq!(count(&u), left - 1);
}

#[test]
fn a_headers_name_opens_the_rename_dialog() {
    let mut u = Hand::new();
    let at = u.h.get_by_label("Kick track name").rect().center();
    u.h.hover_at(at);
    for _ in 0..2 {
        u.button(at, true, Modifiers::NONE);
        u.button(at, false, Modifiers::NONE);
    }
    u.h.run_steps(3);
    assert!(u.h.state().dialogs.open.is_some());
}

impl Hand {
    fn key(&mut self, key: egui::Key, m: Modifiers) {
        self.h.key_press_modifiers(m, key);
        self.h.run_steps(3);
    }
}

#[test]
fn the_arrows_walk_regions_and_tracks_and_with_option_move_regions() {
    let mut u = Hand::new();
    let (track, clip) = u.kick();
    let later = u.run("arrange.move", json!({"clips": [clip.id.0], "by": clip.length * 2, "copy": true}))["clips"][0].as_u64().unwrap();
    u.run("edit.select", json!({"clips": [clip.id.0]}));
    u.key(egui::Key::ArrowRight, Modifiers::NONE);
    assert_eq!(u.selected(), vec![ClipId(later)]);
    u.key(egui::Key::ArrowLeft, SHIFT);
    assert_eq!(u.selected().len(), 2);
    u.run("edit.select", json!({"clips": [clip.id.0]}));
    u.key(egui::Key::ArrowRight, OPTION);
    assert!(u.clip(clip.id).start > clip.start);
    u.key(egui::Key::ArrowDown, Modifiers::NONE);
    let below = u.session().edit.selected_tracks.clone();
    assert!(below.len() == 1 && below[0] != track);
    let of_it: Vec<ClipId> = u.session().track(below[0]).unwrap().clips().iter().map(|c| c.id).collect();
    assert_eq!(u.selected(), of_it, "a track is selected with its regions");
    u.key(egui::Key::ArrowUp, Modifiers::NONE);
    assert_eq!(u.session().edit.selected_tracks, vec![track]);
}

#[test]
fn a_studio_key_can_be_given_to_something_else_and_its_command_another_key() {
    let mut u = Hand::new();
    let mixer = |u: &Hand| u.h.state().ui.studio.shows(soundcraft_ui_egui::studio::Pane::parse("mixer").unwrap());
    let now = u.run("ui.shortcut", json!({"command": "studio.mixer"}));
    assert_eq!(now["default"], "X", "the layout's keys are the defaults while it is up");
    u.run("ui.shortcut", json!({"command": "studio.mixer", "shortcut": "Q"}));
    u.key(egui::Key::X, Modifiers::NONE);
    assert!(!mixer(&u));
    u.key(egui::Key::Q, Modifiers::NONE);
    assert!(mixer(&u));
    u.run("ui.shortcut", json!({"command": "studio.library", "shortcut": "K"}));
    let click = u.session().edit.click;
    u.key(egui::Key::K, Modifiers::NONE);
    assert_eq!(u.session().edit.click, click, "K is the library's now");
}

#[test]
fn z_fits_the_selection_and_goes_back_and_t_twice_is_the_pointer() {
    let mut u = Hand::new();
    let (_, clip) = u.kick();
    let zoom = |u: &Hand| u.session().edit.zoom.samples_per_px;
    let before = zoom(&u);
    u.run("edit.select", json!({"clips": [clip.id.0]}));
    u.key(egui::Key::Z, Modifiers::NONE);
    let app = u.h.state();
    let tl = rect(app.edit_layout.timeline);
    let (a, b) = (x_of(app.engine.session(), tl, clip.start), x_of(app.engine.session(), tl, clip.end()));
    assert!(tl.min.x <= a && b <= tl.max.x && b - a > tl.width() / 2.0);
    u.key(egui::Key::Z, Modifiers::NONE);
    assert_eq!(zoom(&u), before);
    u.key(egui::Key::T, Modifiers::NONE);
    u.key(egui::Key::I, Modifiers::NONE);
    assert_eq!(u.h.state().ui.studio.tool, ArrangeTool::Scissors);
    u.key(egui::Key::T, Modifiers::NONE);
    u.key(egui::Key::T, Modifiers::NONE);
    assert_eq!(u.h.state().ui.studio.tool, ArrangeTool::Pointer);
}

#[test]
fn a_header_click_takes_the_tracks_regions_and_a_drag_over_the_mute_buttons_mutes_each() {
    let mut u = Hand::new();
    let name = u.h.get_by_label("Kick track name").rect().center();
    u.click(name, Modifiers::NONE);
    let regions: Vec<ClipId> = u.track("Kick").clips().iter().map(|c| c.id).collect();
    assert_eq!(u.selected(), regions);
    u.click(u.h.get_by_label("Snare track name").rect().center(), OPTION);
    assert_eq!(u.selected(), regions, "Option leaves the regions alone");
    let (from, to) = (u.h.get_by_label("Mute Kick").rect().center(), u.h.get_by_label("Mute Snare").rect().center());
    let steps = u.undo_steps();
    u.drag(from, to, Modifiers::NONE);
    assert!(u.track("Kick").mixer.mute && u.track("Snare").mixer.mute);
    assert_eq!(u.undo_steps(), steps + 1);
}

/// A double-click under the headers makes another track like the selected one, below it.
#[test]
fn a_double_click_under_the_headers_adds_a_track_below_the_selected_one() {
    let mut hand = Hand::new();
    let names: Vec<u64> = hand.session().tracks.iter().filter(|t| t.name != "Kick" && t.name != "Keys").map(|t| t.id.0).collect();
    hand.run("track.delete", json!({"tracks": names}));
    let keys = hand.track("Keys").id;
    // Keys goes first, so that below it isn't also last.
    hand.run("track.move", json!({"track": keys.0, "to": 0}));
    hand.run("edit.select", json!({"tracks": [keys.0]}));
    let app = hand.h.state();
    let tl = rect(app.edit_layout.timeline);
    let under = pos2(tl.min.x - 60.0, rect(app.edit_layout.rows.last().unwrap().1).max.y + 80.0);
    let steps = hand.undo_steps();
    for pressed in [true, false, true, false] {
        hand.button(under, pressed, Modifiers::NONE);
    }
    hand.h.run_steps(3);
    let s = hand.session();
    assert_eq!(s.tracks.len(), 3);
    assert_eq!((s.tracks[0].id, s.tracks[1].kind), (keys, hand.track("Keys").kind), "the new one is under the selected one, of its kind");
    assert_eq!(s.edit.selected_tracks, [s.tracks[1].id]);
    assert_eq!(hand.undo_steps(), steps + 1);
}

/// The menu of a region that isn't selected is for that region, not for what was selected before.
#[test]
fn the_menu_of_a_region_selects_it() {
    let mut hand = Hand::new();
    let kick = hand.track("Kick").clone();
    let clip = kick.clips()[0].clone();
    let other = hand.track("Bass").clips()[0].id;
    hand.run("edit.select", json!({"clips": [other.0]}));
    let at = hand.point(kick.id, clip.start + clip.length / 2, 0.6);
    for pressed in [true, false] {
        hand.h.event(Event::PointerMoved(at));
        hand.h.event(Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE });
        hand.h.run_steps(2);
    }
    assert_eq!(hand.selected(), [clip.id]);
    hand.h.get_by_label_contains("Mute/Unmute").click();
    hand.h.run_steps(3);
    assert!(hand.clip(clip.id).muted && !hand.clip(other).muted);
}
