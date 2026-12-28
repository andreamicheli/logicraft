//! The Missing Audio window: the audio files the open session names and can't find, each with why, a way to point at the
//! file, and a folder search for all of them. The search runs on a thread of its own; `media.relink` then brings in what
//! it found, as it does for a script.

use crate::SoundApp;
use crate::localization::text;
use crate::theme::Tokens;
use egui::{Role, WidgetInfo, vec2};
use serde_json::{Value, json};
use soundcraft_engine::file_access;
use soundcraft_engine::io::relink::{Relink, Relinked, missing_sources};
use soundcraft_model::SourceId;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

const TITLE: &str = "Missing Audio";

#[derive(Default)]
pub struct MissingAudio {
    pub open: bool,
    search: Option<Search>,
    /// Why the last look brought a file back or not.
    refused: HashMap<SourceId, String>,
    /// How the last look went.
    note: String,
}

struct Search {
    stop: Arc<AtomicBool>,
    rx: Receiver<Result<Relinked, String>>,
    /// The session it is for ([`soundcraft_engine::Engine::session_serial`]).
    session: u64,
}

impl Drop for Search {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl MissingAudio {
    /// Whether a look at a file or folder runs.
    pub fn searching(&self) -> bool {
        self.search.is_some()
    }
}

/// Shows the window for a session a person just opened, when it is missing audio.
pub(crate) fn offer(app: &mut SoundApp) {
    app.missing_audio = MissingAudio { open: missing_sources(app.engine.session()).next().is_some(), ..Default::default() };
}

/// Looks at `path` off the UI thread, for one missing file or for all.
pub fn look(app: &mut SoundApp, ctx: &egui::Context, path: &Path, only: Option<SourceId>) {
    let relink = match Relink::new(&app.engine, path, only) {
        Ok(relink) => relink,
        Err(e) => return finish(app, crate::localization::error_text(&e.to_string())),
    };
    let (tx, rx) = channel();
    let stop = Arc::new(AtomicBool::new(false));
    let (stopped, ctx) = (Arc::clone(&stop), ctx.clone());
    let work = move || {
        let _ = tx.send(relink.run(|| stopped.load(Ordering::Relaxed)).map_err(|e| e.to_string()));
        ctx.request_repaint();
    };
    match std::thread::Builder::new().name("missing-audio".into()).spawn(work) {
        Ok(_) => {
            app.missing_audio.note.clear();
            app.missing_audio.search = Some(Search { stop, rx, session: app.engine.session_serial() });
        }
        Err(e) => finish(app, e.to_string()),
    }
}

/// Says how it went, in the window and to a screen reader.
fn finish(app: &mut SoundApp, note: String) {
    app.missing_audio.note.clone_from(&note);
    app.ui.say(note);
}

/// Takes in a finished look. Called once a frame from `logic`.
pub(crate) fn step(app: &mut SoundApp) {
    // As for the Media Folders: a drag holds the session as it was when it began.
    if app.gesture.is_some() || app.bounce.is_some() {
        return;
    }
    let Some(search) = &app.missing_audio.search else { return };
    let found = match search.rx.try_recv() {
        Ok(found) => found,
        Err(TryRecvError::Empty) => return,
        Err(TryRecvError::Disconnected) => Err(text("The search stopped.").to_owned()),
    };
    let same = search.session == app.engine.session_serial();
    app.missing_audio.search = None;
    // What it looked for went with its session.
    if !same {
        return;
    }
    let found = match found {
        Ok(found) => found,
        Err(e) => return finish(app, crate::localization::error_text(&e)),
    };
    app.engine.offer_relink(found);
    let note = match app.run("media.relink", json!({})) {
        Ok(done) => take_in(app, &done),
        Err(e) => crate::localization::error_text(&e),
    };
    finish(app, note);
}

/// Notes what `media.relink` answered, and puts it in words.
fn take_in(app: &mut SoundApp, done: &Value) -> String {
    let refused = done["failed"].as_array().into_iter().flatten();
    app.missing_audio.refused = refused.filter_map(|f| Some((SourceId(f["source"].as_u64()?), f["why"].as_str()?.to_owned()))).collect();
    let found = done["brought_online"].as_array().map_or(0, Vec::len);
    let left = done["still_missing"].as_u64().unwrap_or(0);
    let mut note = match (found, left) {
        (_, 0) => text("Every audio file was found. Save the session to keep it that way.").to_owned(),
        (0, _) => text("No missing file was found there.").to_owned(),
        _ => crate::localized_format!("Found {found} of the missing files, {left} still missing.", found = found, left = left),
    };
    if done["cut_short"] == true {
        note.push(' ');
        note.push_str(text("The folder holds more than one search looks at: choose a folder inside it."));
    }
    note
}

pub(crate) fn show(app: &mut SoundApp, ctx: &egui::Context) {
    let mut open = app.missing_audio.open;
    let mut asked = None;
    if open {
        // In the middle: it opens by itself with a session, and what a person does next is in it.
        let size = vec2(620.0, 380.0);
        let window = egui::Window::new(text(TITLE)).id(egui::Id::unique(TITLE)).open(&mut open).default_size(size);
        let shown = window.default_pos(ctx.content_rect().center() - size * 0.5).show(ctx, |ui| asked = contents(app, ui));
        crate::panels::escape::window(ctx, &shown, &mut open);
    }
    app.missing_audio.open = open && !matches!(asked, Some(Ask::Close));
    if !app.missing_audio.open {
        // Also stops a search nobody waits for any more.
        app.missing_audio = MissingAudio::default();
        return;
    }
    let (path, only) = match asked {
        Some(Ask::Cancel) => {
            app.missing_audio.search = None;
            return finish(app, text("Search cancelled.").to_owned());
        }
        Some(Ask::Locate(id)) => (app.services.pick_open.as_ref().and_then(|pick| pick("media.relink", &[])), Some(id)),
        Some(Ask::Search) => (app.services.pick_folder.as_ref().and_then(|pick| pick(Path::new(""))), None),
        Some(Ask::Close) | None => return,
    };
    if let Some(path) = path {
        // A person's own choice, whoever opened the window.
        file_access::unconfined(|| look(app, ctx, &path, only));
    }
}

enum Ask {
    Locate(SourceId),
    Search,
    Cancel,
    Close,
}

fn contents(app: &SoundApp, ui: &mut egui::Ui) -> Option<Ask> {
    let t = Tokens::current();
    let state = &app.missing_audio;
    let missing: Vec<_> = missing_sources(app.engine.session()).collect();
    let mut asked = None;
    if missing.is_empty() {
        ui.label(text("The session has all its audio files."));
    } else {
        ui.label(crate::localized_format!("{n} audio file(s) can't be found. Their regions stay in place and are silent.", n = missing.len()));
    }
    ui.separator();
    let list = (ui.available_height() - 74.0).max(80.0);
    egui::ScrollArea::vertical().max_height(list).auto_shrink([false, false]).show(ui, |ui| {
        for src in &missing {
            ui.horizontal(|ui| {
                let can = app.services.pick_open.is_some() && !state.searching();
                let locate = ui.add_enabled(can, egui::Button::new(text("Locate…")));
                let name = crate::localized_format!("Locate… {name}", name = src.name);
                locate.widget_info(|| WidgetInfo::labeled(Role::Button, can, &name));
                if locate.clicked() {
                    asked = Some(Ask::Locate(src.id));
                }
                ui.vertical(|ui| {
                    ui.label(&src.name);
                    ui.add(egui::Label::new(egui::RichText::new(&src.path).small().color(t.text_dim)).truncate()).on_hover_text(&src.path);
                    if let Some(why) = why(state, src) {
                        ui.add(egui::Label::new(egui::RichText::new(crate::localization::error_text(&why)).small()).wrap());
                    }
                });
            });
            ui.add_space(4.0);
        }
    });
    ui.separator();
    if !state.note.is_empty() {
        ui.label(&state.note);
    }
    ui.horizontal(|ui| {
        if state.searching() {
            ui.spinner();
            ui.label(text("Searching…"));
            if ui.button(text("Cancel")).clicked() {
                asked = Some(Ask::Cancel);
            }
            return;
        }
        let can = app.services.pick_folder.is_some() && !missing.is_empty();
        let search = ui.add_enabled(can, egui::Button::new(text("Search a Folder…")));
        if search.on_hover_text(text("Looks in the folder, and the folders in it, for files with the missing names")).clicked() {
            asked = Some(Ask::Search);
        }
        if ui.button(text(if missing.is_empty() { "Close" } else { "Later" })).clicked() {
            asked = Some(Ask::Close);
        }
    });
    asked
}

/// Why `src` isn't here: what the last look found, else what opening the session did.
fn why(state: &MissingAudio, src: &soundcraft_model::Source) -> Option<String> {
    state.refused.get(&src.id).cloned().or_else(|| src.reference.location.clone()?.err())
}
