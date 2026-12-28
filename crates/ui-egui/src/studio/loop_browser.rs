//! The loop browser: what it holds, its `studio.loops*` commands, the scan it runs off the UI thread and the
//! audition. `view` draws the pane and `drag` the drop onto the tracks. Everything the pane changes goes through a
//! command, so an agent can do the same.

mod drag;
mod view;

pub(super) use view::show;

use super::state::{Pane, Right};
use crate::SoundApp;
use serde_json::{Value, json};
use soundcraft_engine::loops::{self, View};
use std::collections::BTreeSet;
use std::sync::Arc;

pub(crate) use drag::{drag_file, drop_overlay, sampler_drop};
pub(super) use view::star;

/// The sort orders of the table's columns, as `loops.search` names them.
pub(super) const SORTS: [&str; 6] = ["kind", "name", "beats", "key", "tempo", "favorite"];

/// The pane's own state: the filters and sorting, what is selected, and what is under way.
#[derive(Default)]
pub(crate) struct Browser {
    text: String,
    tags: BTreeSet<String>,
    kind: Option<&'static str>,
    scale: Option<&'static str>,
    compatible: bool,
    favorites: bool,
    folder: Option<String>,
    sort: &'static str,
    descending: bool,
    pub(super) selected: Option<String>,
    /// More than one loop chosen, to fill a scene with, the one above included.
    marked: Vec<String>,
    /// The loop being listened to, and whether it repeats.
    auditioning: Option<Audition>,
    /// The last thing that could not be done, shown at the bottom of the pane.
    notice: Option<String>,
    scan: Option<Scan>,
    /// The library as the filters see it, and the key it was made for.
    cache: Option<(CacheKey, Arc<View>)>,
    /// The row to scroll to, and to give the keyboard, on the next frame.
    scroll_to: Option<usize>,
    focus: Option<String>,
    /// A folder path typed where there is no folder dialog.
    typing_folder: bool,
    folder_text: String,
    /// The loop being dragged onto the tracks.
    drag: Option<drag::Drag>,
    /// Whether the pane showed at the last frame, so closing it stops what it plays.
    was_shown: bool,
}

#[derive(PartialEq)]
struct CacheKey {
    revision: u64,
    query: Value,
}

struct Audition {
    path: String,
    name: String,
    looped: bool,
    /// The file the output plays, which is a rendered copy when the loop was stretched or transposed.
    playing: Option<std::path::PathBuf>,
}

/// A scan of the loop folders on a thread of its own.
struct Scan {
    #[cfg(not(target_arch = "wasm32"))]
    done: std::sync::mpsc::Receiver<(loops::ScanJob, loops::Scanned)>,
    seen: Arc<std::sync::atomic::AtomicUsize>,
    cancel: Arc<std::sync::atomic::AtomicBool>,
    added: usize,
}

impl Browser {
    /// The loops chosen, in the order they were.
    pub(super) fn chosen(&self) -> Vec<String> {
        if self.marked.is_empty() { self.selected.iter().cloned().collect() } else { self.marked.clone() }
    }

    /// Adds the loop to those chosen, or takes it away.
    fn mark(&mut self, path: String) {
        let mut all = self.chosen();
        match all.iter().position(|p| *p == path) {
            Some(i) if all.len() > 1 => drop(all.remove(i)),
            Some(_) => {}
            None => all.push(path),
        }
        self.selected = all.last().cloned();
        self.marked = all;
    }

    /// Whether an audio loop is being dragged.
    pub(crate) fn dragging_audio(&self) -> bool {
        self.drag.as_ref().is_some_and(|d| d.kind == soundcraft_engine::loops::ItemKind::Audio)
    }

    pub(super) fn scanning(&self) -> Option<usize> {
        self.scan.as_ref().map(|s| s.seen.load(std::sync::atomic::Ordering::Relaxed))
    }

    /// The path of the loop being listened to.
    pub(super) fn auditioning(&self) -> Option<&str> {
        self.auditioning.as_ref().map(|a| a.path.as_str())
    }

    fn sort(&self) -> &'static str {
        if self.sort.is_empty() { "name" } else { self.sort }
    }

    fn filtered(&self) -> bool {
        !self.text.trim().is_empty()
            || !self.tags.is_empty()
            || self.kind.is_some()
            || self.scale.is_some()
            || self.compatible
            || self.favorites
            || self.folder.is_some()
    }

    fn reset(&mut self) {
        self.text.clear();
        self.tags.clear();
        (self.kind, self.scale, self.folder) = (None, None, None);
        (self.compatible, self.favorites) = (false, false);
    }
}

/// The session's key at the playhead, which "compatible keys" and "Play in: Project Key" go by.
pub(super) fn project_key(app: &SoundApp) -> Option<String> {
    let key = loops::session_key(app.engine.session(), app.position())?;
    let mode = match key.mode {
        Some(loops::analyze::Mode::Major) => " major",
        Some(loops::analyze::Mode::Minor) => " minor",
        None => "",
    };
    Some(format!("{}{mode}", key.root_name()))
}

fn query(app: &SoundApp) -> Value {
    let b = &app.loop_browser;
    let mut q = json!({
        "text": b.text,
        "tags": b.tags,
        "favorites": b.favorites,
        "sort": b.sort(),
        "descending": b.descending,
    });
    if let Some(kind) = b.kind {
        q["kind"] = json!(kind);
    }
    if let Some(scale) = b.scale {
        q["scale"] = json!(scale);
    }
    if let Some(folder) = &b.folder {
        q["folder"] = json!(folder);
    }
    if b.compatible
        && let Some(key) = project_key(app)
    {
        q["key"] = json!(key);
        q["compatible"] = json!(true);
    }
    q
}

/// The library as the filters see it, made again only when the library or the filters changed.
pub(super) fn results(app: &mut SoundApp) -> Arc<View> {
    let key = CacheKey { revision: app.engine.loop_revision(), query: query(app) };
    if let Some((had, view)) = &app.loop_browser.cache
        && *had == key
    {
        return Arc::clone(view);
    }
    let view = match loops::view(&mut app.engine, &key.query) {
        Ok(view) => Arc::new(view),
        Err(e) => {
            app.loop_browser.notice = Some(crate::localization::error_text(&e.to_string()));
            Arc::default()
        }
    };
    app.loop_browser.cache = Some((key, Arc::clone(&view)));
    view
}

/// The parameters of the commands here, as `engine.commands` lists them.
pub(super) fn params_doc(id: &str) -> Option<&'static str> {
    Some(match id {
        "studio.loops" => concat!(
            "{text?, tags?: [..], toggle_tag?: word, kind?: \"audio\"|\"midi\"|\"any\", scale?: \"major\"|\"minor\"|\"any\", compatible?: bool, ",
            "favorites?: bool, folder?: a library folder|\"any\", sort?: \"kind\"|\"name\"|\"beats\"|\"key\"|\"tempo\"|\"favorite\", ",
            "descending?: bool, play_in?: \"project\"|\"original\", volume?: dB, reset?: true, offset?: 0, limit?: 50} — the Loop Browser's ",
            "filters; `{}` reads. Reply: the filters, `total`, `facets`, `folders`, `selected`, `auditioning`, `scanning` and `items`. ",
            "Folders are added with studio.loops_add_folder, and loops.insert puts a loop on a track"
        ),
        "studio.loops_add_folder" => "{path: a folder} — adds it to the loop library and scans it in the background",
        "studio.loops_scan" => "{cancel?: true} — scans the loop folders in the background, or stops the scan. Reply: {scanning}",
        "studio.loops_audition" => {
            "{path?, step?: whole number, stop?: true} — listens to a loop at the project tempo (and key with play_in \"project\"); \
             the same path again stops it; `step` moves the selection and listens. Reply: {selected, auditioning}"
        }
        _ => return None,
    })
}

/// Run `id` when it is one of the commands here.
pub(super) fn run(app: &mut SoundApp, id: &str, p: &Value) -> Option<Result<Value, String>> {
    Some(match id {
        "studio.loops" => browse(app, p),
        "studio.loops_add_folder" => add_folder(app, p),
        "studio.loops_scan" => scan_command(app, p),
        "studio.loops_audition" => audition_command(app, p),
        _ => return None,
    })
}

fn flag(p: &Value, key: &str) -> Result<Option<bool>, String> {
    p.get(key).map(|v| v.as_bool().ok_or_else(|| format!("`{key}` must be true or false"))).transpose()
}

fn word<'a>(p: &'a Value, key: &str) -> Result<Option<&'a str>, String> {
    p.get(key).map(|v| v.as_str().ok_or_else(|| format!("`{key}` must be text"))).transpose()
}

/// One of `choices`, or `None` for "any".
fn choice(p: &Value, key: &str, choices: &[&'static str]) -> Result<Option<Option<&'static str>>, String> {
    let Some(v) = word(p, key)? else { return Ok(None) };
    if v == "any" {
        return Ok(Some(None));
    }
    let found = choices.iter().copied().find(|c| *c == v).ok_or_else(|| format!("`{key}` must be \"any\" or one of {}", choices.join(", ")))?;
    Ok(Some(Some(found)))
}

fn browse(app: &mut SoundApp, p: &Value) -> Result<Value, String> {
    // Read first, so a bad parameter changes nothing.
    let text = word(p, "text")?;
    let tags = match p.get("tags") {
        None => None,
        Some(v) => Some(
            v.as_array()
                .and_then(|a| a.iter().map(|t| t.as_str().map(str::to_lowercase)).collect::<Option<BTreeSet<_>>>())
                .ok_or("`tags` must be a list of words")?,
        ),
    };
    let toggle = word(p, "toggle_tag")?;
    let kind = choice(p, "kind", &["audio", "midi"])?;
    let scale = choice(p, "scale", &["major", "minor"])?;
    let sort = word(p, "sort")?
        .map(|s| SORTS.iter().copied().find(|c| *c == s).ok_or_else(|| format!("`sort` must be one of {}", SORTS.join(", "))))
        .transpose()?;
    let folder = word(p, "folder")?;
    let play_in = choice(p, "play_in", &["project", "original"])?.flatten();
    let volume = p.get("volume").map(|v| v.as_f64().filter(|v| v.is_finite()).ok_or("`volume` must be a number of dB")).transpose()?;
    let (compatible, favorites, descending, reset) = (flag(p, "compatible")?, flag(p, "favorites")?, flag(p, "descending")?, flag(p, "reset")?);

    let b = &mut app.loop_browser;
    if reset == Some(true) {
        b.reset();
    }
    if let Some(text) = text {
        b.text = text.to_owned();
    }
    if let Some(tags) = tags {
        b.tags = tags;
    }
    if let Some(tag) = toggle.map(str::to_lowercase)
        && !b.tags.remove(&tag)
    {
        b.tags.insert(tag);
    }
    b.kind = kind.unwrap_or(b.kind);
    b.scale = scale.unwrap_or(b.scale);
    b.sort = sort.unwrap_or(b.sort);
    b.descending = descending.unwrap_or(b.descending);
    b.compatible = compatible.unwrap_or(b.compatible);
    b.favorites = favorites.unwrap_or(b.favorites);
    if let Some(folder) = folder {
        b.folder = (folder != "any").then(|| folder.to_owned());
    }
    if let Some(volume) = volume {
        app.ui.studio.loop_volume = (volume as f32).clamp(-60.0, 6.0);
    }
    if let Some(play_in) = play_in {
        let original = play_in == "original";
        if original != app.ui.studio.loop_original_key {
            app.ui.studio.loop_original_key = original;
            replay(app);
        }
    }
    Ok(state(app, p))
}

fn state(app: &mut SoundApp, p: &Value) -> Value {
    let view = results(app);
    let number = |key: &str, or: usize| p.get(key).and_then(Value::as_u64).map_or(or, |v| usize::try_from(v).unwrap_or(or));
    let (offset, limit) = (number("offset", 0), number("limit", 50).min(1000));
    let items: Vec<Value> = view
        .rows
        .iter()
        .skip(offset)
        .take(limit)
        .map(|r| {
            json!({
                "path": r.path, "name": r.name, "kind": r.kind, "beats": r.beats, "tempo": r.tempo, "favorite": r.favorite,
                "key": r.key.map(|k| k.root_name()), "mode": r.key.and_then(|k| k.mode),
            })
        })
        .collect();
    let b = &app.loop_browser;
    json!({
        "text": b.text, "tags": b.tags, "kind": b.kind, "scale": b.scale, "compatible": b.compatible, "favorites": b.favorites,
        "folder": b.folder, "sort": b.sort(), "descending": b.descending,
        "play_in": if app.ui.studio.loop_original_key { "original" } else { "project" },
        "volume": app.ui.studio.loop_volume, "total": view.rows.len(), "selected": b.selected, "auditioning": b.auditioning(),
        "scanning": b.scanning().is_some(), "folders": view.folders, "facets": view.facets, "items": items,
    })
}

fn add_folder(app: &mut SoundApp, p: &Value) -> Result<Value, String> {
    let added = app.run("loops.folders_add", json!({"path": word(p, "path")?.ok_or("`path` is required")?}))?;
    start_scan(app)?;
    Ok(added)
}

fn scan_command(app: &mut SoundApp, p: &Value) -> Result<Value, String> {
    if flag(p, "cancel")? == Some(true) {
        if let Some(scan) = &app.loop_browser.scan {
            scan.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    } else {
        start_scan(app)?;
    }
    Ok(json!({"scanning": app.loop_browser.scan.is_some()}))
}

#[cfg(target_arch = "wasm32")]
fn start_scan(_: &mut SoundApp) -> Result<(), String> {
    Err("the browser has no folders to scan".into())
}

/// Start a scan unless one is under way; [`tick`] takes its result.
#[cfg(not(target_arch = "wasm32"))]
fn start_scan(app: &mut SoundApp) -> Result<(), String> {
    if app.loop_browser.scan.is_none() {
        spawn_scan(app, 0)?;
    }
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
fn spawn_scan(app: &mut SoundApp, added: usize) -> Result<(), String> {
    let job = loops::ScanJob::new(&mut app.engine, loops::MAX_FILES_PER_SCAN, false);
    let cancel = app.engine.loop_scan_cancel();
    cancel.store(false, std::sync::atomic::Ordering::Relaxed);
    let seen = job.progress();
    let (tx, done) = std::sync::mpsc::channel();
    let flag = Arc::clone(&cancel);
    std::thread::Builder::new()
        .name("loop-scan".into())
        .spawn(move || {
            let scanned = job.run(&flag);
            let _ = tx.send((job, scanned));
        })
        .map_err(|e| e.to_string())?;
    app.loop_browser.scan = Some(Scan { done, seen, cancel, added });
    Ok(())
}

/// Take in a finished scan and notice an audition that ended. Once a frame.
pub(crate) fn tick(app: &mut SoundApp, ctx: &egui::Context) {
    follow_audition(app);
    let pane = Pane::Right(Right::LoopBrowser);
    let shown = super::on(app) && app.ui.studio.shows(pane);
    if std::mem::replace(&mut app.loop_browser.was_shown, shown) && !shown {
        stop_audition(app);
        app.loop_browser.drag = None;
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let Some(scan) = &app.loop_browser.scan else { return };
        match scan.done.try_recv() {
            Err(std::sync::mpsc::TryRecvError::Empty) => ctx.request_repaint_after(std::time::Duration::from_millis(100)),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                app.loop_browser.scan = None;
                app.loop_browser.notice = Some(crate::localization::text("The scan stopped unexpectedly").to_owned());
            }
            Ok((job, scanned)) => {
                let added = app.loop_browser.scan.take().map_or(0, |s| s.added);
                let (report, saved) = job.apply(&mut app.engine, scanned);
                let added = added + report.added;
                if let Err(e) = saved {
                    log::warn!("the loop index was not saved: {e}");
                }
                if report.remaining > 0 && !report.cancelled {
                    if let Err(e) = spawn_scan(app, added) {
                        app.loop_browser.notice = Some(e);
                    }
                } else if report.cancelled {
                    app.ui.say(crate::localization::text("Scan cancelled").to_owned());
                } else {
                    app.loop_browser.notice = (!report.unavailable.is_empty())
                        .then(|| crate::localized_format!("Folders not found: {folders}", folders = report.unavailable.join(", ")));
                    app.ui.say(crate::localized_format!("Scan finished: {n} loops, {added} new", n = report.items, added = added));
                }
                ctx.request_repaint();
            }
        }
    }
    #[cfg(target_arch = "wasm32")]
    let _ = ctx;
}

/// The level and repeat of the preview, while it is a loop being auditioned.
pub(crate) fn preview_sound(app: &SoundApp) -> Option<(f32, bool)> {
    let a = app.loop_browser.auditioning.as_ref()?;
    Some((crate::panels::workspace::gain(f64::from(app.ui.studio.loop_volume)), a.looped))
}

fn follow_audition(app: &mut SoundApp) {
    let Some(a) = &app.loop_browser.auditioning else { return };
    let waiting = app.engine.transport_requests.iter().any(|r| matches!(r, soundcraft_engine::TransportRequest::Preview { .. }));
    let playing = app.workspace.previewing.clone();
    match (&a.playing, playing) {
        (None, Some(path)) => {
            // It has started: say which loop it is rather than the file it is played from.
            let name = a.name.clone();
            app.ui.say(crate::localized_format!("Auditioning {name}", name = name));
            if let Some(a) = &mut app.loop_browser.auditioning {
                a.playing = Some(path);
            }
        }
        (Some(mine), Some(path)) if *mine == path => {}
        _ if waiting => {}
        _ => app.loop_browser.auditioning = None,
    }
}

fn stop_audition(app: &mut SoundApp) {
    if app.loop_browser.auditioning.take().is_some() {
        let _ = app.run("loops.preview_stop", json!({}));
    }
}

/// Listen to `path`, replacing what was heard.
fn audition(app: &mut SoundApp, path: &str) -> Result<Value, String> {
    let row = results(app).rows.iter().find(|r| r.path == path).cloned();
    app.loop_browser.selected = Some(path.to_owned());
    app.loop_browser.marked.clear();
    app.loop_browser.auditioning = None;
    app.loop_browser.notice = None;
    let transpose = !app.ui.studio.loop_original_key;
    let reply = app.run("loops.preview", json!({"path": path, "sync": true, "transpose": transpose}));
    match &reply {
        Ok(r) if r["sent"] == true => {
            let name = row.as_ref().map_or_else(|| path.to_owned(), |r| r.name.clone());
            let looped = row.is_some_and(|r| !r.one_shot);
            app.loop_browser.auditioning = Some(Audition { path: path.to_owned(), name, looped, playing: None });
        }
        Ok(_) => app.loop_browser.notice = Some(crate::localization::text("There is no audio output to play the file on.").to_owned()),
        Err(e) => app.loop_browser.notice = Some(crate::localization::error_text(e)),
    }
    reply
}

/// Play what is heard again, after a choice that changes how it sounds.
fn replay(app: &mut SoundApp) {
    if let Some(path) = app.loop_browser.auditioning().map(str::to_owned) {
        let _ = audition(app, &path);
    }
}

/// Move the selection by `step` rows of the list and listen to it.
fn step_selection(app: &mut SoundApp, step: i64) -> Result<(), String> {
    let view = results(app);
    let last = view.rows.len().checked_sub(1).ok_or("the list is empty")?;
    let now = app.loop_browser.selected.as_ref().and_then(|s| view.rows.iter().position(|r| &r.path == s));
    let at = match now {
        Some(i) => usize::try_from((i as i64).saturating_add(step).max(0)).unwrap_or(0).min(last),
        None => 0,
    };
    let Some(path) = view.rows.get(at).map(|r| r.path.clone()) else { return Ok(()) };
    app.loop_browser.scroll_to = Some(at);
    app.loop_browser.focus = Some(path.clone());
    // A row that can't be heard is still selected; the pane says why.
    let _ = audition(app, &path);
    Ok(())
}

fn audition_command(app: &mut SoundApp, p: &Value) -> Result<Value, String> {
    let path = word(p, "path")?.map(str::to_owned);
    if flag(p, "stop")? == Some(true) {
        stop_audition(app);
    } else if let Some(step) = p.get("step") {
        step_selection(app, step.as_i64().ok_or("`step` must be a whole number")?)?;
    } else {
        let path = path.or_else(|| app.loop_browser.selected.clone()).ok_or("give `path`, `step` or `stop`")?;
        if app.loop_browser.auditioning() == Some(path.as_str()) {
            stop_audition(app);
        } else {
            audition(app, &path)?;
        }
    }
    Ok(json!({"selected": app.loop_browser.selected, "auditioning": app.loop_browser.auditioning()}))
}

/// Put the loop at `path` on `track` at `at`, or on a new track, as it was auditioned. One undo step.
/// Puts a loop on a track, or with `plain` the file as it is.
fn insert(app: &mut SoundApp, (path, plain): (&str, bool), track: Option<u64>, at: i64) {
    stop_audition(app);
    app.loop_browser.selected = Some(path.to_owned());
    app.loop_browser.marked.clear();
    app.loop_browser.notice = None;
    let mut params = json!({"path": path, "at": at, "conform": !plain, "transpose": !plain && !app.ui.studio.loop_original_key});
    match track {
        Some(track) => params["track"] = json!(track),
        None => params["new_track"] = json!(true),
    }
    match app.run("loops.insert", params) {
        Ok(_) if plain => {}
        Ok(r) => {
            if let Some(warning) = r.get("warning").and_then(Value::as_str) {
                app.loop_browser.notice = Some(warning.to_owned());
            }
        }
        Err(e) => app.loop_browser.notice = Some(crate::localization::error_text(&e)),
    }
}

/// The beats of a loop, as the table shows them.
pub(super) fn beats_text(beats: Option<f64>) -> String {
    match beats {
        Some(b) if (b - b.round()).abs() < 0.05 => format!("{}", b.round() as i64),
        Some(b) => format!("{b:.1}"),
        None => "–".to_owned(),
    }
}

/// A key as the table shows it: `A`, `F#m`.
pub(super) fn key_text(key: Option<loops::analyze::Key>) -> String {
    match key {
        Some(k) => format!("{}{}", k.root_name(), if k.mode == Some(loops::analyze::Mode::Minor) { "m" } else { "" }),
        None => "–".to_owned(),
    }
}

pub(super) fn tempo_text(tempo: Option<f64>) -> String {
    tempo.map_or_else(|| "–".to_owned(), |t| format!("{}", t.round() as i64))
}
