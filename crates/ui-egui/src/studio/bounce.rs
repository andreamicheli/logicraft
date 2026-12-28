//! The Bounce in Place and Export as Loop dialogs.

use crate::SoundApp;
use crate::localization::text;
use egui::{Id, Key, Ui};
use serde_json::{Value, json};

#[derive(Clone)]
enum Ask {
    /// Tracks when named, else the selected regions.
    Bounce {
        tracks: Vec<u64>,
        same: bool,
        source: &'static str,
        effects: bool,
        tail: f64,
    },
    Loop {
        dir: String,
        name: String,
        tags: String,
        effects: bool,
    },
}

fn key() -> Id {
    Id::unique("studio_bounce")
}

/// `studio.bounce_in_place`: the selected regions, or the `tracks` given.
pub(super) fn open(app: &mut SoundApp, p: &Value) -> Result<Value, String> {
    let tracks: Vec<u64> = p.get("tracks").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_u64).collect();
    let edit = &app.engine.session().edit;
    let tracks = if tracks.is_empty() && edit.selected_clips.is_empty() { edit.selected_tracks.iter().map(|t| t.0).collect() } else { tracks };
    if tracks.is_empty() && edit.selected_clips.is_empty() {
        return Err(text("Select regions or tracks first").to_owned());
    }
    let tail = if tracks.is_empty() { 0.0 } else { 2.0 };
    put(app, Ask::Bounce { tracks, same: false, source: "mute", effects: true, tail });
    Ok(json!({}))
}

/// `studio.export_loop`.
pub(super) fn open_loop(app: &mut SoundApp) -> Result<Value, String> {
    let s = app.engine.session();
    let first = s.edit.selected_clips.first().and_then(|c| s.find_clip(*c)).map(|(_, c)| c.name.clone());
    let name = first.ok_or_else(|| text("Select the regions to make a loop of").to_owned())?;
    let folders = app.engine.execute("loops.folders_list", &json!({})).map_err(|e| e.to_string())?;
    let dir = folders.get("folders").and_then(|f| f.get(0)).and_then(|f| f.get("path")).and_then(Value::as_str);
    // With no folder in the library yet, one of the app's own in the home folder.
    let dir = dir
        .map_or_else(|| std::path::Path::new(&crate::dialogs::default_dir()).join("SoundCraft Loops").to_string_lossy().into_owned(), str::to_owned);
    put(app, Ask::Loop { dir, name, tags: String::new(), effects: true });
    Ok(json!({}))
}

fn put(app: &mut SoundApp, ask: Ask) {
    app.ui.studio.bounce_asked = Some(super::state::Asked::new(ask));
}

fn field(ui: &mut Ui, label: &str, value: &mut String) -> egui::Response {
    ui.label(text(label));
    let r = ui.text_edit_singleline(value);
    crate::widgets::named_text_field(r.clone(), text(label));
    ui.end_row();
    r
}

/// Draws the dialog while it is open. Enter goes on, Escape leaves it.
pub(crate) fn show(app: &mut SoundApp, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    if let Some(ask) = app.ui.studio.bounce_asked.take()
        && let Some(ask) = ask.get::<Ask>()
    {
        ctx.data_mut(|d| d.insert_temp(key(), (ask.clone(), true)));
    }
    let Some((mut ask, fresh)) = ctx.data(|d| d.get_temp::<(Ask, bool)>(key())) else { return };
    let title = if matches!(ask, Ask::Bounce { .. }) { "Bounce in Place" } else { "Export as Loop" };
    let (mut ok, mut cancel) = (false, false);
    egui::Window::new(text(title)).id(key()).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO).show(
        &ctx,
        |ui| {
            egui::Grid::new("bounce_grid").num_columns(2).show(ui, |ui| match &mut ask {
                Ask::Bounce { tracks, same, source, effects, tail } => {
                    if tracks.is_empty() {
                        ui.label(text("Destination"));
                        ui.horizontal(|ui| {
                            let first = crate::widgets::radio_value(ui, same, false, text("New track"));
                            if fresh {
                                first.request_focus();
                            }
                            crate::widgets::radio_value(ui, same, true, text("Same track"));
                        });
                        ui.end_row();
                    }
                    ui.label(text("Source"));
                    ui.horizontal(|ui| {
                        // The same track takes the bounce in the regions' place.
                        if *same {
                            *source = "delete";
                        }
                        for (value, label) in [("leave", "Leave"), ("mute", "Mute"), ("delete", "Delete")] {
                            ui.add_enabled_ui(!*same || value == "delete", |ui| crate::widgets::radio_value(ui, source, value, text(label)));
                        }
                    });
                    ui.end_row();
                    ui.label(text("Effects"));
                    ui.checkbox(effects, text("Include effects"));
                    ui.end_row();
                    ui.label(text("Tail"));
                    let r = ui.add(egui::DragValue::new(tail).range(0.0..=30.0).speed(0.1).suffix(" s"));
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, text("Tail")));
                    ui.end_row();
                }
                Ask::Loop { dir, name, tags, effects } => {
                    let first = field(ui, "Name", name);
                    if fresh {
                        first.request_focus();
                    }
                    field(ui, "Tags", tags).on_hover_text(text("Words such as drums, bass or dark, separated by spaces"));
                    field(ui, "Folder", dir);
                    ui.label(text("Tempo"));
                    ui.label(text("The song's tempo at the loop's start"));
                    ui.end_row();
                    ui.label(text("Effects"));
                    ui.checkbox(effects, text("Include effects"));
                    ui.end_row();
                }
            });
            ui.horizontal(|ui| {
                ok = ui.button(text("OK")).clicked();
                cancel = ui.button(text("Cancel")).clicked();
            });
        },
    );
    ok |= ctx.input(|i| i.key_pressed(Key::Enter));
    cancel |= crate::framework::take_escape(&ctx);
    if ok && !cancel {
        let done = match &ask {
            Ask::Bounce { tracks, same, source, effects, tail } if tracks.is_empty() => {
                let to = if *same { "same_track" } else { "new_track" };
                app.run("region.bounce_in_place", json!({"destination": to, "source": source, "effects": effects, "tail": tail}))
            }
            Ask::Bounce { tracks, source, effects, tail, .. } => {
                app.run("track.bounce_in_place", json!({"tracks": tracks, "source": source, "effects": effects, "tail": tail}))
            }
            Ask::Loop { dir, name, tags, effects } => {
                let tags: Vec<&str> = tags.split([' ', ',']).filter(|t| !t.is_empty()).collect();
                app.run("loops.export_selection", json!({"dir": dir, "name": name, "tags": tags, "effects": effects}))
            }
        };
        match done {
            Ok(v) => {
                if let Some(path) = v.get("path").and_then(Value::as_str) {
                    app.ui.say(crate::localized_format!("Loop saved as {path}", path = path));
                }
            }
            Err(e) => app.ui.say(e),
        }
    }
    if ok || cancel {
        ctx.data_mut(|d| d.remove::<(Ask, bool)>(key()));
    } else {
        ctx.data_mut(|d| d.insert_temp(key(), (ask, false)));
    }
}
