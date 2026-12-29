//! Steps written by playing.

use super::{MAX_ROWS, color_for, edit, read, step_index, value_of, whole};
use crate::pattern::{Param, Pattern, Row, Target, target_name};
use crate::{Engine, Result, cmd::bad, cmd::clip_id};
use serde_json::{Value, json};
use soundcraft_model::ClipId;

/// The tick of the pattern's own time at `at` samples, when that is inside the region.
fn pattern_tick(e: &Engine, cmd: &str, id: ClipId, at: i64) -> Result<i64> {
    let s = e.session();
    let clip = s.all_clips().find(|c| c.id == id).ok_or_else(|| bad(cmd, "no such clip"))?;
    if at < clip.start || at >= clip.end() {
        return Err(bad(cmd, "`at` is outside the region"));
    }
    let (data, _) = read(e, cmd, id)?;
    let start = s.tempo.samples_to_ticks(clip.start, s.sample_rate);
    Ok(s.tempo.samples_to_ticks(at, s.sample_rate) - start + data.offset)
}

/// The row that plays `pitch`, made when there is none: among the notes, higher ones above.
fn row_of(p: &mut Pattern, pitch: u8, cmd: &str) -> Result<u32> {
    let plays = |r: &&Row| p.pitch_of(r, &crate::pattern::Step::default()) == Some(pitch);
    if let Some(r) = p.rows.iter().find(plays) {
        return Ok(r.id);
    }
    if p.rows.len() >= MAX_ROWS {
        return Err(bad(cmd, "the pattern has no room for more rows"));
    }
    let id = p.next_row_id();
    let target = Target::Note { pitch };
    let last_note = p.rows.iter().rposition(|r| matches!(r.target, Target::Note { .. })).map_or(0, |i| i + 1);
    p.rows.insert(last_note, Row::new(id, target_name(target), color_for(id as usize * 3 + 1), target));
    Ok(id)
}

pub(super) fn record_step(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "pattern.record_step";
    let id = clip_id(p, CMD)?;
    let pitch = whole(p, CMD, "pitch", 0..=127)?.ok_or_else(|| bad(CMD, "`pitch` required"))? as u8;
    let velocity = whole(p, CMD, "velocity", 1..=127)?.unwrap_or(100) as i32;
    let gate = p.get("gate").filter(|g| !g.is_null()).map(|g| value_of(g, Param::Gate, CMD)).transpose()?;
    let tick = whole(p, CMD, "at", 0..=1 << 45)?.map(|at| pattern_tick(e, CMD, id, at)).transpose()?;
    let step = if tick.is_none() { Some(step_index(p.get("step"), CMD)?) } else { None };
    edit(e, CMD, p, |_, d| {
        let row = row_of(&mut d.pattern, pitch, CMD)?;
        let r = d.pattern.row(row).ok_or_else(|| bad(CMD, "no row"))?;
        let step = match tick {
            // The nearest step, by where it sounds: swing delays every second one.
            Some(tick) => {
                let k = d.pattern.nearest(r, tick);
                d.pattern.step_at(r, k).ok_or_else(|| bad(CMD, "every step of that row is skipped"))?
            }
            None => step.filter(|s| *s < d.pattern.row_length(r)).ok_or_else(|| bad(CMD, "`step` is past the end of the row"))?,
        };
        if let Some(r) = d.pattern.row_mut(row) {
            r.edit_step(step, |s| {
                s.on = true;
                s.put(Param::Velocity, velocity);
                if let Some(g) = gate {
                    s.put(Param::Gate, g);
                }
            });
        }
        Ok(json!({"row": row, "step": step}))
    })
}
