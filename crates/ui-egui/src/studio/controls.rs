//! Controls the Studio layout's panes share.

use super::icons::{self, Icon};
use crate::theme::Tokens;
use crate::widgets::{focus_ring, shade, show_focus};
use egui::{Align2, Color32, Rect, Response, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use soundcraft_model::{fader_db_to_pos, fader_pos_to_db};

/// What a key of the control bar shows.
pub(super) enum Face<'a> {
    Icon(Icon),
    /// One of `crate::icons`.
    Shared(&'a str),
}

/// A key: raised at rest, in `lit` with dark ink while `on`. `name` is what a screen reader and the tooltip say.
pub(super) fn key(ui: &mut Ui, r: Rect, face: &Face<'_>, on: bool, lit: Color32, name: &str, chord: Option<&str>) -> Response {
    let t = Tokens::current();
    let resp = ui.interact(r, ui.scope_id().with(("studio_key", name)), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), on, name));
    let base = if on { lit } else { t.studio.key };
    let lift = if resp.is_pointer_button_down_on() {
        -0.12
    } else if resp.hovered() {
        0.10
    } else {
        0.0
    };
    let p = ui.painter();
    crate::widgets::rounded_vgradient(p, r, 5.0, shade(base, lift + 0.05), shade(base, lift - 0.05));
    p.rect_stroke(r, 5.0, Stroke::new(1.0, t.studio.key_edge), StrokeKind::Outside);
    let ink = if on { t.ink_on(lit) } else { t.text };
    let ink = if ui.is_enabled() { ink } else { ink.gamma_multiply(0.4) };
    let at = Rect::from_center_size(r.center(), egui::Vec2::splat(20.0));
    match face {
        Face::Icon(icon) => icons::draw(p, at, *icon, ink),
        Face::Shared(icon) => crate::icons::draw(p, at, icon, ink),
    }
    if resp.has_focus() {
        focus_ring(p, r);
    }
    match chord {
        Some(chord) => resp.on_hover_text(format!("{name} ({chord})")),
        None => resp.on_hover_text(name),
    }
}

/// A small button that is only its icon.
pub(super) fn flat_icon(ui: &mut Ui, r: Rect, icon: Icon, name: &str) -> Response {
    let t = Tokens::current();
    let resp = ui.interact(r, ui.scope_id().with(("studio_icon", name)), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), name));
    if resp.hovered() {
        ui.painter().rect_filled(r, 4.0, t.button_hi);
    }
    icons::draw(ui.painter(), r.shrink(2.0), icon, if resp.hovered() { t.text } else { t.text_dim });
    show_focus(ui.painter(), r, &resp);
    resp.on_hover_text(name)
}

/// A letter button of a track header (M, S, R, I). Off, it is a dark key; `hint` marks a state that is not its own, such
/// as the mute another track's solo implies, with the lit colour's outline.
pub(super) fn letter(ui: &mut Ui, r: Rect, text: &str, on: bool, hint: bool, lit: Color32, name: &str) -> Response {
    let t = Tokens::current();
    let resp = ui.interact(r, ui.scope_id().with(("studio_letter", name)), Sense::click_and_drag());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), on, name));
    let fill = if on { lit } else { t.button };
    let fill = if resp.hovered() { shade(fill, 0.1) } else { fill };
    let p = ui.painter();
    p.rect(r, 3.0, fill, Stroke::new(1.0, if hint && !on { lit } else { t.button_border }), StrokeKind::Inside);
    p.text(r.center(), Align2::CENTER_CENTER, text, crate::theme::bold(11.0), if on { t.ink_on(lit) } else { t.text });
    if resp.has_focus() {
        focus_ring(p, r);
    }
    resp
}

/// What a level slider was asked for.
pub(super) enum Level {
    /// Dragged from the first level to the second.
    Drag(f32, f32),
    /// Set at once, by a double-click or a key.
    Set(f32),
}

/// A horizontal level slider over the fader's own scale, with the signal's `level` (0 to 1) in its groove.
pub(super) fn level_slider(ui: &mut Ui, r: Rect, id: egui::Id, db: f32, level: f32, name: &str) -> Option<Level> {
    let t = Tokens::current();
    let resp = ui.interact(r, id, Sense::click_and_drag());
    let said = crate::localized_format!("{name}, {value}", name = name, value = crate::widgets::db_text(db));
    resp.widget_info(|| egui::WidgetInfo::slider(ui.is_enabled(), f64::from(db), &said));
    let knob = 7.0;
    let groove = Rect::from_center_size(r.center(), vec2(r.width() - 2.0, 6.0));
    let (from, to) = (r.min.x + knob, r.max.x - knob);
    let x = egui::lerp(from..=to, fader_db_to_pos(db));
    let p = ui.painter();
    p.rect(groove, 3.0, t.slot_bg, Stroke::new(1.0, t.border), StrokeKind::Outside);
    p.rect_filled(groove.with_max_x(x), 3.0, t.border_light);
    let heard = groove.with_max_x(groove.min.x + groove.width() * level.clamp(0.0, 1.0));
    if heard.width() > 1.0 {
        p.rect_filled(heard.shrink2(vec2(0.0, 1.0)), 2.0, if level > 0.98 { t.meter_red } else { t.meter_green });
    }
    let c = pos2(x, r.center().y);
    let face = if resp.hovered() || resp.dragged() { t.text } else { t.header_text };
    p.circle(c, knob - 0.5, face, Stroke::new(1.0, t.border));
    if resp.has_focus() {
        focus_ring(p, r);
    }
    let resp = resp.on_hover_text(&said);
    if resp.double_clicked() || (resp.clicked() && ui.input(|i| i.modifiers.alt)) {
        return Some(Level::Set(0.0));
    }
    if resp.dragged()
        && let Some(q) = resp.interact_pointer_pos()
    {
        let start = ui.ctx().data_mut(|d| {
            if resp.drag_started() {
                d.insert_temp(id, db);
            }
            d.get_temp::<f32>(id).unwrap_or(db)
        });
        // A fine drag moves the knob a tenth as far as the pointer, from where it is.
        let pos = if crate::studio::pointer::fine(ui) {
            fader_db_to_pos(db) + ui.input(|i| i.pointer.delta().x) * 0.1 / (to - from)
        } else {
            egui::remap_clamp(q.x, from..=to, 0.0..=1.0)
        };
        return Some(Level::Drag(start, fader_pos_to_db(pos.clamp(0.0, 1.0))));
    }
    if resp.has_focus() {
        ui.memory_mut(|m| m.set_focus_lock_filter(id, egui::EventFilter { horizontal_arrows: true, ..Default::default() }));
        let steps = ui.input(|i| i.num_presses(egui::Key::ArrowRight) as f32 - i.num_presses(egui::Key::ArrowLeft) as f32);
        if steps != 0.0 {
            return Some(Level::Set((db.max(-60.0) + steps).min(12.0)));
        }
    }
    None
}

/// A menu's button in a pane's local bar: its text and a small arrow.
pub(super) fn menu_button(ui: &mut Ui, text: &str, name: &str, items: impl FnOnce(&mut Ui)) -> Response {
    let t = Tokens::current();
    let galley = ui.painter().layout_no_wrap(text.to_owned(), crate::theme::regular(12.0), t.text);
    let (r, resp) = ui.allocate_exact_size(vec2(galley.size().x + 24.0, 19.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), name));
    if resp.hovered() {
        ui.painter().rect_filled(r, 4.0, t.button);
    }
    ui.painter().galley(pos2(r.min.x + 6.0, r.center().y - galley.size().y * 0.5), galley, t.text);
    crate::edit_window::arrow(ui.painter(), pos2(r.max.x - 9.0, r.center().y), true, t.text_dim);
    show_focus(ui.painter(), r, &resp);
    egui::Popup::menu(&resp).show(items);
    resp
}
