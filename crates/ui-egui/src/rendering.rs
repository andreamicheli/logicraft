//! Edits that need audio rendered first (Warp, Tune, Reverse, Freeze and the like): the work runs on a thread of its own while the window goes on, a
//! card shows how far it is, and Cancel or Undo drops the edit. The engine's side is `soundcraft_engine::deferred`.

use crate::SoundApp;
use crate::theme::Tokens;
use serde_json::Value;
use soundcraft_dsp::watch::Watch;
use soundcraft_engine::deferred::{Finished, Work};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::{Duration, Instant};

/// An edit that is ready sooner shows no card.
const PATIENCE: Duration = Duration::from_millis(350);
const REDRAW: Duration = Duration::from_millis(50);

struct Worker {
    serial: u64,
    watch: Arc<Watch>,
    done: Receiver<Option<Finished>>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.watch.stop();
    }
}

#[derive(Default)]
pub struct Rendering {
    worker: Option<Worker>,
    /// Since when edits wait.
    since: Option<Instant>,
    /// The card was announced.
    told: bool,
    /// Requests from outside that get their answer when their edit is made.
    replies: Vec<(u64, Sender<Value>)>,
}

/// The newest edit that waits.
pub(crate) fn newest(app: &SoundApp) -> Option<u64> {
    app.engine.renders_waiting().next_back()
}

/// Stands for the session as it is shown: the document, or what it will be when the edits that wait are made.
pub(crate) fn shown(app: &SoundApp) -> u64 {
    app.engine.revision ^ newest(app).map_or(0, |t| (t + 1) << 32)
}

/// Answers `reply` once the edit `ticket` is made or cancelled.
pub(crate) fn answer_later(app: &mut SoundApp, ticket: u64, reply: Sender<Value>) {
    app.rendering.replies.push((ticket, reply));
}

fn start(work: Work, serial: u64, ctx: &egui::Context) -> Worker {
    let watch = Arc::new(Watch::default());
    let (tx, done) = channel();
    let (own, ctx) = (Arc::clone(&watch), ctx.clone());
    let run = move || {
        let _ = tx.send(work.run(&own));
        ctx.request_repaint();
    };
    // Without a thread to spare nothing is ever sent, and `step` does the work itself.
    if let Err(e) = std::thread::Builder::new().name("warp-render".into()).spawn(run) {
        log::warn!("no thread to render on: {e}");
    }
    Worker { serial, watch, done }
}

/// Once a frame: starts the work of the edit at the front, and makes the edit when its audio is there.
pub(crate) fn step(app: &mut SoundApp, ctx: &egui::Context) {
    let front = app.engine.pending_render().map(soundcraft_engine::deferred::Pending::serial);
    if app.rendering.worker.as_ref().is_some_and(|w| Some(w.serial) != front) {
        app.rendering.worker = None;
    }
    if let Some(p) = app.engine.pending_render() {
        let worker = app.rendering.worker.get_or_insert_with(|| start(p.work(), p.serial(), ctx));
        let finished = match worker.done.try_recv() {
            Ok(finished) => finished,
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => p.work().run(&Arc::default()),
        };
        app.rendering.since.get_or_insert_with(Instant::now);
        ctx.request_repaint_after(REDRAW);
        if let Some(finished) = finished {
            let serial = p.serial();
            let _language = crate::localization::enter(app.ui.language);
            app.engine.finish_render(serial, finished);
            app.dialogs.session_changed(app.engine.session());
            ctx.request_repaint();
        }
    }
    settle(app);
}

/// Tells how edits came out that wait no longer.
fn settle(app: &mut SoundApp) {
    let made = app.engine.made_renders();
    for (ticket, id, made) in &made {
        match made {
            Ok(v) => {
                crate::studio::audio_editor::file::made(app, *ticket, v);
                app.report_rendered(id, v);
            }
            Err(e) => app.ui.say(crate::localization::error_text(&e.to_string())),
        }
    }
    let waiting: Vec<u64> = app.engine.renders_waiting().collect();
    let replies = std::mem::take(&mut app.rendering.replies);
    for (ticket, reply) in replies {
        if waiting.contains(&ticket) {
            app.rendering.replies.push((ticket, reply));
            continue;
        }
        let _ = reply.send(match made.iter().find(|(t, ..)| *t == ticket) {
            Some((_, _, Ok(v))) => crate::control::ok(v.clone()),
            Some((_, _, Err(e))) => crate::control::err(e),
            None => crate::control::err("the edit was cancelled while its audio was rendered"),
        });
    }
    if waiting.is_empty() {
        app.rendering.since = None;
        app.rendering.told = false;
    }
}

/// The card with the progress of the edit at the front.
pub(crate) fn show(app: &mut SoundApp, ctx: &egui::Context) {
    let Some((p, w)) = app.engine.pending_render().zip(app.rendering.worker.as_ref()) else { return };
    if app.rendering.since.is_none_or(|s| s.elapsed() < PATIENCE) {
        return;
    }
    let text = crate::localization::text;
    let (progress, more) = (w.watch.progress(), app.engine.renders_waiting().count() - 1);
    let title = crate::localized_format!("Rendering: {edit}", edit = text(p.label()));
    if !std::mem::replace(&mut app.rendering.told, true) {
        app.ui.say(title.clone());
    }
    let t = Tokens::current();
    let mut stop = false;
    let area = egui::Area::new(egui::Id::unique("render_progress")).order(egui::Order::Foreground);
    area.anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -44.0)).show(ctx, |ui| {
        egui::Frame::popup(ui.style()).inner_margin(egui::Margin::symmetric(12, 10)).show(ui, |ui| {
            ui.set_width(300.0);
            ui.spacing_mut().item_spacing = egui::vec2(8.0, 6.0);
            let title = ui.label(egui::RichText::new(title).font(crate::theme::bold(12.0)).color(t.text));
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    stop = ui.button(text("Cancel")).clicked();
                    ui.add(egui::ProgressBar::new(progress).desired_width(ui.available_width()).desired_height(8.0)).labelled_by(title.id);
                });
            });
            if more > 0 {
                let say = crate::localized_format!("{n} more edits wait for it", n = more);
                ui.label(egui::RichText::new(say).font(crate::theme::regular(11.0)).color(t.text_dim));
            }
        });
    });
    if stop {
        cancel(app);
    }
}

/// Drops the edits that wait: nothing changes.
pub(crate) fn cancel(app: &mut SoundApp) -> bool {
    let any = app.engine.cancel_renders();
    if any {
        app.rendering.worker = None;
        app.ui.say(crate::localization::text("Cancelled: nothing was changed").to_owned());
    }
    any
}

/// Whether a bounce has to wait, because it would leave out the edit that is being rendered. The status line says so.
pub(crate) fn refuses(app: &mut SoundApp) -> bool {
    let busy = app.engine.pending_render().is_some();
    if busy {
        app.ui.say(crate::localization::text("An edit is still being rendered: wait for it or cancel it first").to_owned());
    }
    busy
}

/// What `ui.inspect` tells of it.
pub(crate) fn inspect(app: &SoundApp) -> Value {
    app.engine.pending_render().map_or(Value::Null, |p| {
        let progress = app.rendering.worker.as_ref().map_or(0.0, |w| w.watch.progress());
        serde_json::json!({"edit": p.label(), "progress": progress, "waiting": app.engine.renders_waiting().count()})
    })
}
