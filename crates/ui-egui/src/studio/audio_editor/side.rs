//! The inspector beside the region: its gain and fades, its Warp quantize, or what Tune does to the selected notes.

use super::{Mode, notes};
use crate::SoundApp;
use crate::studio::controls::menu_button;
use crate::studio::inspector::field;
use crate::studio::piano_roll::SCALE_NAMES;
use crate::studio::warp::run;
use crate::theme::Tokens;
use crate::widgets::show_focus;
use egui::{Rect, Sense, Ui, vec2};
use serde_json::json;
use soundcraft_model::{Clip, Fade, FadeShape, Track};
use soundcraft_time::Samples;
use std::ops::RangeInclusive;

const ROOTS: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];

/// The scales `tune.quantize` takes: id and name.
pub(super) fn scales() -> impl Iterator<Item = (&'static str, &'static str)> {
    std::iter::once(("chromatic", "Chromatic")).chain(SCALE_NAMES)
}

/// The inspector's button in the menu row.
pub(super) fn toggle(ui: &mut Ui, shown: bool) -> bool {
    let t = Tokens::current();
    let (r, _) = ui.allocate_exact_size(vec2(24.0, 19.0), Sense::hover());
    let resp = ui.interact(r, ui.scope_id().with("audio_inspector"), Sense::click());
    let name = crate::localization::text("Audio editor inspector");
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, shown, name));
    if shown || resp.hovered() {
        ui.painter().rect_filled(r, 4.0, if shown { t.accent } else { t.button });
    }
    let ink = if shown { t.ink_on(t.accent) } else { t.text };
    crate::studio::icons::draw(ui.painter(), r.shrink(3.0), crate::studio::icons::Icon::Inspector, ink);
    show_focus(ui.painter(), r, &resp);
    resp.on_hover_text(name).clicked()
}

pub(super) fn show(app: &mut SoundApp, ui: &mut Ui, r: Rect, track: &Track, clip: &Clip) {
    let t = Tokens::current();
    ui.painter().rect_filled(r, 0.0, t.panel_bg);
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt("audio_inspector").max_rect(r));
    child.set_clip_rect(r);
    child.spacing_mut().item_spacing.y = 0.0;
    egui::ScrollArea::vertical().id_salt("studio_audio_inspector").auto_shrink([false, false]).show(&mut child, |ui| {
        if app.ui.studio.editor.audio.file {
            super::file::side(app, ui, clip);
            return;
        }
        match app.ui.studio.editor.audio.show {
            Mode::Region => section(ui, "Region", |ui| region(app, ui, clip)),
            Mode::Warp => section(ui, "Region", |ui| {
                if soundcraft_engine::warp::algorithm(track).is_none() {
                    caption(ui, "Warp is off for this track.");
                }
                crate::studio::warp::follow_row(app, ui, &[clip]);
                if crate::studio::warp::follows(app.engine.session(), clip) {
                    crate::studio::region_inspector::quantize_rows(app, ui, &[clip]);
                }
            }),
            Mode::Tune => {
                section(ui, "Scale Quantize", |ui| scale(app, ui, clip));
                section(ui, "Notes", |ui| tune(app, ui, clip));
            }
        }
    });
}

pub(super) fn section(ui: &mut Ui, title: &'static str, body: impl FnOnce(&mut Ui)) {
    let t = Tokens::current();
    let w = ui.available_width();
    egui::Frame::NONE.fill(t.studio.card).inner_margin(egui::Margin::symmetric(8, 6)).show(ui, |ui| {
        ui.set_width(w - 16.0);
        ui.spacing_mut().item_spacing = vec2(6.0, 5.0);
        ui.label(egui::RichText::new(crate::localization::text(title)).font(crate::theme::bold(11.5)).color(t.text));
        body(ui);
    });
    ui.add_space(1.0);
}

fn caption(ui: &mut Ui, say: &'static str) {
    let say = crate::localization::text(say);
    ui.label(egui::RichText::new(say).font(crate::theme::regular(11.0)).color(Tokens::current().text_dim));
}

/// What a number's row is.
pub(super) struct Number {
    pub(super) label: &'static str,
    pub(super) name: &'static str,
    pub(super) range: RangeInclusive<f64>,
    pub(super) speed: f64,
    pub(super) decimals: usize,
    pub(super) suffix: &'static str,
}

/// A row with a number. Dragging or typing changes the row alone; the new value comes back once, when it is settled,
/// because it can take a while to render.
pub(super) fn number(ui: &mut Ui, n: &Number, now: f64) -> Option<f64> {
    let mut settled = None;
    field(ui, crate::localization::text(n.label), |ui| {
        let key = ui.scope_id().with(("studio_audio_number", n.label));
        let mut v = ui.data(|d| d.get_temp::<Option<f64>>(key)).flatten().unwrap_or(now);
        let drag = egui::DragValue::new(&mut v).range(n.range.clone()).speed(n.speed).fixed_decimals(n.decimals).suffix(n.suffix);
        let resp = ui.add(drag.update_while_editing(false)).accessible_name(crate::localization::text(n.name));
        if resp.dragged() {
            ui.data_mut(|d| d.insert_temp(key, Some(v)));
        } else {
            ui.data_mut(|d| d.insert_temp(key, None::<f64>));
            settled = (resp.drag_stopped() || resp.changed()).then_some(v).filter(|v| (v - now).abs() > 1e-6);
        }
    });
    settled
}

fn region(app: &mut SoundApp, ui: &mut Ui, clip: &Clip) {
    let id = clip.id.0;
    let gain = Number { label: "Gain", name: "Region gain", range: -60.0..=24.0, speed: 0.1, decimals: 1, suffix: " dB" };
    if let Some(db) = number(ui, &gain, f64::from(clip.gain_db)) {
        run(app, "clip.gain", &json!({"clips": [id], "db": db}));
    }
    let per_ms = app.engine.session().sample_rate.as_f64() / 1000.0;
    for (fade_in, label, name, shape_name, fade) in [
        (true, "Fade In", "Length of the fade in", "Shape of the fade in", clip.fade_in),
        (false, "Fade Out", "Length of the fade out", "Shape of the fade out", clip.fade_out),
    ] {
        let n = Number { label, name, range: 0.0..=clip.length as f64 / per_ms, speed: 2.0, decimals: 0, suffix: " ms" };
        if let Some(ms) = number(ui, &n, fade.len as f64 / per_ms) {
            let shape = if fade.len > 0 { fade.shape } else { FadeShape::SCurve };
            super::wave::set_fade(app, clip, fade_in, Fade { len: (ms * per_ms).round() as Samples, shape, ..fade });
        }
        if fade.len > 0 {
            field(ui, "", |ui| {
                let shown = crate::localization::text(fade.shape.label());
                let name = crate::localized_format!("{name}: {value}", name = crate::localization::text(shape_name), value = shown);
                menu_button(ui, shown, &name, |ui| {
                    for shape in FadeShape::ALL {
                        if ui.selectable_label(shape == fade.shape, crate::localization::text(shape.label())).clicked() {
                            super::wave::set_fade(app, clip, fade_in, Fade { shape, ..fade });
                        }
                    }
                });
            });
        }
    }
}

fn scale(app: &mut SoundApp, ui: &mut Ui, clip: &Clip) {
    let ed = &app.ui.studio.editor.audio;
    let (root, now, amount) = (usize::from(ed.root), ed.scale.clone(), ed.amount);
    let text = crate::localization::text;
    field(ui, text("Root"), |ui| {
        let shown = ROOTS.get(root).copied().unwrap_or("C");
        menu_button(ui, shown, &crate::localized_format!("Scale root: {root}", root = shown), |ui| {
            for (i, name) in ROOTS.into_iter().enumerate() {
                if ui.selectable_label(i == root, name).clicked() {
                    run(app, "studio.audio_editor", &json!({"root": i}));
                }
            }
        });
    });
    field(ui, text("Scale"), |ui| {
        let shown = text(scales().find(|s| s.0 == now).map_or("", |s| s.1));
        menu_button(ui, shown, &crate::localized_format!("Scale: {scale}", scale = shown), |ui| {
            for (id, name) in scales() {
                if ui.selectable_label(id == now, text(name)).clicked() {
                    run(app, "studio.audio_editor", &json!({"scale": id}));
                }
            }
        });
    });
    let n = Number { label: "Amount", name: "How far notes go to the scale", range: 0.0..=100.0, speed: 1.0, decimals: 0, suffix: "%" };
    if let Some(v) = number(ui, &n, amount) {
        run(app, "studio.audio_editor", &json!({"amount": v}));
    }
    ui.horizontal(|ui| {
        ui.add_space(68.0);
        let name = text("Move the selected notes, or all, to the scale");
        if ui.button(text("Quantize")).accessible_name(name).on_hover_text(name).clicked() {
            notes::quantize(app, clip);
        }
    });
}

/// What is done to the selected notes, or to all. The rows show the first one's.
fn tune(app: &mut SoundApp, ui: &mut Ui, clip: &Clip) {
    let Some((first, count, all)) = notes::chosen(app, ui, clip) else {
        caption(ui, "No notes to change yet.");
        return;
    };
    let say = if all {
        crate::localized_format!("All {n} notes", n = count)
    } else {
        crate::localized_format!("{note}, {n} selected", note = notes::pitch_name(first.pitch), n = count)
    };
    ui.label(egui::RichText::new(say).font(crate::theme::regular(11.0)).color(Tokens::current().text_dim));
    let one = count == 1;
    if one {
        let n = Number { label: "Pitch", name: "Pitch of the note, in semitones", range: 12.0..=115.0, speed: 0.01, decimals: 2, suffix: "" };
        if let Some(v) = number(ui, &n, first.pitch) {
            notes::set(app, clip, "pitch", v);
        }
    }
    let percent = |label, name, range| Number { label, name, range, speed: 1.0, decimals: 0, suffix: "%" };
    let rows = [
        (percent("Drift In", "How much of the glide into the note stays", -100.0..=300.0), "drift_in", first.drift_in * 100.0),
        (percent("Drift Out", "How much of the glide out of the note stays", -100.0..=300.0), "drift_out", first.drift_out * 100.0),
        (percent("Vibrato", "How much of the vibrato stays", 0.0..=300.0), "vibrato", first.vibrato * 100.0),
        (Number { label: "Gain", name: "Gain of the note", range: -60.0..=24.0, speed: 0.1, decimals: 1, suffix: " dB" }, "gain_db", first.gain_db),
        (
            Number { label: "Formant", name: "Formant shift in semitones", range: -12.0..=12.0, speed: 0.05, decimals: 1, suffix: "" },
            "formant",
            first.formant,
        ),
    ];
    for (n, key, now) in rows {
        if let Some(v) = number(ui, &n, now) {
            notes::set(app, clip, key, v);
        }
    }
    ui.add_space(2.0);
    let text = crate::localization::text;
    if ui.button(text("Set to Perfect Pitch")).clicked() {
        notes::on_chosen(app, clip, "tune.perfect");
    }
    if ui.button(text("Revert to Original")).clicked() {
        notes::on_chosen(app, clip, "tune.revert");
    }
}
