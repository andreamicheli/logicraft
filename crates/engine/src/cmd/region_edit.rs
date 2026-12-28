//! A region's edges to the playhead, and repeating regions many times over.

use serde_json::{Value, json};
use soundcraft_model::{ClipId, Session};
use soundcraft_time::{GridValue, NoteValue, Samples};

use super::{bad, clip_ids_param, has_tracks, position_param, str_param};
use crate::arrange::{self as ops, DragMode, Move};
use crate::{CommandSpec, Engine, Result, cmd};

/// The most repeats of one command.
const MAX_REPEATS: u64 = 256;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "region.set_edge",
            "Set Region Edge to Playhead",
            [],
            None,
            "{edge: start|end, clips?: else the selected, at?: else the playhead} — trims or extends each region to there",
            has_tracks,
            set_edge
        ),
        cmd!(
            "region.repeat",
            "Repeat Regions",
            [],
            None,
            "{count, as?: copies|aliases (aliases follow their original, back to back), spacing?: auto|bar|beat (each copy starts at the next such line), clips?}",
            has_tracks,
            repeat
        ),
    ]
}

fn chosen(e: &Engine, p: &Value, id: &str) -> Result<Vec<ClipId>> {
    let ids: Vec<ClipId> = clip_ids_param(e, p).into_iter().filter(|c| e.session().find_clip(*c).is_some()).collect();
    if ids.is_empty() {
        return Err(bad(id, "select the regions first"));
    }
    Ok(ids)
}

fn set_edge(e: &mut Engine, p: &Value) -> Result<Value> {
    const ID: &str = "region.set_edge";
    let edge = str_param(p, "edge").filter(|x| matches!(*x, "start" | "end")).ok_or_else(|| bad(ID, "`edge` must be start or end"))?;
    let start = edge == "start";
    let at = position_param(e, ID, p, "at")?.unwrap_or_else(|| super::section::head(e)).max(0);
    let mode = DragMode::of(e.session());
    let ids = chosen(e, p, ID)?;
    for id in &ids {
        let Some((_, c)) = e.session().find_clip(*id) else { continue };
        if (start && at >= c.end()) || (!start && at <= c.start) {
            return Err(bad(ID, format!("the playhead is past the other end of “{}”", c.name)));
        }
    }
    for id in &ids {
        let r = ops::Resize { clips: vec![*id], clip: *id, start, to: at, same_length: false, mode };
        ops::resize(e.session_mut(), &r).map_err(|why| bad(ID, why))?;
    }
    Ok(json!({"clips": ids.len(), "at": at}))
}

/// The first bar or beat line at or after `at`.
fn line_after(s: &Session, value: NoteValue, at: Samples) -> Samples {
    let grid = GridValue::Note { value, dotted: false, triplet: false };
    let line = grid.line_at_or_before(at, s.sample_rate, &s.tempo, s.frame_rate);
    // A sample short of a line, from rounding, counts as on it.
    let next = grid.next_line(line, s.sample_rate, &s.tempo, s.frame_rate);
    if at <= line.saturating_add(1) { line } else { next }
}

fn repeat(e: &mut Engine, p: &Value) -> Result<Value> {
    const ID: &str = "region.repeat";
    let count = p.get("count").and_then(Value::as_f64).filter(|c| c.is_finite() && *c >= 1.0);
    let count = count.map(|c| (c.round() as u64).min(MAX_REPEATS)).ok_or_else(|| bad(ID, "`count` required"))?;
    let spacing = match str_param(p, "spacing").unwrap_or("auto") {
        "auto" => None,
        "bar" => Some(NoteValue::Bar),
        "beat" => Some(NoteValue::Quarter),
        _ => return Err(bad(ID, "`spacing` must be auto, bar or beat")),
    };
    let ids = chosen(e, p, ID)?;
    match str_param(p, "as").unwrap_or("copies") {
        "copies" => {}
        "aliases" => return aliases(e, &ids, count, spacing.is_some()),
        _ => return Err(bad(ID, "`as` must be copies or aliases")),
    }
    let ranges: Vec<_> = ids.iter().filter_map(|c| e.session().find_clip(*c)).map(|(_, c)| c.range()).collect();
    let (Some(first), Some(last)) = (ranges.iter().map(|r| r.start).min(), ranges.iter().map(|r| r.end).max()) else {
        return Err(bad(ID, "select the regions first"));
    };
    let length = last.saturating_sub(first);
    let mode = DragMode::of(e.session());
    let mut at = first;
    let mut made: Vec<u64> = Vec::new();
    for _ in 0..count {
        let after = at.saturating_add(length);
        at = spacing.map_or(after, |v| line_after(e.session(), v, after));
        let m = Move { clips: ids.clone(), by: at.saturating_sub(first), track: None, anchor: None, copy: true, mode };
        let landed = ops::move_regions(e.session_mut(), &m).map_err(|why| bad(ID, why))?;
        made.extend(landed.iter().map(|c| c.0));
    }
    Ok(json!({"clips": made}))
}

/// Aliases are loop repeats: they follow every edit of their original, and lie back to back.
fn aliases(e: &mut Engine, ids: &[ClipId], count: u64, spaced: bool) -> Result<Value> {
    const ID: &str = "region.repeat";
    if spaced {
        return Err(bad(ID, "aliases follow their original back to back: use auto spacing"));
    }
    let lengths: Vec<(u64, Samples)> = ids.iter().filter_map(|c| e.session().find_clip(*c)).map(|(_, c)| (c.id.0, c.length)).collect();
    for (clip, length) in lengths {
        let total = length.saturating_mul(i64::try_from(count).unwrap_or(0).saturating_add(1));
        super::region::set_loop(e, &json!({"clips": [clip], "on": true, "length": total}))?;
    }
    Ok(json!({"aliases": count}))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn edges_go_to_the_playhead_and_repeats_start_on_bar_lines() {
        let mut e = crate::demo::demo_engine();
        let kick = e.session().track_by_name("Kick").unwrap().id;
        let all: Vec<u64> = e.session().track(kick).unwrap().clips().iter().skip(1).map(|c| c.id.0).collect();
        e.execute("arrange.delete", &json!({"clips": all})).unwrap();
        let c = e.session().track(kick).unwrap().clips()[0].clone();
        e.execute("transport.locate", &json!({"at": c.start + 30_000})).unwrap();
        e.execute("region.set_edge", &json!({"edge": "end", "clips": [c.id.0]})).unwrap();
        assert_eq!(e.session().find_clip(c.id).unwrap().1.end(), c.start + 30_000);
        e.execute("region.repeat", &json!({"clips": [c.id.0], "count": 2, "spacing": "bar"})).unwrap();
        let starts: Vec<i64> = e.session().track(kick).unwrap().clips().iter().map(|c| c.start).collect();
        assert_eq!(starts.len(), 3);
        let s = e.session();
        assert!(starts.iter().skip(1).all(|at| s.tempo.bar_beat_at(*at + 1, s.sample_rate).beat == 1), "{starts:?}");
        assert!(e.execute("region.repeat", &json!({"clips": [c.id.0], "count": 1, "as": "aliases", "spacing": "bar"})).is_err());
    }
}
