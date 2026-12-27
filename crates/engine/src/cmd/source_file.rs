//! The audio file behind a region: where it crosses zero.

use super::{CommandSpec, always, bad, clip_id, position_param};
use crate::{Engine, Result, cmd};
use serde_json::{Value, json};
use soundcraft_model::{Clip, ClipContent, Session};
use soundcraft_time::Samples;

const ZERO: &str = "file.zero_crossing";

pub fn specs() -> Vec<CommandSpec> {
    vec![cmd!(
        query "file.zero_crossing",
        "Find Zero Crossing",
        [],
        None,
        "{clip, at: position} — the place nearest to `at` where the region's audio crosses zero, within 20 ms; an edge there doesn't click — {at, found}. Without one, `at` stays",
        always,
        zero
    )]
}

fn zero(e: &mut Engine, p: &Value) -> Result<Value> {
    let s = e.session();
    let c = s.find_clip(clip_id(p, ZERO)?).ok_or_else(|| bad(ZERO, "no such clip on a playlist shown"))?.1;
    let at = position_param(e, ZERO, p, "at")?.ok_or_else(|| bad(ZERO, "`at` is required"))?;
    let found = zero_crossing(s, c, at);
    Ok(json!({"at": found.unwrap_or(at), "found": found.is_some()}))
}

/// The place on the timeline nearest to `at` where `c`'s source crosses zero, all its channels together.
pub fn zero_crossing(s: &Session, c: &Clip, at: Samples) -> Option<Samples> {
    let ClipContent::Audio { source, offset } = &c.content else { return None };
    let audio = s.pool.get(*source)?;
    let stretch = if c.stretch > 0.0 { c.stretch } else { 1.0 };
    let here = *offset as f64 + (at - c.start) as f64 / stretch;
    let reach = (s.sample_rate.as_f64() * 0.02) as usize;
    let from = (here - reach as f64).max(0.0) as usize;
    let ch = soundcraft_mix::source_span(audio, from, 2 * reach).ok()?;
    let sum: Vec<f32> = (0..ch.first()?.len()).map(|i| ch.iter().filter_map(|c| c.get(i)).sum()).collect();
    let crossings = sum.windows(2).enumerate().filter_map(|(i, w)| match w {
        [a, b] if (*a <= 0.0) != (*b <= 0.0) => Some(from + i + usize::from(b.abs() < a.abs())),
        _ => None,
    });
    let nearest = crossings.min_by(|a, b| (*a as f64 - here).abs().total_cmp(&(*b as f64 - here).abs()))?;
    Some(c.start + ((nearest as f64 - *offset as f64) * stretch).round() as Samples)
}
