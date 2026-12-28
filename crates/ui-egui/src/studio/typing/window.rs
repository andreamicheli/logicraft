//! The Musical Typing window: a piano with the key that plays each note, the octave, the velocity and the pedal.

use super::{Action, Holder, NOTES, OCTAVES, direct_track};
use crate::SoundApp;
use crate::localization::text;
use crate::theme::Tokens;
use egui::{Align2, Key, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use serde_json::json;

const WHITE: egui::Vec2 = vec2(38.0, 108.0);
/// Which of the note keys are black.
const BLACK: [bool; 18] = [false, true, false, true, false, false, true, false, true, false, true, false, false, true, false, true, false, false];

fn run(app: &mut SoundApp, params: serde_json::Value) {
    if let Err(e) = app.run("studio.musical_typing", params) {
        app.ui.say(e);
    }
}

pub(in crate::studio) fn show(app: &mut SoundApp, ctx: &egui::Context) {
    let ty = &mut app.ui.studio.typing;
    ty.names.show(ctx, ty.open);
    if !ty.open {
        return;
    }
    let mut open = true;
    let area = ctx.content_rect();
    egui::Window::new(text("Musical Typing"))
        .id(egui::Id::unique("studio_musical_typing"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_pos(pos2(area.center().x - 220.0, area.min.y + 130.0))
        .show(ctx, |ui| content(app, ui));
    if !open {
        run(app, json!({"open": false}));
    }
}

/// What the note key `i` is called on this keyboard.
fn printed(app: &SoundApp, i: usize) -> String {
    NOTES.get(i).map_or(String::new(), |k| app.ui.studio.typing.names.name(*k))
}

fn content(app: &mut SoundApp, ui: &mut Ui) {
    let t = Tokens::current();
    ui.spacing_mut().item_spacing.y = 6.0;
    destination(app, ui);
    piano(app, ui);
    ui.horizontal(|ui| {
        let ty = &app.ui.studio.typing;
        let (octave, velocity, sustain) = (ty.octave, ty.velocity, ty.latched);
        let [z, x, c, v, b] = [Key::Z, Key::X, Key::C, Key::V, Key::B].map(|k| ty.names.name(k));
        let first = ty.pitch(0).map(soundcraft_midi::note_name).unwrap_or_default();
        ui.label(text("Octave"));
        for (label, name, by) in [
            ("−", crate::localized_format!("Lower octave, key {key}", key = z), -1),
            ("+", crate::localized_format!("Higher octave, key {key}", key = x), 1),
        ] {
            let to = octave + by;
            let resp = ui.add_enabled(OCTAVES.contains(&to), egui::Button::new(label).min_size(vec2(24.0, 20.0)));
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
            if resp.on_hover_text(name).clicked() {
                super::act(app, Key::Z, Action::Octave(by));
            }
            if by < 0 {
                ui.add_sized(vec2(34.0, 20.0), egui::Label::new(egui::RichText::new(&first).font(crate::theme::mono(12.0))));
            }
        }
        ui.add_space(10.0);
        ui.label(text("Velocity"));
        let mut value = i32::from(velocity);
        ui.spacing_mut().slider_width = 90.0;
        let slider = egui::Slider::new(&mut value, 1..=127);
        let hint = crate::localized_format!("Velocity of the typed notes, keys {softer} and {harder}", softer = c, harder = v);
        if crate::widgets::add_slider(ui, slider).accessible_name(&hint).on_hover_text(&hint).changed() {
            run(app, json!({"velocity": value}));
        }
        ui.add_space(10.0);
        let id = ui.scope_id().with("typing_sustain");
        let name = crate::localized_format!("Sustain: hold the notes, or hold key {key} while you play", key = b);
        if let Some(on) = crate::studio::value::tri_check(ui, id, &name, text("Sustain"), Some(sustain)) {
            run(app, json!({"sustain": on}));
        }
    });
    let [z, x, c, v, b] = [Key::Z, Key::X, Key::C, Key::V, Key::B].map(|k| app.ui.studio.typing.names.name(k));
    let help = crate::localized_format!(
        "{lower} and {higher} change the octave, {softer} and {harder} the velocity, {sustain} sustains, 1 and 2 bend, 3 to 8 set the modulation.",
        lower = z,
        higher = x,
        softer = c,
        harder = v,
        sustain = b
    );
    ui.label(egui::RichText::new(help).font(crate::theme::regular(11.0)).color(t.text_dim));
}

/// Which track the keys play, or why nothing will sound.
fn destination(app: &SoundApp, ui: &mut Ui) {
    let s = app.engine.session();
    let listening: Vec<&str> = s.tracks.iter().filter(|t| t.kind.is_midi() && soundcraft_mix::midi_thru(t)).map(|t| t.name.as_str()).collect();
    let say = if !listening.is_empty() {
        crate::localized_format!("Plays {tracks}. Record records what you type.", tracks = listening.join(", "))
    } else if let Some(t) = direct_track(app).and_then(|id| s.track(id)) {
        crate::localized_format!("Plays {track}. Record-enable the track to record what you type.", track = t.name)
    } else {
        text("Select or record-enable an instrument track to hear the keys.").to_owned()
    };
    ui.label(egui::RichText::new(say).font(crate::theme::regular(11.5)));
}

fn piano(app: &mut SoundApp, ui: &mut Ui) {
    let t = Tokens::current();
    let whites = BLACK.iter().filter(|b| !**b).count();
    // Not a stop for Tab: the computer keyboard plays the same keys.
    let sense = Sense::CLICK | Sense::DRAG;
    let (r, resp) = ui.allocate_exact_size(vec2(WHITE.x * whites as f32, WHITE.y), sense);
    let first = app.ui.studio.typing.pitch(0).map(soundcraft_midi::note_name).unwrap_or_default();
    let name = crate::localized_format!("Piano from {note}: the keys A to the second right of L play it", note = first);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, &name));
    let mut keys: Vec<(usize, Rect)> = Vec::with_capacity(NOTES.len());
    let mut x = r.min.x;
    for (i, black) in BLACK.iter().enumerate() {
        if *black {
            keys.push((i, Rect::from_center_size(pos2(x, r.min.y + 33.0), vec2(26.0, 66.0))));
        } else {
            keys.push((i, Rect::from_min_size(pos2(x, r.min.y), WHITE)));
            x += WHITE.x;
        }
    }
    // The black keys lie over the white ones.
    keys.sort_by_key(|(i, _)| BLACK.get(*i).copied().unwrap_or(false));
    let under = resp
        .interact_pointer_pos()
        .filter(|_| resp.is_pointer_button_down_on())
        .and_then(|p| keys.iter().rev().find(|(_, k)| k.contains(p)))
        .and_then(|(i, _)| app.ui.studio.typing.pitch(*i));
    let held = app.ui.studio.typing.held.get(&Holder::Pointer).map(|h| h.0);
    if under != held {
        match under {
            Some(pitch) => super::press(app, Holder::Pointer, pitch),
            None => super::release(app, Holder::Pointer),
        }
    }
    for (i, k) in keys {
        let black = BLACK.get(i).copied().unwrap_or(false);
        let pitch = app.ui.studio.typing.pitch(i);
        let lit = pitch.is_some_and(|p| app.ui.studio.typing.sounds(p));
        let fill = match (lit, black) {
            (true, _) => t.accent,
            (false, true) => t.studio.black_key,
            (false, false) => t.studio.white_key,
        };
        ui.painter().rect(k.shrink(0.5), 3.0, fill, Stroke::new(1.0, t.border), StrokeKind::Inside);
        let ink = t.ink_on(fill);
        if pitch.is_some() {
            let at = pos2(k.center().x, k.max.y - 13.0);
            ui.painter().text(at, Align2::CENTER_CENTER, printed(app, i), crate::theme::bold(13.0), ink);
        }
        if let Some(p) = pitch.filter(|p| p % 12 == 0) {
            let at = pos2(k.center().x, k.max.y - 30.0);
            ui.painter().text(at, Align2::CENTER_CENTER, soundcraft_midi::note_name(p), crate::theme::regular(10.0), ink);
        }
    }
}
