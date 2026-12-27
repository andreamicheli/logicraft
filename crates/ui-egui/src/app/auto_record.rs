//! Automation recording for everything but the faders: pan, mute, send pan and mute, and the parameters of
//! instruments and inserts. However a value is changed (a knob, a plugin window, the Quick Controls, the automation
//! interface), the pass sees it move and writes it by the track's mode, as [`SoundApp::write_automation`] does for
//! volume and send levels.

use crate::SoundApp;
use soundcraft_model::{AutoParam, AutomationMode as M, INSTRUMENT_AUTO_SLOT, Insert, Track, TrackId};
use std::collections::{HashMap, HashSet};

/// What a pass has seen of these values.
#[derive(Default)]
pub(crate) struct Watch {
    /// Each value as last seen, with the plugin it belongs to (empty for a mixer value).
    seen: HashMap<(TrackId, String), (f32, String)>,
    /// Changed during the drag that is still on.
    held: HashSet<(TrackId, String)>,
    /// Changed during this pass: what Latch and Write go on writing.
    latched: HashSet<(TrackId, String)>,
}

impl Watch {
    /// Latch lets go, as at a loop end or a locate.
    pub(crate) fn release(&mut self, keep: impl Fn(TrackId) -> bool) {
        self.latched.retain(|(t, _)| keep(*t));
        self.held.clear();
    }
}

/// The id `automation.set_point` takes for `param`.
pub(crate) fn lane_id(param: &AutoParam) -> String {
    let letter = |i: u8| char::from(b'a'.saturating_add(i.min(25)));
    match param {
        AutoParam::Volume => "volume".into(),
        AutoParam::Pan(0) => "pan".into(),
        AutoParam::Pan(_) => "pan2".into(),
        AutoParam::Mute => "mute".into(),
        AutoParam::SendLevel(i) => format!("send_{}_level", letter(*i)),
        AutoParam::SendPan(i) => format!("send_{}_pan", letter(*i)),
        AutoParam::SendMute(i) => format!("send_{}_mute", letter(*i)),
        AutoParam::Plugin { slot: INSTRUMENT_AUTO_SLOT, param } => format!("plugin:instrument:{param}"),
        AutoParam::Plugin { slot, param } => format!("plugin:{}:{param}", letter(*slot)),
    }
}

fn plugin_in(track: &Track, slot: u8) -> Option<&Insert> {
    if slot == INSTRUMENT_AUTO_SLOT { track.instrument.as_ref() } else { track.mixer.inserts.get(usize::from(slot))?.as_ref() }
}

/// What `param` is set to on `track` (not what its automation plays).
pub(crate) fn value_of(track: &Track, param: &AutoParam) -> Option<f32> {
    let mixer = &track.mixer;
    let send = |i: u8| mixer.sends.get(usize::from(i)).and_then(Option::as_ref);
    let flag = |on: bool| f32::from(u8::from(on));
    match param {
        AutoParam::Volume => Some(mixer.volume_db),
        AutoParam::Pan(i) => mixer.pan.get(usize::from(*i)).copied(),
        AutoParam::Mute => Some(flag(mixer.mute)),
        AutoParam::SendLevel(i) => send(*i).map(|s| s.level_db),
        AutoParam::SendPan(i) => send(*i).map(|s| s.pan),
        AutoParam::SendMute(i) => send(*i).map(|s| flag(s.mute)),
        AutoParam::Plugin { slot, param } => {
            let insert = plugin_in(track, *slot)?;
            insert.params.get(param).copied().or_else(|| crate::mix_window::plugin_info(&insert.plugin)?.param(param).map(|p| p.default))
        }
    }
}

/// Every value of `track` this module records, with the plugin it belongs to.
fn values(track: &Track) -> Vec<(AutoParam, f32, &str)> {
    let mut out = Vec::new();
    let mut mixer = vec![AutoParam::Mute];
    if soundcraft_mix::has_pan_and_sends(track.kind) {
        mixer.extend((0..track.mixer.pan.len().min(2)).filter_map(|i| u8::try_from(i).ok()).map(AutoParam::Pan));
        let sends = track.mixer.sends.iter().enumerate().filter(|(_, s)| s.is_some()).filter_map(|(i, _)| u8::try_from(i).ok());
        mixer.extend(sends.flat_map(|i| [AutoParam::SendPan(i), AutoParam::SendMute(i)]));
    }
    out.extend(mixer.into_iter().filter_map(|p| value_of(track, &p).map(|v| (p, v, ""))));
    let inserts = track.mixer.inserts.iter().enumerate().filter_map(|(i, x)| Some((u8::try_from(i).ok()?, x.as_ref()?)));
    for (slot, insert) in track.instrument.iter().map(|i| (INSTRUMENT_AUTO_SLOT, i)).chain(inserts) {
        let Some(info) = crate::mix_window::plugin_info(&insert.plugin) else { continue };
        for p in info.params.iter().filter(|p| p.automatable) {
            let value = insert.params.get(p.id).copied().unwrap_or(p.default);
            out.push((AutoParam::Plugin { slot, param: p.id.to_string() }, value, insert.plugin.as_str()));
        }
    }
    out
}

impl SoundApp {
    /// The values the pass writes now, besides the faders'. `dragging`: the pointer holds what it changed.
    pub(crate) fn other_points(&mut self, dragging: bool) -> Vec<(TrackId, String, f32, M)> {
        let session = self.engine.session_arc();
        // A turn in a plugin's own window holds its parameter, though the app sees no pointer.
        let in_window = self.plugin_turn_goes_on();
        let mut points = Vec::new();
        if !dragging && !in_window {
            self.write_pass.watch.held.clear();
        }
        for t in &session.tracks {
            let m = t.mixer.automation_mode;
            if !matches!(m, M::Write | M::Touch | M::Latch | M::TouchLatch) {
                continue;
            }
            for (param, value, plugin) in values(t) {
                let key = (t.id, lane_id(&param));
                let watch = &mut self.write_pass.watch;
                let before = watch.seen.insert(key.clone(), (value, plugin.to_string()));
                // Another plugin in the slot is not a move of this one's parameter.
                let moved = before.as_ref().filter(|(was, of)| of == plugin && was.to_bits() != value.to_bits()).map(|(was, _)| *was);
                if let Some(was) = moved {
                    watch.held.insert(key.clone());
                    watch.latched.insert(key.clone());
                    // What a lane with no points played before this pass touched it.
                    self.write_pass.levels.entry(key.clone()).or_insert(was);
                }
                let watch = &self.write_pass.watch;
                let touched_now = moved.is_some() || ((dragging || in_window) && watch.held.contains(&key));
                let write = match m {
                    M::Write => watch.latched.contains(&key) || t.lane(&param).is_some(),
                    M::Touch => touched_now,
                    _ => touched_now || watch.latched.contains(&key),
                };
                if write {
                    self.write_pass.levels.entry(key.clone()).or_insert(value);
                    points.push((key.0, key.1, value, m));
                }
            }
        }
        points
    }
}

#[cfg(test)]
mod tests {
    use crate::{Services, SoundApp};
    use serde_json::json;
    use soundcraft_model::{AutoParam, INSTRUMENT_AUTO_SLOT, TrackId};

    fn pass(app: &mut SoundApp) {
        app.handle_transport(0.1);
        app.write_automation();
    }

    fn lane(app: &SoundApp, t: TrackId, param: &AutoParam) -> Vec<f32> {
        app.engine.session().track(t).unwrap().lane(param).map(|l| l.points.iter().map(|p| p.value).collect()).unwrap_or_default()
    }

    /// Plays the Keys track in `mode`, moves pan, mute and the synth's cutoff, and stops.
    fn ride(mode: &str) -> (SoundApp, TrackId, [AutoParam; 3]) {
        let mut app = SoundApp::new(soundcraft_engine::demo::demo_engine(), None, Services::default());
        let t = app.engine.session().track_by_name("Keys").unwrap().id;
        let params = [AutoParam::Pan(0), AutoParam::Mute, AutoParam::Plugin { slot: INSTRUMENT_AUTO_SLOT, param: "cutoff".into() }];
        app.run("mix.automation_mode", json!({"tracks": ["Keys"], "mode": mode})).unwrap();
        app.run("transport.play", json!({})).unwrap();
        for _ in 0..3 {
            pass(&mut app);
        }
        assert!(params.iter().all(|p| lane(&app, t, p).is_empty()), "{mode}: nothing is written before anything moves");
        app.pointer_down = true;
        app.run("mix.pan", json!({"track": t.0, "pan": 0.5, "index": 0})).unwrap();
        app.run("mix.mute", json!({"track": t.0, "value": true})).unwrap();
        app.run("mix.instrument_param", json!({"track": t.0, "param": "cutoff", "value": 500.0})).unwrap();
        for _ in 0..3 {
            pass(&mut app);
        }
        app.pointer_down = false;
        for _ in 0..4 {
            pass(&mut app);
        }
        app.run("transport.stop", json!({})).unwrap();
        app.handle_transport(0.0);
        app.write_automation();
        (app, t, params)
    }

    #[test]
    fn latch_records_pan_mute_and_a_parameter_as_one_undo_step() {
        let (mut app, t, params) = ride("latch");
        let [pan, mute, cutoff] = params.each_ref().map(|p| lane(&app, t, p));
        assert!(pan.contains(&0.5) && mute.contains(&1.0) && cutoff.contains(&500.0), "{pan:?} {mute:?} {cutoff:?}");
        app.run("edit.undo", json!({})).unwrap();
        assert!(params.iter().all(|p| lane(&app, t, p).is_empty()), "one undo takes the whole pass back");
    }

    #[test]
    fn touch_returns_to_the_curve_from_before_once_let_go() {
        let (app, t, params) = ride("touch");
        let cutoff = lane(&app, t, &params[2]);
        assert!(cutoff.contains(&500.0), "{cutoff:?}");
        assert!(cutoff.last().is_some_and(|v| *v > 500.0), "back to what it was: {cutoff:?}");
    }
}
