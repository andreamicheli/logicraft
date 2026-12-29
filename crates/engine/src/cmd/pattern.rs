//! `pattern.*`: step patterns in MIDI regions ([`crate::pattern`]). Every edit changes the data on the clip and
//! regenerates its notes in the same undo step.

mod live;
mod rows;

use super::{CommandSpec, always, bad, clip_id, position_param, str_param, track_param};
use crate::pattern::{
    self, MAX_ROWS, MAX_STEPS, Mode, Param, Pattern, PatternClip, Rate, Row, Scale, Step, Target, clip_ticks, from_sequence, target_name,
};
use crate::{Engine, Result, cmd, file_access, io};
use serde_json::{Map, Value, json};
use soundcraft_midi::{Sequence, XorShift};
use soundcraft_model::{Clip, ClipContent, ClipId, TRACK_COLORS};
use std::path::PathBuf;

const MAX_TEMPLATE_BYTES: u64 = 4 << 20;
const TEMPLATE_FOLDER: &str = "patterns";

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "pattern.create",
            "New Pattern Region",
            [],
            None,
            "{track: MIDI or instrument track, at?: position (the bar the selection starts in), bars?: 1..256 (1), name?, template?: \"drums\"|\"melodic\"|\"empty\" (drums)} → {clip, start, end}",
            always,
            create
        ),
        cmd!(
            query "pattern.get",
            "Get Pattern",
            [],
            None,
            "{clip} → {clip, offset, detached, ticks, length, rate, swing, root, scale, mode, rows: [{id, name, color, target, channel, mute, solo, length?, rate?, mode?, seed, octave, transpose, steps: {index: {on?, velocity?, gate?, note?, octave?, repeat?, chance?, tie?, skip?, start_offset?}}}]}; steps left at their defaults are not listed",
            always,
            get
        ),
        cmd!(
            "pattern.set",
            "Set Pattern Properties",
            [],
            None,
            "{clip, length?: 1..256, rate?: \"1/4\"..\"1/64\" (add T for triplets), swing?: 0..100, root?: 0..11 (0 = C), scale?: chromatic|major|minor|harmonic_minor|dorian|phrygian|mixolydian|major_pentatonic|minor_pentatonic|blues, mode?: forward|backward|ping_pong|random, attached?: true writes the pattern over a detached region's notes}",
            always,
            set
        ),
        cmd!(
            "pattern.set_steps",
            "Set Pattern Steps",
            [],
            None,
            "{clip, steps: [{row, step: 0-based, on?, velocity?: 0..127, gate?: 5..400 percent of the step, note?: -24..24 scale degrees, octave?: -4..4, repeat?: 1..8, chance?: 0..100, tie?, skip?, start_offset?: -50..50 percent of the step}]} — a step is silent until it is `on`; its other values wait → {changed, off: how many of them are silent}",
            always,
            set_steps
        ),
        cmd!(
            "pattern.set_step_value",
            "Set Step Value",
            [],
            None,
            "{clip, row, step, param: on|velocity|gate|note|octave|repeat|chance|tie|skip|start_offset, value: number or bool} → {changed, value}",
            always,
            set_step_value
        ),
        cmd!(
            "pattern.row_add",
            "Add Pattern Row",
            [],
            None,
            "{clip, pitch?: 0..127 | controller?: 0..127|\"pitch_bend\"|\"pressure\" | automation?: a lane of the track as automation.set_point takes it (volume, pan, plugin:a:<parameter>, ...), whose steps' velocity 0..127 spans `low`..`high`; not played in a Clip Grid cell, and then there is a warning | from_clip?: a row for each pitch of that MIDI clip, name?, color?: [r,g,b], channel?: 0..15, index?, low?, high?} → {rows: [ids added]}",
            always,
            row_add
        ),
        cmd!("pattern.row_remove", "Remove Pattern Row", [], None, "{clip, row}", always, row_remove),
        cmd!("pattern.row_move", "Move Pattern Row", [], None, "{clip, row, to: position from 0}", always, row_move),
        cmd!(
            "pattern.row_set",
            "Set Pattern Row Properties",
            [],
            None,
            "{clip, row, name?, color?: [r,g,b], mute?, solo?, length?: 1..256|null, rate?: as pattern.set|null, mode?: as pattern.set|null, seed?, octave?: -4..4, transpose?: -48..48 semitones, channel?, pitch?, controller?, automation?, low?, high?: the values of an automation row's steps at 0 and 127}; null gives the pattern's own",
            always,
            row_set
        ),
        cmd!(
            "pattern.randomize_row",
            "Randomize Pattern Row",
            [],
            None,
            "{clip, row, param?: as pattern.set_step_value (on), density?: 0..100 percent of steps lit (35), seed?: the same seed gives the same result} → {seed}",
            always,
            randomize_row
        ),
        cmd!("pattern.clear_row", "Clear Pattern Row", [], None, "{clip, row}", always, clear_row),
        cmd!("pattern.rotate_row", "Rotate Pattern Row", [], None, "{clip, row, by?: steps, negative to the left (1)}", always, rotate_row),
        cmd!(
            "pattern.fill_row",
            "Fill Pattern Row",
            [],
            None,
            "{clip, row, every?: light every Nth step, 1..64 (1), from?: first step (0)} — the other steps go out and keep their values → {lit}",
            always,
            rows::fill_row
        ),
        cmd!(
            "pattern.record_step",
            "Record Pattern Step",
            [],
            None,
            "{clip, pitch: 0..127, velocity?: 1..127 (100), step?: the step to light | at?: samples on the timeline, taken to the nearest step, gate?: 5..400} — lights a step of the row that plays the pitch, adding the row when there is none → {row, step}",
            always,
            live::record_step
        ),
        cmd!(noundo "pattern.save", "Save Pattern Template", [], None, "{clip, name} — keeps the pattern in the settings folder for later", always, save),
        cmd!("pattern.load", "Load Pattern Template", [], None, "{clip, name: as pattern.list shows it}", always, load),
        cmd!(query "pattern.list", "List Pattern Templates", [], None, "{} → {patterns: [{name, source: \"starter\"|\"user\"}]}", always, list),
        cmd!(
            "pattern.from_midi",
            "Make Pattern From Region",
            [],
            None,
            "{clip: a MIDI clip, rate?: as pattern.set (1/16)} → {rows, steps, moved: whether any note now plays differently}",
            always,
            from_midi
        ),
        cmd!("pattern.to_midi", "Turn Pattern Into Notes", [], None, "{clip} — keeps the notes and drops the pattern", always, to_midi),
    ]
}

fn read(e: &Engine, cmd: &str, id: ClipId) -> Result<(PatternClip, i64)> {
    let s = e.session();
    let clip = s.all_clips().find(|c| c.id == id).ok_or_else(|| bad(cmd, "no such clip"))?;
    let data = PatternClip::read(clip).ok_or_else(|| bad(cmd, "not a pattern region"))?;
    Ok((data, clip_ticks(s, clip).1))
}

/// Change the pattern of the clip `p` names with `change`, and generate its notes again.
fn edit(e: &mut Engine, cmd: &str, p: &Value, change: impl FnOnce(&mut Engine, &mut PatternClip) -> Result<Value>) -> Result<Value> {
    let id = clip_id(p, cmd)?;
    let (mut data, _) = read(e, cmd, id)?;
    if data.detached {
        return Err(bad(cmd, "the pattern is detached from its notes; pattern.set {attached: true} writes it over them"));
    }
    let before = data.clone();
    let reply = change(e, &mut data)?;
    // Asking for the document marks it changed, so only a real change does.
    if data != before {
        pattern::apply(e.session_mut(), id, &data);
    }
    Ok(reply)
}

fn whole(p: &Value, cmd: &str, key: &str, range: std::ops::RangeInclusive<i64>) -> Result<Option<i64>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            v.as_i64().filter(|v| range.contains(v)).map(Some).ok_or_else(|| bad(cmd, format!("`{key}` must be {}..{}", range.start(), range.end())))
        }
    }
}

fn named<T>(p: &Value, cmd: &str, key: &str, parse: impl Fn(&str) -> Option<T>) -> Result<Option<T>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_str().and_then(&parse).map(Some).ok_or_else(|| bad(cmd, format!("unknown `{key}`: {v}"))),
    }
}

fn switch(p: &Value, cmd: &str, key: &str) -> Result<Option<bool>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(bad(cmd, format!("`{key}` must be true or false"))),
    }
}

fn row_param<'a>(data: &'a mut Pattern, p: &Value, cmd: &str) -> Result<&'a mut Row> {
    let id = p.get("row").and_then(Value::as_u64).ok_or_else(|| bad(cmd, "`row` id required"))?;
    u32::try_from(id).ok().and_then(|id| data.row_mut(id)).ok_or_else(|| bad(cmd, format!("no row {id}")))
}

fn color_param(p: &Value, cmd: &str) -> Result<Option<[u8; 3]>> {
    match p.get("color") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => serde_json::from_value(v.clone()).map(Some).map_err(|_| bad(cmd, "`color` must be [r, g, b]")),
    }
}

fn target_param(p: &Value, cmd: &str) -> Result<Option<Target>> {
    if let Some(pitch) = whole(p, cmd, "pitch", 0..=127)? {
        return Ok(Some(Target::Note { pitch: pitch as u8 }));
    }
    match p.get("controller") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s == "pitch_bend" => Ok(Some(Target::PitchBend)),
        Some(Value::String(s)) if s == "pressure" => Ok(Some(Target::Pressure)),
        Some(v) => v
            .as_u64()
            .filter(|n| *n <= 127)
            .map(|n| Some(Target::Cc { number: n as u8 }))
            .ok_or_else(|| bad(cmd, "`controller` must be 0..127, \"pitch_bend\" or \"pressure\"")),
    }
}

fn color_for(i: usize) -> [u8; 3] {
    TRACK_COLORS.get(i % TRACK_COLORS.len()).copied().unwrap_or([128, 128, 128])
}

// ---- templates -----------------------------------------------------------------------------

/// The drum kit's rows: name and General MIDI note.
const KIT: [(&str, u8); 8] =
    [("Kick", 36), ("Snare", 38), ("Clap", 39), ("Closed Hat", 42), ("Open Hat", 46), ("Low Tom", 45), ("High Tom", 50), ("Shaker", 70)];

fn drum_rows() -> Vec<Row> {
    KIT.iter().enumerate().map(|(i, (name, pitch))| Row::new(i as u32, *name, color_for(i * 3), Target::Note { pitch: *pitch })).collect()
}

/// One row for each degree of an octave of the scale, highest first.
fn scale_rows(root: u8, scale: Scale) -> Vec<Row> {
    let mut pitches: Vec<u8> = scale.degrees().iter().map(|d| 60 + root % 12 + *d as u8).collect();
    pitches.push(72 + root % 12);
    pitches.reverse();
    pitches
        .iter()
        .enumerate()
        .map(|(i, p)| Row::new(i as u32, target_name(Target::Note { pitch: *p }), color_for(9 + i), Target::Note { pitch: *p }))
        .collect()
}

pub const STARTERS: [&str; 6] = ["Four on the Floor", "Broken Beat", "Offbeat Groove", "Half-Time Rolls", "Polymeter Percussion", "Rolling Bass"];

/// Light the steps of `row` that `marks` names: `x` a hit, `o` a soft one, `X` an accent, anything else a rest.
fn mark(p: &mut Pattern, row: usize, marks: &str) {
    let Some(r) = p.rows.get_mut(row) else { return };
    for (i, c) in marks.chars().enumerate() {
        let velocity = match c {
            'x' => 100,
            'X' => 120,
            'o' => 65,
            _ => continue,
        };
        r.edit_step(i as u16, |s| {
            s.on = true;
            s.velocity = velocity;
        });
    }
}

fn change_step(p: &mut Pattern, row: usize, step: u16, edit: impl FnOnce(&mut Step)) {
    if let Some(r) = p.rows.get_mut(row) {
        r.edit_step(step, edit);
    }
}

/// The starter patterns, written for this program.
fn starter(name: &str) -> Option<Pattern> {
    let mut p = Pattern { rows: drum_rows(), ..Pattern::default() };
    let marks: &[(usize, &str)] = match name {
        "Four on the Floor" => &[(0, "X...X...X...X..."), (2, "....x.......x..."), (3, "x.o.x.o.x.o.x.oo"), (4, "..x...x...x...x.")],
        "Broken Beat" => &[(0, "X.....x...X..x.."), (1, "....X..o.o..X..o"), (3, "x.x.x.x.x.x.x.x."), (4, "..........o.....")],
        "Offbeat Groove" => &[(0, "X...X...X...X..."), (2, "....x.......x..o"), (4, "..X...x...X...x."), (7, "oxoxoxoxoxoxoxox")],
        "Half-Time Rolls" => &[(0, "X......x..x....."), (1, "........X......."), (3, "x.x.x.x.x.x.x.x."), (5, "..............o.")],
        "Polymeter Percussion" => &[(0, "X...X...X...X..."), (5, "x...o......."), (6, "..x...o"), (7, "o.oxo.o")],
        "Rolling Bass" => return Some(rolling_bass()),
        _ => return None,
    };
    for (row, m) in marks {
        mark(&mut p, *row, m);
    }
    match name {
        "Broken Beat" => p.swing = 40,
        "Offbeat Groove" => p.swing = 18,
        "Half-Time Rolls" => {
            for (step, n) in [(6, 2), (10, 3), (14, 4)] {
                change_step(&mut p, 3, step, |s| {
                    s.on = true;
                    s.repeat = n;
                    s.velocity = 80;
                });
            }
        }
        "Polymeter Percussion" => {
            for (row, len) in [(5, 12), (6, 7), (7, 7)] {
                if let Some(r) = p.rows.get_mut(row) {
                    r.length = Some(len);
                }
            }
        }
        _ => {}
    }
    Some(p)
}

fn rolling_bass() -> Pattern {
    let target = Target::Note { pitch: 36 };
    let mut p = Pattern { scale: Scale::Minor, rows: vec![Row::new(0, "Bass", color_for(10), target)], swing: 12, ..Pattern::default() };
    // Step, degrees of C minor above the root, octave, gate, tie.
    let line = [
        (0, 0, 0, 80, false),
        (2, 0, 1, 45, false),
        (3, 0, 0, 90, false),
        (5, 2, 0, 60, false),
        (6, 0, 0, 100, false),
        (7, 4, 0, 90, true),
        (8, 0, 0, 80, false),
        (10, -1, 1, 45, false),
        (11, 0, 0, 90, false),
        (13, 3, 0, 60, false),
        (14, 4, 0, 100, false),
        (15, 6, 0, 80, true),
    ];
    for (step, note, octave, gate, tie) in line {
        change_step(&mut p, 0, step, |s| {
            s.on = true;
            s.note = note;
            s.octave = octave;
            s.gate = gate;
            s.tie = tie;
            s.velocity = if step % 4 == 0 { 115 } else { 90 };
        });
    }
    p
}

// ---- commands ------------------------------------------------------------------------------

pub(super) fn create(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "pattern.create";
    let track = track_param(e, CMD, p, "track")?.ok_or_else(|| bad(CMD, "`track` required"))?;
    if !e.session().track(track).is_some_and(|t| t.kind.is_midi()) {
        return Err(bad(CMD, "not a MIDI or instrument track"));
    }
    let bars = whole(p, CMD, "bars", 1..=256)?.unwrap_or(1);
    let template = match p.get("template") {
        None | Some(Value::Null) => "drums",
        Some(v) => {
            v.as_str().filter(|t| ["drums", "melodic", "empty"].contains(t)).ok_or_else(|| bad(CMD, "`template` must be drums, melodic or empty"))?
        }
    };
    let s = e.session();
    let at = match position_param(e, CMD, p, "at")? {
        Some(at) => at.max(0),
        None => {
            // The bar the insertion point is in.
            let bar = soundcraft_time::GridValue::Note { value: soundcraft_time::NoteValue::Bar, dotted: false, triplet: false };
            bar.line_at_or_before(s.edit.selection.start, s.sample_rate, &s.tempo, s.frame_rate)
        }
    };
    let tick = s.tempo.samples_to_ticks(at, s.sample_rate);
    let bar_ticks = s.tempo.meter_at_tick(tick).ticks_per_bar().max(1);
    let end = s.tempo.tick_to_samples(tick.saturating_add(bar_ticks.saturating_mul(bars)), s.sample_rate);
    let mut data = PatternClip::default();
    let steps = (bar_ticks / data.pattern.rate.ticks()).clamp(1, i64::from(MAX_STEPS));
    data.pattern.length = steps as u16;
    match template {
        "drums" => data.pattern.rows = drum_rows(),
        "melodic" => {
            data.pattern.scale = Scale::Minor;
            data.pattern.rows = scale_rows(0, Scale::Minor);
        }
        _ => {}
    }
    let name = str_param(p, "name").map_or_else(|| s.track(track).map(|t| t.name.clone()).unwrap_or_default(), str::to_owned);
    let s = e.session_mut();
    let id = s.new_clip_id();
    let mut clip = Clip::midi(id, name, at, end.saturating_sub(at).max(1), Sequence::default());
    data.write(&mut clip);
    crate::edit::place_clip(s, track, clip);
    pattern::apply(s, id, &data);
    Ok(json!({"clip": id, "start": at, "end": end}))
}

/// What automation rows do in a cell of the Clip Grid.
pub const IN_CELL: &str = "Automation rows don't play in a Clip Grid cell. Copy the cell to the tracks to hear this row";

pub fn in_cell(e: &Engine, clip: ClipId) -> bool {
    crate::grid::cell(e.session(), clip).is_some()
}

fn get(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "pattern.get";
    let id = clip_id(p, CMD)?;
    let (data, ticks) = read(e, CMD, id)?;
    let mut v = serde_json::to_value(&data.pattern).map_err(|err| bad(CMD, err.to_string()))?;
    if let Some(m) = v.as_object_mut() {
        m.insert("clip".into(), json!(id));
        m.insert("ticks".into(), json!(ticks));
        m.insert("offset".into(), json!(data.offset));
        m.insert("detached".into(), json!(data.detached));
        if data.pattern.rows.iter().any(|r| r.target == Target::Automation) && in_cell(e, id) {
            m.insert("warning".into(), json!(IN_CELL));
        }
    }
    Ok(v)
}

fn set(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "pattern.set";
    let length = whole(p, CMD, "length", 1..=i64::from(MAX_STEPS))?;
    let rate = named(p, CMD, "rate", Rate::parse)?;
    let swing = whole(p, CMD, "swing", 0..=100)?;
    let root = whole(p, CMD, "root", 0..=11)?;
    let scale = named(p, CMD, "scale", Scale::parse)?;
    let mode = named(p, CMD, "mode", Mode::parse)?;
    let change = move |d: &mut PatternClip| {
        let q = &mut d.pattern;
        q.length = length.map_or(q.length, |v| v as u16);
        q.rate = rate.unwrap_or(q.rate);
        q.swing = swing.map_or(q.swing, |v| v as u8);
        q.root = root.map_or(q.root, |v| v as u8);
        q.scale = scale.unwrap_or(q.scale);
        q.mode = mode.unwrap_or(q.mode);
    };
    if switch(p, CMD, "attached")? == Some(true) {
        let id = clip_id(p, CMD)?;
        let (mut data, _) = read(e, CMD, id)?;
        data.detached = false;
        change(&mut data);
        pattern::apply(e.session_mut(), id, &data);
        return Ok(json!({}));
    }
    edit(e, CMD, p, |_, d| {
        change(d);
        Ok(json!({}))
    })
}

/// The step fields of one object of `pattern.set_steps`.
fn step_changes(o: &Map<String, Value>, cmd: &str) -> Result<Vec<(Param, i32)>> {
    let mut out = Vec::new();
    for (key, v) in o {
        if key == "row" || key == "step" {
            continue;
        }
        let param = Param::parse(key).ok_or_else(|| bad(cmd, format!("unknown step field `{key}`")))?;
        out.push((param, value_of(v, param, cmd)?));
    }
    Ok(out)
}

fn value_of(v: &Value, param: Param, cmd: &str) -> Result<i32> {
    let (lo, hi) = param.range();
    let n = v.as_i64().or_else(|| v.as_bool().filter(|_| param.is_switch()).map(i64::from));
    n.filter(|n| (i64::from(lo)..=i64::from(hi)).contains(n))
        .map(|n| n as i32)
        .ok_or_else(|| bad(cmd, format!("`{}` must be {lo}..{hi}", param.id())))
}

fn step_index(v: Option<&Value>, cmd: &str) -> Result<u16> {
    v.and_then(Value::as_u64)
        .and_then(|i| u16::try_from(i).ok())
        .filter(|i| *i < MAX_STEPS)
        .ok_or_else(|| bad(cmd, format!("`step` must be 0..{}", MAX_STEPS - 1)))
}

fn set_steps(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "pattern.set_steps";
    let list = p.get("steps").and_then(Value::as_array).ok_or_else(|| bad(CMD, "`steps` (a list) required"))?;
    if list.len() > MAX_ROWS * usize::from(MAX_STEPS) {
        return Err(bad(CMD, "too many steps in one call"));
    }
    edit(e, CMD, p, |_, d| {
        let (mut changed, mut off) = (0, 0);
        for item in list {
            let o = item.as_object().ok_or_else(|| bad(CMD, "each of `steps` must be an object"))?;
            let i = step_index(o.get("step"), CMD)?;
            let changes = step_changes(o, CMD)?;
            let row = row_param(&mut d.pattern, item, CMD)?;
            let was = row.step(i);
            row.edit_step(i, |s| changes.iter().for_each(|(p, v)| s.put(*p, *v)));
            changed += usize::from(row.step(i) != was);
            off += usize::from(!row.step(i).on);
        }
        Ok(json!({"changed": changed, "off": off}))
    })
}

fn set_step_value(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "pattern.set_step_value";
    let i = step_index(p.get("step"), CMD)?;
    let param = named(p, CMD, "param", Param::parse)?.ok_or_else(|| bad(CMD, "`param` required"))?;
    let value = value_of(p.get("value").unwrap_or(&Value::Null), param, CMD)?;
    edit(e, CMD, p, |_, d| {
        let row = row_param(&mut d.pattern, p, CMD)?;
        let was = row.step(i);
        row.edit_step(i, |s| s.put(param, value));
        Ok(json!({"changed": row.step(i) != was, "value": row.step(i).get(param)}))
    })
}

fn row_add(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "pattern.row_add";
    if let Some(lane) = rows::lane_param(e, p, CMD, None)? {
        return rows::add_lane(e, p, CMD, lane);
    }
    let target = target_param(p, CMD)?;
    let learned: Vec<Target> = match p.get("from_clip").and_then(Value::as_u64) {
        Some(from) => {
            let clip = e.session().all_clips().find(|c| c.id == ClipId(from)).ok_or_else(|| bad(CMD, "no such clip"))?;
            let ClipContent::Midi { sequence } = &clip.content else { return Err(bad(CMD, "not a MIDI clip")) };
            let mut pitches: Vec<u8> = sequence.notes.iter().map(|n| n.pitch).collect();
            pitches.sort_unstable_by(|a, b| b.cmp(a));
            pitches.dedup();
            pitches.into_iter().map(|pitch| Target::Note { pitch }).collect()
        }
        None => Vec::new(),
    };
    let color = color_param(p, CMD)?;
    let channel = whole(p, CMD, "channel", 0..=15)?;
    let index = whole(p, CMD, "index", 0..=MAX_ROWS as i64)?;
    let name = str_param(p, "name").map(|n| n.chars().take(64).collect::<String>());
    edit(e, CMD, p, |_, d| {
        let pat = &mut d.pattern;
        let mut wanted: Vec<Target> = if p.get("from_clip").is_some() {
            // Pitches that have a row already need no second one.
            learned.iter().copied().filter(|t| pat.rows.iter().all(|r| r.target != *t)).collect()
        } else {
            let next = pat.rows.iter().filter_map(|r| match r.target {
                Target::Note { pitch } => Some(pitch),
                _ => None,
            });
            vec![target.unwrap_or(Target::Note { pitch: next.max().map_or(60, |m| m.saturating_add(1).min(127)) })]
        };
        wanted.truncate(MAX_ROWS.saturating_sub(pat.rows.len()));
        if wanted.is_empty() {
            return Err(bad(CMD, if pat.rows.len() >= MAX_ROWS { "the pattern has no room for more rows" } else { "no new pitches there" }));
        }
        let mut ids = Vec::new();
        for (n, t) in wanted.into_iter().enumerate() {
            let id = pat.next_row_id();
            let title = name.clone().filter(|n| !n.is_empty()).unwrap_or_else(|| target_name(t));
            let mut row = Row::new(id, title, color.unwrap_or_else(|| color_for(id as usize * 3 + 1)), t);
            row.channel = channel.map_or(0, |c| c as u8);
            let at = index.map_or(pat.rows.len(), |i| (i as usize + n).min(pat.rows.len()));
            pat.rows.insert(at, row);
            ids.push(id);
        }
        Ok(json!({"rows": ids}))
    })
}

fn row_remove(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "pattern.row_remove";
    edit(e, CMD, p, |_, d| {
        let id = row_param(&mut d.pattern, p, CMD)?.id;
        d.pattern.rows.retain(|r| r.id != id);
        Ok(json!({}))
    })
}

fn row_move(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "pattern.row_move";
    let to = whole(p, CMD, "to", 0..=MAX_ROWS as i64)?.ok_or_else(|| bad(CMD, "`to` required"))?;
    edit(e, CMD, p, |_, d| {
        let id = row_param(&mut d.pattern, p, CMD)?.id;
        let rows = &mut d.pattern.rows;
        if let Some(from) = rows.iter().position(|r| r.id == id) {
            let row = rows.remove(from);
            rows.insert((to as usize).min(rows.len()), row);
        }
        Ok(json!({}))
    })
}

fn row_set(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "pattern.row_set";
    let name = str_param(p, "name").map(|n| n.chars().take(64).collect::<String>());
    let color = color_param(p, CMD)?;
    let mute = switch(p, CMD, "mute")?;
    let solo = switch(p, CMD, "solo")?;
    // Outer `None`: not given. Inner `None`: given as null, so the pattern's own.
    let given = |key: &str| p.get(key).is_some();
    let length = whole(p, CMD, "length", 1..=i64::from(MAX_STEPS))?;
    let rate = named(p, CMD, "rate", Rate::parse)?;
    let mode = named(p, CMD, "mode", Mode::parse)?;
    let seed = p.get("seed").and_then(Value::as_u64);
    let octave = whole(p, CMD, "octave", -4..=4)?;
    let transpose = whole(p, CMD, "transpose", -48..=48)?;
    let channel = whole(p, CMD, "channel", 0..=15)?;
    let target = target_param(p, CMD)?;
    let old = read(e, CMD, clip_id(p, CMD)?)?.0.pattern.rows.into_iter().find(|r| p["row"] == r.id).and_then(|r| r.lane);
    let lane = rows::lane_param(e, p, CMD, old.as_ref())?;
    edit(e, CMD, p, |_, d| {
        if let Some(lane) = &lane {
            let row = row_param(&mut d.pattern, p, CMD)?.id;
            rows::check_free(&d.pattern, Some(row), lane, CMD)?;
        }
        let r = row_param(&mut d.pattern, p, CMD)?;
        if let Some(n) = name.filter(|n| !n.is_empty()) {
            r.name = n;
        }
        r.color = color.unwrap_or(r.color);
        r.mute = mute.unwrap_or(r.mute);
        r.solo = solo.unwrap_or(r.solo);
        if given("length") {
            r.length = length.map(|v| v as u16);
        }
        if given("rate") {
            r.rate = rate;
        }
        if given("mode") {
            r.mode = mode;
        }
        r.seed = seed.unwrap_or(r.seed);
        r.octave = octave.map_or(r.octave, |v| v as i8);
        r.transpose = transpose.map_or(r.transpose, |v| v as i8);
        r.channel = channel.map_or(r.channel, |v| v as u8);
        if let Some(t) = target {
            (r.target, r.lane) = (t, None);
        } else if let Some(lane) = lane {
            (r.target, r.lane) = (Target::Automation, Some(lane));
        }
        Ok(json!({}))
    })
}

fn randomize_row(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "pattern.randomize_row";
    let param = named(p, CMD, "param", Param::parse)?.unwrap_or(Param::On);
    let density = whole(p, CMD, "density", 0..=100)?.unwrap_or(35) as u64;
    let seed = p.get("seed").and_then(Value::as_u64);
    edit(e, CMD, p, |_, d| {
        let id = row_param(&mut d.pattern, p, CMD)?.id;
        let len = d.pattern.row(id).map_or(0, |r| d.pattern.row_length(r));
        let row = row_param(&mut d.pattern, p, CMD)?;
        // Without a seed each call takes the next one, so it differs and can still be repeated.
        let seed = seed.unwrap_or_else(|| row.seed.wrapping_add(1));
        row.seed = seed;
        let mut rng = XorShift::new(seed.wrapping_mul(0x9E37_79B9).wrapping_add(param as u64 + 1));
        let (lo, hi) = param.range();
        let (lo, hi) = match param {
            // Values that sound like variation rather than noise.
            Param::Velocity => (50, 127),
            Param::Gate => (25, 120),
            Param::Note => (-4, 7),
            Param::Octave => (-1, 1),
            Param::Repeat => (1, 3),
            Param::Chance => (40, 100),
            Param::StartOffset => (-12, 12),
            _ => (lo, hi),
        };
        for i in 0..len {
            let r = rng.next_u64();
            let v = if param.is_switch() { i32::from(r % 100 < density) } else { lo + (r % (hi - lo + 1) as u64) as i32 };
            row.edit_step(i, |s| s.put(param, v));
        }
        Ok(json!({"seed": seed}))
    })
}

fn clear_row(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "pattern.clear_row";
    edit(e, CMD, p, |_, d| {
        row_param(&mut d.pattern, p, CMD)?.steps.clear();
        Ok(json!({}))
    })
}

fn rotate_row(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "pattern.rotate_row";
    let by = whole(p, CMD, "by", -1024..=1024)?.unwrap_or(1);
    edit(e, CMD, p, |_, d| {
        let id = row_param(&mut d.pattern, p, CMD)?.id;
        let len = i64::from(d.pattern.row(id).map_or(1, |r| d.pattern.row_length(r)));
        let row = row_param(&mut d.pattern, p, CMD)?;
        row.steps = std::mem::take(&mut row.steps)
            .into_iter()
            .map(|(i, s)| if i64::from(i) < len { ((i64::from(i) + by).rem_euclid(len) as u16, s) } else { (i, s) })
            .collect();
        Ok(json!({}))
    })
}

// ---- files ---------------------------------------------------------------------------------

fn folder(e: &Engine, cmd: &str) -> Result<PathBuf> {
    e.settings_dir.as_ref().map(|d| d.join(TEMPLATE_FOLDER)).ok_or_else(|| bad(cmd, "this program has no settings folder to keep patterns in"))
}

fn template_name<'a>(p: &'a Value, cmd: &str) -> Result<&'a str> {
    let name = str_param(p, "name").map(str::trim).unwrap_or_default();
    let fine = !name.is_empty()
        && name.chars().count() <= 64
        && !name.starts_with('.')
        && !name.chars().any(|c| c.is_control() || "/\\:*?\"<>|".contains(c))
        && !file_access::names_no_file(name.as_ref());
    if fine { Ok(name) } else { Err(bad(cmd, "`name` must be 1 to 64 characters that a file name can hold")) }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Template {
    version: u32,
    pattern: Pattern,
}

fn save(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "pattern.save";
    let name = template_name(p, CMD)?;
    if starter(name).is_some() {
        return Err(bad(CMD, "a starter pattern has that name"));
    }
    let (data, _) = read(e, CMD, clip_id(p, CMD)?)?;
    let dir = folder(e, CMD)?;
    io::make_dir(&dir)?;
    let bytes = serde_json::to_vec_pretty(&Template { version: 1, pattern: data.pattern }).map_err(|err| bad(CMD, err.to_string()))?;
    let file = dir.join(format!("{name}.json"));
    io::write_file_replacing(&file.to_string_lossy(), &bytes)?;
    Ok(json!({"name": name}))
}

fn user_template(e: &Engine, cmd: &str, name: &str) -> Result<Pattern> {
    let file = folder(e, cmd)?.join(format!("{name}.json"));
    if !io::file_found(&file) {
        return Err(bad(cmd, format!("no pattern named `{name}`")));
    }
    let bytes = io::read_file_capped(&file, MAX_TEMPLATE_BYTES)?;
    if bytes.len() as u64 > MAX_TEMPLATE_BYTES {
        return Err(bad(cmd, "that pattern file is too large"));
    }
    let mut t: Template = serde_json::from_slice(&bytes).map_err(|err| bad(cmd, format!("`{name}` isn't a pattern: {err}")))?;
    t.pattern.sanitize();
    Ok(t.pattern)
}

fn load(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "pattern.load";
    let name = template_name(p, CMD)?;
    let loaded = match starter(name) {
        Some(found) => found,
        None => user_template(e, CMD, name)?,
    };
    edit(e, CMD, p, |_, d| {
        d.pattern = loaded;
        Ok(json!({"name": name}))
    })
}

fn list(e: &mut Engine, _: &Value) -> Result<Value> {
    let mut out: Vec<Value> = STARTERS.iter().map(|n| json!({"name": n, "source": "starter"})).collect();
    // A folder that isn't there yet, or may not be read, holds no patterns of the user's.
    let dir = e.settings_dir.as_ref().map(|d| d.join(TEMPLATE_FOLDER));
    let mut names: Vec<String> = dir
        .and_then(|d| io::folder_files(&d).ok())
        .into_iter()
        .flatten()
        .filter_map(|f| f.file_name()?.to_str()?.strip_suffix(".json").map(str::to_string))
        .take(1000)
        .collect();
    names.sort();
    out.extend(names.iter().map(|n| json!({"name": n, "source": "user"})));
    Ok(json!({"patterns": out}))
}

fn from_midi(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "pattern.from_midi";
    let id = clip_id(p, CMD)?;
    let rate = named(p, CMD, "rate", Rate::parse)?.unwrap_or_default();
    let s = e.session();
    let clip = s.all_clips().find(|c| c.id == id).ok_or_else(|| bad(CMD, "no such clip"))?;
    let ClipContent::Midi { sequence } = &clip.content else { return Err(bad(CMD, "not a MIDI clip")) };
    if PatternClip::read(clip).is_some_and(|d| !d.detached) {
        return Err(bad(CMD, "that region is a pattern already"));
    }
    let span = clip_ticks(s, clip).1;
    let found = from_sequence(sequence, span, rate, &TRACK_COLORS).map_err(|m| bad(CMD, m))?;
    let was: Vec<(i64, i64, u8, u8)> =
        sequence.notes.iter().filter(|n| !soundcraft_midi::is_muted(n)).map(|n| (n.start, n.length, n.pitch, n.velocity)).collect();
    let mut data = PatternClip { pattern: found, offset: 0, detached: false };
    // The notes say nothing about automation: those rows of the pattern stay.
    if let Some(old) = PatternClip::read(clip) {
        rows::keep_lanes(&mut data.pattern, old.pattern);
    }
    let mut now = data.pattern.generate(0, span).notes.iter().map(|n| (n.start, n.length, n.pitch, n.velocity)).collect::<Vec<_>>();
    let mut was_sorted = was;
    now.sort_unstable();
    was_sorted.sort_unstable();
    let moved = now != was_sorted;
    let (rows, steps) = (data.pattern.rows.len(), data.pattern.length);
    pattern::apply(e.session_mut(), id, &data);
    if moved {
        e.message("Some notes moved to fit the pattern's steps. Undo brings them back.");
    }
    Ok(json!({"rows": rows, "steps": steps, "moved": moved}))
}

fn to_midi(e: &mut Engine, p: &Value) -> Result<Value> {
    const CMD: &str = "pattern.to_midi";
    let id = clip_id(p, CMD)?;
    read(e, CMD, id)?;
    if let Some(clip) = pattern::clip_mut(e.session_mut(), id) {
        clip.extensions.remove(pattern::KEY);
    }
    Ok(json!({}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use soundcraft_model::{ChannelFormat, Session, TrackKind};

    fn engine() -> (Engine, u64) {
        let mut s = Session::default();
        let track = s.add_track(TrackKind::Instrument, ChannelFormat::Stereo, None);
        (Engine::new(s), track.0)
    }

    fn run(e: &mut Engine, id: &str, p: Value) -> Value {
        e.execute(id, &p).unwrap_or_else(|err| panic!("{id}: {err}"))
    }

    fn make(e: &mut Engine, track: u64, bars: u64) -> u64 {
        run(e, "pattern.create", json!({"track": track, "bars": bars, "at": 0}))["clip"].as_u64().unwrap()
    }

    fn starts(e: &Engine, clip: u64) -> Vec<(i64, u8)> {
        let c = e.session().all_clips().find(|c| c.id.0 == clip).unwrap();
        let ClipContent::Midi { sequence } = &c.content else { panic!("not MIDI") };
        sequence.notes.iter().map(|n| (n.start, n.pitch)).collect()
    }

    fn light(e: &mut Engine, clip: u64, row: u32, steps: &[u16]) {
        let list: Vec<Value> = steps.iter().map(|s| json!({"row": row, "step": s, "on": true})).collect();
        run(e, "pattern.set_steps", json!({"clip": clip, "steps": list}));
    }

    #[test]
    fn notes_follow_the_steps_in_one_undo_step_and_fill_the_region() {
        let (mut e, track) = engine();
        let clip = make(&mut e, track, 2);
        light(&mut e, clip, 0, &[0, 4]);
        let bar = 3840;
        assert_eq!(starts(&e, clip), [(0, 36), (960, 36), (bar, 36), (bar + 960, 36)]);
        assert!(e.undo());
        assert_eq!(starts(&e, clip), []);
        assert!(e.redo());
        assert_eq!(starts(&e, clip).len(), 4);
    }

    #[test]
    fn trimming_splitting_and_lengthening_keep_each_part_playing_what_it_played() {
        let (mut e, track) = engine();
        let clip = make(&mut e, track, 2);
        light(&mut e, clip, 0, &[0]);
        light(&mut e, clip, 1, &[4]);
        let whole = starts(&e, clip);
        let beat = e.session().tempo.tick_to_samples(960, e.session().sample_rate);
        let c = e.session().all_clips().next().unwrap().clone();
        // Split after one beat: the right half starts on the snare, four steps into the pattern.
        run(&mut e, "edit.separate", json!({"tracks": [track], "at": beat}));
        let right = e.session().all_clips().find(|c| c.start == beat).unwrap().id.0;
        let shifted: Vec<(i64, u8)> = whole.iter().filter(|(t, _)| *t >= 960).map(|(t, p)| (t - 960, *p)).collect();
        assert_eq!(starts(&e, right), shifted);
        // Editing the right half's pattern keeps it where it is in the pattern.
        light(&mut e, right, 2, &[4]);
        assert!(starts(&e, right).contains(&(0, 39)));
        assert!(e.undo());
        assert!(e.undo());
        assert_eq!(starts(&e, clip), whole);
        run(&mut e, "edit.select", json!({"tracks": [track], "start": 0, "end": c.end() * 2}));
        run(&mut e, "edit.trim_clip", json!({"clip": clip, "end": c.end() * 2}));
        assert_eq!(starts(&e, clip).len(), whole.len() * 2, "the pattern repeats into the new length");
    }

    #[test]
    fn hand_edited_notes_detach_the_pattern_and_are_not_overwritten() {
        let (mut e, track) = engine();
        let clip = make(&mut e, track, 1);
        light(&mut e, clip, 0, &[0]);
        run(&mut e, "midi.note_add", json!({"clip": clip, "pitch": 70, "start_ticks": 100}));
        assert_eq!(run(&mut e, "pattern.get", json!({"clip": clip}))["detached"], true);
        assert!(e.messages_since(0).iter().any(|m| m == pattern::DETACHED_MESSAGE));
        assert!(e.execute("pattern.set_steps", &json!({"clip": clip, "steps": [{"row": 0, "step": 1, "on": true}]})).is_err());
        assert_eq!(starts(&e, clip), [(0, 36), (100, 70)]);
        // One undo takes back the edit and the detachment together.
        assert!(e.undo());
        assert_eq!(run(&mut e, "pattern.get", json!({"clip": clip}))["detached"], false);
        assert_eq!(starts(&e, clip), [(0, 36)]);
    }

    #[test]
    fn playback_modes_chance_and_row_lengths_are_repeatable() {
        let (mut e, track) = engine();
        let clip = make(&mut e, track, 4);
        light(&mut e, clip, 0, &[0, 1]);
        run(&mut e, "pattern.row_set", json!({"clip": clip, "row": 0, "length": 3, "mode": "backward"}));
        // Backward over three steps: rest, hit, hit.
        assert_eq!(starts(&e, clip).iter().take(4).map(|n| n.0).collect::<Vec<_>>(), [240, 480, 960, 1200]);
        run(&mut e, "pattern.row_set", json!({"clip": clip, "row": 0, "length": null, "mode": "random"}));
        run(&mut e, "pattern.set_step_value", json!({"clip": clip, "row": 0, "step": 0, "param": "chance", "value": 50}));
        let first = starts(&e, clip);
        run(&mut e, "pattern.set", json!({"clip": clip, "swing": 1}));
        run(&mut e, "pattern.set", json!({"clip": clip, "swing": 0}));
        assert_eq!(starts(&e, clip), first);
    }

    #[test]
    fn a_region_of_notes_becomes_a_pattern_that_plays_the_same() {
        let (mut e, track) = engine();
        let clip = run(&mut e, "midi.new_clip", json!({"track": track, "start": 0, "end": 96_000}))["clip"].as_u64().unwrap();
        for (pitch, at) in [(36, 0), (42, 480), (36, 960)] {
            run(&mut e, "midi.note_add", json!({"clip": clip, "pitch": pitch, "start_ticks": at, "length_ticks": 120}));
        }
        let was = starts(&e, clip);
        let reply = run(&mut e, "pattern.from_midi", json!({"clip": clip}));
        assert_eq!((reply["rows"].as_u64(), reply["moved"].as_bool()), (Some(2), Some(false)));
        assert_eq!(starts(&e, clip), was);
    }

    #[test]
    fn templates_are_kept_in_the_settings_folder() {
        let dir = std::env::temp_dir().join(format!("sc-pattern-templates-{}", std::process::id()));
        let (mut e, track) = engine();
        e.set_settings_dir(&dir);
        let clip = make(&mut e, track, 1);
        for starter_name in STARTERS {
            run(&mut e, "pattern.load", json!({"clip": clip, "name": starter_name}));
            assert!(!starts(&e, clip).is_empty(), "{starter_name}");
        }
        let kept = starts(&e, clip);
        run(&mut e, "pattern.save", json!({"clip": clip, "name": "Mine"}));
        run(&mut e, "pattern.load", json!({"clip": clip, "name": "Four on the Floor"}));
        run(&mut e, "pattern.load", json!({"clip": clip, "name": "Mine"}));
        assert_eq!(starts(&e, clip), kept);
        assert!(e.execute("pattern.save", &json!({"clip": clip, "name": "../out"})).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }
}
