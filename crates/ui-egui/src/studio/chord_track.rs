//! The chord track among the global tracks: chords as blocks on the timeline, and the picker that names them. Everything
//! it changes goes through the `chords.*` commands.

use crate::SoundApp;
use crate::edit_window::{sample_at, x_of};
use crate::theme::Tokens;
use egui::{Align2, Key, Rect, Sense, Stroke, StrokeKind, Ui, pos2};
use serde_json::{Value, json};
use soundcraft_engine::cmd::chord_parts::following;
use soundcraft_engine::cmd::chords::{PROGRESSIONS, diatonic, list};
use soundcraft_mix::tonality_at;
use soundcraft_model::chords::{Chord, ChordEvent};
use soundcraft_model::{ClipContent, Session};

pub(super) const HEIGHT: f32 = 24.0;
/// How near the right end of a chord a press resizes it.
const EDGE: f32 = 7.0;

/// The chord being named: an existing one, or a new one at `at`.
#[derive(Clone, Default)]
struct Picker {
    id: Option<u64>,
    at: i64,
    text: String,
    refused: bool,
    opened: bool,
}

/// A chord held by the pointer.
#[derive(Clone, Copy)]
struct Drag {
    id: u64,
    resize: bool,
    /// Ticks from the chord's start to where it was taken hold of.
    grab: i64,
    at: i64,
    len: i64,
}

fn picker_id() -> egui::Id {
    egui::Id::unique("chord_picker")
}

fn drag_id() -> egui::Id {
    egui::Id::unique("chord_drag")
}

fn open_picker(ui: &Ui, id: Option<u64>, at: i64, text: String) {
    ui.ctx().data_mut(|d| d.insert_temp(picker_id(), Picker { id, at, text, refused: false, opened: false }));
}

fn run(app: &mut SoundApp, id: &str, p: Value) -> bool {
    match app.run(id, p) {
        Ok(_) => true,
        Err(e) => {
            app.ui.say(crate::localization::error_text(&e));
            false
        }
    }
}

fn tick_at(s: &Session, tl: Rect, x: f32) -> i64 {
    s.tempo.samples_to_ticks(sample_at(s, tl, x).max(0), s.sample_rate)
}

fn x_at(s: &Session, tl: Rect, tick: i64) -> f32 {
    x_of(s, tl, s.tempo.tick_to_samples(tick, s.sample_rate))
}

fn beat(s: &Session, tick: i64) -> i64 {
    let meter = s.tempo.meter_at_tick(tick);
    (meter.ticks_per_bar() / i64::from(meter.numerator.max(1))).max(1)
}

/// `tick` on the nearest beat of its bar.
fn on_beat(s: &Session, tick: i64) -> i64 {
    let start = s.tempo.bar_start_tick(s.tempo.bar_beat_at_tick(tick).bar);
    let beat = beat(s, tick);
    start + (tick - start + beat / 2).div_euclid(beat) * beat
}

/// The start of the bar `tick` is in.
fn bar_of(s: &Session, tick: i64) -> i64 {
    s.tempo.bar_start_tick(s.tempo.bar_beat_at_tick(tick).bar)
}

pub(super) fn lane(app: &mut SoundApp, ui: &mut Ui, area: Rect, tl: Rect, row: Rect) {
    let t = Tokens::current();
    let s = app.engine.session_arc();
    let painter = ui.painter().with_clip_rect(row);
    ui.painter().hline(area.x_range(), row.min.y, Stroke::new(1.0, t.border));
    let label = crate::localization::text("Chords");
    ui.painter().text(pos2(area.min.x + 10.0, row.center().y), Align2::LEFT_CENTER, label, crate::theme::regular(11.0), t.ruler_text);

    let back = ui.interact(row, egui::Id::unique("chord_lane"), Sense::click());
    back.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, crate::localization::text("Chord track: double-click to add a chord")));
    crate::widgets::show_focus(ui.painter(), row, &back);
    let pencil = app.ui.studio.tool == super::tools::ArrangeTool::Pencil;
    let pointed = back.interact_pointer_pos().map(|p| tick_at(&s, tl, p.x));
    let add_here = back.double_clicked() || pencil && back.clicked();
    // From the keyboard, a new chord goes where the playhead is.
    let keyed = back.has_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    if add_here || keyed {
        let here = pointed.filter(|_| !keyed).unwrap_or_else(|| s.tempo.samples_to_ticks(app.position().max(0), s.sample_rate));
        open_picker(ui, None, bar_of(&s, here), String::new());
    }
    let place = back.id.with("at");
    if back.secondary_clicked()
        && let Some(tick) = pointed
    {
        ui.data_mut(|d| d.insert_temp(place, bar_of(&s, tick)));
    }
    back.context_menu(|ui| {
        let at = ui.data(|d| d.get_temp::<i64>(place)).unwrap_or_default();
        lane_menu(app, ui, &s, at);
    });

    let mut drag = ui.data(|d| d.get_temp::<Drag>(drag_id()));
    let view = View { s: &s, painter: painter.clone(), tl, row };
    let chords = list(&s);
    if chords.is_empty() {
        let hint = crate::localization::text("Double-click to add a chord, or right-click for progressions");
        painter.text(pos2(tl.min.x + 10.0, row.center().y), Align2::LEFT_CENTER, hint, crate::theme::regular(11.0), t.text_dim);
    }
    for c in chords {
        chord(app, ui, &view, &c, &mut drag);
    }
    if let Some(d) = drag {
        // The chord being dragged, where letting go would put it.
        let ghost = Rect::from_min_max(pos2(x_at(&s, tl, d.at), row.min.y + 2.0), pos2(x_at(&s, tl, d.at + d.len), row.max.y - 2.0));
        painter.rect_stroke(ghost, 3.0, Stroke::new(1.5, t.selection_edge), StrokeKind::Inside);
    }
    picker(app, ui.ctx(), &s, row);
}

/// Where the blocks are drawn.
struct View<'a> {
    s: &'a Session,
    painter: egui::Painter,
    tl: Rect,
    row: Rect,
}

fn chord(app: &mut SoundApp, ui: &mut Ui, view: &View, c: &ChordEvent, drag: &mut Option<Drag>) {
    let t = Tokens::current();
    let &View { s, ref painter, tl, row } = view;
    let (x0, x1) = (x_at(s, tl, c.at), x_at(s, tl, c.at + c.len));
    if x1 < row.min.x || x0 > row.max.x {
        return;
    }
    let r = Rect::from_min_max(pos2(x0 + 0.5, row.min.y + 2.0), pos2((x1 - 0.5).max(x0 + 4.0), row.max.y - 2.0));
    let id = egui::Id::unique(("chord", c.id));
    let resp = ui.interact(r.intersect(row), id, Sense::click_and_drag());
    let bar = s.tempo.bar_beat_at_tick(c.at).bar;
    let spoken = crate::localized_format!("Chord {name}, bar {bar}", name = c.symbol, bar = bar);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &spoken));
    let fill = if resp.hovered() || resp.has_focus() { crate::widgets::shade(t.accent_dark, 0.12) } else { t.accent_dark };
    painter.rect(r, 3.0, fill, Stroke::new(1.0, t.border_light), StrokeKind::Inside);
    painter.with_clip_rect(r.shrink(2.0)).text(
        pos2(r.min.x + 6.0, r.center().y),
        Align2::LEFT_CENTER,
        &c.symbol,
        crate::theme::regular(12.0),
        t.text_on(fill),
    );
    crate::widgets::show_focus(painter, r, &resp);
    let near_end = |x: f32| x > r.max.x - EDGE;
    if resp.hover_pos().is_some_and(|p| near_end(p.x)) {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }

    // The chord sounds while it is pressed.
    let sounding = id.with("sounding");
    let was = ui.data(|d| d.get_temp::<bool>(sounding)).unwrap_or(false);
    let pressed = resp.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_down());
    if pressed != was {
        ui.data_mut(|d| d.insert_temp(sounding, pressed));
        let _ = app.run("chords.audition", json!({"on": pressed, "symbol": c.symbol}));
    }

    if resp.clicked() {
        resp.request_focus();
    }
    if resp.drag_started_by(egui::PointerButton::Primary)
        && let Some(p) = ui.input(|i| i.pointer.press_origin())
    {
        *drag = Some(Drag { id: c.id, resize: near_end(p.x), grab: tick_at(s, tl, p.x) - c.at, at: c.at, len: c.len });
    }
    if let Some(d) = drag.as_mut().filter(|d| d.id == c.id) {
        if let Some(p) = resp.interact_pointer_pos() {
            let here = tick_at(s, tl, p.x);
            if d.resize {
                d.len = (on_beat(s, here) - c.at).max(beat(s, c.at));
            } else {
                d.at = on_beat(s, here - d.grab).max(0);
            }
        }
        ui.data_mut(|data| data.insert_temp(drag_id(), *d));
        if resp.drag_stopped() {
            let d = *d;
            ui.data_mut(|data| data.remove::<Drag>(drag_id()));
            *drag = None;
            if d.resize && d.len != c.len {
                run(app, "chords.set", json!({"id": c.id, "len": d.len}));
            } else if !d.resize && d.at != c.at {
                let copy = ui.input(|i| i.modifiers.alt);
                run(app, if copy { "chords.duplicate" } else { "chords.set" }, json!({"id": c.id, "at": d.at}));
            }
        }
    }
    if resp.double_clicked() {
        open_picker(ui, Some(c.id), c.at, c.symbol.clone());
    }
    if resp.has_focus() {
        ui.memory_mut(|m| m.set_focus_lock_filter(id, egui::EventFilter { horizontal_arrows: true, ..Default::default() }));
        let (delete, enter, left, right) = ui.input(|i| {
            let pressed = |k| i.key_pressed(k);
            (pressed(Key::Delete) || pressed(Key::Backspace), pressed(Key::Enter), pressed(Key::ArrowLeft), pressed(Key::ArrowRight))
        });
        if delete {
            run(app, "chords.delete", json!({"id": c.id}));
        } else if enter {
            open_picker(ui, Some(c.id), c.at, c.symbol.clone());
        } else if left || right {
            let step = if right { beat(s, c.at) } else { -beat(s, c.at) };
            run(app, "chords.set", json!({"id": c.id, "at": (c.at + step).max(0)}));
        }
    }
    resp.context_menu(|ui| {
        if ui.button(crate::localization::text("Change Chord...")).clicked() {
            open_picker(ui, Some(c.id), c.at, c.symbol.clone());
            ui.close();
        }
        if ui.button(crate::localization::text("Copy After")).clicked() {
            run(app, "chords.duplicate", json!({"id": c.id}));
            ui.close();
        }
        if ui.button(crate::localization::text("Delete Chord")).clicked() {
            run(app, "chords.delete", json!({"id": c.id}));
            ui.close();
        }
    });
}

fn lane_menu(app: &mut SoundApp, ui: &mut Ui, s: &Session, at: i64) {
    let text = crate::localization::text;
    if ui.button(text("Add Chord...")).clicked() {
        open_picker(ui, None, at, String::new());
        ui.close();
    }
    let midi = s.edit.selected_clips.iter().filter_map(|id| s.find_clip(*id)).any(|(_, c)| matches!(c.content, ClipContent::Midi { .. }));
    let from = ui.add_enabled(midi, egui::Button::new(text("Chords From Selected Regions")));
    if from.on_disabled_hover_text(text("Select a MIDI region first")).clicked() {
        run(app, "chords.from_midi", json!({}));
        ui.close();
    }
    ui.add_enabled_ui(!list(s).is_empty(), |ui| {
        ui.menu_button(text("Add Next Chord"), |ui| next_menu(app, ui, s));
        if ui.button(text("Write Bass and Pad")).clicked() {
            run(app, "chords.write_parts", json!({}));
            ui.close();
        }
    });
    ui.menu_button(text("Insert Progression"), |ui| {
        for p in &PROGRESSIONS {
            if ui.button(text(p.name)).clicked() {
                run(app, "chords.insert_progression", json!({"name": p.name, "at": at}));
                ui.close();
            }
        }
    });
}

/// The likely chords to go on with; one of them is added after the last chord, as long as it.
fn next_menu(app: &mut SoundApp, ui: &mut Ui, s: &Session) {
    let Some(last) = list(s).pop() else { return };
    let chord = soundcraft_model::chords::Chord::parse(&last.symbol);
    for symbol in following(tonality_at(s, last.at), chord.as_ref()) {
        if ui.button(symbol.as_str()).clicked() {
            run(app, "chords.add", json!({"symbol": symbol, "at": last.at + last.len, "len": last.len}));
            ui.close();
        }
    }
}

/// The window that names a chord: a field to type it in, and the chords of the key.
fn picker(app: &mut SoundApp, ctx: &egui::Context, s: &Session, row: Rect) {
    let Some(mut state) = ctx.data(|d| d.get_temp::<Picker>(picker_id())) else { return };
    let text = crate::localization::text;
    let mut open = true;
    let mut chosen: Option<String> = None;
    let mut delete = false;
    let title = if state.id.is_some() { text("Change Chord") } else { text("Add Chord") };
    let x = x_at(s, row, state.at).clamp(row.min.x, (row.max.x - 300.0).max(row.min.x));
    egui::Window::new(title)
        .id(picker_id().with("window"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_pos(pos2(x, row.max.y + 8.0))
        .show(ctx, |ui| {
            ui.set_width(280.0);
            let mut enter = false;
            ui.horizontal(|ui| {
                let field = ui.add(egui::TextEdit::singleline(&mut state.text).hint_text("F#m7/E").desired_width(190.0));
                field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, text("Chord name")));
                if !std::mem::replace(&mut state.opened, true) {
                    field.request_focus();
                }
                enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                enter |= ui.button(text("OK")).clicked();
            });
            if enter {
                state.refused = Chord::parse(&state.text).is_none();
                if !state.refused {
                    chosen = Some(state.text.trim().to_string());
                }
            }
            if state.refused {
                let said = ui.label(egui::RichText::new(text("Not a chord name")).color(Tokens::current().text).strong());
                ui.ctx().accesskit_node_builder(said.id, |node| node.set_live(egui::accesskit::Live::Polite));
            }
            ui.label(egui::RichText::new(text("In this key")).color(Tokens::current().text_dim));
            let all = diatonic(tonality_at(s, state.at));
            // Triads, then sevenths.
            for half in all.chunks(all.len().div_ceil(2).max(1)) {
                ui.horizontal_wrapped(|ui| {
                    for symbol in half {
                        if ui.button(symbol).clicked() {
                            chosen = Some(symbol.clone());
                        }
                    }
                });
            }
            if state.id.is_some() && ui.button(text("Delete Chord")).clicked() {
                delete = true;
            }
        });
    if ctx.input(|i| i.key_pressed(Key::Escape)) {
        open = false;
    }
    let done = if delete {
        state.id.is_some_and(|id| run(app, "chords.delete", json!({"id": id})))
    } else if let Some(symbol) = chosen {
        match state.id {
            Some(id) => run(app, "chords.set", json!({"id": id, "symbol": symbol})),
            None => run(app, "chords.add", json!({"symbol": symbol, "at": state.at})),
        }
    } else {
        false
    };
    ctx.data_mut(|d| {
        if done || !open {
            d.remove::<Picker>(picker_id());
        } else {
            d.insert_temp(picker_id(), state);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Services;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    fn harness() -> Harness<'static, SoundApp> {
        let mut engine = soundcraft_engine::demo::demo_engine();
        engine.execute("chords.add", &json!({"symbol": "Am", "bar": 3})).unwrap();
        let mut app = SoundApp::new(engine, None, Services::default());
        app.ui.layout = super::super::LayoutStyle::Studio;
        app.ui.studio.global_tracks = true;
        let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).with_max_steps(60).build_ui_state(
            |ui, app: &mut SoundApp| {
                let ctx = ui.ctx().clone();
                app.logic(&ctx);
                app.ui(ui);
            },
            app,
        );
        h.run_steps(4);
        h
    }

    fn chords(h: &Harness<'static, SoundApp>) -> Vec<(i64, String)> {
        list(h.state().engine.session()).into_iter().map(|c| (c.at, c.symbol)).collect()
    }

    #[test]
    fn a_chord_block_moves_and_goes_from_the_keyboard_and_opens_its_name() {
        let mut h = harness();
        let before = chords(&h);
        h.get_by_label("Chord Am, bar 3").focus();
        h.run_steps(2);
        h.key_press(Key::ArrowRight);
        h.run_steps(3);
        assert!(chords(&h)[0].0 > before[0].0, "moved later: {:?}", chords(&h));
        h.get_by_label_contains("Chord Am").focus();
        h.run_steps(2);
        h.key_press(Key::Enter);
        h.run_steps(3);
        assert!(h.query_by_label("Chord name").is_some(), "Enter opens the picker");
        h.key_press(Key::Escape);
        h.run_steps(3);
        h.get_by_label_contains("Chord Am").focus();
        h.run_steps(2);
        h.key_press(Key::Delete);
        h.run_steps(3);
        assert!(chords(&h).is_empty(), "{:?}", chords(&h));
    }
}
