//! New from Template and the list of backups.

use crate::SoundApp;
use crate::localization::text;
use egui::{Id, Ui};
use serde_json::{Value, json};
use soundcraft_engine::cmd::project::TEMPLATES;

#[derive(Clone)]
enum Ask {
    Templates,
    Backups(Vec<(String, u64)>),
}

fn key() -> Id {
    Id::unique("studio_project")
}

/// `studio.new_from_template`.
pub(super) fn templates(app: &mut SoundApp) -> Result<Value, String> {
    app.ui.studio.project_asked = Some(super::state::Asked::new(Ask::Templates));
    Ok(json!({}))
}

/// `studio.backups`.
pub(super) fn backups(app: &mut SoundApp) -> Result<Value, String> {
    let found = app.engine.execute("session.backups", &json!({})).map_err(|e| e.to_string())?;
    let list = found.get("backups").and_then(Value::as_array).into_iter().flatten();
    let list = list.filter_map(|b| Some((b.get("path")?.as_str()?.to_owned(), b.get("saved_unix")?.as_u64()?))).collect();
    app.ui.studio.project_asked = Some(super::state::Asked::new(Ask::Backups(list)));
    Ok(json!({}))
}

fn when(saved: u64) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(saved, |d| d.as_secs());
    let minutes = now.saturating_sub(saved) / 60;
    match minutes {
        0..60 => crate::localized_format!("{n} minutes ago", n = minutes),
        60..1440 => crate::localized_format!("{n} hours ago", n = minutes / 60),
        _ => crate::localized_format!("{n} days ago", n = minutes / 1440),
    }
}

/// Draws the list while it is open. Escape leaves it.
pub(crate) fn show(app: &mut SoundApp, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    if let Some(ask) = app.ui.studio.project_asked.take()
        && let Some(ask) = ask.get::<Ask>()
    {
        ctx.data_mut(|d| d.insert_temp(key(), (ask.clone(), true)));
    }
    let Some((ask, fresh)) = ctx.data(|d| d.get_temp::<(Ask, bool)>(key())) else { return };
    let title = if matches!(ask, Ask::Templates) { "New from Template" } else { "Backups" };
    let mut cancel = false;
    let mut chosen: Option<(&str, Value, bool)> = None;
    egui::Window::new(text(title)).id(key()).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO).show(
        &ctx,
        |ui| {
            match &ask {
                Ask::Templates => {
                    for (i, t) in TEMPLATES.iter().enumerate() {
                        let r = ui.button(text(t.name));
                        if fresh && i == 0 {
                            r.request_focus();
                        }
                        if r.clicked() {
                            chosen = Some(("project.new", json!({"template": t.id}), t.id == "live_grid"));
                        }
                    }
                    if ui.button(text("From a Saved Template or a Blank Session...")).clicked() {
                        chosen = Some(("session.new", json!({}), false));
                    }
                }
                Ask::Backups(list) => {
                    if list.is_empty() {
                        ui.label(text("No backups yet: one is kept each time a saved session is saved again"));
                    }
                    for (path, saved) in list {
                        let name = std::path::Path::new(path).file_name().map_or_else(Default::default, |n| n.to_string_lossy().into_owned());
                        if ui.button(format!("{} · {name}", when(*saved))).clicked() {
                            chosen = Some(("session.open", json!({"path": path}), false));
                        }
                    }
                }
            }
            cancel = ui.button(text("Cancel")).clicked();
        },
    );
    cancel |= crate::framework::take_escape(&ctx);
    let done = cancel || chosen.is_some();
    if let Some((id, params, grid)) = chosen {
        // Unsaved changes are asked about as for the menu's New and Open.
        match crate::dialogs::run_or_ask(app, id, params) {
            Ok(_) if grid => {
                if let Err(e) = app.run("studio.clip_grid", json!({"value": true})) {
                    app.ui.say(e);
                }
            }
            Ok(_) => {}
            Err(e) => app.ui.say(e),
        }
    }
    if done {
        ctx.data_mut(|d| d.remove::<(Ask, bool)>(key()));
    } else {
        ctx.data_mut(|d| d.insert_temp(key(), (ask, false)));
    }
}
