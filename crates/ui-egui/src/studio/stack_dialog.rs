//! The small dialog that makes a track stack of the selected tracks.

use crate::SoundApp;
use egui::{Area, Context, Id, Order};
use serde_json::{Value, json};

#[derive(Clone)]
struct Draft {
    folder: bool,
    name: String,
    /// Not yet shown: the name takes the keyboard.
    fresh: bool,
}

/// `studio.new_stack`: opens the dialog on the kind asked for.
pub(super) fn open(app: &mut SoundApp, p: &Value) -> Result<Value, String> {
    if app.engine.session().edit.selected_tracks.is_empty() {
        return Err("select the tracks of the stack first".into());
    }
    let folder = p.get("kind").and_then(Value::as_str) == Some("folder");
    app.ui.studio.stack_dialog = Some(folder);
    Ok(json!({}))
}

fn key() -> Id {
    Id::unique("studio_stack_dialog")
}

/// Draws the dialog while it is open. Enter creates the stack; Escape or Cancel closes it.
pub(crate) fn show(app: &mut SoundApp, ctx: &Context) {
    if let Some(folder) = app.ui.studio.stack_dialog.take() {
        ctx.data_mut(|d| d.insert_temp(key(), Draft { folder, name: String::new(), fresh: true }));
    }
    let Some(mut draft) = ctx.data(|d| d.get_temp::<Draft>(key())) else { return };
    let tracks = app.engine.session().edit.selected_tracks.clone();
    let (mut create, mut cancel) = (false, false);
    let text = crate::localization::text;
    Area::new(key()).order(Order::Foreground).anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO).show(ctx, |ui| {
        egui::Frame::window(ui.style()).show(ui, |ui| {
            ui.set_width(280.0);
            ui.label(egui::RichText::new(text("New Track Stack")).strong());
            crate::widgets::radio_value(ui, &mut draft.folder, false, text("Summing Stack"))
                .on_hover_text(text("The tracks play into the stack's fader"));
            crate::widgets::radio_value(ui, &mut draft.folder, true, text("Folder Stack"))
                .on_hover_text(text("Outputs stay; the fader works on each track"));
            let label = ui.label(text("Name"));
            let field = ui.text_edit_singleline(&mut draft.name).labelled_by(label.id);
            if draft.fresh {
                field.request_focus();
            }
            create = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            ui.horizontal(|ui| {
                create |= ui.button(text("Create")).clicked();
                cancel = ui.button(text("Cancel")).clicked();
            });
        });
    });
    cancel |= ctx.input(|i| i.key_pressed(egui::Key::Escape));
    if create {
        let kind = if draft.folder { "folder" } else { "summing" };
        let mut params = json!({"tracks": tracks.iter().map(|t| t.0).collect::<Vec<_>>(), "kind": kind});
        if !draft.name.trim().is_empty() {
            params["name"] = json!(draft.name.trim());
        }
        if let Err(e) = app.run("track.stack", params) {
            app.ui.say(e);
        }
    }
    draft.fresh = false;
    ctx.data_mut(|d| {
        if create || cancel {
            d.remove::<Draft>(key());
        } else {
            d.insert_temp(key(), draft);
        }
    });
}
