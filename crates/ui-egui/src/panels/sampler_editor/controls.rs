//! The editor's cards of knobs, its drawn envelopes and its LFOs.

use egui::{Align2, Color32, Rect, Sense, Stroke, Ui, pos2, vec2};
use soundcraft_dsp::ParamInfo;

use super::Cx;
use crate::SoundApp;
use crate::knob::Knob;
use crate::localization::text;
use crate::theme::{Tokens, mono, regular};

fn info(id: &str) -> Option<&'static ParamInfo> {
    soundcraft_dsp::plugin_info("sampler").and_then(|i| i.param(id))
}

/// A framed group with an optional title.
pub(super) fn card(ui: &mut Ui, title: Option<&str>, add: impl FnOnce(&mut Ui)) {
    let t = Tokens::current();
    egui::Frame::new().fill(t.panel_bg2.gamma_multiply(0.6)).stroke(Stroke::new(1.0, t.border)).corner_radius(6.0).inner_margin(8.0).show(ui, |ui| {
        ui.vertical(|ui| {
            if let Some(title) = title {
                ui.label(egui::RichText::new(text(title)).font(regular(11.0)).color(t.text_dim));
            }
            add(ui);
        });
    });
}

/// A knob's radius and the width of its column.
struct Size {
    radius: f32,
    width: f32,
}

/// A knob with its name above and value below. `short` is what is printed; screen readers get the
/// parameter's own name.
fn knob_sized(app: &mut SoundApp, ui: &mut Ui, cx: &Cx, id: &str, short: &str, colour: Color32, size: Size) {
    let Size { radius, width } = size;
    let Some(p) = info(id) else { return };
    let t = Tokens::current();
    let (r, _) = ui.allocate_exact_size(vec2(width, radius * 2.0 + 38.0), Sense::hover());
    ui.painter().text(pos2(r.center().x, r.min.y), Align2::CENTER_TOP, text(short), regular(11.0), t.text);
    // A whole-number parameter keeps the fraction of a turn between frames, so that a fine drag adds up.
    let whole = crate::sampler_window::whole_number("sampler", id);
    let held = egui::Id::unique(("sampler_whole", cx.track.0, id));
    let stored = cx.get(id);
    let mut value = ui.data(|d| d.get_temp::<f32>(held)).filter(|v| whole && v.round() == stored).unwrap_or(stored);
    let center = pos2(r.center().x, r.min.y + 19.0 + radius);
    let changed = Knob::new(p, text(p.name), colour, radius).show(ui, center, &mut value).changed();
    let set = if whole { value.round() } else { value };
    // The value as a label, so that it is read out as written ("C3 (60)").
    let shown = crate::sampler_window::format_param("sampler", p, set);
    let line = Rect::from_min_max(pos2(r.min.x, r.max.y - 13.0), r.max);
    ui.put(line, egui::Label::new(egui::RichText::new(shown).font(mono(10.0)).color(t.text_dim)).extend());
    if changed {
        ui.data_mut(|d| d.insert_temp(held, value));
        if set != stored {
            cx.set(app, id, set);
        }
    }
}

fn knob(app: &mut SoundApp, ui: &mut Ui, cx: &Cx, id: &str, short: &str, colour: Color32) {
    knob_sized(app, ui, cx, id, short, colour, Size { radius: 15.0, width: 50.0 });
}

pub(super) fn small_knob(app: &mut SoundApp, ui: &mut Ui, cx: &Cx, id: &str, short: &str) {
    knob_sized(app, ui, cx, id, short, Tokens::current().accent, Size { radius: 11.0, width: 96.0 });
}

/// A list of a choice parameter's values.
pub(super) fn choice(app: &mut SoundApp, ui: &mut Ui, cx: &Cx, id: &str, label: &str) {
    let Some(p) = info(id) else { return };
    let mut i = cx.get(id).round().max(0.0) as usize;
    let before = i;
    let shown = ui.label(text(label));
    egui::ComboBox::from_id_salt(("sampler_choice", cx.track.0, id))
        .selected_text(text(p.choices.get(i).copied().unwrap_or("?")))
        .show_ui(ui, |ui| {
            for (n, c) in p.choices.iter().enumerate() {
                ui.selectable_value(&mut i, n, text(c));
            }
        })
        .response
        .labelled_by(shown.id);
    if i != before {
        cx.set(app, id, i as f32);
    }
}

pub(super) fn toggle(app: &mut SoundApp, ui: &mut Ui, cx: &Cx, id: &str, label: &str) {
    let mut on = cx.get(id) >= 0.5;
    if ui.checkbox(&mut on, text(label)).changed() {
        cx.set(app, id, if on { 1.0 } else { 0.0 });
    }
}

/// An envelope as a shape with a handle at the end of attack, of decay and of release.
fn envelope(app: &mut SoundApp, ui: &mut Ui, cx: &Cx, ids: [&str; 4], name: &str, colour: Color32, width: f32) {
    let t = Tokens::current();
    let [Some(a), Some(d), Some(s), Some(r)] = ids.map(info) else { return };
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 70.0), Sense::drag());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, text(name)));
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, t.playlist_bg);
    let area = rect.shrink(6.0);
    let w = area.width();
    let share = |p: &ParamInfo, id: &str| p.to_normalized(cx.get(id));
    let sustain = (cx.get(ids[2]) / 100.0).clamp(0.0, 1.0);
    let top = area.min.y;
    let y = |level: f32| area.max.y - level * area.height();
    let attack_x = area.min.x + 0.28 * w * share(a, ids[0]);
    let decay_x = attack_x + 0.28 * w * share(d, ids[1]);
    let hold_x = decay_x + 0.16 * w;
    let release_x = hold_x + 0.28 * w * share(r, ids[3]);
    let points =
        [pos2(area.min.x, area.max.y), pos2(attack_x, top), pos2(decay_x, y(sustain)), pos2(hold_x, y(sustain)), pos2(release_x, area.max.y)];
    let mut fill = egui::Mesh::default();
    for pair in points.windows(2) {
        let [p0, p1] = [pair[0], pair[1]];
        let base = fill.vertices.len() as u32;
        for p in [p0, p1, pos2(p1.x, area.max.y), pos2(p0.x, area.max.y)] {
            fill.colored_vertex(p, colour.gamma_multiply(0.18));
        }
        fill.add_triangle(base, base + 1, base + 2);
        fill.add_triangle(base, base + 2, base + 3);
    }
    painter.add(fill);
    painter.add(egui::Shape::line(points.to_vec(), Stroke::new(1.8, colour)));
    let handles = [points[1], points[2], points[4]];
    let grab = resp.id.with("handle");
    if resp.drag_started()
        && let Some(at) = ui.input(|i| i.pointer.press_origin()).or(resp.interact_pointer_pos())
    {
        let near = handles.iter().enumerate().map(|(i, h)| (i, h.distance(at))).min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((i, _)) = near.filter(|n| n.1 < 24.0) {
            ui.data_mut(|d| d.insert_temp(grab, i));
        }
    }
    let held = ui.data(|d| d.get_temp::<usize>(grab));
    for (i, h) in handles.iter().enumerate() {
        painter.circle(*h, if held == Some(i) { 5.0 } else { 3.5 }, t.playlist_bg, Stroke::new(1.5, colour));
    }
    if resp.dragged()
        && let Some(i) = held
    {
        let by = resp.drag_delta();
        let moved = |p: &ParamInfo, id: &str| p.from_normalized(p.to_normalized(cx.get(id)) + by.x / (0.28 * w));
        match i {
            0 => cx.set(app, ids[0], moved(a, ids[0])),
            1 => {
                if by.x != 0.0 {
                    cx.set(app, ids[1], moved(d, ids[1]));
                }
                if by.y != 0.0 {
                    cx.set(app, ids[2], s.clamp((sustain - by.y / area.height()) * 100.0));
                }
            }
            _ => cx.set(app, ids[3], moved(r, ids[3])),
        }
    }
    if resp.drag_stopped() {
        ui.data_mut(|d| d.remove::<usize>(grab));
    }
}

const AMP: [&str; 4] = ["attack", "decay", "sustain", "release"];
const FILTER_ENVELOPE: [&str; 4] = ["filter_attack", "filter_decay", "filter_sustain", "filter_release"];

pub(super) fn show(app: &mut SoundApp, ui: &mut Ui, cx: &Cx) {
    let t = Tokens::current();
    let (pitch, filter, amp, lfo) = (t.studio.play_on, t.studio.cycle_on, t.accent, t.studio.click_on);
    ui.horizontal_top(|ui| {
        card(ui, Some("Pitch"), |ui| {
            ui.set_width(204.0);
            ui.horizontal(|ui| {
                knob(app, ui, cx, "root_note", "Root", pitch);
                knob(app, ui, cx, "transpose", "Trans.", pitch);
                knob(app, ui, cx, "fine_tune", "Fine", pitch);
                knob(app, ui, cx, "glide", "Glide", pitch);
            });
            ui.horizontal(|ui| {
                knob(app, ui, cx, "bend_range", "Bend", pitch);
                ui.vertical(|ui| {
                    ui.horizontal(|ui| choice(app, ui, cx, "voice_mode", "Voices"));
                    toggle(app, ui, cx, "key_track", "Key Tracking");
                });
            });
        });
        card(ui, Some("Filter"), |ui| {
            ui.set_width(316.0);
            ui.horizontal(|ui| choice(app, ui, cx, "filter_type", "Type"));
            ui.horizontal(|ui| {
                knob(app, ui, cx, "cutoff", "Cutoff", filter);
                knob(app, ui, cx, "resonance", "Reso", filter);
                knob(app, ui, cx, "filter_env", "Env", filter);
                knob(app, ui, cx, "filter_key", "Key", filter);
                knob(app, ui, cx, "filter_vel", "Vel", filter);
            });
            envelope(app, ui, cx, FILTER_ENVELOPE, "Filter envelope", filter, 310.0);
            ui.horizontal(|ui| {
                for (id, short) in FILTER_ENVELOPE.iter().zip(["A", "D", "Sus", "R"]) {
                    knob(app, ui, cx, id, short, filter);
                }
            });
        });
        card(ui, Some("Amp"), |ui| {
            ui.set_width(316.0);
            ui.horizontal(|ui| {
                knob(app, ui, cx, "level", "Level", amp);
                knob(app, ui, cx, "pan", "Pan", amp);
                knob(app, ui, cx, "velocity", "Velocity", amp);
            });
            envelope(app, ui, cx, AMP, "Amp envelope", amp, 310.0);
            ui.horizontal(|ui| {
                for (id, short) in AMP.iter().zip(["A", "D", "Sus", "R"]) {
                    knob(app, ui, cx, id, short, amp);
                }
            });
        });
    });
    ui.horizontal_top(|ui| {
        for n in ["1", "2"] {
            card(ui, Some(if n == "1" { "LFO 1" } else { "LFO 2" }), |ui| {
                ui.set_width(432.0);
                let id = |what: &str| format!("lfo{n}_{what}");
                ui.horizontal(|ui| {
                    choice(app, ui, cx, &id("shape"), "Shape");
                    choice(app, ui, cx, &id("sync"), "Sync");
                    toggle(app, ui, cx, &id("retrigger"), "Retrigger");
                });
                ui.horizontal(|ui| {
                    ui.add_enabled_ui(cx.get(&id("sync")) < 0.5, |ui| knob(app, ui, cx, &id("rate"), "Rate", lfo));
                    ui.add_space(12.0);
                    knob(app, ui, cx, &id("pitch"), "Pitch", lfo);
                    knob(app, ui, cx, &id("cutoff"), "Cutoff", lfo);
                    knob(app, ui, cx, &id("amp"), "Volume", lfo);
                    knob(app, ui, cx, &id("pan"), "Pan", lfo);
                    shape(ui, cx.get(&id("shape")).round() as usize, lfo);
                });
            });
        }
    });
}

/// The LFO's shape, two cycles of it.
fn shape(ui: &mut Ui, shape: usize, colour: Color32) {
    let (r, resp) = ui.allocate_exact_size(vec2(72.0, 40.0), Sense::hover());
    let name = soundcraft_dsp::plugin_info("sampler").and_then(|i| i.param("lfo1_shape")).and_then(|p| p.choices.get(shape)).copied().unwrap_or("");
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, text(name)));
    ui.painter().rect_filled(r, 4.0, Tokens::current().playlist_bg);
    let area = Rect::from_center_size(r.center(), r.size() - vec2(8.0, 10.0));
    let level = |x: f32| {
        let f = (x * 2.0).fract();
        match shape {
            1 => 1.0 - 4.0 * ((f + 0.25).fract() - 0.5).abs(),
            2 => 2.0 * f - 1.0,
            3 => 1.0 - 2.0 * f,
            4 => {
                if f < 0.5 {
                    1.0
                } else {
                    -1.0
                }
            }
            // Held random steps, for the look of it.
            5 => [0.3, -0.8, 0.9, -0.2, 0.55, -0.55, 0.1, 0.75].get((x * 8.0) as usize).copied().unwrap_or(0.0),
            _ => (f * std::f32::consts::TAU).sin(),
        }
    };
    let line =
        (0..=96).map(|i| i as f32 / 96.0).map(|x| pos2(area.min.x + x * area.width(), area.center().y - level(x.min(0.999)) * area.height() / 2.0));
    ui.painter().add(egui::Shape::line(line.collect(), Stroke::new(1.5, colour)));
}
