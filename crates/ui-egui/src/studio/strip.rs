//! The Studio channel strip, shared by the inspector and the mixer pane: setting, EQ curve, MIDI effect slots,
//! input or instrument, audio effect slots that grow as they fill, sends with a level knob, output, group,
//! automation mode, pan, the fader with its meter and read-outs, mute and solo, and the name.
//!
//! The slots, routing menus, fader and meter are the classic mixer's. Rows line up across strips drawn with the
//! same [`Rows`].

use super::midifx_ui;
use crate::SoundApp;
use crate::mix_window::{Readout, editable_readout, parse_db};
use crate::theme::{Tokens, bold, regular};
use crate::widgets::{SelectorLabels, db_text, selector_box_named, show_focus, text_toggle};
use egui::{Align2, Color32, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use serde_json::{Value, json};
use soundcraft_model::{AutomationMode, Track, TrackId, TrackKind, fader_db_to_pos, fader_pos_to_db};

const GAP: f32 = 3.0;
const ROW: f32 = 17.0;
const EQ_H: f32 = 28.0;
const PAN_H: f32 = 32.0;
const READ_H: f32 = 14.0;
/// The least the fader and meter are drawn at: the slots above scroll before the fader gets any shorter.
const FADER_MIN: f32 = 112.0;
const MOST_INSERTS: usize = 10;
const MOST_SENDS: usize = 10;

/// The slots a row of strips shows, the most any of them needs.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Rows {
    midi: usize,
    inserts: usize,
    sends: usize,
}

/// Whether the track's signal can be processed and sent: it has inserts, sends and an EQ.
fn processes(kind: TrackKind) -> bool {
    matches!(kind, TrackKind::Audio | TrackKind::Aux | TrackKind::Instrument | TrackKind::Master)
}

/// The filled slots, and an empty one after the last.
fn grown(used: impl Iterator<Item = bool>, most: usize) -> usize {
    used.enumerate().filter(|(_, u)| *u).last().map_or(1, |(i, _)| (i + 2).min(most))
}

impl Rows {
    pub(super) fn of<'a>(tracks: impl Iterator<Item = &'a Track>) -> Self {
        let mut r = Rows::default();
        for t in tracks {
            r.midi = r.midi.max(midifx_ui::slots(t));
            if processes(t.kind) {
                r.inserts = r.inserts.max(grown(t.mixer.inserts.iter().map(Option::is_some), MOST_INSERTS));
                if soundcraft_mix::has_pan_and_sends(t.kind) {
                    r.sends = r.sends.max(grown(t.mixer.sends.iter().map(Option::is_some), MOST_SENDS));
                }
            }
        }
        r
    }

    /// The height a strip needs to show everything without scrolling, its fader at the least.
    pub(super) fn height(self) -> f32 {
        Self::min_height() + self.slots_height()
    }

    /// The height of a strip whose slots are scrolled away altogether.
    pub(super) fn min_height() -> f32 {
        // Padding, the setting, output and automation mode, then pan, read-outs, fader, mute and solo, and the name.
        4.0 + 3.0 * (ROW + GAP) + (PAN_H + GAP) + (READ_H + GAP) + FADER_MIN + GAP + ROW + GAP + ROW + 4.0
    }

    /// The part that scrolls when the strip is short: EQ, slots and group.
    fn slots_height(self) -> f32 {
        let rows = |n: usize| if n == 0 { 0.0 } else { n as f32 * (ROW + 1.0) + GAP - 1.0 };
        EQ_H + GAP + rows(self.midi) + ROW + GAP + rows(self.inserts) + rows(self.sends) + ROW + GAP
    }

    /// How much of the slots to show in `room`: up to the foot of the last row that fits, so that none is half drawn.
    fn shown(self, room: f32) -> f32 {
        let want = self.slots_height();
        if want <= room {
            return want;
        }
        // The rows as `slots` lays them: the EQ, then each block with its own spacing.
        let mut y = EQ_H + GAP;
        let mut fits = if y <= room { y } else { room };
        for (n, step) in [(self.midi, ROW + 1.0), (1, ROW + GAP), (self.inserts, ROW + 1.0), (self.sends, ROW + 1.0), (1, ROW + GAP)] {
            for _ in 0..n {
                if y + ROW <= room {
                    fits = y + ROW;
                }
                y += step;
            }
            if n > 0 && step < ROW + GAP {
                y += GAP - 1.0;
            }
        }
        fits
    }
}

/// Lays rows down a strip.
struct Down {
    x: f32,
    w: f32,
    y: f32,
}

impl Down {
    fn take(&mut self, h: f32) -> Rect {
        let r = Rect::from_min_size(pos2(self.x, self.y), vec2(self.w, h));
        self.y += h + GAP;
        r
    }

    /// A block of `n` rows.
    fn rows(&mut self, n: usize) -> Vec<Rect> {
        let mut out = Vec::new();
        for _ in 0..n {
            out.push(Rect::from_min_size(pos2(self.x, self.y), vec2(self.w, ROW)));
            self.y += ROW + 1.0;
        }
        if n > 0 {
            self.y += GAP - 1.0;
        }
        out
    }
}

fn child(ui: &mut Ui, r: Rect, salt: impl std::hash::Hash + std::fmt::Debug) -> Ui {
    ui.new_child(egui::UiBuilder::new().id_salt(salt).max_rect(r))
}

fn run(app: &mut SoundApp, id: &str, params: Value) {
    if let Err(e) = app.run(id, params) {
        app.ui.say(e);
    }
}

/// Draw the strip of `id` in `r`. Strips given the same `scroll` id scroll their slots together, so rows stay level.
pub(super) fn show(app: &mut SoundApp, ui: &mut Ui, id: TrackId, rows: Rows, scroll: egui::Id, r: Rect) {
    let t = Tokens::current();
    let s = app.engine.session_arc();
    let Some(track) = s.track(id) else { return };
    let selected = s.edit.selected_tracks.contains(&id);
    let fill = if selected { crate::widgets::shade(t.studio.card, 0.07) } else { t.studio.card };
    ui.painter().rect(r, 4.0, fill, Stroke::new(1.0, t.border), StrokeKind::Inside);
    let inner = r.shrink(4.0);
    let mut down = Down { x: inner.min.x, w: inner.width(), y: inner.min.y };

    let setting = down.take(ROW);
    setting_button(app, ui, track, setting);

    // The slots take what they need, or what the fader and the rows under them leave.
    let want = rows.slots_height();
    let room = (r.height() - Rows::min_height()).max(0.0);
    let view = Rect::from_min_size(pos2(inner.min.x, down.y), vec2(inner.width(), rows.shown(room)));
    if view.height() >= 1.0 {
        let offset = ui.ctx().data(|d| d.get_temp::<f32>(scroll)).unwrap_or(0.0);
        let mut area = child(ui, view, ("slots", id.0));
        area.set_clip_rect(view.intersect(ui.clip_rect()));
        area.spacing_mut().item_spacing = vec2(0.0, 0.0);
        area.spacing_mut().scroll = egui::style::ScrollStyle::thin();
        let out = egui::ScrollArea::vertical()
            .id_salt(("strip_slots", id.0))
            .auto_shrink([false, false])
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .vertical_scroll_offset(offset)
            .show(&mut area, |ui| {
                let (content, _) = ui.allocate_exact_size(vec2(view.width(), want), Sense::hover());
                slots(app, ui, track, rows, content);
            });
        if (out.state.unclamped_offset().y - offset).abs() > 0.5 {
            ui.ctx().data_mut(|d| d.insert_temp(scroll, out.state.unclamped_offset().y));
            ui.ctx().request_repaint();
        }
        if want > view.height() + 0.5 {
            // More below or above: a mark in the gap, since the slots have no scroll bar.
            for (y, more) in
                [(view.min.y, out.state.unclamped_offset().y > 0.5), (view.max.y, out.state.unclamped_offset().y + view.height() < want - 0.5)]
            {
                if more {
                    ui.painter().hline(view.x_range().shrink(view.width() * 0.3), y, Stroke::new(2.0, t.accent));
                }
            }
        }
    }
    down.y = view.max.y + GAP;

    let output = down.take(ROW);
    if !matches!(track.kind, TrackKind::Vca | TrackKind::Folder) {
        route(app, ui, track, output, false);
    }
    let mode = down.take(ROW);
    automation_box(app, ui, track, mode);
    let pan = down.take(PAN_H);
    pan_knobs(app, ui, track, pan);
    // From the foot up: name, mute and solo; the fader takes what is left.
    let name = Rect::from_min_size(pos2(inner.min.x, inner.max.y - ROW), vec2(inner.width(), ROW));
    let ms = name.translate(vec2(0.0, -(ROW + GAP)));
    let read = Rect::from_min_size(pos2(inner.min.x, down.y), vec2(inner.width(), READ_H));
    let fader = Rect::from_min_max(pos2(inner.min.x, read.max.y + GAP), pos2(inner.max.x, (ms.min.y - GAP).max(read.max.y + GAP + FADER_MIN)));
    fader_and_meter(app, ui, track, read, fader);
    mute_solo(app, ui, track, ms);
    name_plate(app, ui, track, selected, name);
}

/// The EQ, the slots and the group, laid from the top of `r`.
fn slots(app: &mut SoundApp, ui: &mut Ui, track: &Track, rows: Rows, r: Rect) {
    let id = track.id;
    let mut down = Down { x: r.min.x, w: r.width(), y: r.min.y };
    let eq = down.take(EQ_H);
    if processes(track.kind) {
        eq_thumb(app, ui, track, eq);
    }
    for (i, row) in down.rows(rows.midi).into_iter().enumerate() {
        if i < midifx_ui::slots(track) {
            midifx_ui::slot(app, ui, track, i, row);
        }
    }
    let source = down.take(ROW);
    source_slot(app, ui, track, source);
    for (i, row) in down.rows(rows.inserts).into_iter().enumerate() {
        if processes(track.kind) && i < grown(track.mixer.inserts.iter().map(Option::is_some), MOST_INSERTS) {
            let mut c = child(ui, row, ("insert", id.0, i));
            crate::mix_window::insert_slot(app, &mut c, track, i, row);
        }
    }
    for (i, row) in down.rows(rows.sends).into_iter().enumerate() {
        if processes(track.kind)
            && soundcraft_mix::has_pan_and_sends(track.kind)
            && i < grown(track.mixer.sends.iter().map(Option::is_some), MOST_SENDS)
        {
            send_row(app, ui, track, i, row);
        }
    }
    let group = down.take(ROW);
    group_box(app, ui, track, group);
}

/// The strip's setting: load or save the whole channel, or bypass its effects.
fn setting_button(app: &mut SoundApp, ui: &mut Ui, track: &Track, r: Rect) {
    let t = Tokens::current();
    let text = crate::localization::text;
    let mut c = child(ui, r, ("setting", track.id.0));
    let label = text("Setting");
    let said = crate::localized_format!("Channel setting of {track}", track = track.name);
    let resp = selector_box_named(&mut c, r.width(), r.height(), label, t.text_dim, SelectorLabels { name: &said, value: label, tooltip: &said });
    let id = track.id;
    egui::Popup::menu(&resp).show(|ui| {
        let ask = |app: &mut SoundApp, ui: &mut Ui, cmd: &str, label: &str| {
            if ui.button(label).clicked() {
                // The preset commands act on the selected tracks.
                run(app, "edit.select", json!({"tracks": [id.0]}));
                if !app.dialogs.open_for_command(&app.engine, cmd) {
                    app.ui.say(crate::localization::text("That setting command is not available now").to_owned());
                }
                ui.close();
            }
        };
        ask(app, ui, "track.load_preset", text("Load Setting…"));
        ask(app, ui, "track.save_preset", text("Save Setting…"));
        if processes(track.kind) && ui.button(text("Bypass All Effects")).clicked() {
            run(app, "track.bypass_inserts", json!({"tracks": [id.0]}));
            ui.close();
        }
    });
}

/// The EQ curve; a click opens the EQ, adding one to a free slot when the track has none.
fn eq_thumb(app: &mut SoundApp, ui: &mut Ui, track: &Track, r: Rect) {
    let t = Tokens::current();
    let text = crate::localization::text;
    let resp = ui.interact(r, ui.scope_id().with(("eq_thumb", track.id.0)), Sense::click());
    let eq = track.mixer.inserts.iter().position(|i| i.as_ref().is_some_and(|i| matches!(i.plugin.as_str(), "eq_7band" | "eq_1band")));
    let said = if eq.is_some() {
        crate::localized_format!("Open the EQ of {track}", track = track.name)
    } else {
        crate::localized_format!("Add an EQ to {track}", track = track.name)
    };
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), &said));
    let p = ui.painter();
    p.rect(r, 3.0, t.counter_bg, Stroke::new(1.0, if resp.hovered() { t.text_dim } else { t.border }), StrokeKind::Inside);
    let rate = app.engine.session().sample_rate.hz() as f32;
    let n = 40;
    let freqs = crate::mix_window::eq_freqs(n, rate);
    let zero = Stroke::new(1.0, t.border_light);
    let span = r.shrink(2.0).x_range();
    if let Some(curve) = crate::mix_window::eq_curve(track, &freqs, rate) {
        p.hline(span, r.center().y, zero);
        let points = curve.iter().enumerate().map(|(i, db)| {
            pos2(r.min.x + 2.0 + (r.width() - 4.0) * i as f32 / (n - 1) as f32, r.center().y - db.clamp(-18.0, 18.0) / 18.0 * r.height() * 0.42)
        });
        p.add(egui::Shape::line(points.collect(), Stroke::new(1.5, t.accent)));
    } else {
        // The flat line stops short of the word, so it does not strike it through.
        let word = p.text(r.center(), Align2::CENTER_CENTER, text("EQ"), bold(10.0), t.text_dim).expand(4.0);
        p.hline(span.min..=word.left(), r.center().y, zero);
        p.hline(word.right()..=span.max, r.center().y, zero);
    }
    show_focus(p, r, &resp);
    let resp = resp.on_hover_text(&said);
    if !resp.clicked() {
        return;
    }
    let slot = match eq {
        Some(slot) => Some(slot),
        None => {
            let free = (0..MOST_INSERTS).find(|i| track.mixer.inserts.get(*i).is_none_or(Option::is_none));
            let Some(free) = free else {
                app.ui.say(text("Every effect slot is in use").to_owned());
                return;
            };
            let params = json!({"track": track.id.0, "slot": crate::plugin_windows::slot_value(free), "plugin": "eq_7band"});
            app.run("mix.insert", params).ok().map(|_| free)
        }
    };
    if let Some(slot) = slot {
        crate::plugin_windows::slot_click(app, (track.id, slot), false, resp.id);
    }
}

/// Where the signal comes from: the instrument, or the input.
fn source_slot(app: &mut SoundApp, ui: &mut Ui, track: &Track, r: Rect) {
    if matches!(track.kind, TrackKind::Instrument | TrackKind::Midi) {
        let mut c = child(ui, r, ("source", track.id.0));
        if crate::mix_window::instrument_row(app, &mut c, track, r) {
            return;
        }
    }
    if track.kind.has_playlist() || track.kind == TrackKind::Aux {
        route(app, ui, track, r, true);
    }
}

fn route(app: &mut SoundApp, ui: &mut Ui, track: &Track, r: Rect, input: bool) {
    let t = Tokens::current();
    let name = if input { crate::mix_window::input_name(app, track) } else { crate::mix_window::output_name(app, &track.mixer.output) };
    let tip = crate::localization::text(if input { "Input" } else { "Output" });
    let said = if input { crate::localized_format!("Input for {}", track.name) } else { crate::localized_format!("Output for {}", track.name) };
    let mut c = child(ui, r, ("route", track.id.0, input));
    let resp = selector_box_named(&mut c, r.width(), r.height(), &name, t.text, SelectorLabels { name: &said, value: &name, tooltip: tip });
    crate::mix_window::route_popup(app, &resp, track.id, input);
    crate::mix_window::path_context_menu(app, &resp, track.id, input);
}

/// A send and the knob of its level.
fn send_row(app: &mut SoundApp, ui: &mut Ui, track: &Track, slot: usize, r: Rect) {
    let send = track.mixer.sends.get(slot).and_then(Option::as_ref);
    let knob_w = if send.is_some() { ROW } else { 0.0 };
    let body = r.with_max_x(r.max.x - knob_w - if knob_w > 0.0 { 2.0 } else { 0.0 });
    let mut c = child(ui, body, ("send", track.id.0, slot));
    crate::mix_window::send_slot(app, &mut c, track, slot, body);
    let Some(send) = send else { return };
    let knob = Rect::from_min_size(pos2(r.max.x - ROW, r.min.y), vec2(ROW, ROW));
    let letter = (b'A' + slot as u8) as char;
    let name = crate::localized_format!("Send {letter} level knob for {track}", letter = letter, track = track.name);
    if let Some(db) = send_knob(ui, knob, ui.scope_id().with(("send_knob", track.id.0, slot)), send.level_db, &name) {
        crate::mix_window::move_send_fader(app, track.id, slot, db);
    }
}

/// A small knob over the fader's scale. Returns the level asked for.
fn send_knob(ui: &mut Ui, r: Rect, id: egui::Id, db: f32, name: &str) -> Option<f32> {
    let t = Tokens::current();
    let resp = ui.interact(r, id, Sense::click_and_drag());
    let said = crate::localized_format!("{name}, {value}", name = name, value = db_text(db));
    resp.widget_info(|| egui::WidgetInfo::slider(ui.is_enabled(), f64::from(db), &said));
    let pos = fader_db_to_pos(db);
    let c = r.center();
    let angle = std::f32::consts::PI * (0.75 + 1.5 * pos);
    let p = ui.painter();
    p.circle(c, 7.5, t.knob_bg, Stroke::new(1.0, if resp.hovered() { t.text_dim } else { t.button_border }));
    p.line_segment([c, c + 6.5 * egui::Vec2::angled(angle)], Stroke::new(1.8, t.knob_pointer));
    show_focus(p, r, &resp);
    let resp = resp.on_hover_text(&said);
    if resp.double_clicked() || (resp.clicked() && ui.input(|i| i.modifiers.alt)) {
        return Some(0.0);
    }
    if resp.dragged() {
        let dy = ui.input(|i| i.pointer.delta().y);
        return (dy != 0.0).then(|| fader_pos_to_db((pos - dy / 150.0).clamp(0.0, 1.0)).clamp(-144.0, 12.0));
    }
    if resp.has_focus() {
        ui.memory_mut(|m| m.set_focus_lock_filter(id, egui::EventFilter { vertical_arrows: true, ..Default::default() }));
        let steps = ui.input(|i| i.num_presses(egui::Key::ArrowUp) as f32 - i.num_presses(egui::Key::ArrowDown) as f32);
        if steps != 0.0 {
            return Some((db.max(-60.0) + steps).clamp(-144.0, 12.0));
        }
    }
    None
}

/// The groups the track is in. The menu switches them on and off and makes a new one.
fn group_box(app: &mut SoundApp, ui: &mut Ui, track: &Track, r: Rect) {
    let t = Tokens::current();
    let text = crate::localization::text;
    let s = app.engine.session_arc();
    let mine: Vec<_> = s.groups.iter().filter(|g| g.members.contains(&track.id)).collect();
    let shown = if mine.is_empty() { text("No group").to_owned() } else { mine.iter().map(|g| g.name.as_str()).collect::<Vec<_>>().join(", ") };
    let said = crate::localized_format!("Group for {}", track.name);
    let mut c = child(ui, r, ("group", track.id.0));
    let resp =
        selector_box_named(&mut c, r.width(), r.height(), &shown, t.text_dim, SelectorLabels { name: &said, value: &shown, tooltip: text("Group") });
    let id = track.id;
    egui::Popup::menu(&resp).show(|ui| {
        for g in &mine {
            if ui.selectable_label(g.active, &g.name).clicked() {
                run(app, "track.group_toggle", json!({"group": g.id.0}));
                ui.close();
            }
        }
        if ui.button(text("New Group…")).clicked() {
            run(app, "edit.select", json!({"tracks": [id.0]}));
            if !app.dialogs.open_for_command(&app.engine, "track.group") {
                run(app, "track.group", json!({"tracks": [id.0]}));
            }
            ui.close();
        }
    });
}

fn automation_box(app: &mut SoundApp, ui: &mut Ui, track: &Track, r: Rect) {
    let t = Tokens::current();
    let mode = track.mixer.automation_mode;
    let color = match mode {
        AutomationMode::Off => t.text_dim,
        AutomationMode::Read => t.auto_read,
        _ => t.auto_write,
    };
    let label = crate::localization::text(mode.label());
    let said = crate::localized_format!("Automation mode for {}", track.name);
    let mut c = child(ui, r, ("automation", track.id.0));
    let resp = selector_box_named(&mut c, r.width(), r.height(), label, color, SelectorLabels { name: &said, value: label, tooltip: &said });
    let id = track.id;
    egui::Popup::menu(&resp).show(|ui| {
        for m in AutomationMode::ALL {
            if ui.selectable_label(m == mode, crate::localization::text(m.label())).clicked() {
                run(app, "mix.automation_mode", json!({"track": id.0, "mode": m.label()}));
                ui.close();
            }
        }
    });
}

fn pan_knobs(app: &mut SoundApp, ui: &mut Ui, track: &Track, r: Rect) {
    if !soundcraft_mix::has_pan_and_sends(track.kind) || track.mixer.pan.is_empty() {
        return;
    }
    if crate::mix_window::surround_panned(app, track) {
        let note = crate::localization::text("Surround pan: see the Classic mixer");
        ui.painter().text(r.center(), Align2::CENTER_CENTER, note, regular(9.0), Tokens::current().text_dim);
        return;
    }
    let n = track.mixer.pan.len().min(2);
    let size = if n == 2 { 29.0 } else { 31.0 };
    for i in 0..n {
        let x = r.min.x + r.width() * if n == 2 { 0.27 + 0.46 * i as f32 } else { 0.5 };
        let kr = Rect::from_center_size(pos2(x, r.center().y), vec2(size, size));
        let mut c = child(ui, kr, ("pan", track.id.0, i));
        let mut v = track.mixer.pan.get(i).copied().unwrap_or(0.0);
        let before = v;
        let name = crate::localized_format!("{} pan {} (drag; double-click centres)", track.name, i + 1);
        let resp = crate::widgets::pan_knob(&mut c, size, &mut v, &name);
        let step = format!("pan:{}:{i}", track.id.0);
        if (v - before).abs() > f32::EPSILON
            && let Err(e) = app.engine.execute_merged("mix.pan", &json!({"track": track.id.0, "pan": v, "index": i}), &step)
        {
            app.ui.say(e.to_string());
        }
        crate::widgets::end_value_edit(&mut app.engine, &resp, &step);
    }
}

/// The level read-out, the peak read-out, the fader and the meter.
fn fader_and_meter(app: &mut SoundApp, ui: &mut Ui, track: &Track, read: Rect, r: Rect) {
    let t = Tokens::current();
    let id = track.id;
    let db = crate::mix_window::mixer_display_volume_db(app, track, id);
    let value = Rect::from_min_max(read.min, pos2(read.center().x - 1.0, read.max.y));
    let peak = Rect::from_min_max(pos2(read.center().x + 1.0, read.min.y), read.max);
    crate::widgets::inset(ui.painter(), value, t.counter_bg);
    let (_, entered) = editable_readout(
        ui,
        value,
        ui.scope_id().with(("studio_volume", id.0)),
        Readout {
            name: &crate::localized_format!("{} volume", track.name),
            display: &db_text(db),
            edit_initial: &format!("{db:.1}"),
            parse: parse_db,
            reset: 0.0,
        },
    );
    if let Some(db) = entered {
        crate::mix_window::commit_volume(app, id, db);
    }
    let md = app.meters.get(&id).copied().unwrap_or_default();
    let held = md.hold.iter().copied().fold(0.0_f32, f32::max);
    let held_db = if held > 1e-6 { format!("{:.1}", 20.0 * held.log10()) } else { "-inf".into() };
    crate::widgets::inset(ui.painter(), peak, t.counter_bg);
    let peak_color = if md.clip { t.meter_red } else { t.counter_text };
    ui.painter().text(peak.center(), Align2::CENTER_CENTER, &held_db, regular(10.0), peak_color);
    let peak_resp = ui.interact(peak, ui.scope_id().with(("studio_peak", id.0)), Sense::hover());
    let said = crate::localized_format!("Peak of {track}: {value} dB", track = track.name, value = held_db);
    peak_resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &said));

    let fr = Rect::from_min_size(r.min, vec2(r.width() * 0.56, r.height()));
    if let Some(next) = crate::widgets::fader(ui, fr, db, ui.scope_id().with(("studio_fader", id.0)), &format!("{} level", track.name)) {
        super::multi::fader(app, id, db, next);
    }
    let slot = crate::widgets::fader_slot(fr);
    let mr = Rect::from_min_max(pos2(fr.max.x + 5.0, slot.min.y - 5.0), pos2(r.max.x - 3.0, slot.max.y + 1.0));
    if track.channels() >= 2 {
        let mw = mr.width() / 2.0 - 1.0;
        crate::widgets::meter(ui, Rect::from_min_size(mr.min, vec2(mw, mr.height())), md.level[0], md.hold[0], md.clip);
        crate::widgets::meter(ui, Rect::from_min_size(pos2(mr.min.x + mw + 2.0, mr.min.y), vec2(mw, mr.height())), md.level[1], md.hold[1], md.clip);
    } else {
        crate::widgets::meter(ui, mr, md.level[0], md.hold[0], md.clip);
    }
    if crate::widgets::clip_light(ui, mr, ui.scope_id().with(("studio_clip", id.0)), md.clip, &track.name) {
        run(app, "track.clear_clip_indicators", json!({}));
    }
    // How much the strip's dynamics take off, over the meter.
    if md.gr > 0.1 {
        ui.painter().text(pos2(mr.center().x, mr.min.y - 3.0), Align2::CENTER_BOTTOM, format!("-{:.0}", md.gr), regular(8.0), t.meter_yellow);
    }
}

fn mute_solo(app: &mut SoundApp, ui: &mut Ui, track: &Track, r: Rect) {
    if track.kind == TrackKind::Master {
        return;
    }
    let t = Tokens::current();
    let id = track.id;
    let mut row = ui.new_child(egui::UiBuilder::new().id_salt(("ms", id.0)).max_rect(r).layout(egui::Layout::left_to_right(egui::Align::Min)));
    row.spacing_mut().item_spacing.x = 4.0;
    let size = vec2((r.width() - 4.0) / 2.0, ROW);
    let name = crate::localized_format!("Mute for {}", track.name);
    if text_toggle(&mut row, size, "M", track.mixer.mute, t.mute, &name).clicked() {
        let held = row.input(|i| i.modifiers);
        if !super::multi::toggle(app, id, "mix.mute", track.mixer.mute, held) {
            crate::solo_mute::mute_click(app, id, held);
        }
    }
    let name = crate::localized_format!("Solo for {}", track.name);
    let solo = text_toggle(&mut row, size, "S", track.mixer.solo, t.solo, &name);
    if track.mixer.solo_safe {
        crate::solo_mute::mark_solo_safe(&row, &solo, track.mixer.solo);
    }
    let held = row.input(|i| i.modifiers);
    if solo.clicked() && !super::multi::toggle(app, id, "mix.solo", track.mixer.solo, held) {
        crate::solo_mute::solo_click(app, id, held);
    }
}

/// The name on the track's colour: a click selects, a double click renames.
fn name_plate(app: &mut SoundApp, ui: &mut Ui, track: &Track, selected: bool, r: Rect) {
    let plate = crate::theme::rgb(track.color);
    let ink = crate::mix_window::ink_on(plate);
    ui.painter().rect(r, 3.0, plate, Stroke::new(1.0, Color32::BLACK), StrokeKind::Inside);
    if selected {
        ui.painter().rect_stroke(r.shrink(1.5), 2.0, Stroke::new(1.5, ink), StrokeKind::Inside);
    }
    let font = bold(11.0);
    let shown = crate::name_fit::fit_to(ui.painter(), &track.name, &font, r.width() - 6.0);
    ui.painter().with_clip_rect(r).text(r.center(), Align2::CENTER_CENTER, &shown, font, ink);
    let resp = ui.interact(r, ui.scope_id().with(("studio_name", track.id.0)), Sense::click());
    let said = crate::localized_format!("{} track name", track.name);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), selected, &said));
    show_focus(ui.painter(), r, &resp);
    let id = track.id;
    if resp.clicked() {
        crate::edit_window::click_track(app, id, ui.input(|i| i.modifiers), crate::mix_window::in_mix);
    }
    if resp.double_clicked() {
        app.dialogs.open_rename_track(id, &track.name);
    }
    resp.context_menu(|ui| {
        let selected = app.engine.session().edit.selected_tracks.clone();
        crate::edit_window::track_context_menu_among(app, ui, id, resp.id, &selected);
    });
}

#[cfg(test)]
mod tests {
    use super::grown;

    #[test]
    fn an_empty_slot_follows_the_last_used_one() {
        assert_eq!(grown([false; 10].into_iter(), 10), 1);
        assert_eq!(grown([false, true, false].into_iter(), 10), 3, "a gap stays where it is");
        assert_eq!(grown([true; 10].into_iter(), 10), 10, "no slot past the last");
    }
}
