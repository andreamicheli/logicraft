//! Audio and MIDI files from outside the app for cells: dragged over the grid, or chosen in a file dialog.

use super::drag::{draw, loop_over, spot_at};
use super::{menu, run};
use crate::SoundApp;
use crate::localization::text;
use egui::{Context, Pos2};
use serde_json::{Value, json};
use soundcraft_engine::loops::ItemKind;

type Drops = Vec<(egui::DroppedFileHandle, Option<Pos2>)>;

/// Takes the files out of `drops` that were let go over the grid: one goes into the cell there, several fill the scene.
pub(crate) fn dropped(app: &mut SoundApp, ctx: &Context, drops: &mut Drops, at: Option<Pos2>) {
    let Some(spot) = at.filter(|_| crate::studio::on(app)).and_then(|p| spot_at(app, ctx, p)) else { return };
    let path = |f: &egui::DroppedFileHandle| {
        let playable = f.path().is_absolute() && ItemKind::of(f.path()).is_some();
        playable.then(|| crate::dialogs::unicode(f.path()).ok().map(str::to_owned)).flatten()
    };
    let paths: Vec<String> = drops.iter().filter_map(|d| path(&d.0)).collect();
    drops.retain(|d| path(&d.0).is_none());
    match (paths.as_slice(), spot.scene) {
        ([], _) => {}
        (_, None) => app.ui.say(text("There is no scene there: add one first").to_owned()),
        ([one], _) => {
            let kind = ItemKind::of(std::path::Path::new(one)).unwrap_or(ItemKind::Audio);
            if let Some(p) = at {
                loop_over(app, ctx, (one, one, kind), p, true);
            }
        }
        (many, Some(scene)) => menu::fill(app, many, scene, spot.track),
    }
}

/// Shows where files that hover over the grid would go.
pub(super) fn hover(app: &mut SoundApp, ctx: &Context) {
    let (paths, at) = ctx.input(|i| (i.raw.hovered_files.iter().filter_map(|f| f.path.clone()).collect::<Vec<_>>(), i.pointer.latest_pos()));
    let playable: Vec<_> = paths.iter().filter_map(|p| Some((p, ItemKind::of(p)?))).collect();
    let Some(p) = at.filter(|_| !paths.is_empty()) else { return };
    let Some(spot) = spot_at(app, ctx, p) else { return };
    match playable.as_slice() {
        [] => {}
        [(path, kind)] => {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            loop_over(app, ctx, ("", &name, *kind), p, false);
        }
        many => {
            draw(ctx, p, Some(spot.r), spot.scene.is_none(), &crate::localized_format!("{n} files", n = many.len()));
        }
    }
}

/// `studio.cell_file_dialog`: asks for a file for the cell that is selected.
pub(super) fn ask(app: &mut SoundApp) -> Result<Value, String> {
    if soundcraft_engine::file_access::current().is_some() {
        return Err("a file dialog is for the person at the window: pass the file to grid.cell_from_file".into());
    }
    let grid = &app.ui.studio.grid;
    let Some((track, scene)) = grid.cursor.filter(|_| grid.shown) else { return Err("select a cell of the Clip Grid first".into()) };
    if app.services.pick_open.is_none() {
        return Err("this window has no file dialog: drop the file on the cell".into());
    }
    let midi = app.engine.session().track(track).is_some_and(|t| t.kind.is_midi());
    let kinds: &[&str] = if midi { &["mid", "midi"] } else { craft_audio::DECODE_EXTENSIONS };
    let picked = app.services.pick_open.as_ref().and_then(|pick| pick("grid.cell_from_file", kinds));
    let Some(path) = picked else { return Ok(json!({"cell": null})) };
    let path = crate::dialogs::unicode(&path).map_err(|e| e.to_string())?.to_owned();
    let made = run(app, "grid.cell_from_file", json!({"path": path, "track": track.0, "scene": scene}));
    Ok(json!({"cell": made.map(|m| m["clip"].clone())}))
}
