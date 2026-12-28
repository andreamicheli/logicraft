//! Recording steps by playing a MIDI keyboard or the computer keyboard ([`crate::studio::typing`]). While the transport
//! runs a note lights the step nearest to the playhead, in one undo step for the whole pass; while it is stopped notes
//! light the step at the cursor, which moves on when the last one is let go of.

use super::{Action, Editor, View, next_gesture};
use crate::SoundApp;
use crate::studio::Bottom;
use serde_json::json;
use soundcraft_engine::pattern::Param;
use soundcraft_model::ClipId;

#[derive(Clone, Copy, Debug)]
struct Held {
    pitch: u8,
    /// The row and step written, and where the playhead was; none while stopped.
    at: Option<(u32, u16, i64)>,
}

#[derive(Clone, Debug, Default)]
pub(super) struct Live {
    held: Vec<Held>,
    /// The gesture of the pass being recorded.
    pass: Option<u64>,
}

/// Whether the sequencer shows a pattern and writes what is played into it.
pub(in crate::studio) fn on(app: &SoundApp) -> bool {
    app.ui.studio.editor.record_steps
        && crate::studio::on(app)
        && app.ui.studio.bottom == Some(Bottom::Editors)
        && !app.ui.studio.editor.score
        && crate::studio::editors::pattern_shown(app)
}

pub(in crate::studio) fn set(app: &mut SoundApp, on: bool) -> Result<(), String> {
    if on && !crate::studio::editors::pattern_shown(app) {
        return Err("steps are recorded into a pattern region: select one".into());
    }
    if on && !app.ui.studio.editor.record_steps {
        app.ui.say(crate::localization::text("Recording steps: play a MIDI keyboard or the computer keyboard").to_owned());
    }
    app.ui.studio.editor.record_steps = on;
    Ok(())
}

/// Write what was played since the frame before.
pub(super) fn frame(app: &mut SoundApp, ed: &Editor<'_>, view: &mut View, out: &mut Vec<Action>) {
    if !on(app) {
        view.live = Live::default();
        return;
    }
    let playing = app.is_playing();
    if !playing {
        view.live.pass = None;
    }
    for p in app.ui.studio.typing.played.clone() {
        if p.velocity == 0 {
            released(app, ed, view, p.pitch, out);
            continue;
        }
        let gesture = match view.live.pass {
            Some(g) if playing => g,
            _ => next_gesture(view),
        };
        view.live.pass = playing.then_some(gesture);
        let mut params = json!({"clip": ed.clip, "pitch": p.pitch, "velocity": p.velocity});
        let now = app.position();
        if playing {
            let s = app.engine.session();
            if !s.find_clip(ClipId(ed.clip)).is_some_and(|(_, c)| (c.start..c.end()).contains(&now)) {
                continue;
            }
            params["at"] = json!(now);
        } else {
            params["step"] = json!(view.cursor.step);
        }
        // Run here rather than with the other actions: the row and step it chose are needed for the release.
        match app.engine.execute_merged("pattern.record_step", &params, &format!("pattern:{gesture}")) {
            Ok(made) => {
                let row = made["row"].as_u64().unwrap_or_default() as u32;
                let step = made["step"].as_u64().unwrap_or_default() as u16;
                view.live.held.retain(|h| h.pitch != p.pitch);
                view.live.held.push(Held { pitch: p.pitch, at: playing.then_some((row, step, now)) });
                if !playing {
                    (view.cursor.row, view.cursor.lane) = (row, None);
                }
            }
            Err(e) => app.ui.say(e.to_string()),
        }
    }
}

fn released(app: &SoundApp, ed: &Editor<'_>, view: &mut View, pitch: u8, out: &mut Vec<Action>) {
    let Some(i) = view.live.held.iter().position(|h| h.pitch == pitch) else { return };
    let held = view.live.held.remove(i);
    let Some((row, step, from)) = held.at else {
        if view.live.held.is_empty() {
            let length = ed.data.pattern.row(view.cursor.row).map_or(ed.data.pattern.length, |r| ed.data.pattern.row_length(r));
            view.cursor.step = (view.cursor.step + 1) % length.max(1);
        }
        return;
    };
    // As long as it was held, unless the playhead jumped in between.
    let s = app.engine.session();
    let ticks = s.tempo.samples_to_ticks(app.position(), s.sample_rate) - s.tempo.samples_to_ticks(from, s.sample_rate);
    let rate = ed.data.pattern.row(row).map_or(ed.data.pattern.rate, |r| ed.data.pattern.row_rate(r)).ticks();
    if ticks <= 0 {
        return;
    }
    let (lo, hi) = Param::Gate.range();
    let gate = (ticks.saturating_mul(100) / rate).clamp(i64::from(lo), i64::from(hi));
    out.push(Action {
        id: "pattern.set_step_value",
        params: json!({"clip": ed.clip, "row": row, "step": step, "param": "gate", "value": gate}),
        gesture: view.live.pass,
    });
}
