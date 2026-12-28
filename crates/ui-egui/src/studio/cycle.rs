//! The cycle range: the timeline selection, unlinked from what is selected on the tracks, that Loop Playback goes round.

use crate::SoundApp;
use serde_json::{Value, json};
use soundcraft_model::Session;
use soundcraft_time::{BarBeat, Range};

/// The cycle range, on or off; `None` while there is none. While the timeline selection is linked to the edit selection
/// it is only what is selected.
pub(crate) fn range(s: &Session) -> Option<Range> {
    let e = &s.edit;
    (!e.link_timeline_edit && !e.timeline_selection.is_empty()).then_some(e.timeline_selection)
}

/// The range playback goes round, while cycle is on.
pub(crate) fn active(s: &Session) -> Option<Range> {
    range(s).filter(|_| s.edit.loop_playback)
}

/// What a plain Record records: the cycle range while cycle is on, else on from the playhead.
pub(crate) fn record_range(app: &SoundApp) -> Range {
    active(app.engine.session()).unwrap_or_else(|| Range::point(app.engine.transport.position))
}

/// `studio.cycle`.
pub(super) fn command(app: &mut SoundApp, p: &Value) -> Result<Value, String> {
    let edge = |key: &str| match p.get(key) {
        None => Ok(None),
        Some(v) => v.as_i64().map(|at| Some(at.max(0))).ok_or_else(|| format!("`{key}` must be a whole number of samples")),
    };
    let (start, end) = (edge("start")?, edge("end")?);
    let had = range(app.engine.session());
    if start.is_some() || end.is_some() {
        let (Some(a), Some(b)) = (start.or(had.map(|r| r.start)), end.or(had.map(|r| r.end))) else {
            return Err("there is no cycle range yet: give both `start` and `end`".into());
        };
        set(app, Range::new(a.min(b), a.max(b)))?;
    }
    let moved = start.is_some() || end.is_some();
    let was = active(app.engine.session()).is_some();
    let on = p.get("on").and_then(Value::as_bool).unwrap_or(if moved { was } else { !was });
    if on && range(app.engine.session()).is_none() {
        let range = first_range(app);
        set(app, range)?;
    }
    // Recording with cycle on goes round it too, a take each time.
    for id in ["options.loop_playback", "options.loop_record"] {
        app.run(id, json!({"value": on}))?;
    }
    Ok(state(app))
}

/// `studio.cycle_selection`: the cycle round what is selected, switched on.
pub(super) fn from_selection(app: &mut SoundApp) -> Result<Value, String> {
    let r = selected(app.engine.session()).ok_or("select regions or a time range first")?;
    command(app, &json!({"start": r.start, "end": r.end, "on": true}))
}

fn state(app: &SoundApp) -> Value {
    let s = app.engine.session();
    let r = range(s).unwrap_or_default();
    json!({"on": active(s).is_some(), "start": r.start, "end": r.end})
}

fn set(app: &mut SoundApp, r: Range) -> Result<(), String> {
    if r.is_empty() {
        return Err("a cycle range can't be empty".into());
    }
    if app.engine.session().edit.link_timeline_edit {
        app.run("options.link_timeline_edit", json!({"value": false}))?;
    }
    app.run("edit.select", json!({"start": r.start, "end": r.end, "timeline": true})).map(drop)
}

/// The time the selected regions, or the selected range, take up.
pub(super) fn selected(s: &Session) -> Option<Range> {
    let clips = s.edit.selected_clips.iter().filter_map(|id| s.find_clip(*id)).map(|(_, c)| c.range());
    let clips = clips.reduce(|a, b| Range::new(a.start.min(b.start), a.end.max(b.end)));
    clips.or(Some(s.edit.selection)).filter(|r| !r.is_empty())
}

/// The first range cycle goes round: what is selected, or four bars from the playhead's.
fn first_range(app: &SoundApp) -> Range {
    let s = app.engine.session();
    selected(s).unwrap_or_else(|| {
        let bar = s.tempo.bar_beat_at(app.position(), s.sample_rate).bar;
        let start_of = |bar| s.tempo.samples_at_bar_beat(BarBeat { bar, beat: 1, tick: 0 }, s.sample_rate);
        Range::new(start_of(bar).max(0), start_of(bar.saturating_add(4)))
    })
}
