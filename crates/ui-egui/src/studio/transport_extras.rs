//! What the control bar's keys and display do beyond a click: menus on a right-click (or the Menu key), Stop a second
//! time, Command on Rewind and Forward, and the position, which is dragged or typed.

use crate::SoundApp;
use crate::theme::Tokens;
use egui::{Key, Modifiers, Rect, Response, Sense, Ui, pos2, vec2};
use serde_json::{Value, json};
use soundcraft_time::{Samples, TICKS_PER_QUARTER};

/// Points of drag to a step of the position.
const STEP: f32 = 6.0;

fn run(app: &mut SoundApp, id: &str, params: Value) {
    if let Err(e) = app.run(id, params) {
        app.ui.say(e);
    }
}

/// What Stop runs: it stops; stopped already, it goes to the start of the cycle while cycle is on, else to the start.
pub(super) fn stop(app: &SoundApp) -> (&'static str, Value) {
    if app.is_playing() || app.engine.transport.recording {
        return ("transport.stop", json!({}));
    }
    match super::cycle::active(app.engine.session()) {
        Some(r) => ("transport.locate", json!({"at": r.start})),
        None => ("transport.rtz", json!({})),
    }
}

/// What Rewind (`bars` -1) or Forward (1) runs: a bar, or with Command the previous or next marker.
pub(super) fn step(ui: &Ui, bars: i64) -> (&'static str, Value) {
    match (ui.input(|i| i.modifiers.command), bars < 0) {
        (false, _) => ("studio.step", json!({"bars": bars})),
        (true, true) => ("markers.previous", json!({})),
        (true, false) => ("markers.next", json!({})),
    }
}

/// Opens `add` on a right-click of `resp`, or with the Menu key or Shift+F10 while it has the keyboard.
pub(super) fn menu(ui: &Ui, resp: &Response, add: impl FnOnce(&mut Ui)) {
    let popup_id = egui::Popup::default_response_id(resp);
    let keyed = resp.has_focus() && ui.input_mut(|i| i.consume_key(Modifiers::SHIFT, Key::F10) || i.consume_key(Modifiers::NONE, Key::Menu));
    let popup = if keyed || egui::Popup::is_id_open(ui.ctx(), popup_id) && !resp.secondary_clicked() {
        egui::Popup::menu(resp).open_memory(keyed.then_some(egui::SetOpenCommand::Bool(true)))
    } else {
        egui::Popup::context_menu(resp)
    };
    popup.show(add);
}

/// A menu item that switches a command's toggle.
fn check(app: &mut SoundApp, ui: &mut Ui, label: &str, mut on: bool, command: &str) {
    if ui.checkbox(&mut on, crate::localization::text(label)).changed() {
        run(app, command, json!({"value": on}));
        ui.close();
    }
}

fn dialog(app: &mut SoundApp, ui: &mut Ui, label: &str, command: &str) {
    if ui.button(crate::localization::text(label)).clicked() {
        let _ = crate::dialogs::open_or_refuse(app, command);
        ui.close();
    }
}

/// The settings behind the Metronome, Record and Cycle keys.
pub(super) fn settings(app: &mut SoundApp, ui: &Ui, resp: &Response, command: &str) {
    let e = app.engine.session().edit.clone();
    match command {
        "options.click" | "options.countoff" => menu(ui, resp, |ui| {
            check(app, ui, "Click", e.click, "options.click");
            check(app, ui, "Count-In", e.countoff, "options.countoff");
            for bars in [1, 2, 4] {
                let label = crate::localized_format!("Count in bars: {bars}", bars = bars);
                if ui.radio(e.countoff_bars == bars, label).clicked() {
                    run(app, "setup.click_countoff", json!({"countoff_bars": bars}));
                    ui.close();
                }
            }
            ui.separator();
            dialog(app, ui, "Click Settings...", "setup.click_countoff");
        }),
        "transport.record" => menu(ui, resp, |ui| {
            check(app, ui, "Count-In", e.countoff, "options.countoff");
            check(app, ui, "Punch Recording", e.quickpunch, "options.quickpunch");
            check(app, ui, "Pre/Post-Roll", e.pre_post_roll, "options.pre_post_roll");
            check(app, ui, "Loop Record", e.loop_record, "options.loop_record");
        }),
        "studio.cycle" => menu(ui, resp, |ui| {
            check(app, ui, "Loop Record", e.loop_record, "options.loop_record");
            if ui.button(crate::localization::text("Cycle the Selection")).clicked() {
                run(app, "studio.cycle_selection", json!({}));
                ui.close();
            }
        }),
        _ => {}
    }
}

/// Ticks of one step of the position's `part`: bar, beat, division or tick.
fn unit(app: &SoundApp, at: Samples, part: usize) -> i64 {
    let s = app.engine.session();
    let meter = s.tempo.meter_at_tick(s.tempo.samples_to_ticks(at, s.sample_rate));
    let beat = TICKS_PER_QUARTER * 4 / i64::from(meter.denominator.max(1));
    match part {
        0 => beat * i64::from(meter.numerator),
        1 => beat,
        2 => TICKS_PER_QUARTER / 4,
        _ => 1,
    }
}

fn moved(app: &SoundApp, from: Samples, part: usize, steps: i64) -> Samples {
    let s = app.engine.session();
    let tick = s.tempo.samples_to_ticks(from, s.sample_rate).saturating_add(steps.saturating_mul(unit(app, from, part)));
    s.tempo.tick_to_samples(tick.max(0), s.sample_rate)
}

/// The position in the display: drag its bar, beat, division or tick digits up and down to move the playhead,
/// double-click it (or Enter) to type a position, or move by beats with the arrow keys (Shift: bars).
pub(super) fn position(app: &mut SoundApp, ui: &mut Ui, r: Rect, edges: [f32; 3], said: &str) {
    let id = ui.scope_id().with("studio_position");
    if typing(app, ui, r, id) {
        return;
    }
    let resp = ui.interact(r, id, Sense::click_and_drag());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, said));
    crate::widgets::show_focus(ui.painter(), r, &resp);
    let drag = id.with("drag");
    if resp.drag_started()
        && let Some(p) = resp.interact_pointer_pos()
    {
        let origin = ui.input(|i| i.pointer.press_origin()).unwrap_or(p);
        let part = edges.iter().filter(|x| origin.x > **x).count();
        ui.data_mut(|d| d.insert_temp(drag, (part, origin.y, app.position())));
    }
    if resp.dragged()
        && let Some(p) = resp.interact_pointer_pos()
        && let Some((part, y, from)) = ui.data(|d| d.get_temp::<(usize, f32, Samples)>(drag))
    {
        let at = moved(app, from, part, ((y - p.y) / STEP) as i64);
        if at != app.position() {
            run(app, "studio.locate", json!({"at": at}));
        }
    }
    let mut enter = false;
    if resp.has_focus() {
        ui.memory_mut(|m| m.set_focus_lock_filter(id, egui::EventFilter { vertical_arrows: true, ..Default::default() }));
        let (up, down, shift) = ui.input_mut(|i| {
            let shift = i.modifiers.shift;
            let m = if shift { Modifiers::SHIFT } else { Modifiers::NONE };
            (i.consume_key(m, Key::ArrowUp), i.consume_key(m, Key::ArrowDown), shift)
        });
        if up || down {
            let at = moved(app, app.position(), usize::from(!shift), if up { 1 } else { -1 });
            run(app, "studio.locate", json!({"at": at}));
        }
        enter = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
    }
    if resp.double_clicked() || enter {
        let [bar, beat, div, tick] = super::control_bar::position_parts(app.engine.session(), app.position());
        let text = format!("{bar}|{beat}|{}", (div - 1) * TICKS_PER_QUARTER / 4 + tick - 1);
        ui.data_mut(|d| d.insert_temp(id.with("typed"), (text, true)));
    }
    resp.on_hover_text(crate::localization::text("Drag the digits to move the playhead, or double-click to type a position"));
}

/// The field a position is typed into, while there is one.
fn typing(app: &mut SoundApp, ui: &mut Ui, r: Rect, id: egui::Id) -> bool {
    let key = id.with("typed");
    let Some((mut text, fresh)) = ui.data(|d| d.get_temp::<(String, bool)>(key)) else { return false };
    let field = Rect::from_center_size(pos2(r.center().x, r.min.y + 17.0), vec2(r.width() - 16.0, 24.0));
    let edit = egui::TextEdit::singleline(&mut text).font(crate::theme::mono(18.0)).text_color(Tokens::current().text);
    let resp = ui.put(field, edit).accessible_name(crate::localization::text("Position (bar|beat|tick)"));
    if fresh {
        resp.request_focus();
    }
    if resp.lost_focus() {
        if ui.input(|i| i.key_pressed(Key::Enter)) && !text.trim().is_empty() {
            run(app, "transport.locate", json!({"at": text.trim()}));
        }
        ui.data_mut(|d| d.remove::<(String, bool)>(key));
    } else {
        ui.data_mut(|d| d.insert_temp(key, (text, false)));
    }
    true
}
