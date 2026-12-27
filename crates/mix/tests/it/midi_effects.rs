//! Region parameters and MIDI effects: what reaches the instrument, wherever playback starts, and that every note ends.

use serde_json::{Value, json};
use soundcraft_dsp::{Plugin, PluginInfo};
use soundcraft_midi::{Note, Sequence};
use soundcraft_mix::{INSTRUMENT_SLOT, LiveMidi, MIDI_FX_KEY, MixEngine, PreparedInstance, REGION_PARAMS_KEY};
use soundcraft_model::{ChannelFormat, Clip, ClipContent, Insert, Session, TrackId, TrackKind};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// Samples in a tick at 120 BPM and 48 kHz.
const TICK: i64 = 25;
const BEAT: i64 = 960;

#[derive(Default)]
struct Heard {
    pos: i64,
    /// Sample, pitch, velocity (0: a release), in the order they were sent.
    notes: Vec<(i64, u8, u8)>,
}

struct Log(Box<dyn Plugin>, Arc<Mutex<Heard>>);

impl Log {
    fn push(&self, at: usize, pitch: u8, velocity: u8) {
        let mut h = self.1.lock().unwrap();
        let at = h.pos + at as i64;
        h.notes.push((at, pitch, velocity));
    }
}

/// Not a note: everything sounding was cut.
const ALL_OFF: u8 = 255;

impl Plugin for Log {
    fn info(&self) -> &'static PluginInfo {
        self.0.info()
    }
    fn prepare(&mut self, _: f32, _: usize, _: usize) {}
    fn reset(&mut self) {}
    fn set_param(&mut self, _: &str, _: f32) -> bool {
        false
    }
    fn param(&self, _: &str) -> Option<f32> {
        None
    }
    fn process(&mut self, _: &mut [Vec<f32>], _: usize) {}
    fn note_on(&mut self, at: usize, note: u8, velocity: u8) {
        self.push(at, note, velocity);
    }
    fn note_off(&mut self, at: usize, note: u8) {
        self.push(at, note, 0);
    }
    fn all_notes_off(&mut self) {
        self.push(0, ALL_OFF, 0);
    }
}

struct Rig {
    s: Box<Session>,
    /// The session before the last edit: the audio thread gets each at an address of its own.
    before: Option<Box<Session>>,
    t: TrackId,
    eng: MixEngine,
    heard: Arc<Mutex<Heard>>,
}

type Notes = Vec<(i64, u8, u8)>;

impl Rig {
    /// A track with a clip of `notes` (tick, length in ticks, pitch) from 0 to `beats`.
    fn new(notes: &[(i64, i64, u8)], beats: i64) -> Rig {
        let mut s = Session::default();
        let t = s.add_track(TrackKind::Instrument, ChannelFormat::Stereo, None);
        s.track_mut(t).unwrap().instrument = Some(Insert::new("clap:test.log"));
        let notes = notes.iter().map(|&(start, length, pitch)| Note { pitch, velocity: 100, release_velocity: 64, channel: 0, start, length });
        let sequence = Sequence { notes: notes.collect(), ..Sequence::default() };
        let id = s.new_clip_id();
        s.track_mut(t).unwrap().playlist_mut().unwrap().clips.push(Clip::midi(id, "m", 0, beats * BEAT * TICK, sequence));
        let heard = Arc::new(Mutex::new(Heard::default()));
        let mut eng = MixEngine::new(48_000.0, 512);
        eng.set_external_instances(true);
        let log = Log(soundcraft_dsp::create("gain").unwrap(), Arc::clone(&heard));
        eng.adopt(vec![PreparedInstance { track: t, slot: INSTRUMENT_SLOT, id: "clap:test.log".into(), ch: 2, plugin: Box::new(log) }]);
        Rig { s: Box::new(s), before: None, t, eng, heard }
    }

    /// The next change comes as an edit during playback does: in another session.
    fn edit(&mut self) {
        let next = self.s.clone();
        self.before = Some(std::mem::replace(&mut self.s, next));
    }

    fn fx(mut self, chain: &[(&str, Value)]) -> Rig {
        self.set_fx(chain);
        self
    }

    fn set_fx(&mut self, chain: &[(&str, Value)]) {
        let list: Vec<Value> = chain.iter().enumerate().map(|(id, (ty, params))| json!({"id": id, "type": ty, "params": params})).collect();
        self.s.track_mut(self.t).unwrap().extensions.insert(MIDI_FX_KEY.into(), list.into());
    }

    fn clip(&mut self) -> &mut Clip {
        &mut self.s.track_mut(self.t).unwrap().playlist_mut().unwrap().clips[0]
    }

    fn region(mut self, params: Value) -> Rig {
        self.clip().extensions.insert(REGION_PARAMS_KEY.into(), params);
        self
    }

    /// What the instrument got since the last call, playing from tick `from` to tick `to`, live `events` (sample, status, note) included.
    fn play_with(&mut self, from: i64, to: i64, block: i64, events: &[(i64, u8, u8)]) -> Notes {
        let mut out = vec![vec![0.0; 512]; 2];
        let (mut at, to) = (from * TICK, to * TICK);
        while at < to {
            let n = block.min(to - at);
            self.heard.lock().unwrap().pos = at;
            self.eng.midi.clear();
            let now = events.iter().filter(|e| (at..at + n).contains(&e.0));
            self.eng.midi.extend(now.map(|e| LiveMidi { offset: (e.0 - at) as u32, port: 0, status: e.1, data1: e.2, data2: 100 }));
            self.eng.render(&self.s, at, n as usize, &mut out);
            at += n;
        }
        self.eng.midi.clear();
        let mut notes = std::mem::take(&mut self.heard.lock().unwrap().notes);
        // An instrument plays what a block sends in the order of time.
        notes.sort_by_key(|n| n.0);
        notes
    }

    fn play(&mut self, from: i64, to: i64) -> Notes {
        self.play_with(from, to, 512, &[])
    }
}

/// What sounds after `notes`.
fn left_over(before: &[u8], notes: &Notes) -> Vec<u8> {
    let mut held: BTreeMap<u8, bool> = before.iter().map(|p| (*p, true)).collect();
    for (_, pitch, velocity) in notes {
        if *pitch == ALL_OFF {
            held.clear();
        } else {
            held.insert(*pitch, *velocity > 0);
        }
    }
    held.into_iter().filter(|(_, on)| *on).map(|(p, _)| p).collect()
}

/// Nothing sounds.
const NONE: [u8; 0] = [];

/// The strikes, as (tick, pitch).
fn strikes(notes: &Notes) -> Vec<(i64, u8)> {
    notes.iter().filter(|n| n.2 > 0).map(|n| (n.0 / TICK, n.1)).collect()
}

/// (tick, length, pitch, velocity) of each note.
fn lengths(notes: &Notes) -> Vec<(i64, i64, u8, u8)> {
    let end = |i: usize, p: u8| notes[i..].iter().find(|n| n.1 == p && n.2 == 0).map_or(i64::MAX, |n| n.0);
    notes.iter().enumerate().filter(|(_, n)| n.2 > 0).map(|(i, n)| (n.0 / TICK, (end(i, n.1) - n.0) / TICK, n.1, n.2)).collect()
}

const CHORD: &[(i64, i64, u8)] = &[(0, 4 * BEAT, 60), (0, 4 * BEAT, 64), (0, 4 * BEAT, 67)];

#[test]
fn region_parameters_change_what_plays_and_not_the_notes() {
    let notes = &[(10, 100, 60), (250, 100, 62), (470, 200, 64)];
    let play = |params: Value| {
        let mut rig = Rig::new(notes, 4).region(params);
        let before = rig.clip().content.clone();
        let heard = lengths(&rig.play(0, 4 * BEAT));
        assert!(rig.clip().content == before);
        heard
    };
    assert_eq!(play(json!({})), [(10, 100, 60, 100), (250, 100, 62, 100), (470, 200, 64, 100)]);
    let starts = |params: Value| play(params).iter().map(|n| n.0).collect::<Vec<_>>();
    assert_eq!(starts(json!({"grid": 240})), [0, 240, 480]);
    assert_eq!(starts(json!({"grid": 240, "strength": 50})), [5, 245, 475]);
    assert_eq!(starts(json!({"grid": 320})), [0, 320, 320], "eighth triplets");
    assert_eq!(starts(json!({"grid": 240, "swing": 100})), [0, 320, 480]);
    assert_eq!(starts(json!({"delay": 30})), [40, 280, 500]);
    assert_eq!(play(json!({"transpose": -12, "velocity": 10, "gate": 50}))[2], (470, 100, 52, 110));
    assert_eq!(play(json!({"dynamics": 0}))[0].3, 64);
    assert_eq!(play(json!({"dynamics": 50}))[0].3, 82);
    // Values no command would store.
    assert_eq!(play(json!({"transpose": 1e300, "gate": "x", "grid": -5, "delay": null}))[0].2, 127);
}

#[test]
fn an_arpeggio_is_the_same_from_wherever_it_is_played() {
    let arp = json!({"rate": "1/16t", "order": "random", "octaves": 2, "swing": 60, "gate": 70});
    let random = json!({"velocity": 40, "chance": 70, "pitch": 3});
    let rig = || Rig::new(CHORD, 4).fx(&[("arpeggiator", arp.clone()), ("randomizer", random.clone())]);
    let whole = rig().play(0, 5 * BEAT);
    assert!(whole.len() > 20);
    assert_eq!(left_over(&[], &whole), NONE);
    for block in [64, 333, 512] {
        assert_eq!(rig().play_with(0, 5 * BEAT, block, &[]), whole, "blocks of {block}");
    }
    // From the middle, and in every round of a loop there.
    let mut rig = rig();
    let from = 2 * BEAT + 1;
    let want: Notes = whole.iter().copied().filter(|n| n.0 >= from * TICK && n.0 < 3 * BEAT * TICK && n.2 > 0).collect();
    for _ in 0..3 {
        let round = rig.play(from, 3 * BEAT);
        // What sounds where the round starts is struck there.
        let got: Notes = round.iter().copied().filter(|n| n.2 > 0 && n.0 > from * TICK).collect();
        assert_eq!(got, want);
    }
}

#[test]
fn the_effects_do_what_their_settings_say() {
    let play = |notes: &[(i64, i64, u8)], fx: &str, params: Value| Rig::new(notes, 4).fx(&[(fx, params)]).play(0, 4 * BEAT);
    let pitches = |heard: Notes| strikes(&heard).iter().map(|n| n.1).collect::<Vec<_>>();
    let one = &[(0, BEAT, 62)];
    assert_eq!(pitches(play(CHORD, "arpeggiator", json!({"rate": "1/4", "order": "up"}))), [60, 64, 67, 60]);
    assert_eq!(pitches(play(CHORD, "arpeggiator", json!({"rate": "1/4", "order": "down"}))), [67, 64, 60, 67]);
    assert_eq!(pitches(play(CHORD, "arpeggiator", json!({"rate": "1/8", "order": "up_down"}))), [60, 64, 67, 64, 60, 64, 67, 64]);
    assert_eq!(pitches(play(one, "arpeggiator", json!({"rate": "1/16", "octaves": 3}))), [62, 74, 86, 62]);
    // Latched, one short note goes on to the end of the clip and no further.
    let latched = play(&[(0, 10, 62)], "arpeggiator", json!({"rate": "1/4", "latch": true}));
    assert_eq!(strikes(&latched), [(0, 62), (BEAT, 62), (2 * BEAT, 62), (3 * BEAT, 62)]);
    assert_eq!(left_over(&[], &latched), NONE);
    assert_eq!(pitches(play(one, "chord", json!({"intervals": [0, 3, 7]}))), [62, 65, 69]);
    assert_eq!(pitches(play(one, "chord", json!({"mode": "scale", "scale": "major", "steps": [0, 2, 4, -1]}))), [62, 65, 69, 60]);
    assert_eq!(pitches(play(&[(0, BEAT, 61)], "transposer", json!({"scale": "major", "snap": "up"}))), [62]);
    assert_eq!(pitches(play(&[(0, BEAT, 61)], "transposer", json!({"semitones": 12, "scale": "major", "snap": "down"}))), [72]);
    assert!(play(&[(0, BEAT, 120)], "transposer", json!({"semitones": 12})).iter().all(|n| n.1 == ALL_OFF));
    let repeats = lengths(&play(one, "note_repeat", json!({"rate": "1/16", "gate": 50, "ramp": -50, "repeats": 3})));
    assert_eq!(repeats, [(0, 120, 62, 100), (240, 120, 62, 50), (480, 120, 62, 25)]);
    assert_eq!(play(one, "velocity", json!({"scale": 50, "offset": 5}))[0].2, 55);
    assert_eq!(play(one, "velocity", json!({"min": 90, "max": 90}))[0].2, 90);
    let dice = |seed: i64| play(CHORD, "randomizer", json!({"velocity": 50, "seed": seed}));
    assert!(dice(1) == dice(1) && dice(1) != dice(2));
}

/// Live keys go through the same effects: played as the clip has them, they give what the clip gives.
#[test]
fn live_input_sounds_as_the_clip_does() {
    let chain = [("arpeggiator", json!({"rate": "1/16", "octaves": 2, "swing": 50})), ("chord", json!({})), ("transposer", json!({"semitones": -5}))];
    let clip = Rig::new(CHORD, 4).fx(&chain).play(0, 5 * BEAT);
    let mut live = Rig::new(&[], 4).fx(&chain);
    live.s.track_mut(live.t).unwrap().mixer.input_monitor = true;
    let keys: Vec<_> = [(0, 0x90), (4 * BEAT * TICK, 0x80)].iter().flat_map(|&(at, status)| [60, 64, 67].map(|p| (at, status, p))).collect();
    assert_eq!(live.play_with(0, 5 * BEAT, 512, &keys), clip);
    // Stopped, the pattern begins with the key.
    live.eng.reset();
    live.eng.monitor_only = true;
    let late: Vec<_> = keys.iter().map(|k| (k.0 + 1000, k.1, k.2)).collect();
    let heard = live.play_with(0, 5 * BEAT, 512, &late);
    assert_eq!(heard.iter().find(|n| n.2 > 0).unwrap().0, 1000);
    assert_eq!(strikes(&heard).len(), strikes(&clip).len());
    assert_eq!(left_over(&[], &heard), NONE);
}

/// Stops, jumps, loops, edits of the chain and the clip, bypass, and live keys, in any order: when everything is let
/// go, nothing sounds.
#[test]
fn no_note_is_left_hanging() {
    let chains: [&[(&str, Value)]; 6] = [
        &[],
        &[("arpeggiator", json!({"rate": "1/32", "gate": 100, "swing": 80}))],
        &[("note_repeat", json!({"rate": "1/16d", "gate": 100})), ("chord", json!({"intervals": [0, 0, 12]}))],
        &[("chord", json!({})), ("arpeggiator", json!({"latch": true, "order": "random"})), ("randomizer", json!({"pitch": 5, "chance": 60}))],
        &[("transposer", json!({"semitones": 7, "scale": "minor_pentatonic"})), ("velocity", json!({"scale": 30}))],
        &[("arpeggiator", json!({"rate": "1/8"})), ("note_repeat", json!({"rate": "1/32t"}))],
    ];
    // Overlapping notes of one pitch too.
    let notes = &[(0, 2000, 60), (100, 900, 60), (240, 4000, 64), (1000, 10, 67), (1001, 3000, 60), (3839, 1, 72)];
    let mut dice = 7u64;
    let mut roll = |n: u64| {
        dice = dice.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (dice >> 33) % n
    };
    for round in 0..40 {
        let mut rig = Rig::new(notes, 4);
        rig.s.track_mut(rig.t).unwrap().mixer.input_monitor = true;
        let (mut at, mut held) = (0, Vec::new());
        let mut trace = Vec::new();
        for _ in 0..12 {
            rig.edit();
            let what = roll(7);
            match what {
                0 | 1 => rig.set_fx(chains[roll(6) as usize]),
                2 => at = roll(3000) as i64,
                3 => {
                    let transpose = roll(5);
                    rig.clip().extensions.insert(REGION_PARAMS_KEY.into(), json!({"transpose": transpose, "gate": 50 + transpose * 50}));
                }
                4 => rig.clip().muted ^= true,
                5 => {
                    rig.eng.reset();
                    rig.eng.monitor_only ^= true;
                }
                _ => {
                    if let ClipContent::Midi { sequence } = &mut rig.clip().content {
                        sequence.notes.rotate_left(1);
                        sequence.notes[0].pitch ^= 1;
                    }
                }
            }
            let to = at + 200 + roll(900) as i64;
            let key = 50 + roll(20) as u8;
            let keys = [(at * TICK + 77, 0x90, key), (at * TICK + 5000, if roll(3) == 0 { 0x90 } else { 0x80 }, key)];
            let heard = rig.play_with(at, to, 64 + roll(448) as i64, &keys);
            held = left_over(&held, &heard);
            trace.push((what, at, to, key));
            if !rig.eng.monitor_only {
                at = to;
            }
        }
        // Every key goes up, and the clips run out.
        let up: Vec<_> = (0..128).map(|p| (at.max(5000) * TICK + 10, 0x80, p)).collect();
        rig.s.track_mut(rig.t).unwrap().mixer.input_monitor = true;
        let heard = rig.play_with(at.max(5000), at.max(5000) + 400, 512, &up);
        held = left_over(&held, &heard);
        rig.edit();
        rig.s.track_mut(rig.t).unwrap().mixer.input_monitor = false;
        let heard = rig.play_with(at.max(5000) + 400, at.max(5000) + 4 * BEAT, 512, &[]);
        assert_eq!(left_over(&held, &heard), NONE, "round {round}: {trace:?}");
    }
}

/// Playback gets the effects made ahead with each session, and plays what a bounce does.
#[test]
fn effects_made_ahead_play_as_those_the_engine_makes() {
    let chains = [[("arpeggiator", json!({"rate": "1/16"}))], [("arpeggiator", json!({"rate": "1/8t"}))], [("chord", json!({}))]];
    let notes: Vec<_> = (0..12).map(|i| (i * 400, 600, 60 + i as u8)).collect();
    let (mut own, mut ahead) = (Rig::new(&notes, 4), Rig::new(&notes, 4));
    let mut plans = soundcraft_mix::MidiPlans::default();
    for (i, chain) in chains.iter().enumerate() {
        own.edit();
        ahead.edit();
        own.set_fx(chain);
        ahead.set_fx(chain);
        ahead.eng.swap_midi(&mut plans.plan(&ahead.s));
        let i = i as i64;
        let (from, to) = (i * BEAT, (i + 1) * BEAT);
        let (a, b) = (own.play(from, to), ahead.play(from, to));
        assert!(!strikes(&a).is_empty());
        assert_eq!(a, b, "chain {i}");
    }
}
