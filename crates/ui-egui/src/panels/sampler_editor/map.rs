//! The zone map: zones over keys (across) and velocities (up), their settings and audio.

use egui::{Align2, CursorIcon, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use serde_json::{Value, json};
use soundcraft_model::{SamplerLoop, SamplerZone};

use super::{Cx, controls, pick, run_merged, wave};
use crate::SoundApp;
use crate::localization::text;
use crate::theme::{Tokens, mono, regular};

const HEIGHT: f32 = 170.0;

#[derive(Debug, Clone, Copy)]
enum Edge {
    Body,
    Left,
    Right,
    Top,
    Bottom,
}

fn edit(app: &mut SoundApp, cx: &Cx, zone: u64, fields: Value, what: &str) {
    let mut params = fields;
    if let Some(o) = params.as_object_mut() {
        o.insert("track".into(), json!(cx.track.0));
        o.insert("zone".into(), json!(zone));
    }
    run_merged(app, "sampler.set_zone", &params, &format!("sampler_zone:{}:{zone}:{what}", cx.track.0));
}

pub(super) fn show(app: &mut SoundApp, ui: &mut Ui, cx: &Cx) {
    let chosen_id = egui::Id::unique(("sampler_zone_chosen", cx.track.0));
    let mut chosen = ui.data(|d| d.get_temp::<u64>(chosen_id)).unwrap_or(0);
    let zones = &cx.program.zones;
    if !zones.iter().any(|z| z.id == chosen) {
        chosen = zones.first().map_or(0, |z| z.id);
    }
    buttons(app, ui, cx, chosen);
    grid(app, ui, cx, &mut chosen);
    ui.data_mut(|d| d.insert_temp(chosen_id, chosen));
    if let Some(z) = zones.iter().find(|z| z.id == chosen) {
        settings(app, ui, cx, z);
        wave::zone(app, ui, cx, z);
    }
}

fn buttons(app: &mut SoundApp, ui: &mut Ui, cx: &Cx, chosen: u64) {
    ui.horizontal(|ui| {
        let can = app.services.pick_open.is_some();
        if ui.add_enabled(can, egui::Button::new(text("Add Zone…"))).clicked()
            && let Some(path) = pick(app, "sampler.add_zone")
        {
            let _ = app.run("sampler.add_zone", json!({"track": cx.track.0, "path": path}));
        }
        let folder = ui.add_enabled(can, egui::Button::new(text("Map a Folder…")));
        if folder
            .on_hover_text(text("Pick any file: every audio file beside it becomes a zone, placed by the note in its name or its pitch."))
            .clicked()
            && let Some(path) = pick(app, "sampler.auto_map")
            && let Some(parent) = std::path::Path::new(&path).parent().and_then(std::path::Path::to_str)
            && let Ok(v) = app.run("sampler.auto_map", json!({"track": cx.track.0, "folder": parent}))
        {
            let zones = v.get("zones").and_then(Value::as_u64).unwrap_or(0);
            let skipped = v.get("unpitched").and_then(Value::as_array).map_or(0, Vec::len);
            app.ui.say(crate::localized_format!("{zones} zones mapped, {skipped} files without a note left out", zones = zones, skipped = skipped));
        }
        if ui.add_enabled(chosen != 0, egui::Button::new(text("Remove Zone"))).clicked() {
            let _ = app.run("sampler.remove_zone", json!({"track": cx.track.0, "zone": chosen}));
        }
        if ui.add_enabled(cx.ins.sample.is_some(), egui::Button::new(text("Zone from Sample"))).clicked() {
            let _ = app.run(
                "sampler.add_zone",
                json!({"track": cx.track.0, "source": cx.ins.sample.map(|s| s.0), "root": cx.get("root_note").round() as u64}),
            );
        }
        ui.label(egui::RichText::new(crate::localized_format!("{n} zones", n = cx.program.zones.len())).color(Tokens::current().text_dim));
    });
}

fn grid(app: &mut SoundApp, ui: &mut Ui, cx: &Cx, chosen: &mut u64) {
    let t = Tokens::current();
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::click_and_drag());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, text("Key and velocity map")));
    let p = ui.painter_at(r);
    p.rect_filled(r, 6.0, t.playlist_bg);
    let kw = r.width() / 128.0;
    let vh = r.height() / 127.0;
    for c in (0..=120).step_by(12) {
        let x = r.min.x + c as f32 * kw;
        p.line_segment([pos2(x, r.min.y), pos2(x, r.max.y)], Stroke::new(1.0, t.border_light.gamma_multiply(0.5)));
        p.text(pos2(x + 2.0, r.max.y - 2.0), Align2::LEFT_BOTTOM, soundcraft_midi::note_name(c as u8), regular(9.0), t.text_dim);
    }
    if cx.program.zones.is_empty() {
        p.text(r.center(), Align2::CENTER_CENTER, text("No zones yet. Add a zone or map a folder."), regular(13.0), t.text_dim);
    }
    let rect_of = |z: &SamplerZone| {
        Rect::from_min_max(
            pos2(r.min.x + f32::from(z.key_low) * kw, r.max.y - f32::from(z.vel_high) * vh),
            pos2(r.min.x + f32::from(z.key_high.saturating_add(1)) * kw, r.max.y - f32::from(z.vel_low.saturating_sub(1)) * vh),
        )
    };
    for z in &cx.program.zones {
        let k = rect_of(z);
        let on = z.id == *chosen;
        p.rect_filled(k, 3.0, t.accent.gamma_multiply(if on { 0.45 } else { 0.18 }));
        p.rect_stroke(k, 3.0, Stroke::new(if on { 2.0 } else { 1.0 }, t.accent), StrokeKind::Inside);
        let root = r.min.x + (f32::from(z.root) + 0.5) * kw;
        p.circle_filled(pos2(root, k.center().y), 3.0, t.text);
        ui.painter_at(k.intersect(r)).text(k.left_top() + vec2(4.0, 2.0), Align2::LEFT_TOP, &z.name, regular(10.0), t.text);
    }
    // The topmost zone under the pointer, and which of its edges.
    let current = *chosen;
    let at_zone = |at: egui::Pos2| {
        let z = cx.program.zones.iter().rev().filter(|z| rect_of(z).contains(at)).max_by_key(|z| z.id == current)?;
        let k = rect_of(z);
        let edge = if at.x - k.min.x < 5.0 {
            Edge::Left
        } else if k.max.x - at.x < 5.0 {
            Edge::Right
        } else if at.y - k.min.y < 5.0 {
            Edge::Top
        } else if k.max.y - at.y < 5.0 {
            Edge::Bottom
        } else {
            Edge::Body
        };
        Some((z.id, edge))
    };
    if let Some((_, edge)) = resp.hover_pos().and_then(at_zone) {
        ui.ctx().set_cursor_icon(match edge {
            Edge::Left | Edge::Right => CursorIcon::ResizeHorizontal,
            Edge::Top | Edge::Bottom => CursorIcon::ResizeVertical,
            Edge::Body => CursorIcon::Grab,
        });
    }
    let drag = resp.id.with("drag");
    if let Some(at) = ui.input(|i| i.pointer.press_origin()).filter(|_| resp.drag_started() || resp.clicked())
        && let Some((id, edge)) = at_zone(at)
        && let Some(z) = cx.program.zones.iter().find(|z| z.id == id)
    {
        *chosen = id;
        ui.data_mut(|d| d.insert_temp(drag, (at, edge, z.clone())));
    }
    if let Some(at) = resp.interact_pointer_pos().filter(|_| resp.clicked())
        && let Some((id, _)) = at_zone(at)
    {
        *chosen = id;
        if let Some(z) = cx.program.zones.iter().find(|z| z.id == id) {
            let velocity = ((r.max.y - at.y) / vh).clamp(1.0, 127.0) as u8;
            crate::panels::midi_editor::audition_tap(app, cx.track, z.root.clamp(z.key_low, z.key_high), velocity);
        }
    }
    if resp.dragged()
        && let Some((from, edge, z)) = ui.data(|d| d.get_temp::<(egui::Pos2, Edge, SamplerZone)>(drag))
        && let Some(at) = resp.interact_pointer_pos()
    {
        let keys = ((at.x - from.x) / kw).round() as i32;
        let vels = ((from.y - at.y) / vh).round() as i32;
        let key = |k: u8, by: i32| (i32::from(k) + by).clamp(0, 127);
        let vel = |v: u8, by: i32| (i32::from(v) + by).clamp(1, 127);
        let fields = match edge {
            Edge::Left => json!({"key_low": key(z.key_low, keys).min(i32::from(z.key_high))}),
            Edge::Right => json!({"key_high": key(z.key_high, keys).max(i32::from(z.key_low))}),
            Edge::Top => json!({"vel_high": vel(z.vel_high, vels).max(i32::from(z.vel_low))}),
            Edge::Bottom => json!({"vel_low": vel(z.vel_low, vels).min(i32::from(z.vel_high))}),
            Edge::Body => {
                let keys = keys.clamp(-i32::from(z.key_low), 127 - i32::from(z.key_high));
                json!({"key_low": key(z.key_low, keys), "key_high": key(z.key_high, keys), "root": key(z.root, keys)})
            }
        };
        edit(app, cx, z.id, fields, "drag");
    }
    if resp.drag_stopped() {
        ui.data_mut(|d| d.remove::<(egui::Pos2, Edge, SamplerZone)>(drag));
    }
    // By keyboard and for screen readers: the zones as a row of choices.
    egui::ScrollArea::horizontal().id_salt("sampler_zone_list").show(ui, |ui| {
        ui.horizontal(|ui| {
            for z in &cx.program.zones {
                let range = format!("{} ({}–{})", z.name, soundcraft_midi::note_name(z.key_low), soundcraft_midi::note_name(z.key_high));
                if ui.selectable_label(z.id == *chosen, egui::RichText::new(range).font(mono(11.0))).clicked() {
                    *chosen = z.id;
                }
            }
        });
    });
}

/// One number of a zone, as a field to drag or type.
struct Field {
    key: &'static str,
    label: &'static str,
    value: f32,
    range: std::ops::RangeInclusive<f32>,
    /// Shown as a note name.
    note: bool,
}

fn number(app: &mut SoundApp, ui: &mut Ui, cx: &Cx, z: &SamplerZone, field: Field) {
    let Field { key, label, value, range, note } = field;
    let mut x = value;
    let whole = note || matches!(key, "vel_low" | "vel_high" | "choke");
    let shown = ui.label(text(label));
    let mut drag = egui::DragValue::new(&mut x).range(range).speed(if note { 0.2 } else { 0.25 });
    if note {
        drag = drag.custom_formatter(|v, _| soundcraft_midi::note_name(v.round() as u8)).fixed_decimals(0);
    } else {
        drag = drag.max_decimals(if whole { 0 } else { 2 });
    }
    if ui.add(drag).labelled_by(shown.id).changed() {
        let mut fields = json!({});
        if let Some(o) = fields.as_object_mut() {
            o.insert(key.into(), if whole { json!(x.round() as i64) } else { json!(x) });
        }
        edit(app, cx, z.id, fields, key);
    }
}

fn settings(app: &mut SoundApp, ui: &mut Ui, cx: &Cx, z: &SamplerZone) {
    controls::card(ui, None, |ui| {
        ui.horizontal(|ui| {
            number(app, ui, cx, z, Field { key: "root", label: "Root", value: f32::from(z.root), range: 0.0..=127.0, note: true });
            number(app, ui, cx, z, Field { key: "key_low", label: "Low key", value: f32::from(z.key_low), range: 0.0..=127.0, note: true });
            number(app, ui, cx, z, Field { key: "key_high", label: "High key", value: f32::from(z.key_high), range: 0.0..=127.0, note: true });
            number(app, ui, cx, z, Field { key: "vel_low", label: "Low vel.", value: f32::from(z.vel_low), range: 1.0..=127.0, note: false });
            number(app, ui, cx, z, Field { key: "vel_high", label: "High vel.", value: f32::from(z.vel_high), range: 1.0..=127.0, note: false });
            number(app, ui, cx, z, Field { key: "tune", label: "Tune", value: z.tune, range: -48.0..=48.0, note: false });
            number(app, ui, cx, z, Field { key: "gain_db", label: "Gain dB", value: z.gain_db, range: -48.0..=24.0, note: false });
            number(app, ui, cx, z, Field { key: "pan", label: "Pan", value: z.pan, range: -1.0..=1.0, note: false });
        });
        ui.horizontal(|ui| {
            let loops =
                [(SamplerLoop::Off, "off", "Off"), (SamplerLoop::Forward, "forward", "Forward"), (SamplerLoop::PingPong, "ping_pong", "Ping-Pong")];
            let mut mode = z.loop_mode;
            let label = ui.label(text("Loop"));
            egui::ComboBox::from_id_salt(("sampler_zone_loop", cx.track.0))
                .selected_text(text(loops.iter().find(|l| l.0 == mode).map_or("Off", |l| l.2)))
                .show_ui(ui, |ui| {
                    for (value, _, name) in loops {
                        ui.selectable_value(&mut mode, value, text(name));
                    }
                })
                .response
                .labelled_by(label.id);
            if mode != z.loop_mode {
                edit(app, cx, z.id, json!({"loop_mode": loops.iter().find(|l| l.0 == mode).map_or("off", |l| l.1)}), "loop_mode");
            }
            for (key, label, on) in [("one_shot", "One Shot", z.one_shot), ("reverse", "Reverse", z.reverse)] {
                let mut x = on;
                if ui.checkbox(&mut x, text(label)).changed() {
                    let mut fields = json!({});
                    if let Some(o) = fields.as_object_mut() {
                        o.insert(key.into(), json!(x));
                    }
                    edit(app, cx, z.id, fields, key);
                }
            }
            number(app, ui, cx, z, Field { key: "choke", label: "Choke group", value: f32::from(z.choke), range: 0.0..=16.0, note: false });
        });
    });
}
