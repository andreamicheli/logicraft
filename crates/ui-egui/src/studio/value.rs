//! Controls for a value of the inspector: a number that drags up and down, a box that is checked, mixed or not, and
//! a menu of choices. Each takes `None` for "the selection has several values".

use crate::theme::Tokens;
use crate::widgets::show_focus;
use egui::accesskit::{Action, ActionData, Toggled};
use egui::{Align2, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

/// The mark of several different values.
pub(super) const MIXED: &str = "–";

/// How a number behaves.
pub(super) struct Spec<'a> {
    pub min: f64,
    pub max: f64,
    pub default: f64,
    /// What a point of drag adds.
    pub per_point: f64,
    /// What an arrow key adds; the dragged value is rounded to it too.
    pub step: f64,
    pub show: &'a dyn Fn(f64) -> String,
}

impl Spec<'_> {
    fn fit(&self, v: f64) -> f64 {
        let v = if v.is_finite() { v } else { self.default };
        let v = if self.step > 0.0 { (v / self.step).round() * self.step } else { v };
        v.clamp(self.min, self.max)
    }
}

/// What the person did to a number.
#[derive(Debug, PartialEq)]
pub(super) enum Change {
    /// A drag moved it; more follow, and they make one undo step.
    Live(f64),
    /// The drag ended.
    Done,
    /// Set at once: typed, a key, or reset.
    Set(f64),
}

/// The first number in `text`, with its sign: "+3 st" is 3, "-12.5 dB" is -12.5.
fn number(text: &str) -> Option<f64> {
    let t: String = text.trim().replace(',', ".");
    let end = t.char_indices().find(|(i, c)| !(c.is_ascii_digit() || *c == '.' || (*i == 0 && matches!(c, '+' | '-')))).map_or(t.len(), |(i, _)| i);
    t.get(..end)?.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// A number in a small box of `width`. Drag it up or down, double-click or press Enter to type it, Option-click or
/// press Delete for the default.
pub(super) fn drag_value(ui: &mut Ui, id: egui::Id, name: &str, value: Option<f64>, width: f32, spec: &Spec<'_>) -> Option<Change> {
    let t = Tokens::current();
    let edit_id = id.with("typing");
    if let Some(mut typed) = ui.ctx().data(|d| d.get_temp::<String>(edit_id)) {
        let resp = ui.add(egui::TextEdit::singleline(&mut typed).id(id.with("field")).desired_width(width - 8.0).font(crate::theme::regular(11.5)));
        let resp = crate::widgets::named_text_field(resp, name);
        let lost = resp.lost_focus();
        if !lost && !ui.ctx().data(|d| d.get_temp::<bool>(edit_id.with("open")).unwrap_or(false)) {
            resp.request_focus();
            ui.ctx().data_mut(|d| d.insert_temp(edit_id.with("open"), true));
        }
        if lost {
            ui.ctx().data_mut(|d| {
                d.remove::<String>(edit_id);
                d.remove::<bool>(edit_id.with("open"));
            });
            let cancel = ui.input(|i| i.key_pressed(egui::Key::Escape));
            return number(&typed).filter(|_| !cancel).map(|v| Change::Set(spec.fit(v)));
        }
        ui.ctx().data_mut(|d| d.insert_temp(edit_id, typed));
        return None;
    }
    let (r, _) = ui.allocate_exact_size(vec2(width, 18.0), Sense::hover());
    let resp = ui.interact(r, id, Sense::click_and_drag());
    let shown = value.map_or_else(|| MIXED.to_owned(), |v| (spec.show)(v));
    let spoken = if value.is_some() { shown.clone() } else { crate::localization::text("Mixed").to_owned() };
    let said = crate::localized_format!("{name}, {value}", name = name, value = spoken);
    let v0 = value.unwrap_or(spec.default);
    resp.widget_info(|| egui::WidgetInfo::slider(ui.is_enabled(), v0, &said));
    ui.ctx().accesskit_node_builder(resp.id, |node| {
        node.set_min_numeric_value(spec.min);
        node.set_max_numeric_value(spec.max);
        node.set_value(spoken.as_str());
        for action in [Action::SetValue, Action::Increment, Action::Decrement] {
            node.add_action(action);
        }
    });
    let p = ui.painter();
    let fill = if resp.hovered() || resp.dragged() { t.button_hi } else { t.slot_bg };
    p.rect(r, 3.0, fill, Stroke::new(1.0, t.border), StrokeKind::Inside);
    let ink = if value.is_some() { t.text } else { t.text_dim };
    p.with_clip_rect(r.shrink(2.0)).text(pos2(r.max.x - 6.0, r.center().y), Align2::RIGHT_CENTER, &shown, crate::theme::regular(11.5), ink);
    show_focus(p, r, &resp);
    let resp = resp.on_hover_text(crate::localization::text("Drag up or down. Double-click to type, Option-click to reset"));

    let alt = ui.input(|i| i.modifiers.alt);
    let start_typing = |ui: &Ui| {
        let text = value.map_or_else(String::new, |v| (spec.show)(v));
        ui.ctx().data_mut(|d| d.insert_temp(edit_id, text));
    };
    if resp.clicked_by(egui::PointerButton::Primary) && alt {
        return Some(Change::Set(spec.default));
    }
    if resp.double_clicked() {
        start_typing(ui);
        return None;
    }
    let drag_id = id.with("drag");
    if resp.drag_started() {
        ui.ctx().data_mut(|d| d.insert_temp(drag_id, (v0, 0.0_f32, v0)));
    }
    if resp.dragged()
        && let Some((start, travel, last)) = ui.ctx().data(|d| d.get_temp::<(f64, f32, f64)>(drag_id))
    {
        let travel = travel - resp.drag_delta().y;
        let next = spec.fit(start + f64::from(travel) * spec.per_point);
        ui.ctx().data_mut(|d| d.insert_temp(drag_id, (start, travel, next)));
        return (next != last).then_some(Change::Live(next));
    }
    if resp.drag_stopped() {
        ui.ctx().data_mut(|d| d.remove::<(f64, f32, f64)>(drag_id));
        return Some(Change::Done);
    }
    if resp.has_focus() {
        ui.memory_mut(|m| m.set_focus_lock_filter(resp.id, egui::EventFilter { vertical_arrows: true, ..Default::default() }));
        let (steps, reset, type_it) = ui.input(|i| {
            let steps = i.num_presses(egui::Key::ArrowUp) as f64 - i.num_presses(egui::Key::ArrowDown) as f64;
            let reset = i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::Backspace);
            (steps, reset, i.key_pressed(egui::Key::Enter))
        });
        if steps != 0.0 {
            return Some(Change::Set(spec.fit(v0 + steps * spec.step)));
        }
        if reset {
            return Some(Change::Set(spec.default));
        }
        if type_it {
            start_typing(ui);
            return None;
        }
    }
    ui.input(|i| {
        let asked = |a| i.num_accesskit_action_requests(resp.id, a) as f64;
        let steps = asked(Action::Increment) - asked(Action::Decrement);
        if steps != 0.0 {
            return Some(Change::Set(spec.fit(v0 + steps * spec.step)));
        }
        i.accesskit_action_requests(resp.id, Action::SetValue).find_map(|r| match r.data {
            Some(ActionData::NumericValue(v)) => Some(Change::Set(spec.fit(v))),
            _ => None,
        })
    })
}

/// A box with its caption: checked, unchecked or (`None`) mixed. Returns the value a click asks for.
pub(super) fn tri_check(ui: &mut Ui, id: egui::Id, name: &str, caption: &str, on: Option<bool>) -> Option<bool> {
    let t = Tokens::current();
    let galley = ui.painter().layout_no_wrap(caption.to_owned(), crate::theme::regular(11.5), t.text);
    let (r, _) = ui.allocate_exact_size(vec2(18.0 + galley.size().x, 18.0), Sense::hover());
    let resp = ui.interact(r, id, Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, ui.is_enabled(), on == Some(true), name));
    if on.is_none() {
        ui.ctx().accesskit_node_builder(resp.id, |node| node.set_toggled(Toggled::Mixed));
    }
    let b = Rect::from_min_size(pos2(r.min.x, r.center().y - 6.5), vec2(13.0, 13.0));
    let p = ui.painter();
    let filled = on != Some(false);
    let fill = if filled { t.accent } else { t.slot_bg };
    p.rect(b, 3.0, fill, Stroke::new(1.0, if resp.hovered() { t.text_dim } else { t.button_border }), StrokeKind::Inside);
    let ink = Stroke::new(1.8, t.ink_on(t.accent));
    match on {
        Some(true) => {
            p.line_segment([pos2(b.min.x + 3.0, b.center().y), pos2(b.min.x + 5.5, b.max.y - 3.5)], ink);
            p.line_segment([pos2(b.min.x + 5.5, b.max.y - 3.5), pos2(b.max.x - 2.5, b.min.y + 3.5)], ink);
        }
        None => {
            p.line_segment([pos2(b.min.x + 3.0, b.center().y), pos2(b.max.x - 3.0, b.center().y)], ink);
        }
        Some(false) => {}
    }
    p.galley(pos2(r.min.x + 18.0, r.center().y - galley.size().y * 0.5), galley, t.text);
    show_focus(p, r, &resp);
    resp.clicked().then_some(on != Some(true))
}

/// A menu of `items` (value, caption), showing the current one or the mixed mark. Returns the value picked.
pub(super) fn choose<'a>(ui: &mut Ui, id: egui::Id, name: &str, current: Option<&str>, items: &[(&'a str, String)], width: f32) -> Option<&'a str> {
    let shown = current.and_then(|c| items.iter().find(|(v, _)| *v == c)).map_or_else(|| MIXED.to_owned(), |(_, l)| l.clone());
    let mut picked = None;
    let resp = egui::ComboBox::from_id_salt(id)
        .width(width - 8.0)
        .selected_text(egui::RichText::new(&shown).font(crate::theme::regular(11.5)))
        .show_ui(ui, |ui| {
            for (value, label) in items {
                if ui.selectable_label(current == Some(*value), label).clicked() {
                    picked = Some(*value);
                }
            }
        });
    let said = crate::localized_format!("{name}, {value}", name = name, value = shown);
    resp.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, ui.is_enabled(), &said));
    picked
}

#[cfg(test)]
mod tests {
    use super::number;

    #[test]
    fn typed_numbers_keep_their_sign_and_drop_their_unit() {
        assert_eq!(number("+3 st"), Some(3.0));
        assert_eq!(number("-12,5 dB"), Some(-12.5));
        assert_eq!(number("dB"), None);
    }
}
