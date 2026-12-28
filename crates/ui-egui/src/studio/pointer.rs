//! Pointer gestures of the Studio layout that widgets shared with the Classic layout ask about: Shift for fine drags,
//! and the typed value a double-click on a pan knob opens.

use egui::{Area, Id, Key, Order, Response, Ui};

fn flag() -> Id {
    Id::unique("studio_gestures")
}

/// Says, each frame, whether the Studio gestures apply.
pub(crate) fn mark(app: &crate::SoundApp, ctx: &egui::Context) {
    let on = super::on(app);
    ctx.data_mut(|d| d.insert_temp(flag(), on));
}

/// Whether the gestures of the Studio layout apply.
pub(crate) fn studio(ui: &Ui) -> bool {
    ui.data(|d| d.get_temp(flag())).unwrap_or(false)
}

/// Whether a drag is a fine one: Command or Control held, or in the Studio layout Shift.
pub(crate) fn fine(ui: &Ui) -> bool {
    let shift = studio(ui);
    ui.input(|i| i.modifiers.command || i.modifiers.ctrl || shift && i.modifiers.shift)
}

/// A double-click on the pan knob `resp` opens a field for its value, -100 (left) to 100 (right). Returns what was
/// typed, -1 to 1, when Enter closes it.
pub(super) fn pan_entry(ui: &mut Ui, resp: &Response, now: f32) -> Option<f32> {
    let id = resp.id.with("pan_entry");
    if resp.double_clicked() {
        ui.data_mut(|d| d.insert_temp(id, (format!("{:.0}", now * 100.0), true)));
    }
    let (mut text, fresh) = ui.data(|d| d.get_temp::<(String, bool)>(id))?;
    let shown = Area::new(id).order(Order::Foreground).fixed_pos(resp.rect.left_bottom()).constrain(true).show(ui.ctx(), |ui| {
        egui::Frame::menu(ui.style()).show(ui, |ui| {
            let edit = egui::TextEdit::singleline(&mut text).desired_width(44.0);
            let field = ui.add(edit).accessible_name(crate::localization::text("Pan, -100 to 100"));
            if fresh {
                field.request_focus();
            }
            field.lost_focus()
        })
    });
    if !shown.inner.inner {
        ui.data_mut(|d| d.insert_temp(id, (text, false)));
        return None;
    }
    ui.data_mut(|d| d.remove::<(String, bool)>(id));
    let typed = ui.input(|i| i.key_pressed(Key::Enter)).then(|| text.trim().parse::<f32>().ok()).flatten()?;
    typed.is_finite().then(|| (typed / 100.0).clamp(-1.0, 1.0))
}
