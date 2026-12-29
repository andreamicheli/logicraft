//! Step input: what is played on a MIDI keyboard or typed (see [`super::super::typing`]) is written at the playhead,
//! which then moves on by one step. Keys held together make a chord, written when the last one is let go.

use super::{Edited, edited, note_command, run_state};
use crate::SoundApp;
use crate::studio::editors::grid_ticks;
use serde_json::json;

#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::studio) struct StepInput {
    held: Vec<u8>,
    /// The chord being held: pitch and velocity.
    chord: Vec<(u8, u8)>,
    /// Where the next step starts, from the session's start: the playhead itself is only as fine as a sample.
    at: i64,
    /// The steps written, for Backspace: the region, the tick in it and the pitches.
    made: Vec<(u64, i64, Vec<u8>)>,
}

pub(in crate::studio) fn set(app: &mut SoundApp, on: bool) -> Result<(), String> {
    if !on {
        run_state(app).step = None;
        return Ok(());
    }
    if edited(app).is_none() {
        return Err("step input writes into a MIDI region: select one".into());
    }
    if run_state(app).step.is_none() {
        run_state(app).step = Some(StepInput::default());
        app.ui.say(crate::localization::text("Step input on: play a MIDI keyboard or the computer keyboard").to_owned());
    }
    Ok(())
}

pub(super) fn length(app: &SoundApp) -> i64 {
    grid_ticks(&app.ui.studio.editor.step_length)
}

/// The tick the next step is written at, from the session's start.
pub(super) fn position(app: &SoundApp) -> i64 {
    let s = app.engine.session();
    let at = s.tempo.samples_to_ticks(app.position(), s.sample_rate);
    match &app.ui.studio.editor.run.step {
        Some(step) if (step.at - at).abs() <= 2 => step.at,
        _ => at,
    }
}

fn go_to(app: &mut SoundApp, tick: i64) {
    let tick = tick.max(0);
    let s = app.engine.session();
    let at = s.tempo.tick_to_samples(tick, s.sample_rate);
    if let Err(e) = app.run("studio.locate", json!({"at": at})) {
        app.ui.say(e);
    }
    if let Some(step) = &mut run_state(app).step {
        step.at = tick;
    }
}

/// Move the playhead by `by` steps without writing: a rest, or a step back.
pub(super) fn step(app: &mut SoundApp, by: i64) {
    go_to(app, position(app) + by * length(app));
}

/// Take back the last step written and go to where it was.
pub(super) fn back(app: &mut SoundApp) {
    let Some(clip) = edited(app) else { return };
    let last = run_state(app).step.as_mut().and_then(|s| s.made.pop()).filter(|m| m.0 == clip.id.0);
    let Some((_, tick, pitches)) = last else { return step(app, -1) };
    let notes: Vec<usize> = clip.notes.iter().enumerate().filter(|(_, n)| n.start == tick && pitches.contains(&n.pitch)).map(|(i, _)| i).collect();
    if !notes.is_empty() {
        note_command(app, "midi.note_delete", json!({"clip": clip.id.0, "indices": notes}));
        super::regions::clear(app);
    }
    let base = base(app, &clip);
    go_to(app, base + tick);
}

fn base(app: &SoundApp, clip: &Edited) -> i64 {
    let s = app.engine.session();
    s.find_clip(clip.id).map_or(0, |(_, c)| s.tempo.samples_to_ticks(c.start, s.sample_rate))
}

/// Write what was played since the frame before.
pub(super) fn frame(app: &mut SoundApp) {
    if app.ui.studio.editor.run.step.is_none() {
        return;
    }
    let played = app.ui.studio.typing.played.clone();
    // While the transport runs, Record is what writes notes.
    if app.engine.transport.playing {
        if let Some(step) = &mut run_state(app).step {
            (step.held, step.chord) = Default::default();
        }
        return;
    }
    for p in played {
        let Some(step) = &mut run_state(app).step else { return };
        step.held.retain(|h| *h != p.pitch);
        if p.velocity > 0 {
            step.held.push(p.pitch);
            step.chord.retain(|c| c.0 != p.pitch);
            step.chord.push((p.pitch, p.velocity));
        } else if step.held.is_empty() && !step.chord.is_empty() {
            let chord = std::mem::take(&mut step.chord);
            write(app, &chord);
        }
    }
}

fn write(app: &mut SoundApp, chord: &[(u8, u8)]) {
    let Some(clip) = edited(app) else { return };
    let (at, length) = (position(app), length(app));
    let s = app.engine.session();
    let end = s.find_clip(clip.id).map_or(0, |(_, c)| s.tempo.samples_to_ticks(c.end(), s.sample_rate));
    let from = at - base(app, &clip);
    if from < 0 || at >= end {
        app.ui.say(crate::localization::text("The playhead is outside the region: nothing was written").to_owned());
        return;
    }
    let notes: Vec<_> =
        chord.iter().map(|(pitch, velocity)| json!({"pitch": pitch, "velocity": velocity, "start_ticks": from, "length_ticks": length})).collect();
    if note_command(app, "midi.notes_add", json!({"clip": clip.id.0, "notes": notes})).is_none() {
        return;
    }
    let run = run_state(app);
    run.also.clear();
    run.reveal = true;
    if let Some(step) = &mut run.step {
        step.made.push((clip.id.0, from, chord.iter().map(|c| c.0).collect()));
    }
    go_to(app, at + length);
}
