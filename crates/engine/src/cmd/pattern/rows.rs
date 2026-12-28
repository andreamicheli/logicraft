//! Automation rows and the filling of a row.

use super::{MAX_ROWS, color_for, color_param, edit, row_param};
use crate::pattern::{Pattern, Row, Target, lanes::Lane};
use crate::{Engine, Result, cmd::bad, cmd::clip_id, cmd::mix, cmd::str_param};
use serde_json::{Value, json};
use soundcraft_model::{Track, TrackId, TrackPlugins};

fn number(p: &Value, cmd: &str, key: &str) -> Result<Option<f32>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            v.as_f64().map(|v| v as f32).filter(|v| v.is_finite()).map(Some).ok_or_else(|| bad(cmd, format!("`{key}` must be a finite number")))
        }
    }
}

/// The lane `automation` names on the clip's track, with the range `low` and `high` give; or `old` with a new range.
pub(super) fn lane_param(e: &Engine, p: &Value, cmd: &str, old: Option<&Lane>) -> Result<Option<Lane>> {
    let (low, high) = (number(p, cmd, "low")?, number(p, cmd, "high")?);
    let named = str_param(p, "automation");
    let mut lane = match (named, old) {
        (Some(name), _) => {
            let id = clip_id(p, cmd)?;
            let owner = |t: &&Track| t.playlists.iter().any(|l| l.clips.iter().any(|c| c.id == id));
            let track = e.session().tracks.iter().find(owner).ok_or_else(|| bad(cmd, "no such clip"))?;
            let param = soundcraft_model::parse_auto_param(name).ok_or_else(|| bad(cmd, format!("unknown automation param `{name}`")))?;
            let param = mix::resolve_automation_lane(track, &param, cmd)?;
            if !crate::pattern::lanes::has_param(track, &param) {
                return Err(bad(cmd, format!("the track has no `{name}`")));
            }
            super::super::validate_automation_target(e, cmd, &[track.id], &param)?;
            Lane::new(track, &param)
        }
        (None, Some(old)) if low.is_some() || high.is_some() => old.clone(),
        (None, None) if low.is_some() || high.is_some() => return Err(bad(cmd, "`low` and `high` are for automation rows")),
        _ => return Ok(None),
    };
    let (min, max, _) = lane.auto().map_or((f32::MIN, f32::MAX, 0.0), |a| a.range());
    lane.low = low.unwrap_or(lane.low).clamp(min, max);
    lane.high = high.unwrap_or(lane.high).clamp(min, max);
    Ok(Some(lane))
}

/// Two rows can't write one lane.
pub(super) fn check_free(p: &Pattern, row: Option<u32>, lane: &Lane, cmd: &str) -> Result<()> {
    let taken = p.rows.iter().any(|r| Some(r.id) != row && r.lane.as_ref().is_some_and(|l| l.param == lane.param));
    if taken { Err(bad(cmd, format!("another row writes `{}` already", lane.param))) } else { Ok(()) }
}

/// The name of a lane, by the plugin's own name for a parameter.
fn lane_name(track: Option<&Track>, lane: &Lane) -> String {
    let Some(param) = lane.auto() else { return lane.param.clone() };
    let knob = match &param {
        soundcraft_model::AutoParam::Plugin { slot, param } => {
            track.and_then(|t| t.plugin_at(*slot)).and_then(|i| crate::cmd::clap::plugin_info(&i.plugin)).and_then(|i| i.param(param)).map(|k| k.name)
        }
        soundcraft_model::AutoParam::Volume => Some("Volume"),
        soundcraft_model::AutoParam::Pan(0) => Some("Pan"),
        soundcraft_model::AutoParam::Mute => Some("Mute"),
        _ => None,
    };
    knob.map_or_else(|| soundcraft_model::auto_param_label(&param), str::to_string)
}

pub(super) fn add_lane(e: &mut Engine, p: &Value, cmd: &str, lane: Lane) -> Result<Value> {
    let id = clip_id(p, cmd)?;
    let track: Option<TrackId> = e.session().find_clip(id).map(|(t, _)| t);
    let name = str_param(p, "name").filter(|n| !n.is_empty()).map(|n| n.chars().take(64).collect::<String>());
    let name = name.unwrap_or_else(|| lane_name(track.and_then(|t| e.session().track(t)), &lane));
    let color = color_param(p, cmd)?;
    let index = super::whole(p, cmd, "index", 0..=MAX_ROWS as i64)?;
    let silent = super::in_cell(e, id);
    edit(e, cmd, p, |_, d| {
        let pat = &mut d.pattern;
        check_free(pat, None, &lane, cmd)?;
        if pat.rows.len() >= MAX_ROWS {
            return Err(bad(cmd, "the pattern has no room for more rows"));
        }
        let id = pat.next_row_id();
        let mut row = Row::new(id, name, color.unwrap_or_else(|| color_for(id as usize * 3 + 1)), Target::Automation);
        row.lane = Some(lane);
        pat.rows.insert(index.map_or(pat.rows.len(), |i| (i as usize).min(pat.rows.len())), row);
        let mut done = json!({"rows": [id]});
        if silent {
            done["warning"] = json!(super::IN_CELL);
        }
        Ok(done)
    })
}

/// Give `p` the automation rows of `old`.
pub(super) fn keep_lanes(p: &mut Pattern, old: Pattern) {
    for mut row in old.rows.into_iter().filter(|r| r.target == Target::Automation) {
        if p.rows.len() < MAX_ROWS {
            row.id = p.next_row_id();
            p.rows.push(row);
        }
    }
}

pub(super) fn fill_row(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "pattern.fill_row";
    let every = super::whole(p, CMD, "every", 1..=64)?.unwrap_or(1) as u16;
    let from = super::whole(p, CMD, "from", 0..=i64::from(crate::pattern::MAX_STEPS - 1))?.unwrap_or(0) as u16 % every;
    edit(e, CMD, p, |_, d| {
        let id = row_param(&mut d.pattern, p, CMD)?.id;
        let len = d.pattern.row(id).map_or(0, |r| d.pattern.row_length(r));
        let row = row_param(&mut d.pattern, p, CMD)?;
        let mut lit = 0;
        for i in 0..len {
            let on = i % every == from;
            lit += u32::from(on);
            row.edit_step(i, |s| s.on = on);
        }
        Ok(json!({"lit": lit}))
    })
}
