//! The record pass behind a cell of the Clip Grid ([`soundcraft_engine::grid_take`]): starts it, ends it once the input has
//! taken in the last of the cell, and has its take moved into the cell.

use crate::SoundApp;
use crate::localization::text;
use soundcraft_engine::TransportRequest;
use soundcraft_time::{Range, Samples};
use std::time::Duration;

/// How long the pass goes on after the end of the cell, past the latency of the output, for the input to deliver it.
const TAIL: Duration = Duration::from_millis(200);

impl SoundApp {
    /// Looks after the cell being recorded. Once a frame.
    pub(crate) fn poll_cell_take(&mut self) {
        let Some(take) = self.engine.cell_take() else { return };
        if take.from.is_none() {
            self.begin_cell_pass();
        } else if self.engine.transport.recording {
            let at = self.position();
            self.cell_pass_at = at;
            let latency = self.player.as_ref().and_then(|p| p.output_latency()).unwrap_or_default();
            let tail = (latency + TAIL).as_secs_f64() * self.engine.session().sample_rate.as_f64();
            if self.engine.cell_take_end(at).is_some_and(|end| at >= end.saturating_add(tail as Samples)) {
                self.engine.transport_requests.push(TransportRequest::Record);
            }
        } else if self.take_tail.is_none() {
            let said = std::mem::take(&mut self.ui.status);
            let made = if self.take_plan.is_none() { self.engine.finish_cell_take(self.cell_pass_at) } else { Vec::new() };
            self.engine.drop_cell_take();
            match made.as_slice() {
                [id] => {
                    self.dialogs.session_changed(self.engine.session());
                    let name = self.engine.session().find_clip(*id).map(|(_, c)| c.name.clone()).unwrap_or_default();
                    self.ui.say(crate::localized_format!("Recorded the cell {name}", name = name));
                }
                // The pass said why it kept nothing.
                [] => self.ui.status = said,
                many => {
                    self.dialogs.session_changed(self.engine.session());
                    self.ui.say(crate::localized_format!("Recorded {n} cells", n = many.len()));
                }
            }
        }
    }

    fn begin_cell_pass(&mut self) {
        if self.play_loop.is_some() {
            self.engine.drop_cell_take();
            return self.ui.say(text("Turn off Cycle to record into a cell").to_owned());
        }
        let playing = self.is_playing();
        let s = self.engine.session();
        let tick = s.tempo.samples_to_ticks(self.engine.transport.position.max(0), s.sample_rate);
        let bar = s.tempo.tick_to_samples(s.tempo.bar_start_tick(s.tempo.bar_beat_at_tick(tick).bar), s.sample_rate).max(0);
        self.start_recording(Some(Range::point(bar)));
        if !self.engine.transport.recording {
            // Refused, and the status line has the reason.
            return self.engine.drop_cell_take();
        }
        self.cell_pass_at = if playing { self.record_start } else { bar };
        self.engine.cell_take_begun(self.cell_pass_at, !playing);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use soundcraft_model::{ClipContent, TrackId};
    use soundcraft_playback::midi::RecordedMidi;

    /// A bar of 4/4 at 120 and 48 kHz.
    const BAR: Samples = 96_000;

    /// One second of the app, which plays by its own clock without an audio device.
    fn second(app: &mut SoundApp) {
        for _ in 0..50 {
            app.handle_transport(0.02);
            app.poll_cell_take();
        }
    }

    #[test]
    fn a_cell_of_a_set_length_is_recorded_beside_the_regions_while_playback_goes_on() {
        let mut app = SoundApp::new(soundcraft_engine::Engine::default(), None, crate::Services::default());
        app.midi_inputs = Some(soundcraft_playback::midi::MidiInputs::with_port_names(Vec::new(), vec!["Keys".to_string()]));
        let id = app.run("track.new", json!({"name": "Keys", "kind": "instrument"})).unwrap()["tracks"][0].as_u64().unwrap();
        app.run("mix.record_arm", json!({"tracks": [id], "value": true})).unwrap();
        app.engine.grid_feed().attach(true);
        let track = TrackId(id);
        app.engine.transport_requests.push(TransportRequest::PlayFrom(BAR / 2));
        app.handle_transport(0.0);
        app.run("grid.record_cell", json!({"track": id, "scene": 2, "bars": 1})).unwrap();
        app.poll_cell_take();
        assert!(app.engine.transport.recording, "{}", app.ui.status);
        // One key before the cell begins at bar 2, one in it.
        let key = |at, status, pitch| RecordedMidi { at, port: 0, status, data1: pitch, data2: 100 };
        app.midi_take.extend([key(60_000, 0x90, 50), key(70_000, 0x80, 50), key(BAR + 24_000, 0x90, 60), key(BAR + 48_000, 0x80, 60)]);
        second(&mut app);
        second(&mut app);
        assert!(app.engine.transport.recording, "until the end of bar 2");
        second(&mut app);
        second(&mut app);
        assert!(!app.engine.transport.recording && app.is_playing() && app.engine.cell_take().is_none());
        let t = app.engine.session().track(track).unwrap();
        assert!(t.clips().is_empty(), "nothing in the tracks area");
        let (clip, cell) = soundcraft_engine::grid::cell_in(t, 2).expect("a cell");
        let ClipContent::Midi { sequence } = &clip.content else { panic!("a MIDI cell") };
        let notes: Vec<_> = sequence.notes.iter().map(|n| (n.pitch, n.start, n.length)).collect();
        assert_eq!((cell.length, notes), (3840, vec![(60, 960, 960)]));
    }

    #[test]
    fn every_armed_track_records_into_its_own_cell_of_the_scene() {
        let mut app = SoundApp::new(soundcraft_engine::Engine::default(), None, crate::Services::default());
        app.midi_inputs = Some(soundcraft_playback::midi::MidiInputs::with_port_names(Vec::new(), vec!["Keys".to_string()]));
        let made = app.run("track.new", json!({"name": "Keys", "kind": "instrument", "count": 2})).unwrap();
        let ids: Vec<u64> = made["tracks"].as_array().unwrap().iter().filter_map(serde_json::Value::as_u64).collect();
        app.run("mix.record_arm", json!({"tracks": ids, "value": true})).unwrap();
        app.engine.grid_feed().attach(true);
        // One of them has a cell there already: its take has nowhere to go.
        app.run("grid.cell_new", json!({"track": ids[1], "scene": 1})).unwrap();
        assert!(app.run("grid.record_cell", json!({"scene": 1, "bars": 1})).is_err());
        app.run("grid.record_cell", json!({"scene": 2, "bars": 1})).unwrap();
        app.poll_cell_take();
        let key = |at, status| RecordedMidi { at, port: 0, status, data1: 60, data2: 100 };
        app.midi_take.extend([key(24_000, 0x90), key(48_000, 0x80)]);
        (0..4).for_each(|_| second(&mut app));
        for id in ids {
            let t = app.engine.session().track(TrackId(id)).unwrap();
            let (clip, _) = soundcraft_engine::grid::cell_in(t, 2).expect("a cell");
            let ClipContent::Midi { sequence } = &clip.content else { panic!("a MIDI cell") };
            assert_eq!((sequence.notes.len(), t.clips().len()), (1, 0));
        }
    }
}
