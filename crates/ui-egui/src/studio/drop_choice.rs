//! Audio let go on the empty tracks area that could make more than one thing: several files, or a
//! loop from the browser. A small menu at the pointer asks: one track each, or one sampler track.

use crate::SoundApp;
use crate::import::Prepared;
use egui::{Area, Context, Id, Order, Pos2, Ui};
use serde_json::json;
use soundcraft_time::Samples;

/// What was let go, waiting for the answer.
#[derive(Clone)]
pub(crate) struct Choice {
    paths: Vec<String>,
    at: Samples,
    pos: Pos2,
    /// A loop from the browser, which lands as a loop does: stretched to the song.
    from_loops: bool,
    /// Not yet shown: the first button takes the keyboard.
    fresh: bool,
}

impl Choice {
    pub(crate) fn loop_file(path: String, at: Samples, pos: Pos2) -> Self {
        Choice { paths: vec![path], at, pos, from_loops: true, fresh: true }
    }
}

fn key() -> Id {
    Id::unique("studio_drop_choice")
}

pub(crate) fn ask(ctx: &Context, choice: Choice) {
    ctx.data_mut(|d| d.insert_temp(key(), choice));
    ctx.request_repaint();
}

/// Takes the audio files out of `drops` when two or more were let go on the empty tracks area, to
/// ask about them.
pub(crate) fn intercept(app: &SoundApp, ctx: &Context, drops: &mut Vec<(egui::DroppedFileHandle, Option<Pos2>)>, released: Option<Pos2>, flip: bool) {
    if !super::on(app) {
        return;
    }
    let audio = |f: &egui::DroppedFileHandle| f.path().is_absolute() && crate::sampler_window::is_audio_name(f.path());
    let paths: Vec<String> =
        drops.iter().filter(|d| audio(&d.0)).filter_map(|d| crate::dialogs::unicode(d.0.path()).ok().map(str::to_string)).collect();
    if paths.len() < 2 {
        return;
    }
    let Some(pos) = released else { return };
    let Some(land) = crate::edit_window::file_drop::landing(app, pos, flip).filter(|l| l.track.is_none()) else { return };
    drops.retain(|d| !audio(&d.0));
    ask(ctx, Choice { paths, at: land.at, pos, from_loops: false, fresh: true });
}

/// Draws the question while there is one, and does what is answered. Escape or a click elsewhere
/// drops nothing.
pub(crate) fn show(app: &mut SoundApp, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    let Some(mut choice) = ctx.data(|d| d.get_temp::<Choice>(key())) else { return };
    let mut each = false;
    let mut sampler = false;
    let area = Area::new(key()).order(Order::Foreground).fixed_pos(choice.pos).constrain(true).show(&ctx, |ui| {
        egui::Frame::menu(ui.style()).show(ui, |ui| {
            let count = choice.paths.len();
            if count > 1 {
                ui.label(crate::localized_format!("{count} audio files", count = count));
            }
            let first = ui.button(crate::localization::text("One Track Each"));
            if choice.fresh {
                first.request_focus();
            }
            each = first.clicked();
            sampler = ui.button(crate::localization::text("One Sampler Track")).clicked();
        });
    });
    let away = !choice.fresh && area.response.clicked_elsewhere();
    let done = each || sampler || away || ctx.input(|i| i.key_pressed(egui::Key::Escape));
    if done {
        ctx.data_mut(|d| d.remove::<Choice>(key()));
    } else {
        choice.fresh = false;
        ctx.data_mut(|d| d.insert_temp(key(), choice.clone()));
    }
    if each {
        for path in &choice.paths {
            if choice.from_loops {
                super::loop_browser::insert(app, path, None, choice.at);
            } else {
                crate::import::place(app, json!({"path": path, "at": choice.at}), Prepared::No);
            }
        }
    } else if sampler {
        let params = match choice.paths.as_slice() {
            [one] => json!({"path": one}),
            many => json!({"paths": many}),
        };
        if let Err(e) = app.run("sampler.create_track", params) {
            app.ui.say(e);
        }
    }
}
