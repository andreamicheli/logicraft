//! An edge dragged with Option stretches what is in the region. While it is held, and until the audio is rendered, the
//! lanes draw the waveform stretched on the screen.

use super::{icons, length, tools};
use crate::SoundApp;
use egui::{CursorIcon, Pos2};
use soundcraft_engine::arrange::{self as ops, DragMode};
use soundcraft_model::{ClipId, Session};
use soundcraft_time::{Range, Samples, TimeFormat};
use std::sync::Arc;

/// Does to `s` what the command will do, but for the audio, which is only drawn longer or shorter.
pub(super) fn apply(s: &mut Session, clips: &[ClipId], clip: ClipId, start: bool, (to, mode): (Samples, DragMode)) -> Result<(), String> {
    let (ratio, _) = ops::stretch(s, &ops::Stretch { clips: clips.to_vec(), clip, start, to, mode })?;
    for id in std::iter::once(&clip).chain(clips.iter().filter(|c| **c != clip)) {
        if let Some(c) = s.find_clip_mut(*id).filter(|c| c.is_audio()) {
            c.stretch *= ratio;
        }
    }
    Ok(())
}

/// How much longer the region is than before, and its place.
pub(super) fn says(s: &Session, was: Range, now: Range, start: bool) -> String {
    let percent = format!("{:.1}", now.len() as f64 * 100.0 / was.len().max(1) as f64);
    let edge = s.format_position(if start { now.start } else { now.end }, TimeFormat::BarsBeats);
    crate::localized_format!(
        "Stretch {percent}% to {position}\nLength {length}",
        percent = percent,
        position = edge,
        length = length(s, now.start, now.end)
    )
}

pub(super) fn cursor(ctx: &egui::Context, p: Pos2) {
    ctx.set_cursor_icon(CursorIcon::ResizeHorizontal);
    tools::badge(ctx, p, |p, r, c| icons::draw(p, r, icons::Icon::Warp, c));
}

/// The lanes as the drag left them, for as long as the edit waits for its audio.
#[derive(Clone, Debug)]
pub struct Held {
    waits: u64,
    session: Arc<Session>,
}

impl PartialEq for Held {
    fn eq(&self, other: &Self) -> bool {
        self.waits == other.waits && Arc::ptr_eq(&self.session, &other.session)
    }
}

pub(super) fn keep(app: &mut SoundApp, session: Arc<Session>) {
    app.ui.studio.stretched = crate::rendering::newest(app).map(|waits| Held { waits, session });
}

pub(super) fn shown(app: &SoundApp) -> Option<Arc<Session>> {
    let held = app.ui.studio.stretched.as_ref()?;
    let first = app.engine.renders_waiting().next()?;
    // A view that scrolled since is drawn as it is now.
    let same = first == held.waits && held.session.edit.zoom == app.engine.session().edit.zoom;
    (same && app.engine.promised().is_some()).then(|| Arc::clone(&held.session))
}
