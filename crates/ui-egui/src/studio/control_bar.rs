//! The control bar across the window's top: pane toggles, transport, the display and the master volume; and the toolbar
//! row that opens under it.

use super::controls::{Face, Level, key, level_slider};
use super::icons::Icon;
use super::state::{Bottom, Pane, Right};
use super::{cycle, keys, transport_extras as extras};
use crate::SoundApp;
use crate::theme::Tokens;
use egui::{Align2, Color32, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use serde_json::{Value, json};
use soundcraft_model::TrackKind;

const KEY: egui::Vec2 = vec2(34.0, 28.0);
const GAP: f32 = 3.0;

const LEFT: [(Pane, Icon); 6] = [
    (Pane::Library, Icon::Library),
    (Pane::Inspector, Icon::Inspector),
    (Pane::Toolbar, Icon::Toolbar),
    (Pane::Bottom(Bottom::QuickControls), Icon::QuickControls),
    (Pane::Bottom(Bottom::Mixer), Icon::Mixer),
    (Pane::Bottom(Bottom::Editors), Icon::Editors),
];
const RIGHT: [(Pane, Icon); 4] = [
    (Pane::Right(Right::ListEditors), Icon::ListEditors),
    (Pane::Right(Right::Notes), Icon::Notes),
    (Pane::Right(Right::LoopBrowser), Icon::Loops),
    (Pane::Right(Right::FileBrowser), Icon::Browser),
];

/// `n` keys side by side from `x`, centred on `y`.
fn row(x: f32, y: f32, i: usize) -> Rect {
    Rect::from_min_size(pos2(x + i as f32 * (KEY.x + GAP), y - KEY.y * 0.5), KEY)
}

fn width(n: usize) -> f32 {
    n as f32 * (KEY.x + GAP) - GAP
}

/// A key that runs a command, with the chord it has here in its tooltip.
struct Run<'a> {
    face: Face<'a>,
    name: &'a str,
    command: &'a str,
    params: Value,
    on: bool,
    lit: Color32,
}

impl Run<'_> {
    fn show(self, app: &mut SoundApp, ui: &mut Ui, r: Rect) {
        let chord = keys::chord_of(self.command, &self.params);
        let name = crate::localization::text(self.name);
        let resp = key(ui, r, &self.face, self.on, self.lit, name, chord.as_deref());
        extras::settings(app, ui, &resp, self.command);
        if resp.clicked()
            && let Err(e) = app.run(self.command, self.params)
        {
            app.ui.say(e);
        }
    }
}

fn pane_key(app: &mut SoundApp, ui: &mut Ui, r: Rect, pane: Pane, icon: Icon) {
    let on = app.ui.studio.shows(pane);
    let lit = Tokens::current().accent;
    let params = json!({"pane": pane.id()});
    Run { face: Face::Icon(icon), name: pane.label(), command: "studio.toggle_pane", params, on, lit }.show(app, ui, r);
}

pub(super) fn show(app: &mut SoundApp, ui: &mut Ui) {
    let t = Tokens::current();
    let c = t.studio;
    let bar = ui.max_rect();
    crate::widgets::vgradient(ui.painter(), bar, c.bar[0], c.bar[1]);
    let background = ui.interact(bar, ui.scope_id().with("studio_bar"), Sense::click());
    extras::menu(ui, &background, |ui| {
        let mut capture = app.ui.studio.capture_key;
        if ui.checkbox(&mut capture, crate::localization::text("Capture Recording Button")).changed() {
            if let Err(e) = app.run("studio.control_bar", json!({"capture": capture})) {
                app.ui.say(e);
            }
            ui.close();
        }
    });
    ui.painter().hline(bar.x_range(), bar.max.y - 0.5, Stroke::new(1.0, t.border));
    let y = bar.center().y;
    for (i, (pane, icon)) in LEFT.into_iter().enumerate() {
        pane_key(app, ui, row(bar.min.x + 12.0, y, i), pane, icon);
    }
    let left_end = bar.min.x + 12.0 + width(LEFT.len());
    let right_x = bar.max.x - 12.0 - width(RIGHT.len());
    for (i, (pane, icon)) in RIGHT.into_iter().enumerate() {
        pane_key(app, ui, row(right_x, y, i), pane, icon);
    }
    // The transport, the display and the two click keys go round the window's middle while there is room, then between
    // the ends. The master volume, then the display's last cells, give way in a narrow window.
    let capture = app.ui.studio.capture_key;
    let transport_keys = 6 + usize::from(capture);
    let (keys_w, clicks_w) = (width(transport_keys), width(2));
    let fixed = keys_w + clicks_w + 24.0;
    let volume_w = 128.0;
    let volume = right_x - left_end >= fixed + DISPLAY_LEAST + volume_w + 48.0;
    let room_right = if volume { right_x - volume_w - 28.0 } else { right_x - 14.0 };
    let display_w = (room_right - left_end - 14.0 - fixed).clamp(DISPLAY_LEAST, DISPLAY_W);
    let total = fixed + display_w;
    let x = (bar.center().x - total * 0.5).min(room_right - total).max(left_end + 14.0);
    transport(app, ui, x, y);
    let display = Rect::from_min_size(pos2(x + keys_w + 12.0, bar.min.y + 5.0), vec2(display_w, bar.height() - 11.0));
    show_display(app, ui, display);
    let e = &app.engine.session().edit;
    let (count_in, click) = (e.countoff, e.click);
    let x = display.max.x + 12.0;
    let params = json!({});
    Run { face: Face::Icon(Icon::CountIn), name: "Count-In", command: "options.countoff", params: params.clone(), on: count_in, lit: c.click_on }
        .show(app, ui, row(x, y, 0));
    Run { face: Face::Icon(Icon::Metronome), name: "Metronome", command: "options.click", params, on: click, lit: c.click_on }.show(
        app,
        ui,
        row(x, y, 1),
    );
    if volume {
        master_volume(app, ui, Rect::from_center_size(pos2(right_x - 14.0 - volume_w * 0.5, y), vec2(volume_w, 20.0)));
    }
}

fn transport(app: &mut SoundApp, ui: &mut Ui, x: f32, y: f32) {
    let c = Tokens::current().studio;
    let (playing, recording) = (app.is_playing(), app.engine.transport.recording);
    let cycle = cycle::active(app.engine.session()).is_some();
    let ((back, back_by), (on, on_by)) = (extras::step(ui, -1), extras::step(ui, 1));
    let (stop, stop_params) = extras::stop(app);
    let mut all = vec![
        Run { face: Face::Shared("rewind"), name: "Rewind", command: back, params: back_by, on: false, lit: c.play_on },
        Run { face: Face::Shared("ffwd"), name: "Forward", command: on, params: on_by, on: false, lit: c.play_on },
        Run { face: Face::Shared("stop"), name: "Stop", command: stop, params: stop_params, on: false, lit: c.play_on },
        Run { face: Face::Shared("play"), name: "Play", command: "transport.toggle", params: json!({}), on: playing, lit: c.play_on },
        Run { face: Face::Shared("record"), name: "Record", command: "transport.record", params: json!({}), on: recording, lit: c.record_on },
        Run { face: Face::Icon(Icon::Cycle), name: "Cycle", command: "studio.cycle", params: json!({}), on: cycle, lit: c.cycle_on },
    ];
    if app.ui.studio.capture_key {
        let face = Face::Icon(Icon::Capture);
        all.push(Run { face, name: "Capture Recording", command: "event.retrospective_record", params: json!({}), on: false, lit: c.record_on });
    }
    for (i, run) in all.into_iter().enumerate() {
        run.show(app, ui, row(x, y, i));
    }
}

const DISPLAY_W: f32 = 408.0;
/// Room for the position and the tempo.
const DISPLAY_LEAST: f32 = 262.0;
const POSITION_W: f32 = 186.0;
const TEMPO_W: f32 = 76.0;

/// The playhead's bar, beat, division (a sixteenth) and tick, all counted from 1.
pub(super) fn position_parts(s: &soundcraft_model::Session, at: soundcraft_time::Samples) -> [i64; 4] {
    let b = s.tempo.bar_beat_at(at, s.sample_rate);
    let sixteenth = soundcraft_time::TICKS_PER_QUARTER / 4;
    [b.bar, b.beat, b.tick / sixteenth + 1, b.tick % sixteenth + 1]
}

fn show_display(app: &mut SoundApp, ui: &mut Ui, r: Rect) {
    let c = Tokens::current().studio;
    let p = ui.painter().clone();
    p.rect(r, 6.0, c.display, Stroke::new(1.0, c.display_edge), StrokeKind::Outside);
    p.hline(r.x_range().shrink(6.0), r.max.y + 1.5, Stroke::new(1.0, Tokens::current().edge_light));
    let (digits_y, caption_y) = (r.min.y + 17.0, r.max.y - 8.0);
    let caption = |x: f32, text: &'static str| {
        p.text(pos2(x, caption_y), Align2::CENTER_CENTER, crate::localization::text(text), crate::theme::bold(8.5), c.display_label);
    };
    let s = app.engine.session_arc();
    let at = app.position();
    let count = count_in(app);
    if let Some(count) = &count {
        let place = Rect::from_min_max(r.min, pos2(r.min.x + POSITION_W, r.max.y));
        p.text(pos2(place.center().x, digits_y), Align2::CENTER_CENTER, count.beat.to_string(), crate::theme::mono(21.0), c.display_text);
        caption(place.center().x, "COUNT-IN");
        let track = Rect::from_center_size(pos2(place.center().x, r.min.y + 31.0), vec2(place.width() - 24.0, 3.0));
        p.rect_filled(track, 1.5, c.display_rule);
        p.rect_filled(track.with_max_x(track.min.x + track.width() * count.done), 1.5, c.record_on);
        ui.ctx().request_repaint();
    }
    let parts = position_parts(&s, at);
    let mut x = r.min.x + 12.0;
    let digits = [(3, 58.0, "BAR"), (1, 32.0, "BEAT"), (1, 32.0, "DIV"), (3, 48.0, "TICK")];
    for ((places, w, name), n) in digits.into_iter().zip(parts).filter(|_| count.is_none()) {
        // Leading places stay in view, dimmed, so the digits don't move.
        let text = n.to_string();
        let pad = "0".repeat(usize::saturating_sub(places, text.len()));
        let font = crate::theme::mono(21.0);
        let digit = p.layout_no_wrap("0".into(), font.clone(), c.display_text).size().x;
        let from = x + (w - digit * (pad.len() + text.len()) as f32) * 0.5;
        p.text(pos2(from, digits_y), Align2::LEFT_CENTER, &pad, font.clone(), c.display_rule);
        p.text(pos2(from + digit * pad.len() as f32, digits_y), Align2::LEFT_CENTER, &text, font, c.display_text);
        caption(x + w * 0.5, name);
        x += w;
    }
    let said = match &count {
        Some(count) => crate::localized_format!("Count-in: beat {beat}", beat = count.beat),
        None => crate::localized_format!(
            "Position: bar {bar}, beat {beat}, division {div}, tick {tick}",
            bar = parts[0],
            beat = parts[1],
            div = parts[2],
            tick = parts[3]
        ),
    };
    let place = Rect::from_min_max(r.min, pos2(r.min.x + POSITION_W, r.max.y));
    // Where the beat, division and tick digits start.
    let edges = [r.min.x + 70.0, r.min.x + 102.0, r.min.x + 134.0];
    extras::position(app, ui, place, edges, &said);
    let rule = |x: f32| p.vline(x, r.y_range().shrink(6.0), Stroke::new(1.0, c.display_rule));
    rule(r.min.x + POSITION_W);
    let tempo = Rect::from_min_size(pos2(r.min.x + POSITION_W, r.min.y), vec2(TEMPO_W, r.height()));
    tempo_cell(app, ui, tempo.with_max_y(r.max.y - 14.0));
    caption(tempo.center().x, "TEMPO");
    // What is left is for the meter and the key, each when it fits.
    let rest = tempo.right_top().x;
    let room = r.max.x - rest;
    if room >= 60.0 {
        rule(rest);
        let meter_w = if room >= 130.0 { 66.0 } else { room };
        let cell = Rect::from_min_size(pos2(rest, r.min.y), vec2(meter_w, r.height()));
        meter_cell(app, ui, cell.with_max_y(r.max.y - 14.0));
        caption(cell.center().x, "TIME");
        if room >= 130.0 {
            rule(cell.max.x);
            let cell = Rect::from_min_max(cell.right_top(), r.max);
            key_cell(app, ui, cell.with_max_y(r.max.y - 14.0));
            caption(cell.center().x, "KEY");
        }
    }
}

/// The count-in of the take about to start.
struct CountIn {
    /// The beat it is at, from 1.
    beat: i64,
    /// How much of it has played, from 0 to 1.
    done: f32,
}

/// Where the count-in is, from what the transport reports; `None` when none plays, or none is reported.
fn count_in(app: &SoundApp) -> Option<CountIn> {
    if !app.engine.transport.recording {
        return None;
    }
    let status = serde_json::to_value(app.engine.transport).ok()?;
    let s = app.engine.session();
    counted(status.get("count_in")?, s, app.position())
}

fn counted(status: &serde_json::Value, s: &soundcraft_model::Session, at: soundcraft_time::Samples) -> Option<CountIn> {
    let (bars, left) = (status.get("bars")?.as_i64()?, status.get("remaining")?.as_i64()?);
    let tick = s.tempo.samples_to_ticks(at, s.sample_rate);
    let meter = s.tempo.meter_at_tick(tick);
    let bpm = s.tempo.tempos().iter().rev().find(|e| e.tick <= tick).map_or(120.0, |e| e.bpm);
    let beat = s.sample_rate.as_f64() * 60.0 / bpm * 4.0 / f64::from(meter.denominator.max(1));
    let beats = bars.saturating_mul(i64::from(meter.numerator)).max(1);
    let played = (beats as f64 - left.max(0) as f64 / beat).clamp(0.0, beats as f64);
    Some(CountIn { beat: (played.floor() as i64 + 1).min(beats), done: (played / beats as f64) as f32 })
}

/// The tempo in effect at the playhead: drag it, or click and type.
fn tempo_cell(app: &mut SoundApp, ui: &mut Ui, r: Rect) {
    let t = Tokens::current();
    let s = app.engine.session();
    let tick = s.tempo.samples_to_ticks(app.position(), s.sample_rate);
    let (event, bpm) = s.tempo.tempos().iter().rev().find(|e| e.tick <= tick).map_or((0, 120.0), |e| (e.tick, e.bpm));
    let at = s.tempo.tick_to_samples(event, s.sample_rate);
    let mut c = ui.new_child(egui::UiBuilder::new().max_rect(r.shrink2(vec2(3.0, 2.0))));
    c.style_mut().override_font_id = Some(crate::theme::mono(16.0));
    let v = c.visuals_mut();
    v.override_text_color = Some(t.studio.display_text);
    for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active] {
        w.weak_bg_fill = Color32::TRANSPARENT;
        w.bg_stroke = Stroke::NONE;
    }
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, t.studio.display_rule);
    let mut value = bpm;
    let resp = c
        .add_sized(r.shrink2(vec2(3.0, 2.0)).size(), egui::DragValue::new(&mut value).speed(0.1).range(5.0..=1000.0).max_decimals(2))
        .accessible_name(crate::localization::text("Tempo (BPM)"));
    let step = "studio_tempo";
    if resp.changed() {
        let _ = app.engine.execute_merged("event.tempo", &json!({"bpm": value, "at": at}), step);
    }
    crate::widgets::end_value_edit(&mut app.engine, &resp, step);
    resp.on_hover_text(crate::localization::text("Drag to change the tempo (Shift: fine steps), or click to type it"));
}

/// A display cell that opens a menu of choices.
fn choice_cell(ui: &mut Ui, r: Rect, name: &'static str, value: &str, items: impl FnOnce(&mut Ui)) {
    let c = Tokens::current().studio;
    let resp = ui.interact(r.shrink(2.0), ui.scope_id().with(("studio_cell", name)), Sense::click());
    let said = crate::localized_format!("{name}: {value}", name = crate::localization::text(name), value = value);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &said));
    if resp.hovered() {
        ui.painter().rect_stroke(r.shrink(2.0), 3.0, Stroke::new(1.0, c.display_rule), StrokeKind::Inside);
    }
    ui.painter().with_clip_rect(r).text(r.center() + vec2(0.0, 1.0), Align2::CENTER_CENTER, value, crate::theme::mono(15.0), c.display_text);
    crate::widgets::show_focus(ui.painter(), r.shrink(2.0), &resp);
    egui::Popup::menu(&resp).show(items);
}

fn meter_cell(app: &mut SoundApp, ui: &mut Ui, r: Rect) {
    let s = app.engine.session();
    let at = app.position();
    let m = s.tempo.meter_at_tick(s.tempo.samples_to_ticks(at, s.sample_rate));
    let value = format!("{}/{}", m.numerator, m.denominator);
    // The change in effect at the playhead is replaced; it starts on a bar.
    let bar = s.tempo.bar_beat_at(at, s.sample_rate).bar;
    let at = s.tempo.samples_at_bar_beat(soundcraft_time::BarBeat { bar, beat: 1, tick: 0 }, s.sample_rate).max(0);
    choice_cell(ui, r, "Time signature", &value, |ui| {
        for (n, d) in [(2, 4), (3, 4), (4, 4), (5, 4), (7, 4), (6, 8), (7, 8), (9, 8), (12, 8)] {
            let text = format!("{n}/{d}");
            if ui.selectable_label(text == value, &text).clicked() {
                let _ = app.run("event.meter", json!({"numerator": n, "denominator": d, "at": at}));
                ui.close();
            }
        }
        ui.separator();
        if ui.button(crate::localization::text("Change Meter...")).clicked() {
            let _ = crate::dialogs::open_or_refuse(app, "event.meter");
            ui.close();
        }
    });
}

fn key_cell(app: &mut SoundApp, ui: &mut Ui, r: Rect) {
    let at = app.position();
    let s = app.engine.session();
    let now = s.key_signatures.iter().rev().find(|(from, _)| *from <= at).map(|(from, key)| (*from, key.clone()));
    let (from, name) = now.unwrap_or_else(|| (0, "C major".into()));
    let mut words = name.split_whitespace();
    let tonic = words.next().unwrap_or("C").to_owned();
    let mode = if words.next().is_some_and(|m| m.eq_ignore_ascii_case("minor")) { "min" } else { "maj" };
    choice_cell(ui, r, "Key signature", &format!("{tonic}{mode}"), |ui| {
        for mode in ["major", "minor"] {
            ui.menu_button(crate::localization::text(if mode == "major" { "Major" } else { "Minor" }), |ui| {
                for tonic in ["C", "Db", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B"] {
                    let key = format!("{tonic} {mode}");
                    if ui.selectable_label(key.eq_ignore_ascii_case(&name), &key).clicked() {
                        if let Err(e) = app.run("event.add_key_change", json!({"key": key, "at": from})) {
                            app.ui.say(e);
                        }
                        ui.close();
                    }
                }
            });
        }
    });
}

/// The volume of the session's first master track; without one there is nothing to turn, which the tooltip says.
fn master_volume(app: &mut SoundApp, ui: &mut Ui, r: Rect) {
    let s = app.engine.session_arc();
    let master = s.tracks.iter().find(|t| t.kind == TrackKind::Master);
    let t = Tokens::current();
    let speaker = Rect::from_min_size(pos2(r.min.x, r.center().y - 8.0), vec2(16.0, 16.0));
    super::icons::draw(ui.painter(), speaker, Icon::Speaker, t.text_dim);
    let r = r.with_min_x(r.min.x + 20.0);
    let Some(track) = master else {
        let resp = ui.interact(r, ui.scope_id().with("studio_master"), Sense::hover());
        let why = crate::localization::text("Add a master track to have a master volume");
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Slider, false, why));
        ui.painter().rect_filled(Rect::from_center_size(r.center(), vec2(r.width(), 4.0)), 2.0, t.slot_bg);
        resp.on_hover_text(why);
        return;
    };
    let db = crate::mix_window::mixer_display_volume_db(app, track, track.id);
    let level = app.meters.get(&track.id).map_or(0.0, |m| crate::widgets::level_pos(m.level.iter().copied().fold(0.0, f32::max)));
    let id = ui.scope_id().with("studio_master");
    match level_slider(ui, r, id, db, level, crate::localization::text("Master volume")) {
        Some(Level::Drag(from, to)) => crate::mix_window::move_track_fader(app, track.id, from, to),
        Some(Level::Set(db)) => crate::mix_window::commit_volume(app, track.id, db),
        None => {}
    }
}

/// The toolbar: commands on tracks and regions a click away, named under their icons' row.
pub(super) fn toolbar(app: &mut SoundApp, ui: &mut Ui) {
    let r = ui.max_rect();
    let t = Tokens::current();
    ui.painter().hline(r.x_range(), r.max.y - 0.5, Stroke::new(1.0, t.border));
    let items: [(&str, &str, Value); 9] = [
        ("New Tracks...", "track.new", json!({})),
        ("Split at Playhead", "studio.split", json!({})),
        ("Join", "arrange.join", json!({})),
        ("Repeat", "edit.repeat", json!({"count": 1})),
        ("Loop", "studio.loop_regions", json!({})),
        ("Set Cycle", "studio.cycle_selection", json!({})),
        ("Consolidate", "edit.consolidate", json!({})),
        ("Import Audio...", "file.import_audio", json!({})),
        ("Bounce...", "file.bounce_mix", json!({})),
    ];
    let mut child =
        ui.new_child(egui::UiBuilder::new().max_rect(r.shrink2(vec2(12.0, 8.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
    child.spacing_mut().item_spacing.x = 6.0;
    for (label, command, params) in items {
        let text = egui::RichText::new(crate::localization::text(label)).font(crate::theme::regular(12.0));
        if child.button(text).clicked()
            && let Err(e) = crate::dialogs::run_or_ask(app, command, params)
        {
            app.ui.say(e);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The display counts up through the beats of the count-in, and shows none for a transport that reports none.
    #[test]
    fn the_count_in_counts_up_to_the_take() {
        let e = soundcraft_engine::demo::demo_engine();
        let s = e.session();
        let at = |remaining: i64| counted(&json!({"bars": 2, "remaining": remaining}), s, 0).map(|c| (c.beat, c.done));
        let (first, near, end) = (at(i64::from(u32::MAX)), at(1000), at(0));
        assert_eq!(first, Some((1, 0.0)), "longer than its bars is still their start");
        assert!(near.is_some_and(|(beat, done)| beat > 1 && done < 1.0) && near < end, "{near:?} {end:?}");
        assert!(counted(&json!(null), s, 0).is_none());
    }
}
