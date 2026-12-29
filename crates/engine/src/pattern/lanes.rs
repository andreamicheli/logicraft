//! Automation rows: rows whose steps are values of one of the track's automation lanes.
//!
//! They make no MIDI. After every edit [`follow`] writes the lanes of the regions that changed, inside those regions,
//! as ordinary breakpoints in the same undo step: playback and older builds only ever see automation. Outside the
//! region the lane keeps its curve.

use super::{Pattern, PatternClip, Row, Target, Walk, clip_ticks};
use serde::{Deserialize, Serialize};
use soundcraft_dsp::Taper;
use soundcraft_model::{AutoParam, AutomationLane, AutomationPoint, ClipId, Session, Track, TrackId, TrackPlugins, parse_auto_param};
use std::collections::BTreeSet;
use std::sync::Arc;

/// Positions looked back over for the value a region starts with.
const LOOK_BACK: i64 = 1024;

/// What an automation row writes: the lane, and the values its steps span.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Lane {
    /// The lane's id, as the `automation.*` commands take it.
    pub param: String,
    /// The value of a step at 0.
    pub low: f32,
    /// The value of a step at 127.
    pub high: f32,
    /// Steps are spread over the range by ratio, as a frequency is.
    #[serde(default, skip_serializing_if = "super::is_false")]
    pub log: bool,
}

impl Lane {
    /// The lane `param` of `track`, over the range its control has.
    pub fn new(track: &Track, param: &AutoParam) -> Self {
        let id = crate::arrange::param_id(param);
        let (low, high, _) = param.range();
        match param {
            // Down to silence as steps would mostly be inaudible differences.
            AutoParam::Volume | AutoParam::SendLevel(_) => Self { param: id, low: -48.0, high: 0.0, log: false },
            AutoParam::Plugin { slot, param } => {
                match track.plugin_at(*slot).and_then(|i| crate::cmd::clap::plugin_info(&i.plugin)).and_then(|i| i.param(param)) {
                    Some(p) => Self { param: id, low: p.min, high: p.max, log: p.taper == Taper::Log && p.min > 0.0 },
                    None => Self { param: id, low: 0.0, high: 1.0, log: false },
                }
            }
            _ => Self { param: id, low, high, log: false },
        }
    }

    pub fn auto(&self) -> Option<AutoParam> {
        parse_auto_param(&self.param)
    }

    /// The automation value of a step's `velocity`; 64 is the middle of the range.
    pub fn value(&self, velocity: u8) -> f32 {
        let v = f32::from(velocity.min(127));
        let k = if v <= 64.0 { v / 128.0 } else { 0.5 + (v - 64.0) / 126.0 };
        if self.log && self.low > 0.0 && self.high > 0.0 {
            return self.low * (self.high / self.low).powf(k);
        }
        self.low + (self.high - self.low) * k
    }

    pub(super) fn is_sound(&self) -> bool {
        self.low.is_finite() && self.high.is_finite() && self.auto().is_some()
    }
}

/// Whether `track` has what `param` controls. A plugin that isn't installed here is given the benefit of the doubt.
pub fn has_param(track: &Track, param: &AutoParam) -> bool {
    match param {
        AutoParam::Plugin { slot, param } => {
            track.plugin_at(*slot).is_some_and(|i| crate::cmd::clap::plugin_info(&i.plugin).is_none_or(|info| info.param(param).is_some()))
        }
        AutoParam::SendLevel(i) | AutoParam::SendPan(i) | AutoParam::SendMute(i) => {
            track.mixer.sends.get(usize::from(*i)).is_some_and(Option::is_some)
        }
        AutoParam::Pan(i) => track.mixer.pan.len() > usize::from(*i),
        AutoParam::Volume | AutoParam::Mute => true,
    }
}

/// One step's value: where it starts, in ticks from the region's start, and whether the lane glides to it.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Hold {
    tick: i64,
    velocity: u8,
    glide: bool,
}

impl Pattern {
    /// The values an automation row holds over `[offset, offset + span)`. The first is at 0 when the row had one before.
    fn holds(&self, r: &Row, offset: i64, span: i64) -> Vec<Hold> {
        let len = self.row_rate(r).ticks();
        let mut walk = Walk::new(self, r);
        let mut out: Vec<Hold> = Vec::new();
        for k in self.positions(r, offset, span) {
            let Some((_, s)) = walk.lit(k) else { continue };
            let tick = self.start_of(r, &s, k) - offset;
            let hold = Hold { tick, velocity: s.velocity, glide: s.tie };
            if tick >= span || out.len() >= super::MAX_EVENTS {
                break;
            }
            match out.last_mut() {
                // A step moved to where the one before it starts.
                Some(last) if last.tick >= tick.max(0) => *last = Hold { tick: last.tick, ..hold },
                _ => out.push(Hold { tick: tick.max(0), ..hold }),
            }
        }
        if out.first().is_none_or(|h| h.tick > 0) {
            let first = offset.div_euclid(len) - 1;
            let before = (0..first).rev().take(LOOK_BACK as usize).find_map(|k| walk.lit(k));
            if let Some((_, s)) = before {
                out.insert(0, Hold { tick: 0, velocity: s.velocity, glide: false });
            }
        }
        out
    }
}

/// What one row writes into one lane.
#[derive(Debug, Clone, PartialEq)]
struct Write {
    clip: ClipId,
    track: TrackId,
    param: AutoParam,
    start: i64,
    end: i64,
    /// Sample, value, and whether the lane glides there from the value before.
    points: Vec<(i64, f32, bool)>,
}

/// Everything the automation rows of the session's audible pattern regions write.
fn writes(s: &Session) -> Vec<Write> {
    let mut out = Vec::new();
    for track in &s.tracks {
        for clip in track.clips().iter().filter(|c| !c.muted) {
            let Some(data) = PatternClip::read(clip).filter(|d| !d.detached) else { continue };
            let (start_tick, span) = clip_ticks(s, clip);
            let mut taken = BTreeSet::new();
            for r in data.pattern.rows.iter().filter(|r| data.pattern.audible(r)) {
                let Some((lane, param)) = r.lane.as_ref().filter(|_| r.target == Target::Automation).and_then(|l| Some((l, l.auto()?))) else {
                    continue;
                };
                if !has_param(track, &param) || !taken.insert(param.clone()) {
                    continue;
                }
                let at = |tick: i64| {
                    let at = if tick == 0 { clip.start } else { s.tempo.tick_to_samples(start_tick.saturating_add(tick), s.sample_rate) };
                    at.clamp(clip.start, clip.end().saturating_sub(1))
                };
                let holds = data.pattern.holds(r, data.offset, span);
                let points: Vec<_> = holds.iter().map(|h| (at(h.tick), lane.value(h.velocity), h.glide)).collect();
                if !points.is_empty() {
                    out.push(Write { clip: clip.id, track: track.id, param, start: clip.start, end: clip.end(), points });
                }
            }
        }
    }
    out
}

/// Whether everything `lane` holds where `w` wrote is what it wrote, or lies where `new` is about to be written, so that
/// taking it away takes nothing of anyone else's. Edits that lift the curve along with the region leave points at its
/// edges.
fn ours(lane: &AutomationLane, w: &Write, new: &[&Write]) -> bool {
    let first = w.points.first().map_or(w.end, |p| p.0);
    let made = breakpoints(w, Beside::Region(0.0), Beside::Region(0.0));
    let known = |p: &AutomationPoint| {
        [w.start, first - 1, w.end - 1].contains(&p.at)
            || made.binary_search_by(|m| m.at.cmp(&p.at)).ok().and_then(|i| made.get(i)).is_some_and(|m| m.value == p.value)
            || new.iter().any(|n| (n.start - 1..=n.end).contains(&p.at))
    };
    lane.points.iter().filter(|p| (w.start..w.end).contains(&p.at)).all(known)
}

/// Whether the automation `w` wrote goes away with what the edit did: the pattern is still there and writes something
/// else, or its region is gone. Notes turned free of their pattern, or merged into another region, keep it.
fn goes(after: &Session, w: &Write) -> bool {
    match after.all_clips().find(|c| c.id == w.clip) {
        Some(clip) => clip.muted || PatternClip::read(clip).is_some_and(|d| !d.detached),
        None => {
            let covered = |t: &Track| t.clips().iter().any(|c| c.start < w.end && w.start < c.end());
            !after.track(w.track).is_some_and(covered)
        }
    }
}

/// What stands beside a region in its lane.
#[derive(Clone, Copy)]
enum Beside {
    /// The curve, at this value.
    Curve(f32),
    /// Another pattern region that touches this one, whose value there is this.
    Region(f32),
}

/// The breakpoints of `w`, with a step of the lane at each value and the curve around the region left as it is.
fn breakpoints(w: &Write, before: Beside, after: Beside) -> Vec<AutomationPoint> {
    let mut out: Vec<AutomationPoint> = Vec::with_capacity(w.points.len() * 2 + 3);
    let mut push = |at: i64, value: f32| {
        if out.last().is_none_or(|p| p.at < at) {
            out.push(AutomationPoint { at, value });
        }
    };
    let mut last = match before {
        Beside::Curve(v) => {
            if w.start > 0 {
                push(w.start - 1, v);
            }
            v
        }
        Beside::Region(v) => v,
    };
    if w.points.first().is_none_or(|p| p.0 > w.start) {
        push(w.start, last);
    }
    for (at, v, glide) in &w.points {
        if last != *v && !glide {
            push(at - 1, last);
        }
        push(*at, *v);
        last = *v;
    }
    push(w.end - 1, last);
    if let Beside::Curve(v) = after {
        push(w.end, v);
    }
    out
}

/// `moved` are those of `new` whose region came from elsewhere, perhaps with its stretch of the lane.
fn write_lane(track: &mut Track, param: &AutoParam, gone: &[&Write], new: &[&Write], moved: &[&Write]) {
    let default = crate::cmd::current_value(track, param);
    let lane = track.lane_mut(param);
    for w in gone {
        lane.clear_range(w.start.saturating_sub(1), w.end.saturating_add(1));
    }
    for w in moved {
        lane.clear_range(w.start, w.end);
    }
    // What is around each region, before any of them is written. Regions that touch have no curve between them.
    let ending = |at: i64| new.iter().find(|o| o.end == at).and_then(|o| o.points.last()).map(|p| Beside::Region(p.1));
    let starting = |at: i64| new.iter().find(|o| o.start == at).and_then(|o| o.points.first()).map(|p| Beside::Region(p.1));
    let written: Vec<AutomationPoint> = new
        .iter()
        .flat_map(|w| {
            let before = ending(w.start).unwrap_or_else(|| Beside::Curve(lane.value_at(w.start.saturating_sub(1), default)));
            let after = starting(w.end).unwrap_or_else(|| Beside::Curve(lane.value_at(w.end, default)));
            breakpoints(w, before, after)
        })
        .collect();
    for w in new {
        lane.clear_range(w.start.saturating_sub(1), w.end.saturating_add(1));
    }
    lane.points.extend(written);
    lane.points.sort_by_key(|p| p.at);
    lane.points.dedup_by_key(|p| p.at);
    let empty = lane.points.is_empty();
    if empty {
        track.automation.retain(|l| &l.param != param);
    }
}

/// Write the lanes of the pattern regions the edit from `before` to `doc` changed.
pub(crate) fn follow(before: &Session, doc: &mut Arc<Session>) {
    let (was, now) = (writes(before), writes(doc));
    if was == now {
        return;
    }
    let changed: BTreeSet<(TrackId, AutoParam)> =
        was.iter().filter(|w| !now.contains(w)).chain(now.iter().filter(|w| !was.contains(w))).map(|w| (w.track, w.param.clone())).collect();
    let mut todo = Vec::new();
    for (id, param) in &changed {
        let Some(track) = doc.track(*id) else { continue };
        let of = |w: &&Write| w.track == *id && w.param == *param;
        let new: Vec<&Write> = now.iter().filter(of).collect();
        let held = |w: &&Write| track.lane(param).is_some_and(|l| ours(l, w, &new));
        let gone: Vec<&Write> = was.iter().filter(of).filter(held).filter(|w| goes(doc, w)).collect();
        if !gone.is_empty() || !new.is_empty() {
            let from_elsewhere = |n: &&&Write| was.iter().any(|w| w.clip == n.clip && w.param == n.param && (w.track, w.start) != (n.track, n.start));
            let moved: Vec<&Write> = new.iter().filter(from_elsewhere).copied().collect();
            todo.push((*id, param, gone, new, moved));
        }
    }
    if todo.is_empty() {
        return;
    }
    let s = Arc::make_mut(doc);
    for (id, param, gone, new, moved) in todo {
        if let Some(track) = s.track_mut(id) {
            write_lane(track, param, &gone, &new, &moved);
        }
    }
}

/// Plugins of `track` changed slots: the automation rows of its patterns go with them, as its lanes do.
pub(crate) fn slots_moved(track: &mut Track, moved: impl Fn(u8) -> u8) {
    for clip in track.playlists.iter_mut().flat_map(|p| &mut p.clips) {
        let Some(mut data) = PatternClip::read(clip) else { continue };
        let mut any = false;
        for lane in data.pattern.rows.iter_mut().filter_map(|r| r.lane.as_mut()) {
            if let Some(AutoParam::Plugin { slot, param }) = lane.auto()
                && moved(slot) != slot
            {
                lane.param = crate::arrange::param_id(&AutoParam::Plugin { slot: moved(slot), param });
                any = true;
            }
        }
        if any {
            data.write(clip);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::Engine;
    use serde_json::{Value, json};
    use soundcraft_model::{AutoParam, ChannelFormat, Session, TrackId, TrackKind};

    fn run(e: &mut Engine, id: &str, p: Value) -> Value {
        e.execute(id, &p).unwrap_or_else(|err| panic!("{id}: {err}"))
    }

    /// A pattern region of one bar at bar 2, with a volume row lit at steps 0 (full), 4 (bottom) and 8 (full).
    fn rig() -> (Engine, TrackId, u64, u64) {
        let mut s = Session::default();
        let track = s.add_track(TrackKind::Instrument, ChannelFormat::Stereo, None);
        let bar = s.tempo.tick_to_samples(3840, s.sample_rate);
        let mut e = Engine::new(s);
        run(&mut e, "automation.set_point", json!({"track": track.0, "param": "volume", "at": 0, "value": -20.0}));
        let clip = run(&mut e, "pattern.create", json!({"track": track.0, "at": bar, "template": "empty"}))["clip"].as_u64().unwrap();
        let row = run(&mut e, "pattern.row_add", json!({"clip": clip, "automation": "volume", "low": -40, "high": 0}))["rows"][0].as_u64().unwrap();
        run(
            &mut e,
            "pattern.set_steps",
            json!({"clip": clip, "steps": [
                {"row": row, "step": 0, "on": true, "velocity": 127},
                {"row": row, "step": 4, "on": true, "velocity": 0},
                {"row": row, "step": 8, "on": true, "velocity": 127}]}),
        );
        (e, track, clip, row)
    }

    fn volume(e: &Engine, track: TrackId, tick: i64) -> f32 {
        let s = e.session();
        s.track(track).unwrap().lane(&AutoParam::Volume).unwrap().value_at(s.tempo.tick_to_samples(tick, s.sample_rate), 99.0)
    }

    const BAR: i64 = 3840;

    #[test]
    fn steps_are_held_in_the_region_and_the_lane_keeps_its_curve_around_it() {
        let (mut e, track, clip, row) = rig();
        let at = |e: &Engine, t: i64| volume(e, track, t);
        assert_eq!([at(&e, 0), at(&e, BAR - 10), at(&e, 2 * BAR + 10)], [-20.0; 3]);
        assert_eq!([at(&e, BAR + 10), at(&e, BAR + 950), at(&e, BAR + 970), at(&e, 2 * BAR - 10)], [0.0, 0.0, -40.0, 0.0]);
        // A tie glides from the value before.
        run(&mut e, "pattern.set_step_value", json!({"clip": clip, "row": row, "step": 4, "param": "tie", "value": true}));
        assert!((at(&e, BAR + 480) + 20.0).abs() < 0.1);
        assert!(e.undo());
        assert_eq!(at(&e, BAR + 480), 0.0);
    }

    #[test]
    fn the_values_follow_the_region_and_leave_with_it() {
        let (mut e, track, clip, _) = rig();
        let from = e.session().find_clip(soundcraft_model::ClipId(clip)).unwrap().1.start;
        run(&mut e, "pattern.create", json!({"track": track.0, "at": 0, "template": "empty"}));
        run(&mut e, "edit.move_clips", json!({"clips": [clip], "to": from * 2}));
        assert_eq!([volume(&e, track, BAR + 970), volume(&e, track, 2 * BAR + 970)], [-20.0, -40.0]);
        run(&mut e, "edit.select", json!({"clips": [clip]}));
        run(&mut e, "edit.clear", json!({}));
        assert_eq!([volume(&e, track, BAR + 970), volume(&e, track, 2 * BAR + 970)], [-20.0; 2]);
        assert!(e.undo());
        assert_eq!(volume(&e, track, 2 * BAR + 970), -40.0);
        // Turned into notes, what was written stays as plain automation.
        run(&mut e, "pattern.to_midi", json!({"clip": clip}));
        assert_eq!(volume(&e, track, 2 * BAR + 970), -40.0);
    }

    #[test]
    fn touching_regions_and_a_split_keep_each_its_values() {
        let (mut e, track, _, _) = rig();
        // Splitting between steps: the second part starts with the value held there.
        let s = e.session();
        let at = s.tempo.tick_to_samples(BAR + 1440, s.sample_rate);
        run(&mut e, "edit.separate", json!({"tracks": [track], "at": at}));
        assert_eq!(e.session().track(track).unwrap().clips().len(), 2);
        for (tick, v) in [(BAR + 10, 0.0), (BAR + 1430, -40.0), (BAR + 1450, -40.0), (BAR + 1930, 0.0), (2 * BAR + 10, -20.0)] {
            assert_eq!(volume(&e, track, tick), v, "at {tick}");
        }
    }

    #[test]
    fn a_plugin_row_moves_with_its_plugin_and_a_missing_parameter_is_refused() {
        let (mut e, track, clip, _) = rig();
        run(&mut e, "mix.insert", json!({"track": track.0, "slot": 0, "plugin": "eq_1band"}));
        assert!(e.execute("pattern.row_add", &json!({"clip": clip, "automation": "plugin:b:freq"})).is_err());
        assert!(e.execute("pattern.row_add", &json!({"clip": clip, "automation": "volume"})).is_err(), "two rows for one lane");
        let row = run(&mut e, "pattern.row_add", json!({"clip": clip, "automation": "plugin:a:freq"}))["rows"][0].clone();
        run(&mut e, "pattern.fill_row", json!({"clip": clip, "row": row, "every": 4}));
        run(&mut e, "mix.insert_move", json!({"track": track.0, "from": 0, "to": 2}));
        let lanes: Vec<_> =
            e.session().track(track).unwrap().automation.iter().map(|l| (crate::arrange::param_id(&l.param), l.points.len() > 1)).collect();
        assert_eq!(lanes, [("volume".to_string(), true), ("plugin:c:freq".to_string(), true)]);
    }

    #[test]
    fn what_is_played_lights_the_nearest_step_and_makes_a_missing_row() {
        let (mut e, _, clip, _) = rig();
        let s = e.session();
        let near = s.tempo.tick_to_samples(BAR + 3 * 240 - 60, s.sample_rate);
        let made = run(&mut e, "pattern.record_step", json!({"clip": clip, "pitch": 40, "velocity": 90, "at": near}));
        assert_eq!(made["step"], 3);
        let again = run(&mut e, "pattern.record_step", json!({"clip": clip, "pitch": 40, "step": 5}));
        assert_eq!(again["row"], made["row"], "the row is used again");
        // Just before the region's end the nearest step is the first one of the next round.
        let end = e.session().find_clip(soundcraft_model::ClipId(clip)).unwrap().1.end() - 1;
        assert_eq!(run(&mut e, "pattern.record_step", json!({"clip": clip, "pitch": 40, "at": end}))["step"], 0);
        assert!(e.execute("pattern.record_step", &json!({"clip": clip, "pitch": 40, "at": end + 1})).is_err());
    }
}
