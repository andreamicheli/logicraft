//! The inspector's Region section: mute, loop, the region parameters of MIDI regions, gain, fades and colour. With
//! several regions selected an edit goes to all of those it applies to, and values that differ show as mixed.

use super::inspector::{field, hint, section, shown};
use super::value::{self, Change, Spec};
use crate::SoundApp;
use crate::theme::Tokens;
use egui::{Sense, Stroke, StrokeKind, Ui, vec2};
use serde_json::{Value, json};
use soundcraft_mix::RegionParams;
use soundcraft_model::chords::Follow;
use soundcraft_model::{Clip, ClipContent, FadeShape, Session};

/// The grids of `region.set_params`, with their ticks.
const GRIDS: [(&str, i64); 14] = [
    ("off", 0),
    ("1/1", 3840),
    ("1/1t", 2560),
    ("1/2", 1920),
    ("1/2t", 1280),
    ("1/4", 960),
    ("1/4t", 640),
    ("1/8", 480),
    ("1/8t", 320),
    ("1/16", 240),
    ("1/16t", 160),
    ("1/32", 120),
    ("1/32t", 80),
    ("1/64", 60),
];

/// The value all of `values` share, or `None` when they differ.
pub(super) fn common<T: PartialEq>(mut values: impl Iterator<Item = T>) -> Option<T> {
    let first = values.next()?;
    values.all(|v| v == first).then_some(first)
}

fn signed(v: f64) -> String {
    let n = v.round() as i64;
    if n > 0 { format!("+{n}") } else { format!("{n}") }
}

fn percent(v: f64) -> String {
    format!("{}%", v.round() as i64)
}

/// A command for a value being edited: drags merge into one undo step.
pub(super) fn edit(app: &mut SoundApp, step: &str, change: &Change, cmd: impl Fn(f64) -> Vec<(&'static str, Value)>) {
    let v = match change {
        Change::Live(v) | Change::Set(v) => *v,
        Change::Done => return app.engine.end_merge(),
    };
    for (id, params) in cmd(v) {
        if let Err(e) = app.engine.execute_merged(id, &params, step) {
            app.ui.say(e.to_string());
            break;
        }
    }
    if matches!(change, Change::Set(_)) {
        app.engine.end_merge();
    }
}

/// One region parameter as a row.
fn param(app: &mut SoundApp, ui: &mut Ui, clips: &[&Clip], name: &str, key: &'static str, spec: &Spec<'_>) {
    let ids: Vec<u64> = clips.iter().map(|c| c.id.0).collect();
    let now = common(clips.iter().map(|c| {
        let mut p = RegionParams::of(&c.extensions);
        p.slot(key).map_or(0, |v| *v)
    }));
    field(ui, name, |ui| {
        let w = ui.available_width();
        let spoken = crate::localized_format!("Region {name}", name = name);
        if let Some(change) = value::drag_value(ui, ui.scope_id().with(("region", key)), &spoken, now.map(|v| v as f64), w, spec) {
            edit(app, &format!("studio_region_{key}"), &change, |v| vec![("region.set_params", json!({"clips": ids, key: v as i64}))]);
        }
    });
}

/// Fade in or out of the audio regions: its length in milliseconds and its shape.
fn fade(app: &mut SoundApp, ui: &mut Ui, s: &Session, audio: &[&Clip], fade_in: bool) {
    let text = crate::localization::text;
    let rate = f64::from(s.sample_rate.hz().max(1));
    let of = |c: &Clip| if fade_in { c.fade_in } else { c.fade_out };
    let (name, side) = if fade_in { (text("Fade In"), "in") } else { (text("Fade Out"), "out") };
    let ms = |len: i64| (len as f64 / rate * 1000.0).round();
    let now = common(audio.iter().map(|c| ms(of(c).len) as i64)).map(|v| v as f64);
    let longest = audio.iter().map(|c| ms(c.length)).fold(f64::INFINITY, f64::min).max(0.0);
    let spec = Spec { min: 0.0, max: longest, default: 0.0, per_point: (longest / 400.0).max(1.0), step: 1.0, show: &|v| format!("{v:.0} ms") };
    let fades: Vec<(u64, FadeShape, f32)> = audio.iter().map(|c| (c.id.0, of(c).shape, of(c).curvature)).collect();
    let set = |v: f64, shape: Option<FadeShape>| {
        let length = (v / 1000.0 * rate).round() as i64;
        fades
            .iter()
            .map(|(clip, own, curvature)| {
                let shape = shape.unwrap_or(*own).label();
                let mut params = json!({"clip": clip, "side": side, "shape": shape, "curvature": curvature});
                if length > 0 {
                    params["length"] = json!(length);
                } else {
                    params["remove"] = json!(true);
                }
                ("edit.fades_create", params)
            })
            .collect::<Vec<_>>()
    };
    field(ui, name, |ui| {
        let w = ui.available_width();
        if let Some(change) = value::drag_value(ui, egui::Id::unique(("region_fade", side)), name, now, w, &spec) {
            edit(app, &format!("studio_region_fade_{side}"), &change, |v| set(v, None));
        }
    });
    // The shape matters once there is a fade; a shape for no fade would be lost.
    if audio.iter().all(|c| of(c).len == 0) {
        return;
    }
    let bent = common(audio.iter().map(|c| (of(c).curvature * 100.0).round() as i64)).map(|v| v as f64);
    let spec = Spec { min: -100.0, max: 100.0, default: 0.0, per_point: 1.0, step: 5.0, show: &|v| format!("{v:+.0}") };
    field(ui, "Curve", |ui| {
        let w = ui.available_width();
        let spoken = crate::localized_format!("{name} curve", name = name);
        if let Some(change) = value::drag_value(ui, egui::Id::unique(("region_curve", side)), &spoken, bent, w, &spec) {
            edit(app, &format!("studio_region_curve_{side}"), &change, |v| {
                audio
                    .iter()
                    .filter(|c| of(c).len > 0)
                    .map(|c| {
                        let fade = of(c);
                        let params = json!({"clip": c.id.0, "side": side, "length": fade.len, "shape": fade.shape.label(), "curvature": v / 100.0});
                        ("edit.fades_create", params)
                    })
                    .collect()
            });
        }
    });
    let shape = common(audio.iter().map(|c| of(c).shape));
    let items: Vec<(&str, String)> = FadeShape::ALL.iter().map(|f| (f.label(), text(f.label()).to_owned())).collect();
    field(ui, "", |ui| {
        let w = ui.available_width();
        let spoken = crate::localized_format!("{name} shape", name = name);
        if let Some(picked) = value::choose(ui, egui::Id::unique(("region_shape", side)), &spoken, shape.map(FadeShape::label), &items, w) {
            let shape = FadeShape::from_id(picked);
            // One command per region, each keeping its own length.
            for (c, (clip, _, curvature)) in audio.iter().zip(&fades) {
                if of(c).len == 0 {
                    continue;
                }
                let params =
                    json!({"clip": clip, "side": side, "length": of(c).len, "shape": shape.unwrap_or_default().label(), "curvature": curvature});
                if let Err(e) = app.engine.execute_merged("edit.fades_create", &params, "studio_region_shape") {
                    app.ui.say(e.to_string());
                }
            }
            app.engine.end_merge();
        }
    });
}

/// A swatch that opens the palette, for the colour of the regions.
fn colour(app: &mut SoundApp, ui: &mut Ui, s: &Session, clips: &[&Clip]) {
    let text = crate::localization::text;
    let ids: Vec<u64> = clips.iter().map(|c| c.id.0).collect();
    let shown_colour = common(clips.iter().map(|c| c.color.or_else(|| s.find_clip(c.id).and_then(|(t, _)| s.track(t)).map(|t| t.color))));
    field(ui, text("Color"), |ui| {
        let resp = swatch_button(ui, shown_colour.flatten(), text("Region color"));
        egui::Popup::menu(&resp).show(|ui| {
            if let Some(color) = palette_grid(ui) {
                let _ = app.run("clip.color", json!({"clips": ids, "color": color}));
            }
            if ui.button(text("Track color")).clicked() {
                let _ = app.run("clip.color", json!({"clips": ids, "color": Value::Null}));
            }
        });
    });
}

/// A button filled with `color`, or marked as mixed.
pub(super) fn swatch_button(ui: &mut Ui, color: Option<[u8; 3]>, name: &str) -> egui::Response {
    let t = Tokens::current();
    let (r, resp) = ui.allocate_exact_size(vec2(36.0, 16.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), name));
    let fill = color.map_or(t.slot_bg, crate::theme::rgb);
    ui.painter().rect(r, 3.0, fill, Stroke::new(1.0, t.border_light), StrokeKind::Inside);
    if color.is_none() {
        ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, value::MIXED, crate::theme::regular(11.0), t.text_dim);
    }
    crate::widgets::show_focus(ui.painter(), r, &resp);
    resp.on_hover_text(name)
}

/// The palette, a row per brightness. Returns the colour clicked.
pub(super) fn palette_grid(ui: &mut Ui) -> Option<[u8; 3]> {
    use soundcraft_model::{PALETTE_COLUMNS, PALETTE_ROWS, palette_color};
    let t = Tokens::current();
    let mut picked = None;
    ui.spacing_mut().item_spacing = vec2(2.0, 2.0);
    for row in 0..PALETTE_ROWS {
        ui.horizontal(|ui| {
            for column in 0..PALETTE_COLUMNS {
                let Some(c) = palette_color(row, column) else { continue };
                let (r, resp) = ui.allocate_exact_size(vec2(11.0, 13.0), Sense::click());
                let name = crate::localized_format!("Color {n}", n = row * PALETTE_COLUMNS + column + 1);
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), &name));
                ui.painter().rect_filled(r, 2.0, crate::theme::rgb(c));
                if resp.hovered() {
                    ui.painter().rect_stroke(r, 2.0, Stroke::new(1.0, t.text), StrokeKind::Outside);
                }
                crate::widgets::show_focus(ui.painter(), r, &resp);
                if resp.clicked() {
                    picked = Some(c);
                    ui.close();
                }
            }
        });
    }
    picked
}

/// Quantize with its swing and strength, for regions that take it: MIDI, and audio with Warp on.
pub(super) fn quantize_rows(app: &mut SoundApp, ui: &mut Ui, clips: &[&Clip]) {
    let text = crate::localization::text;
    let ids: Vec<u64> = clips.iter().map(|c| c.id.0).collect();
    let grid = common(clips.iter().map(|c| RegionParams::of(&c.extensions).grid));
    // A grid with no name (set in ticks by a script) shows as ticks.
    let custom = grid.filter(|g| !GRIDS.iter().any(|(_, t)| t == g)).map(|g| crate::localized_format!("{n} ticks", n = g));
    let mut items: Vec<(&str, String)> =
        GRIDS.iter().map(|(n, _)| (*n, if *n == "off" { text("Off").to_owned() } else { (*n).to_owned() })).collect();
    if let Some(custom) = custom {
        items.push(("custom", custom));
    }
    let current = grid.map(|g| GRIDS.iter().find(|(_, t)| *t == g).map_or("custom", |(n, _)| n));
    let open_id = egui::Id::unique("studio_region_more");
    let mut more = ui.ctx().data(|d| d.get_temp::<bool>(open_id).unwrap_or(false));
    field(ui, text("Quantize"), |ui| {
        let w = ui.available_width();
        if let Some(picked) = value::choose(ui, ui.scope_id().with("region_grid"), text("Quantize"), current, &items, w)
            && picked != "custom"
        {
            let _ = app.run("region.set_params", json!({"clips": ids, "grid": picked}));
        }
    });
    field(ui, "", |ui| {
        let resp = ui.selectable_label(more, egui::RichText::new(if more { text("Less") } else { text("More") }).font(crate::theme::regular(11.0)));
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, more, text("More quantize settings")));
        if resp.clicked() {
            more = !more;
            ui.ctx().data_mut(|d| d.insert_temp(open_id, more));
        }
    });
    if more {
        let spec = Spec { min: 0.0, max: 100.0, default: 0.0, per_point: 0.5, step: 1.0, show: &percent };
        param(app, ui, clips, text("Swing"), "swing", &spec);
        let spec = Spec { min: 0.0, max: 100.0, default: 100.0, per_point: 0.5, step: 1.0, show: &percent };
        param(app, ui, clips, text("Strength"), "strength", &spec);
    }
}

fn midi_rows(app: &mut SoundApp, ui: &mut Ui, midi: &[&Clip]) {
    let text = crate::localization::text;
    let spec = Spec { min: -96.0, max: 96.0, default: 0.0, per_point: 0.2, step: 1.0, show: &signed };
    param(app, ui, midi, text("Transpose"), "transpose", &spec);
    let spec = Spec { min: -127.0, max: 127.0, default: 0.0, per_point: 0.5, step: 1.0, show: &signed };
    param(app, ui, midi, text("Velocity"), "velocity", &spec);
    let spec = Spec { min: 0.0, max: 400.0, default: 100.0, per_point: 1.0, step: 1.0, show: &percent };
    param(app, ui, midi, text("Dynamics"), "dynamics", &spec);
    let spec = Spec { min: 1.0, max: 1000.0, default: 100.0, per_point: 1.0, step: 1.0, show: &percent };
    param(app, ui, midi, text("Gate Time"), "gate", &spec);
    let spec = Spec { min: -9600.0, max: 9600.0, default: 0.0, per_point: 2.0, step: 1.0, show: &signed };
    param(app, ui, midi, text("Delay"), "delay", &spec);
    let ids: Vec<u64> = midi.iter().map(|c| c.id.0).collect();
    follow_row(app, ui, midi, &ids);
}

/// How the notes follow the chord track.
fn follow_row(app: &mut SoundApp, ui: &mut Ui, midi: &[&Clip], ids: &[u64]) {
    let text = crate::localization::text;
    let items: Vec<(&str, String)> = Follow::NAMES
        .iter()
        .zip([text("Off"), text("Chord tones"), text("Bass"), text("Scale")])
        .map(|(value, label)| (*value, label.to_owned()))
        .collect();
    let now = common(midi.iter().map(|c| RegionParams::of(&c.extensions).follow));
    let current = now.and_then(|n| Follow::NAMES.get(usize::try_from(n).ok()?).copied());
    field(ui, text("Follow Chords"), |ui| {
        let w = ui.available_width();
        if let Some(picked) = value::choose(ui, egui::Id::unique("region_follow"), text("Follow Chords"), current, &items, w) {
            let _ = app.run("region.set_params", json!({"clips": ids, "follow": picked}));
        }
    });
}

pub(super) fn show(app: &mut SoundApp, ui: &mut Ui, s: &Session) {
    let text = crate::localization::text;
    let clips: Vec<&Clip> = s.edit.selected_clips.iter().filter_map(|id| s.find_clip(*id)).map(|(_, c)| c).collect();
    let title = match clips.as_slice() {
        [] => text("Region").to_owned(),
        [clip] => crate::localized_format!("Region: {name}", name = clip.name),
        many => crate::localized_format!("Region: {n} selected", n = many.len()),
    };
    section(ui, &title, true, |ui| {
        if clips.is_empty() {
            return hint(ui, text("Select a region to see it here."));
        }
        let ids: Vec<u64> = clips.iter().map(|c| c.id.0).collect();
        field(ui, text("Mute"), |ui| {
            if value::tri_check(ui, egui::Id::unique("region_mute"), text("Mute region"), "", common(clips.iter().map(|c| c.muted))).is_some() {
                let _ = app.run("edit.mute_clips", json!({"clips": ids}));
            }
        });
        let looped = |c: &Clip| c.extensions.contains_key("region.loop") || c.extensions.contains_key("region.loop_of") || c.loop_id.is_some();
        // A cell has a section of its own for how it plays.
        let cell = clips.iter().any(|c| c.extensions.contains_key(soundcraft_model::GRID_CELL_KEY));
        if !cell {
            field(ui, text("Loop"), |ui| {
                if let Some(on) =
                    value::tri_check(ui, egui::Id::unique("region_loop"), text("Loop region"), "", common(clips.iter().map(|c| looped(c))))
                {
                    // Loops made by the classic Clip > Loop command are taken off by the command that made them.
                    let classic: Vec<u64> = clips.iter().filter(|c| c.loop_id.is_some()).map(|c| c.id.0).collect();
                    let made = if !on && !classic.is_empty() {
                        app.run("clip.unloop", json!({"clips": classic}))
                    } else {
                        app.run("region.loop", json!({"clips": ids, "on": on}))
                    };
                    match made {
                        Ok(v) if on && v["regions"].as_array().is_some_and(|r| r.iter().all(|r| r["repeats"] == 0)) => {
                            app.ui.say(text("Nothing to loop up to: another region follows, or the session ends here").to_owned());
                        }
                        Ok(_) => {}
                        Err(e) => app.ui.say(e),
                    }
                }
            });
        }
        let midi: Vec<&Clip> = clips.iter().copied().filter(|c| matches!(c.content, ClipContent::Midi { .. })).collect();
        let audio: Vec<&Clip> = clips.iter().copied().filter(|c| c.is_audio()).collect();
        super::warp::follow_row(app, ui, &audio);
        let quantized: Vec<&Clip> = clips.iter().copied().filter(|c| midi.iter().any(|m| m.id == c.id) || super::warp::follows(s, c)).collect();
        if !quantized.is_empty() {
            quantize_rows(app, ui, &quantized);
        }
        if !midi.is_empty() {
            midi_rows(app, ui, &midi);
        }
        if !audio.is_empty() {
            let ids: Vec<u64> = audio.iter().map(|c| c.id.0).collect();
            let gain = common(audio.iter().map(|c| c.gain_db.to_bits())).map(|b| f64::from(f32::from_bits(b)));
            let spec = Spec { min: -60.0, max: 36.0, default: 0.0, per_point: 0.1, step: 0.1, show: &|v| format!("{v:.1} dB") };
            field(ui, text("Gain"), |ui| {
                let w = ui.available_width();
                if let Some(change) = value::drag_value(ui, egui::Id::unique("region_gain"), text("Region gain"), gain, w, &spec) {
                    edit(app, "studio_region_gain", &change, |v| vec![("clip.gain", json!({"clips": ids, "db": v}))]);
                }
            });
            let back = common(audio.iter().map(|c| soundcraft_engine::cmd::reverse::reversed(c)));
            field(ui, text("Reverse"), |ui| {
                let mut on = back == Some(true);
                let resp = ui.add(egui::Checkbox::without_text(&mut on).indeterminate(back.is_none()));
                resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, text("Reverse")));
                if resp.clicked()
                    && let Err(e) = app.run("clip.reverse", json!({"clips": ids, "on": on}))
                {
                    app.ui.say(e);
                }
            });
            fade(app, ui, s, &audio, true);
            fade(app, ui, s, &audio, false);
        }
        colour(app, ui, s, &clips);
        if let [clip] = clips.as_slice()
            && !cell
        {
            field(ui, text("Position"), |ui| shown(ui, s.format_position(clip.start, s.edit.main_counter)));
            field(ui, text("End"), |ui| shown(ui, s.format_position(clip.end(), s.edit.main_counter)));
        }
    });
}
