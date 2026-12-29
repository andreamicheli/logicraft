//! Musical typing: the computer keyboard plays the instruments.
//!
//! A key is told by where it is on the keyboard, not by what is printed on it, so the piano has the same shape on every
//! layout. The names below are those of a US keyboard, as egui names positions; on an Italian one the keys `;` and `'`
//! are printed `ò` and `à`.
//!
//! What is played goes into the MIDI input like a device's messages ([`soundcraft_playback::midi::TYPING_PORT`]), so a
//! record-enabled track plays and records it and Capture Performance finds it. When no track listens to MIDI input, the
//! selected track's instrument sounds the notes instead. The note entry of the editors reads [`Typing::played`], which
//! also holds what the MIDI devices play.

mod window;

pub(super) use window::show;

use crate::SoundApp;
use egui::Key;
use serde_json::{Value, json};
use soundcraft_model::TrackId;
use std::collections::BTreeMap;

/// The keys that play, from the C the octave starts at.
pub(super) const NOTES: [Key; 18] = [
    Key::A,
    Key::W,
    Key::S,
    Key::E,
    Key::D,
    Key::F,
    Key::T,
    Key::G,
    Key::Y,
    Key::H,
    Key::U,
    Key::J,
    Key::K,
    Key::O,
    Key::L,
    Key::P,
    Key::Semicolon,
    Key::Quote,
];
/// The pitch of the first key when the octave is 0.
const MIDDLE_C: i32 = 60;
pub(super) const OCTAVES: std::ops::RangeInclusive<i32> = -5..=5;
const VELOCITY_STEP: i32 = 10;
/// How far the bend keys push the wheel, of 8192.
const BEND: i32 = 4096;

/// A note started or ended, by the computer keyboard or a MIDI device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Played {
    pub(super) pitch: u8,
    /// 0: it ended.
    pub(super) velocity: u8,
}

/// What a key does besides playing a note.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Octave(i32),
    Velocity(i32),
    Sustain,
    Bend(i32),
    Modulation(u8),
}

/// The keys around the notes, and what they do.
pub(super) const ACTIONS: [(Key, Action); 13] = [
    (Key::Z, Action::Octave(-1)),
    (Key::X, Action::Octave(1)),
    (Key::C, Action::Velocity(-VELOCITY_STEP)),
    (Key::V, Action::Velocity(VELOCITY_STEP)),
    (Key::B, Action::Sustain),
    (Key::Num1, Action::Bend(-BEND)),
    (Key::Num2, Action::Bend(BEND)),
    (Key::Num3, Action::Modulation(0)),
    (Key::Num4, Action::Modulation(25)),
    (Key::Num5, Action::Modulation(51)),
    (Key::Num6, Action::Modulation(76)),
    (Key::Num7, Action::Modulation(102)),
    (Key::Num8, Action::Modulation(127)),
];

fn action_of(key: Key) -> Option<Action> {
    ACTIONS.iter().find(|a| a.0 == key).map(|a| a.1)
}

/// Whether `key`, a position, is one that musical typing uses.
pub(super) fn uses(key: Key) -> bool {
    NOTES.contains(&key) || action_of(key).is_some()
}

/// Who holds a note: a key of the keyboard, or the pointer on the window's piano.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Holder {
    Key(Key),
    Pointer,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Typing {
    pub(super) open: bool,
    pub(super) octave: i32,
    pub(super) velocity: u8,
    /// The sustain switch of the window, and the key.
    pub(super) latched: bool,
    pedal: bool,
    /// The notes held, each with the track that sounds it when none listens to MIDI input.
    held: BTreeMap<Holder, (u8, Option<TrackId>)>,
    /// Notes of a track sounded directly, let go of while the pedal is down.
    ringing: Vec<(TrackId, u8)>,
    bend: Option<Key>,
    pub(super) modulation: u8,
    /// What the keys type on this keyboard, learned as they are pressed.
    pub(super) printed: BTreeMap<usize, String>,
    /// What was played since the frame before.
    pub(super) played: Vec<Played>,
}

impl Default for Typing {
    fn default() -> Self {
        Self {
            open: false,
            octave: 0,
            velocity: 100,
            latched: false,
            pedal: false,
            held: BTreeMap::new(),
            ringing: Vec::new(),
            bend: None,
            modulation: 0,
            printed: BTreeMap::new(),
            played: Vec::new(),
        }
    }
}

impl Typing {
    /// The pitch of the note key `i`, when it is one MIDI has.
    pub(super) fn pitch(&self, i: usize) -> Option<u8> {
        u8::try_from(MIDDLE_C + self.octave * 12 + i as i32).ok().filter(|p| *p < 128)
    }

    pub(super) fn sustain(&self) -> bool {
        self.latched || self.pedal
    }

    pub(super) fn sounds(&self, pitch: u8) -> bool {
        self.held.values().any(|h| h.0 == pitch)
    }

    fn idle(&self) -> bool {
        self.held.is_empty() && self.ringing.is_empty() && !self.pedal && self.bend.is_none()
    }
}

/// Whether the keys play: the window is open, or an editor takes notes from them.
pub(super) fn active(app: &SoundApp) -> bool {
    super::on(app) && (app.ui.studio.typing.open || enters_notes(app))
}

/// Whether an editor turns what is played into notes or steps.
fn enters_notes(app: &SoundApp) -> bool {
    super::piano_roll::step_input_on(app) || super::step_sequencer::live::on(app)
}

/// Whether a MIDI or instrument track plays the MIDI input.
fn heard_by_input(app: &SoundApp) -> bool {
    app.engine.session().tracks.iter().any(|t| t.kind.is_midi() && soundcraft_mix::midi_thru(t))
}

/// The track that sounds the notes when none listens to MIDI input: the selected one that has an instrument.
pub(super) fn direct_track(app: &SoundApp) -> Option<TrackId> {
    if heard_by_input(app) {
        return None;
    }
    let s = app.engine.session();
    let playable = |t: &&soundcraft_model::Track| t.kind.is_midi() && !t.inactive;
    let edited = || app.midi.clip.filter(|_| enters_notes(app)).and_then(|c| s.find_clip(c)).and_then(|(t, _)| s.track(t)).filter(playable);
    s.tracks.iter().filter(playable).find(|t| s.edit.selected_tracks.contains(&t.id)).or_else(edited).map(|t| t.id)
}

fn send(app: &SoundApp, bytes: &[u8]) {
    if let Some(m) = &app.midi_inputs {
        m.type_message(bytes);
    }
}

fn sound(app: &mut SoundApp, track: TrackId, pitch: u8, velocity: u8) {
    let _ = app.run("midi.audition", json!({"track": track.0, "note": pitch, "velocity": velocity.max(1), "on": velocity > 0}));
}

/// Start a note for `holder`, ending the one it held.
pub(super) fn press(app: &mut SoundApp, holder: Holder, pitch: u8) {
    release(app, holder);
    let track = direct_track(app);
    let ty = &mut app.ui.studio.typing;
    let velocity = ty.velocity;
    ty.held.insert(holder, (pitch, track));
    ty.played.push(Played { pitch, velocity });
    send(app, &[0x90, pitch, velocity]);
    if let Some(t) = track {
        app.ui.studio.typing.ringing.retain(|r| *r != (t, pitch));
        sound(app, t, pitch, velocity);
    }
}

pub(super) fn release(app: &mut SoundApp, holder: Holder) {
    let ty = &mut app.ui.studio.typing;
    let Some((pitch, track)) = ty.held.remove(&holder) else { return };
    // Another key holds the same pitch (the octave changed in between).
    if ty.sounds(pitch) {
        return;
    }
    ty.played.push(Played { pitch, velocity: 0 });
    let sustain = ty.sustain();
    if let Some(t) = track.filter(|_| sustain) {
        ty.ringing.push((t, pitch));
    }
    send(app, &[0x80, pitch, 64]);
    if let Some(t) = track.filter(|_| !sustain) {
        sound(app, t, pitch, 0);
    }
}

/// The pedal changed: tell the MIDI input, and end the notes only it held.
fn pedal_moved(app: &mut SoundApp, was: bool) {
    let now = app.ui.studio.typing.sustain();
    if now == was {
        return;
    }
    send(app, &[0xB0, 64, if now { 127 } else { 0 }]);
    if !now {
        for (t, pitch) in std::mem::take(&mut app.ui.studio.typing.ringing) {
            sound(app, t, pitch, 0);
        }
    }
}

pub(super) fn set_latched(app: &mut SoundApp, on: bool) {
    let was = app.ui.studio.typing.sustain();
    app.ui.studio.typing.latched = on;
    pedal_moved(app, was);
}

fn set_pedal(app: &mut SoundApp, down: bool) {
    let was = app.ui.studio.typing.sustain();
    app.ui.studio.typing.pedal = down;
    pedal_moved(app, was);
}

fn bend(app: &SoundApp, by: i32) {
    let v = (8192 + by).clamp(0, 16383);
    send(app, &[0xE0, (v & 0x7F) as u8, (v >> 7) as u8]);
}

pub(super) fn set_modulation(app: &mut SoundApp, value: u8) {
    app.ui.studio.typing.modulation = value;
    send(app, &[0xB0, 1, value]);
}

fn act(app: &mut SoundApp, key: Key, action: Action) {
    match action {
        Action::Octave(by) => {
            let ty = &mut app.ui.studio.typing;
            ty.octave = (ty.octave + by).clamp(*OCTAVES.start(), *OCTAVES.end());
            let first = ty.pitch(0).map(soundcraft_midi::note_name).unwrap_or_default();
            app.ui.say(crate::localized_format!("Musical typing starts at {note}", note = first));
        }
        Action::Velocity(by) => {
            let ty = &mut app.ui.studio.typing;
            ty.velocity = (i32::from(ty.velocity) + by).clamp(1, 127) as u8;
            let velocity = ty.velocity;
            app.ui.say(crate::localized_format!("Musical typing velocity {velocity}", velocity = velocity));
        }
        Action::Sustain => set_pedal(app, true),
        Action::Bend(by) => {
            app.ui.studio.typing.bend = Some(key);
            bend(app, by);
        }
        Action::Modulation(value) => set_modulation(app, value),
    }
}

/// End everything the keys hold: the window closed, lost the focus, or a dialog opened.
pub(super) fn all_off(app: &mut SoundApp) {
    let held: Vec<Holder> = app.ui.studio.typing.held.keys().copied().collect();
    for h in held {
        release(app, h);
    }
    let was = app.ui.studio.typing.sustain();
    app.ui.studio.typing.pedal = false;
    app.ui.studio.typing.latched = false;
    pedal_moved(app, was);
    if app.ui.studio.typing.bend.take().is_some() {
        bend(app, 0);
    }
}

fn key_down(app: &mut SoundApp, key: Key) {
    if let Some(pitch) = NOTES.iter().position(|k| *k == key).and_then(|i| app.ui.studio.typing.pitch(i)) {
        press(app, Holder::Key(key), pitch);
    } else if let Some(action) = action_of(key) {
        act(app, key, action);
    }
}

/// Whether the release of `key` was one of ours.
fn key_up(app: &mut SoundApp, key: Key) -> bool {
    if app.ui.studio.typing.held.contains_key(&Holder::Key(key)) {
        release(app, Holder::Key(key));
        return true;
    }
    if app.ui.studio.typing.bend == Some(key) {
        app.ui.studio.typing.bend = None;
        bend(app, 0);
        return true;
    }
    let pedal = action_of(key) == Some(Action::Sustain) && app.ui.studio.typing.pedal;
    if pedal {
        set_pedal(app, false);
    }
    pedal
}

/// Take the keys that play out of the frame's input, before the shortcuts read it. Keys with Command, Control or Option
/// go on to the shortcuts, and a text field keeps its letters.
pub(crate) fn take_keys(app: &mut SoundApp, ctx: &egui::Context) {
    app.ui.studio.typing.played.clear();
    let on = active(app);
    if let Some(m) = &mut app.midi_inputs {
        m.set_typing(on);
        let feed = m.feed();
        feed.listen(on);
        while let Some(e) = feed.take_heard() {
            let kind = e.status & 0xF0;
            // The computer keyboard's own notes are in `played` already.
            if matches!(kind, 0x80 | 0x90) && feed.ports().name(e.port) != Some(soundcraft_playback::midi::TYPING_PORT) {
                app.ui.studio.typing.played.push(Played { pitch: e.data1, velocity: if kind == 0x90 { e.data2 } else { 0 } });
            }
        }
    }
    let blocked = !on || crate::shortcuts::shortcuts_held(app) || crate::framework::modal_open(ctx) || !ctx.input(|i| i.focused);
    if blocked && !app.ui.studio.typing.idle() {
        all_off(app);
    }
    if blocked {
        return;
    }
    let typing_text = ctx.text_edit_focused();
    let events = ctx.input_mut(|i| std::mem::take(&mut i.events));
    let mut kept = Vec::with_capacity(events.len());
    let mut last: Option<usize> = None;
    for event in events {
        let took = match &event {
            egui::Event::Key { key, physical_key, pressed, repeat, modifiers } => {
                let at = physical_key.unwrap_or(*key);
                last = None;
                if !pressed {
                    key_up(app, at)
                } else if typing_text || modifiers.any() || !uses(at) {
                    false
                } else {
                    last = NOTES.iter().position(|k| *k == at);
                    if !repeat {
                        key_down(app, at);
                    }
                    true
                }
            }
            egui::Event::Text(typed) if last.is_some() => {
                if let Some(i) = last.take() {
                    app.ui.studio.typing.printed.insert(i, typed.to_uppercase());
                }
                true
            }
            _ => false,
        };
        if !took {
            kept.push(event);
        }
    }
    ctx.input_mut(|i| i.events = kept);
}

pub(super) const PARAMS: &str = "{open?: bool, octave?: -5..5 (0: the first key is middle C), velocity?: 1..127, sustain?: bool} — musical typing: the computer keyboard plays the instruments; `{}` opens or closes its window. Reply: {open, octave, velocity, sustain}";

/// The `studio.musical_typing` command.
pub(super) fn command(app: &mut SoundApp, p: &Value) -> Result<Value, String> {
    let flag = |key: &str| match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_bool().map(Some).ok_or_else(|| format!("`{key}` must be true or false")),
    };
    let whole = |key: &str, range: std::ops::RangeInclusive<i64>| match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_i64()
            .filter(|n| range.contains(n))
            .map(Some)
            .ok_or_else(|| format!("`{key}` must be a whole number from {} to {}", range.start(), range.end())),
    };
    let (open, sustain) = (flag("open")?, flag("sustain")?);
    let octave = whole("octave", i64::from(*OCTAVES.start())..=i64::from(*OCTAVES.end()))?;
    let velocity = whole("velocity", 1..=127)?;
    let toggle = open.is_none() && sustain.is_none() && octave.is_none() && velocity.is_none();
    if let Some(v) = octave {
        app.ui.studio.typing.octave = v as i32;
    }
    if let Some(v) = velocity {
        app.ui.studio.typing.velocity = v as u8;
    }
    if let Some(on) = sustain {
        set_latched(app, on);
    }
    if toggle || open.is_some() {
        let on = open.unwrap_or(!app.ui.studio.typing.open);
        app.ui.studio.typing.open = on;
        if !on {
            all_off(app);
        }
    }
    let ty = &app.ui.studio.typing;
    Ok(json!({"open": ty.open, "octave": ty.octave, "velocity": ty.velocity, "sustain": ty.sustain()}))
}
