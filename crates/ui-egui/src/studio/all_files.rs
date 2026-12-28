//! The File Browser's All Files tab: places to go to (the home and project folders and the favourites), and under them
//! the list, search and player of the Workspace window. A click plays a file; a drag takes it to a track, a cell of the
//! Clip Grid or a sampler.

use super::state::{Pane, Right};
use crate::SoundApp;
use crate::localization::text;
use crate::theme::Tokens;
use egui::{Rect, Ui, vec2};
use serde_json::{Value, json};
use soundcraft_engine::file_access::{self, check_read};

/// The File Browser's tab for this pane.
const TAB: usize = 1;
/// How many favourites are kept, and how tall the list of places grows.
const MOST: usize = 64;
const PLACES_H: f32 = 104.0;

pub(super) const PARAMS: &str = concat!(
    "{folder?: a folder's path, favorite?: bool (the folder shown becomes a favourite, or no longer is one)} — shows the files ",
    "of this computer in the File Browser. Reply: {folder, favorites}"
);

/// Whether the tab is on screen, but for the Workspace window, which shows the same.
pub(crate) fn shown(app: &SoundApp) -> bool {
    super::on(app) && app.ui.studio.browser_tab == TAB && app.ui.studio.shows(Pane::Right(Right::FileBrowser)) && !super::right::has_guest(app)
}

fn folder(app: &SoundApp) -> String {
    if app.ui.workspace_dir.is_empty() { crate::dialogs::default_dir() } else { app.ui.workspace_dir.clone() }
}

/// `studio.all_files`.
pub(super) fn command(app: &mut SoundApp, p: &Value) -> Result<Value, String> {
    if cfg!(target_arch = "wasm32") {
        return Err("the browser has no folders to show".into());
    }
    let to = match p.get("folder").filter(|v| !v.is_null()) {
        None => None,
        Some(v) => {
            let path = v.as_str().ok_or("`folder` must be a folder's path")?;
            check_read(path)?;
            if !std::path::Path::new(path).is_dir() {
                return Err(format!("there is no folder {path}"));
            }
            Some(path.to_owned())
        }
    };
    let favorite = match p.get("favorite").filter(|v| !v.is_null()) {
        None => None,
        Some(v) => Some(v.as_bool().ok_or("`favorite` must be true or false")?),
    };
    let dir = to.clone().unwrap_or_else(|| folder(app));
    if favorite.is_some() {
        check_read(&dir)?;
    }
    if favorite == Some(true) && !app.ui.workspace_favorites.contains(&dir) && app.ui.workspace_favorites.len() >= MOST {
        return Err(format!("there are {MOST} favorites already: take one away first"));
    }
    app.ui.studio.set_shown(Pane::Right(Right::FileBrowser), true);
    app.ui.studio.browser_tab = TAB;
    if let Some(to) = to {
        app.ui.workspace_dir = to;
    }
    let all = &mut app.ui.workspace_favorites;
    match favorite {
        Some(true) if !all.contains(&dir) => all.push(dir.clone()),
        Some(false) => all.retain(|f| *f != dir),
        _ => {}
    }
    crate::panels::workspace::after_command(app);
    // An agent is told of no folder that it may not read.
    let seen = |path: &String| check_read(path).is_ok();
    let favorites: Vec<&String> = app.ui.workspace_favorites.iter().filter(|f| seen(f)).collect();
    Ok(json!({"folder": Some(&dir).filter(|d| seen(d)), "favorites": favorites}))
}

pub(super) fn show(app: &mut SoundApp, ui: &mut Ui, area: Rect) {
    if cfg!(target_arch = "wasm32") {
        ui.add_space(10.0);
        ui.label(text("The browser has no folders to show: drop files on the window."));
        return;
    }
    if app.ui.show_workspace {
        ui.add_space(10.0);
        ui.label(text("The Workspace window shows the files."));
        if ui.button(text("Show Them Here")).clicked() {
            let _ = app.run("window.workspace_close", json!({}));
        }
        return;
    }
    let dir = folder(app);
    places(app, ui, &dir);
    ui.separator();
    crate::panels::workspace_pane(app, ui, &dir, area);
}

/// The folders to go to with one click.
fn places(app: &mut SoundApp, ui: &mut Ui, dir: &str) {
    let mut all: Vec<(String, String, bool)> = vec![(text("Home").to_owned(), crate::dialogs::default_dir(), false)];
    let project = app.engine.path.as_ref().and_then(|p| std::path::Path::new(p).parent()).and_then(|p| p.to_str());
    if let Some(p) = project.filter(|p| !p.is_empty()) {
        all.push((text("Project Folder").to_owned(), p.to_owned(), false));
    }
    let name = |f: &String| crate::panels::workspace::file_name(std::path::Path::new(f));
    all.extend(app.ui.workspace_favorites.iter().map(|f| (name(f), f.clone(), true)));
    if file_access::current().is_some() {
        all.retain(|(_, path, _)| check_read(path).is_ok());
    }
    let t = Tokens::current();
    egui::ScrollArea::vertical().id_salt("places").max_height(PLACES_H).auto_shrink([false, true]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        for (name, path, favorite) in &all {
            let on = path == dir;
            let button = egui::Button::selectable(on, format!("      {name}")).min_size(vec2(ui.available_width(), 22.0)).truncate();
            let resp = ui.add(button);
            let ink = if on { t.on_selection } else { t.text_dim };
            let at = Rect::from_center_size(resp.rect.left_center() + vec2(14.0, 0.0), vec2(15.0, 15.0));
            if *favorite {
                super::loop_browser::star(ui.painter(), at.center(), true, ink);
            } else {
                super::icons::draw(ui.painter(), at, super::icons::Icon::Folder, ink);
            }
            let spoken = if *favorite { crate::localized_format!("{name}, favorite folder", name = name) } else { name.clone() };
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, &spoken));
            if resp.on_hover_text(path).clicked() {
                let _ = app.run("studio.all_files", json!({"folder": path}));
            }
        }
    });
    let kept = app.ui.workspace_favorites.iter().any(|f| f == dir);
    let label = if kept { "Remove Folder from Favorites" } else { "Add Folder to Favorites" };
    if ui.button(text(label)).clicked() {
        let _ = app.run("studio.all_files", json!({"favorite": !kept}));
    }
}
