//! A track's header in the Studio layout: number, icon, name, M S R I, volume and pan. What its controls do is what the
//! Edit window's header and the mixer do.

use super::controls::{Level, letter, level_slider};
use crate::SoundApp;
use crate::edit_window::{click_track, folder_depth, in_edit_window, shown_automation, track_context_menu};
use crate::theme::Tokens;
use egui::{Align2, Color32, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use serde_json::json;
use soundcraft_model::{AutoParam, AutomationMode, Track, TrackId, TrackKind};

const NUMBER_W: f32 = 24.0;
const BUTTON: egui::Vec2 = vec2(22.0, 19.0);
/// From this height on, the controls go on a row under the name.
const TWO_ROWS: f32 = 40.0;
/// From this height on, there is room for a row of automation under both.
const THREE_ROWS: f32 = 74.0;

/// Draw `track`'s header in `head`, whose ground the row has painted.
pub(crate) fn show(app: &mut SoundApp, ui: &mut Ui, track: &Track, head: Rect, selected: bool, head_bg: Color32) {
    let t = Tokens::current();
    let id = track.id;
    let bg = ui.interact(head, ui.scope_id().with(("hdr", id.0)), Sense::CLICK | Sense::DRAG);
    if bg.clicked() {
        select(app, ui, id);
    }
    crate::track_reorder::begin(app, &bg, id, crate::track_reorder::View::Edit);
    // What its menu opens gives the focus back to the name, because the background can't take it.
    let name_id = ui.scope_id().with(("name", id.0));
    bg.context_menu(|ui| track_context_menu(app, ui, id, name_id));
    let p = ui.painter().clone();
    p.rect_filled(head.with_max_x(head.min.x + 4.0), 0.0, crate::theme::rgb(track.color));
    let number = app.engine.session().track_index(id).map_or(0, |i| i + 1);
    let ink = if selected { t.text } else { t.text_dim };
    let number_at = pos2(head.min.x + 4.0 + NUMBER_W * 0.5, head.center().y);
    p.text(number_at, Align2::CENTER_CENTER, number.to_string(), crate::theme::regular(11.0), ink);

    let two_rows = head.height() >= TWO_ROWS;
    let indent = (folder_depth(app.engine.session(), track) as f32 * 12.0).min(48.0);
    let mut x = head.min.x + 6.0 + NUMBER_W + indent;
    if track.is_folder() {
        let r = Rect::from_center_size(pos2(x + 9.0, head.center().y), vec2(20.0, 16.0));
        crate::edit_window::folder_button(app, ui, track, r, head_bg);
        x += 24.0;
    }
    let side = (head.height() - 10.0).clamp(14.0, 42.0);
    let plate = Rect::from_center_size(pos2(x + side * 0.5, head.center().y), vec2(side, side));
    p.rect_filled(plate, 6.0, t.studio.icon_plate);
    super::track_icons::draw_for(&p, plate.shrink(side * 0.14), track, crate::theme::rgb(track.color).lerp_to_gamma(t.text, 0.35));
    x = plate.max.x + 9.0;

    let right = head.max.x - 10.0;
    // While the tracks show automation, each says which and how it runs in a row of its own.
    let param = super::commands::shows_automation(app).then(|| shown_automation(track)).flatten();
    let warp = super::warp::in_header(app, track) && param.is_none();
    let row_h = if head.height() >= THREE_ROWS { 22.0 } else { 20.0 };
    let row = |i: usize, of: usize| {
        let top = head.center().y - of as f32 * row_h * 0.5 + i as f32 * row_h;
        Rect::from_min_max(pos2(x, top), pos2(right, top + row_h))
    };
    let three = (param.is_some() || warp) && head.height() >= THREE_ROWS;
    if two_rows && (param.is_none() && !warp || three) {
        let of = if three { 3 } else { 2 };
        name(app, ui, track, row(0, of).shrink2(vec2(0.0, 1.0)), name_id, selected);
        let r = row(1, of);
        let from = buttons(app, ui, track, x, r.center().y);
        levels(app, ui, track, r.with_min_x(from + 6.0));
        if let Some(param) = param {
            automation(app, ui, track, &param, row(2, of));
        } else if warp {
            super::warp::header(app, ui, track, row(2, of));
        }
    } else {
        // The name, then its buttons at the right, in the only row or over the automation.
        let line = if two_rows { row(0, 2) } else { row(0, 1) };
        let y = line.center().y;
        if let Some(param) = param.filter(|_| two_rows) {
            automation(app, ui, track, &param, row(1, 2));
        } else if warp && two_rows {
            super::warp::header(app, ui, track, row(1, 2));
        }
        let n = letters(track).filter(|l| l.shown).count().min(if head.width() >= 240.0 { 4 } else { 2 });
        let from = right - n as f32 * (BUTTON.x + 2.0);
        name(app, ui, track, Rect::from_min_max(pos2(x, y - 9.0), pos2(from - 4.0, y + 9.0)), name_id, selected);
        if head.height() >= BUTTON.y {
            buttons(app, ui, track, from, y);
        }
    }
    crate::edit_window::resize_edge(app, ui, track, head);
    // Last, so a control inside the header takes a drop on it first.
    crate::plugin_browser::drop_target(app, ui, &bg, crate::plugin_browser::DropTarget::Track(id));
}

/// A click on a header selects its track, as `click_track` reads the keys held, and with it its regions; Option leaves
/// the regions alone.
fn select(app: &mut SoundApp, ui: &Ui, track: TrackId) {
    let mods = ui.input(|i| i.modifiers);
    click_track(app, track, mods, in_edit_window);
    if !mods.alt {
        let tracks = app.engine.session().edit.selected_tracks.clone();
        if let Err(e) = super::actions::select_tracks(app, &tracks) {
            app.ui.say(e);
        }
    }
}

/// The name: a click selects the track, a double-click renames it, a drag moves it.
fn name(app: &mut SoundApp, ui: &mut Ui, track: &Track, r: Rect, id: egui::Id, selected: bool) {
    let t = Tokens::current();
    let font = if selected { crate::theme::bold(13.0) } else { crate::theme::regular(13.0) };
    let fitted = crate::name_fit::fit_to(ui.painter(), &track.name, &font, r.width() - 4.0);
    ui.painter().with_clip_rect(r.intersect(ui.clip_rect())).text(pos2(r.min.x, r.center().y), Align2::LEFT_CENTER, &fitted, font, t.text);
    let mut resp = ui.interact(r, id, Sense::click_and_drag());
    let said = if track.is_folder() {
        crate::localized_format!("{name}, folder track", name = track.name)
    } else {
        crate::localized_format!("{} track name", track.name)
    };
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), &said));
    crate::widgets::show_focus(ui.painter(), r.expand(1.0), &resp);
    if fitted != track.name {
        resp = resp.on_hover_text(&track.name);
    }
    if resp.double_clicked() {
        app.dialogs.open_rename_track(track.id, &track.name);
    } else if resp.clicked() {
        select(app, ui, track.id);
    }
    resp.context_menu(|ui| track_context_menu(app, ui, track.id, resp.id));
    crate::track_reorder::begin(app, &resp, track.id, crate::track_reorder::View::Edit);
}

/// A press on a header button dragged on over the others: each one of its kind it reaches is switched as the first was.
#[derive(Clone, Copy)]
struct Swipe {
    what: What,
    track: TrackId,
    value: bool,
    /// It has reached a second button.
    going: bool,
}

/// Take the swipe on to the button `r` of `track`. Whether the button's own click is still to be run.
pub(super) fn swipe(app: &mut SoundApp, ui: &Ui, resp: &egui::Response, what: What, track: TrackId, on: bool) -> bool {
    let key = egui::Id::unique("studio_header_swipe");
    let (pressed, down, at) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_down(), i.pointer.latest_pos()));
    if pressed && resp.is_pointer_button_down_on() {
        ui.data_mut(|d| d.insert_temp(key, Swipe { what, track, value: !on, going: false }));
        return true;
    }
    let Some(mut held) = ui.data(|d| d.get_temp::<Swipe>(key)) else { return true };
    if !down {
        return !held.going;
    }
    if held.what != what || held.track == track || !at.is_some_and(|p| resp.rect.contains(p)) {
        return true;
    }
    let command = match what {
        What::Mute => "mix.mute",
        What::Solo => "mix.solo",
        What::Record => "mix.record_arm",
        What::Input => "mix.input_monitor",
        What::Freeze => "track.freeze",
    };
    let first = (!held.going).then_some(held.track);
    for t in first.into_iter().chain((on != held.value).then_some(track)) {
        let set = json!({"tracks": [t.0], "value": held.value});
        if let Err(e) = app.engine.execute_merged(command, &set, "studio:header_swipe") {
            app.ui.say(e.to_string());
        }
    }
    held.going = true;
    ui.data_mut(|d| d.insert_temp(key, held));
    true
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum What {
    Mute,
    Solo,
    Record,
    Input,
    Freeze,
}

struct Letter {
    what: What,
    text: &'static str,
    on: bool,
    shown: bool,
}

/// The buttons a track has: a master has none, and only tracks that hold a recording arm and monitor.
fn letters(track: &Track) -> impl Iterator<Item = Letter> {
    let (m, mixes, records) = (&track.mixer, track.kind != TrackKind::Master, track.kind.has_playlist());
    [
        Letter { what: What::Mute, text: "M", on: m.mute, shown: mixes },
        Letter { what: What::Solo, text: "S", on: m.solo, shown: mixes },
        Letter { what: What::Record, text: "R", on: m.record_arm, shown: records },
        Letter { what: What::Input, text: "I", on: m.input_monitor, shown: records },
        // Only a frozen track shows it: it says so, and unfreezes. The inspector freezes.
        Letter { what: What::Freeze, text: "F", on: track.frozen, shown: track.frozen },
    ]
    .into_iter()
}

/// Draw the buttons from `x`, centred on `y`; returns where they end.
fn buttons(app: &mut SoundApp, ui: &mut Ui, track: &Track, mut x: f32, y: f32) -> f32 {
    let t = Tokens::current();
    let id = track.id;
    let video = track.kind == TrackKind::Video;
    let implied = soundcraft_mix::solo_mutes(app.engine.session(), track);
    let safe = soundcraft_engine::record_safe::is_on(app.engine.session(), id);
    let room = ui.clip_rect().max.x.min(ui.max_rect().max.x);
    for Letter { what, text, on, .. } in letters(track).filter(|l| l.shown) {
        let r = Rect::from_min_size(pos2(x, y - BUTTON.y * 0.5), BUTTON);
        if r.max.x > room {
            break;
        }
        x = r.max.x + 2.0;
        let (lit, hint, name) = match what {
            What::Mute => (t.mute, implied, crate::localized_format!("Mute {track}", track = track.name)),
            What::Solo => (t.solo, false, crate::localized_format!("Solo {track}", track = track.name)),
            What::Record => (t.studio.record_on, false, crate::localized_format!("Record enable {track}", track = track.name)),
            What::Input => (t.input, false, crate::localized_format!("Input monitoring of {track}", track = track.name)),
            What::Freeze => (t.accent, false, crate::localized_format!("Freeze {track}", track = track.name)),
        };
        let resp = letter(ui, r, text, on, hint, lit, &name);
        if what == What::Solo && track.mixer.solo_safe {
            crate::solo_mute::mark_solo_safe(ui, &resp, on);
        }
        let resp = match what {
            What::Record => resp.on_hover_text(crate::solo_mute::record_hint(video, safe)),
            What::Input => resp.on_hover_text(crate::solo_mute::record_input_hint(video)),
            What::Freeze => resp.on_hover_text(crate::localization::text("Frozen: click to unfreeze")),
            What::Mute | What::Solo => resp.on_hover_text(name),
        };
        if swipe(app, ui, &resp, what, id, on) && resp.clicked() {
            let mods = ui.input(|i| i.modifiers);
            match what {
                What::Mute => crate::solo_mute::mute_click(app, id, mods),
                What::Solo => crate::solo_mute::solo_click(app, id, mods),
                What::Record => crate::solo_mute::record_input_click(app, id, mods, "mix.record_arm", on),
                What::Input => crate::solo_mute::record_input_click(app, id, mods, "mix.input_monitor", on),
                What::Freeze => _ = app.run("track.freeze", serde_json::json!({"tracks": [id.0], "value": !on})),
            }
        }
    }
    x
}

/// The automation row: how the track's automation runs, which parameter the lane shows, and its value at the playhead.
fn automation(app: &mut SoundApp, ui: &mut Ui, track: &Track, param: &AutoParam, r: Rect) {
    let t = Tokens::current();
    let text = crate::localization::text;
    let r = r.shrink2(vec2(0.0, 1.5));
    super::lanes::disclosure(app, ui, track, Rect::from_center_size(pos2(r.min.x - 9.0, r.center().y), vec2(16.0, 16.0)));
    let (mode_r, rest) = r.split_left_right_at_x(r.min.x + 74.0);
    let (param_r, value_r) = rest.split_left_right_at_x((rest.max.x - 54.0).max(rest.min.x + 40.0));
    let mode = track.mixer.automation_mode;
    let id = track.id.0;
    let key = |what: &str| egui::Id::unique(("studio_automation", what.to_owned(), id));
    let name = crate::localized_format!("Automation mode for {}", track.name);
    let mode_menu = |ui: &mut Ui| {
        for m in AutomationMode::ALL {
            if ui.selectable_label(m == mode, text(m.label())).clicked() {
                let _ = app.run("mix.automation_mode", json!({"track": id, "mode": m.label()}));
            }
        }
    };
    tinted_menu_box(ui, mode_r, key("mode"), text(mode.label()), &name, mode_colour(&t, mode), mode_menu);
    let shown = crate::edit_window::param_label(track, param);
    let name = crate::localized_format!("Automation shown on {track}: {parameter}", track = track.name, parameter = shown);
    menu_box(ui, param_r.with_min_x(param_r.min.x + 4.0), key("param"), &shown, &name, |ui| {
        if ui.selectable_label(false, text("Show Regions")).clicked() {
            let view = if track.kind.is_midi() { "notes" } else { "waveform" };
            let _ = app.run("track.view", json!({"track": id, "view": view}));
            ui.close();
        }
        ui.separator();
        super::lanes::parameters(app, ui, track, &crate::edit_window::automation_id(param), |app, to| {
            let _ = app.run("track.view", json!({"track": id, "view": to}));
        });
    });
    let value = value_text(param, crate::edit_window::value_at(track, param, app.position()));
    let well = value_r.with_min_x(value_r.min.x + 4.0);
    ui.painter().rect(well, 3.0, t.slot_bg, Stroke::new(1.0, t.border), StrokeKind::Inside);
    ui.painter().with_clip_rect(well.intersect(ui.clip_rect())).text(
        well.center(),
        Align2::CENTER_CENTER,
        &value,
        crate::theme::regular(11.0),
        t.text,
    );
    let resp = ui.interact(well, key("value"), Sense::hover());
    let said = crate::localized_format!("{parameter} at the playhead: {value}", parameter = shown, value = value);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &said));
    resp.on_hover_text(said);
}

pub(super) fn value_text(param: &AutoParam, v: f32) -> String {
    match param {
        AutoParam::Volume | AutoParam::SendLevel(_) => crate::widgets::db_text(v),
        AutoParam::Pan(_) | AutoParam::SendPan(_) => crate::widgets::pan_text(v),
        AutoParam::Mute | AutoParam::SendMute(_) => crate::localization::text(if v >= 0.5 { "On" } else { "Off" }).to_owned(),
        AutoParam::Plugin { .. } => format!("{v:.2}"),
    }
}

/// A box that shows a choice and opens its menu.
pub(super) fn menu_box(ui: &mut Ui, r: Rect, id: egui::Id, text: &str, name: &str, items: impl FnOnce(&mut Ui)) {
    tinted_menu_box(ui, r, id, text, name, None, items);
}

/// The colour an automation mode is known by; none while automation is off.
fn mode_colour(t: &Tokens, mode: AutomationMode) -> Option<Color32> {
    match mode {
        AutomationMode::Off => None,
        AutomationMode::Read => Some(t.studio.play_on),
        AutomationMode::Touch | AutomationMode::TouchLatch => Some(t.studio.cycle_on),
        AutomationMode::Latch | AutomationMode::Trim => Some(t.mute),
        AutomationMode::Write => Some(t.studio.record_on),
    }
}

fn tinted_menu_box(ui: &mut Ui, r: Rect, id: egui::Id, text: &str, name: &str, fill: Option<Color32>, items: impl FnOnce(&mut Ui)) {
    let t = Tokens::current();
    let resp = ui.interact(r, id, Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), name));
    let p = ui.painter();
    let ground = fill.unwrap_or(if resp.hovered() { t.button_hi } else { t.button });
    let ink = if fill.is_some() { t.ink_on(ground) } else { t.text };
    p.rect(r, 3.0, ground, Stroke::new(1.0, t.button_border), StrokeKind::Inside);
    let font = crate::theme::regular(11.0);
    let fitted = crate::name_fit::fit_to(p, text, &font, r.width() - 22.0);
    p.text(pos2(r.min.x + 6.0, r.center().y), Align2::LEFT_CENTER, fitted, font, ink);
    crate::edit_window::arrow(p, pos2(r.max.x - 8.0, r.center().y), true, if fill.is_some() { ink } else { t.text_dim });
    crate::widgets::show_focus(p, r, &resp);
    egui::Popup::menu(&resp).show(items);
}

/// The volume slider with the track's level in it, and the pan knob.
fn levels(app: &mut SoundApp, ui: &mut Ui, track: &Track, r: Rect) {
    if track.is_folder() && track.mixer.pan.is_empty() || r.width() < 30.0 {
        return;
    }
    let id = track.id;
    let knob = 22.0;
    let pans = !track.mixer.pan.is_empty() && r.width() >= 90.0;
    let slider = if pans { r.with_max_x(r.max.x - knob - 6.0) } else { r };
    let db = crate::mix_window::mixer_display_volume_db(app, track, id);
    let level = app.meters.get(&id).map_or(0.0, |m| crate::widgets::level_pos(m.level.iter().copied().fold(0.0, f32::max)));
    let name = crate::localized_format!("{} volume", track.name);
    match level_slider(ui, slider, ui.scope_id().with(("studio_volume", id.0)), db, level, &name) {
        Some(Level::Drag(from, to)) => crate::mix_window::move_track_fader(app, id, from, to),
        Some(Level::Set(db)) => crate::mix_window::commit_volume(app, id, db),
        None => {}
    }
    if pans {
        pan(app, ui, track, Rect::from_min_max(pos2(r.max.x - knob, r.min.y), r.max));
    }
}

/// One knob for the track's place: a stereo track's two panners keep their distance and move together.
fn pan(app: &mut SoundApp, ui: &mut Ui, track: &Track, r: Rect) {
    let pans = &track.mixer.pan;
    let stereo = pans.len() == 2;
    let now = if stereo { (pans[0] + pans[1]) * 0.5 } else { pans.first().copied().unwrap_or(0.0) };
    let mut value = now;
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt(("studio_pan", track.id.0)).max_rect(r));
    let tip = crate::localized_format!("{} pan", track.name);
    let resp = crate::widgets::pan_knob(&mut child, r.height(), &mut value, &tip);
    // A double-click types the value; the knob's own centring on it is not sent.
    let typed = super::pointer::pan_entry(ui, &resp, now);
    if resp.double_clicked() {
        value = now;
    }
    if let Some(v) = typed {
        value = v;
    }
    if resp.clicked() && ui.input(|i| i.modifiers.alt) {
        crate::edit_window::reset_pan(app, track);
    } else if (value - now).abs() > f32::EPSILON {
        let to: Vec<f32> = if stereo { pans.iter().map(|p| (p + value - now).clamp(-1.0, 1.0)).collect() } else { vec![value] };
        for (index, pan) in to.into_iter().enumerate() {
            let params = json!({"track": track.id.0, "pan": pan, "index": index});
            let _ = app.engine.execute_merged("mix.pan", &params, &format!("studio-pan:{}", track.id.0));
        }
    }
}
