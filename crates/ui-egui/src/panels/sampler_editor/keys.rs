//! A keyboard to try the Sampler with, showing which keys have sound.

use egui::{Align2, Color32, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

use super::{Cx, Tab};
use crate::SoundApp;
use crate::localization::text;
use crate::theme::{Tokens, regular};

const HEIGHT: f32 = 66.0;
/// White keys on show: seven octaves.
const WHITES: u8 = 49;
/// The lowest key drawn (C0).
const LOW: u8 = 24;
const BLACK: [bool; 12] = [false, true, false, true, false, false, true, false, true, false, true, false];

/// Whether a note on `key` would sound.
fn mapped(cx: &Cx, key: u8) -> bool {
    if cx.tab == Tab::Slice || cx.get("play_mode").round() == 2.0 {
        let first = cx.get("slice_root").round() as usize;
        return usize::from(key).checked_sub(first).is_some_and(|i| i < cx.program.slices.len().max(1));
    }
    if !cx.program.zones.is_empty() {
        return cx.program.zones.iter().any(|z| (z.key_low..=z.key_high).contains(&key));
    }
    f32::from(key) >= cx.get("key_low") && f32::from(key) <= cx.get("key_high")
}

pub(super) fn show(app: &mut SoundApp, ui: &mut Ui, cx: &Cx) {
    let t = Tokens::current();
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::click_and_drag());
    let white = r.width() / f32::from(WHITES);
    let mut blacks = Vec::new();
    let mut keys = Vec::new();
    let mut n = 0u8;
    for key in LOW.. {
        if BLACK[usize::from(key % 12)] {
            let x = r.min.x + f32::from(n) * white;
            blacks.push((key, Rect::from_min_size(pos2(x - white * 0.32, r.min.y), vec2(white * 0.64, HEIGHT * 0.6))));
        } else if n < WHITES {
            keys.push((key, Rect::from_min_size(pos2(r.min.x + f32::from(n) * white, r.min.y), vec2(white, HEIGHT))));
            n += 1;
        } else {
            break;
        }
    }
    let under = |at: egui::Pos2| blacks.iter().chain(&keys).find(|(_, k)| k.contains(at)).map(|(key, _)| *key);
    // The key the keyboard is on.
    let cursor_id = resp.id.with("cursor");
    let mut cursor = ui.data(|d| d.get_temp::<u8>(cursor_id)).unwrap_or(60);
    if resp.has_focus() {
        ui.memory_mut(|m| m.set_focus_lock_filter(resp.id, egui::EventFilter { horizontal_arrows: true, ..Default::default() }));
        let by = ui.input(|i| i.num_presses(egui::Key::ArrowRight) as i32 - i.num_presses(egui::Key::ArrowLeft) as i32);
        cursor = (i32::from(cursor) + by).clamp(i32::from(LOW), 107) as u8;
        if ui.input(|i| i.key_pressed(egui::Key::Enter) || i.key_pressed(egui::Key::Space)) {
            crate::panels::midi_editor::audition_tap(app, cx.track, cursor, 100);
        }
        ui.data_mut(|d| d.insert_temp(cursor_id, cursor));
    }
    if resp.is_pointer_button_down_on()
        && let Some(at) = resp.interact_pointer_pos()
        && let Some(key) = under(at)
    {
        crate::panels::midi_editor::audition_hold(app, cx.track, key);
    }
    let sounding = app.midi.audition.sounding(cx.track);
    let name = format!("{}: {}", text("Keyboard"), soundcraft_midi::note_name(cursor));
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
    let p = ui.painter_at(r);
    let slicing = cx.get("play_mode").round() == 2.0;
    let paint = |key: u8, k: Rect, base: Color32| {
        let on = sounding == Some(key);
        p.rect_filled(k.shrink2(vec2(0.5, 0.0)), 2.0, if on { t.accent } else { base });
        p.rect_stroke(k.shrink2(vec2(0.5, 0.0)), 2.0, Stroke::new(1.0, t.border), StrokeKind::Inside);
        if mapped(cx, key) {
            let dot = pos2(k.center().x, k.max.y - 6.0);
            p.circle_filled(dot, 2.5, if on { t.ink_on(t.accent) } else { t.accent });
        }
        if resp.has_focus() && key == cursor {
            p.rect_stroke(k, 2.0, Stroke::new(2.0, t.playhead), StrokeKind::Inside);
        }
    };
    for (key, k) in &keys {
        paint(*key, *k, t.on_selection);
        let first_slice = slicing && *key == cx.get("slice_root").round() as u8;
        if key % 12 == 0 || first_slice {
            p.text(
                pos2(k.center().x, k.max.y - 17.0),
                Align2::CENTER_CENTER,
                soundcraft_midi::note_name(*key),
                regular(9.0),
                t.ink_on(t.on_selection),
            );
        }
    }
    for (key, k) in &blacks {
        paint(*key, *k, t.text_dark);
    }
}
