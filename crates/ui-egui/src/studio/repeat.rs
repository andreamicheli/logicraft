//! The Repeat Multiple question: how many, copies or aliases, and how far apart.

use crate::SoundApp;
use crate::localization::text;
use egui::{Id, Order, Ui};
use serde_json::{Value, json};

#[derive(Clone, Debug)]
struct Ask {
    count: u32,
    aliases: bool,
    spacing: &'static str,
    fresh: bool,
}

fn key() -> Id {
    Id::unique("studio_repeat_multiple")
}

/// `studio.repeat_dialog`.
pub(super) fn open(app: &mut SoundApp) -> Result<Value, String> {
    if app.engine.session().edit.selected_clips.is_empty() {
        return Err(text("Select the regions to repeat first").to_owned());
    }
    app.ui.studio.repeat_asked = true;
    Ok(json!({}))
}

/// Draws the question while there is one. Enter repeats, Escape leaves it.
pub(crate) fn show(app: &mut SoundApp, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    if std::mem::take(&mut app.ui.studio.repeat_asked) {
        ctx.data_mut(|d| d.insert_temp(key(), Ask { count: 2, aliases: false, spacing: "auto", fresh: true }));
    }
    let Some(mut ask) = ctx.data(|d| d.get_temp::<Ask>(key())) else { return };
    let (mut go, mut cancel) = (false, false);
    egui::Window::new(text("Repeat Multiple"))
        .id(key())
        .order(Order::Foreground)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(&ctx, |ui| {
            egui::Grid::new("repeat_grid").num_columns(2).show(ui, |ui| {
                ui.label(text("Repeats"));
                let count = ui.add(egui::DragValue::new(&mut ask.count).range(1..=256));
                count.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, text("Repeats")));
                if std::mem::take(&mut ask.fresh) {
                    count.request_focus();
                }
                ui.end_row();
                ui.label(text("As"));
                ui.horizontal(|ui| {
                    crate::widgets::radio_value(ui, &mut ask.aliases, false, text("Copies"));
                    crate::widgets::radio_value(ui, &mut ask.aliases, true, text("Aliases"));
                });
                ui.end_row();
                ui.label(text("Spacing"));
                ui.horizontal(|ui| {
                    // Aliases follow their original back to back.
                    if ask.aliases {
                        ask.spacing = "auto";
                    }
                    for (value, label) in [("auto", "Auto"), ("bar", "Bar"), ("beat", "Beat")] {
                        ui.add_enabled_ui(!ask.aliases || value == "auto", |ui| {
                            crate::widgets::radio_value(ui, &mut ask.spacing, value, text(label))
                        });
                    }
                });
                ui.end_row();
            });
            ui.horizontal(|ui| {
                go = ui.button(text("Repeat")).clicked();
                cancel = ui.button(text("Cancel")).clicked();
            });
        });
    go |= ctx.input(|i| i.key_pressed(egui::Key::Enter));
    cancel |= crate::framework::take_escape(&ctx);
    if go && !cancel {
        let params = json!({"count": ask.count, "as": if ask.aliases { "aliases" } else { "copies" }, "spacing": ask.spacing});
        if let Err(e) = app.run("region.repeat", params) {
            app.ui.say(e);
        }
    }
    if go || cancel {
        ctx.data_mut(|d| d.remove::<Ask>(key()));
    } else {
        ctx.data_mut(|d| d.insert_temp(key(), ask));
    }
}
