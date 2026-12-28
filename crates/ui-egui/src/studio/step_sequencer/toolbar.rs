//! The sequencer's bars: the menus and edit modes, and the pattern's own settings.

use super::{Action, Editor, View, next_gesture};
use crate::SoundApp;
use crate::localization::text;
use egui::{Rect, Sense, Stroke, StrokeKind, Ui, vec2};
use serde_json::{Value, json};
use soundcraft_engine::pattern::{Mode, Param, Rate, Scale, Target};

const BAR_H: f32 = 28.0;
const PITCH_CLASSES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];

pub(super) fn param_label(p: Param) -> &'static str {
    match p {
        Param::On => "On/Off",
        Param::Velocity => "Velocity",
        Param::Gate => "Gate",
        Param::Note => "Note",
        Param::Octave => "Octave",
        Param::Repeat => "Repeat",
        Param::Chance => "Chance",
        Param::Tie => "Tie",
        Param::StartOffset => "Start Offset",
        Param::Skip => "Skip",
    }
}

pub(super) fn mode_label(m: Mode) -> &'static str {
    match m {
        Mode::Forward => "Forward",
        Mode::Backward => "Backward",
        Mode::PingPong => "Ping-Pong",
        Mode::Random => "Random",
    }
}

fn scale_label(s: Scale) -> &'static str {
    match s {
        Scale::Chromatic => "Chromatic",
        Scale::Major => "Major",
        Scale::Minor => "Minor",
        Scale::HarmonicMinor => "Harmonic Minor",
        Scale::Dorian => "Dorian",
        Scale::Phrygian => "Phrygian",
        Scale::Mixolydian => "Mixolydian",
        Scale::MajorPentatonic => "Major Pentatonic",
        Scale::MinorPentatonic => "Minor Pentatonic",
        Scale::Blues => "Blues",
    }
}

/// A row of its own `BAR_H` high, filled with `ground`.
fn bar(ui: &mut Ui, ground: egui::Color32) -> (Rect, Ui) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), BAR_H), Sense::hover());
    ui.painter().rect_filled(r, 0.0, ground);
    let mut row = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(("bar", r.min.y as i32))
            .max_rect(r.shrink2(vec2(8.0, 2.0)))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    row.set_clip_rect(r);
    row.spacing_mut().item_spacing = vec2(6.0, 0.0);
    row.spacing_mut().button_padding = vec2(7.0, 2.0);
    row.spacing_mut().interact_size.y = 20.0;
    (r, row)
}

pub(super) fn show(app: &mut SoundApp, ui: &mut Ui, ed: &Editor<'_>, view: &mut View, out: &mut Vec<Action>) {
    let (_, mut row) = bar(ui, ed.t.studio.menu_row);
    menus(app, &mut row, ed, view, out);
    row.add_space(6.0);
    record(app, &mut row, ed);
    row.add_space(6.0);
    modes(&mut row, ed, view);
    let (r, mut row) = bar(ui, ed.t.panel_bg);
    egui::ScrollArea::horizontal().id_salt("settings").scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(
        &mut row,
        |ui| {
            ui.horizontal_centered(|ui| {
                settings(ui, ed, out);
                ui.separator();
                patterns(app, ui, ed, view, out);
                add_row(app, ui, ed, out);
            });
        },
    );
    ui.painter().hline(r.x_range(), r.max.y - 0.5, Stroke::new(1.0, ed.t.border));
}

/// The switch that records steps by playing.
fn record(app: &mut SoundApp, ui: &mut Ui, ed: &Editor<'_>) {
    let t = ed.t;
    let on = super::live::on(app);
    let (r, resp) = ui.allocate_exact_size(vec2(24.0, 20.0), Sense::click());
    let name = text("Record Steps");
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, !ed.data.detached, on, name));
    let fill = if on {
        t.rec
    } else if resp.hovered() {
        t.button_hi
    } else {
        t.button
    };
    ui.painter().rect(r, 3.0, fill, Stroke::new(1.0, t.button_border), StrokeKind::Inside);
    ui.painter().circle_filled(r.center(), 5.0, if on { t.ink_on(t.rec) } else { t.rec });
    crate::widgets::show_focus(ui.painter(), r, &resp);
    let hint = text("Record steps by playing: at the playhead while the song plays, at the cursor while it is stopped");
    if resp.on_hover_text(hint).clicked()
        && let Err(e) = app.run("studio.roll", json!({"record_steps": !on}))
    {
        app.ui.say(e);
    }
}

/// The edit-mode selector: which value of a step the grid shows and changes.
fn modes(ui: &mut Ui, ed: &Editor<'_>, view: &mut View) {
    let t = ed.t;
    ui.spacing_mut().item_spacing.x = 1.0;
    let fits = ui.available_width() > 640.0;
    if !fits {
        let name = text("Edit mode");
        let shown = egui::ComboBox::from_id_salt("edit_mode").selected_text(text(param_label(view.mode))).show_ui(ui, |ui| {
            for p in Param::ALL {
                ui.selectable_value(&mut view.mode, p, text(param_label(p)));
            }
        });
        shown.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, name));
        return;
    }
    for p in Param::ALL {
        let label = text(param_label(p));
        let on = view.mode == p;
        let galley = ui.painter().layout_no_wrap(label.to_owned(), crate::theme::regular(11.5), if on { t.ink_on(t.accent) } else { t.text });
        let (r, resp) = ui.allocate_exact_size(vec2(galley.size().x + 14.0, 20.0), Sense::click());
        let fill = if on {
            t.accent
        } else if resp.hovered() {
            t.button_hi
        } else {
            t.button
        };
        let name = crate::localized_format!("Edit mode: {mode}", mode = label);
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, &name));
        ui.painter().rect(r, 3.0, fill, Stroke::new(1.0, t.button_border), StrokeKind::Inside);
        ui.painter().galley(r.center() - galley.size() * 0.5, galley, t.text);
        crate::widgets::show_focus(ui.painter(), r, &resp);
        if resp.clicked() {
            view.mode = p;
        }
    }
}

fn pattern_action(ed: &Editor<'_>, key: &str, value: Value) -> Action {
    Action::new("pattern.set", json!({"clip": ed.clip, key: value}))
}

fn settings(ui: &mut Ui, ed: &Editor<'_>, out: &mut Vec<Action>) {
    let p = &ed.data.pattern;
    let dim = |ui: &mut Ui, s: &str| ui.label(egui::RichText::new(s).color(ed.t.text_dim).size(11.0));
    dim(ui, text("Length"));
    ui.menu_button(crate::localized_format!("{count} steps", count = p.length), |ui| {
        for n in [8_u16, 12, 16, 24, 32, 48, 64, 128, 256] {
            if ui.selectable_label(p.length == n, crate::localized_format!("{count} steps", count = n)).clicked() {
                out.push(pattern_action(ed, "length", json!(n)));
            }
        }
        ui.separator();
        ui.horizontal(|ui| {
            let mut n = p.length;
            let label = text("Custom length");
            ui.label(label);
            let r = ui.add(egui::DragValue::new(&mut n).range(1..=256).speed(0.2));
            r.widget_info(|| egui::WidgetInfo::slider(true, f64::from(n), label));
            if r.changed() {
                out.push(pattern_action(ed, "length", json!(n)));
            }
        });
    });
    dim(ui, text("Step"));
    ui.menu_button(p.rate.id(), |ui| {
        for r in Rate::ALL {
            if ui.selectable_label(p.rate == r, r.id()).clicked() {
                out.push(pattern_action(ed, "rate", json!(r.id())));
            }
        }
    });
    dim(ui, text("Swing"));
    let mut swing = p.swing;
    let label = text("Swing");
    let r = ui.add(egui::DragValue::new(&mut swing).range(0..=100).suffix("%"));
    r.widget_info(|| egui::WidgetInfo::slider(true, f64::from(swing), label));
    if r.changed() {
        out.push(pattern_action(ed, "swing", json!(swing)));
    }
    dim(ui, text("Scale"));
    ui.menu_button(PITCH_CLASSES.get(usize::from(p.root)).copied().unwrap_or("C"), |ui| {
        for (i, n) in PITCH_CLASSES.iter().enumerate() {
            if ui.selectable_label(usize::from(p.root) == i, *n).clicked() {
                out.push(pattern_action(ed, "root", json!(i)));
            }
        }
    });
    ui.menu_button(text(scale_label(p.scale)), |ui| {
        for s in Scale::ALL {
            if ui.selectable_label(p.scale == s, text(scale_label(s))).clicked() {
                out.push(pattern_action(ed, "scale", json!(s.id())));
            }
        }
    });
    dim(ui, text("Playback"));
    ui.menu_button(text(mode_label(p.mode)), |ui| {
        for m in Mode::ALL {
            if ui.selectable_label(p.mode == m, text(mode_label(m))).clicked() {
                out.push(pattern_action(ed, "mode", json!(m.id())));
            }
        }
    });
}

/// The pattern templates: load one, or keep this one.
fn patterns(app: &mut SoundApp, ui: &mut Ui, ed: &Editor<'_>, view: &mut View, out: &mut Vec<Action>) {
    let config = egui::containers::menu::MenuConfig::default().close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
    let button = egui::containers::menu::MenuButton::new(text("Patterns")).config(config);
    button.ui(ui, |ui| {
        let listed = app.engine.execute("pattern.list", &json!({})).unwrap_or_default();
        let mut user_heading = false;
        for item in listed["patterns"].as_array().into_iter().flatten() {
            let Some(name) = item["name"].as_str() else { continue };
            if item["source"] == "user" && !std::mem::replace(&mut user_heading, true) {
                ui.separator();
            }
            if ui.button(name).clicked() {
                out.push(Action::new("pattern.load", json!({"clip": ed.clip, "name": name})));
                ui.close();
            }
        }
        ui.separator();
        ui.horizontal(|ui| {
            let label = text("Name to save as");
            let edit = ui.add(egui::TextEdit::singleline(&mut view.save_name).desired_width(120.0).hint_text(label));
            edit.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, label));
            let ready = !view.save_name.trim().is_empty();
            if ui.add_enabled(ready, egui::Button::new(text("Save"))).clicked() {
                out.push(Action::new("pattern.save", json!({"clip": ed.clip, "name": view.save_name.trim()})));
                ui.close();
            }
        });
    });
}

fn add_row(app: &SoundApp, ui: &mut Ui, ed: &Editor<'_>, out: &mut Vec<Action>) {
    ui.menu_button(text("Add Row"), |ui| {
        if ui.button(text("Note Row")).clicked() {
            out.push(Action::new("pattern.row_add", json!({"clip": ed.clip})));
        }
        ui.menu_button(text("Controller Row"), |ui| {
            for (label, controller) in
                [("Modulation", json!(1)), ("Volume", json!(7)), ("Pan", json!(10)), ("Expression", json!(11)), ("Filter Cutoff", json!(74))]
            {
                if ui.button(text(label)).clicked() {
                    let params = json!({"clip": ed.clip, "controller": controller, "name": text(label)});
                    out.push(Action::new("pattern.row_add", params));
                }
            }
            for (label, controller) in [("Pitch Bend", "pitch_bend"), ("Channel Pressure", "pressure")] {
                if ui.button(text(label)).clicked() {
                    let params = json!({"clip": ed.clip, "controller": controller, "name": text(label)});
                    out.push(Action::new("pattern.row_add", params));
                }
            }
        });
        ui.menu_button(text("Automation Row"), |ui| automation_rows(app, ui, ed, out));
        // Learn: a row for each pitch of the other selected MIDI regions.
        let s = app.engine.session();
        let others: Vec<u64> = s.edit.selected_clips.iter().map(|c| c.0).filter(|c| *c != ed.clip).collect();
        let learn = ui.add_enabled(!others.is_empty(), egui::Button::new(text("Rows from Selected Region")));
        if learn.on_disabled_hover_text(text("Select another MIDI region as well, to learn its notes")).clicked() {
            for from in others {
                out.push(Action::new("pattern.row_add", json!({"clip": ed.clip, "from_clip": from})));
            }
        }
    });
}

/// The lanes of the region's track that a row can write: its fader, pan and mute, and its plugins' parameters.
fn automation_rows(app: &SoundApp, ui: &mut Ui, ed: &Editor<'_>, out: &mut Vec<Action>) {
    let s = app.engine.session();
    let Some(track) = s.find_clip(soundcraft_model::ClipId(ed.clip)).and_then(|(t, _)| s.track(t)) else { return };
    let mut item = |ui: &mut Ui, label: &str, lane: String| {
        let taken = ed.data.pattern.rows.iter().any(|r| r.lane.as_ref().is_some_and(|l| l.param == lane));
        if ui.add_enabled(!taken, egui::Button::new(label)).on_disabled_hover_text(text("A row writes this already")).clicked() {
            out.push(Action::new("pattern.row_add", json!({"clip": ed.clip, "automation": lane, "name": label})));
            ui.close();
        }
    };
    item(ui, text("Volume"), "volume".into());
    // A stereo track has a panner for each side.
    if track.mixer.pan.len() > 1 {
        item(ui, text("Pan Left"), "pan".into());
        item(ui, text("Pan Right"), "pan2".into());
    } else {
        item(ui, text("Pan"), "pan".into());
    }
    item(ui, text("Mute"), "mute".into());
    let instrument = track.instrument.as_ref().map(|i| (soundcraft_model::INSTRUMENT_AUTO_SLOT, i));
    let inserts = track.mixer.inserts.iter().enumerate().filter_map(|(i, x)| Some((i as u8, x.as_ref()?)));
    for (slot, plugin) in instrument.into_iter().chain(inserts) {
        let Some(info) = crate::mix_window::plugin_info(&plugin.plugin) else { continue };
        ui.push_id(slot, |ui| {
            ui.menu_button(info.name, |ui| {
                let max_h = (ui.ctx().content_rect().height() - 40.0).max(120.0);
                egui::ScrollArea::vertical().max_height(max_h).show(ui, |ui| {
                    for p in info.params.iter().filter(|p| p.automatable) {
                        let param = soundcraft_model::AutoParam::Plugin { slot, param: p.id.to_owned() };
                        item(ui, p.name, soundcraft_engine::arrange::param_id(&param));
                    }
                });
            });
        });
    }
}

/// The Edit, Functions and View menus.
fn menus(app: &mut SoundApp, ui: &mut Ui, ed: &Editor<'_>, view: &mut View, out: &mut Vec<Action>) {
    ui.spacing_mut().button_padding = vec2(6.0, 2.0);
    let selected = ed.data.pattern.row(view.cursor.row).map(|r| r.id);
    ui.menu_button(text("Edit"), |ui| {
        if ui.button(text("Undo")).clicked() {
            out.push(Action::new("edit.undo", json!({})));
        }
        if ui.button(text("Redo")).clicked() {
            out.push(Action::new("edit.redo", json!({})));
        }
        ui.separator();
        if ui.add_enabled(selected.is_some(), egui::Button::new(text("Clear Selected Row"))).clicked() {
            out.push(Action::new("pattern.clear_row", json!({"clip": ed.clip, "row": selected})));
        }
        if ui.add_enabled(selected.is_some(), egui::Button::new(text("Remove Selected Row"))).clicked() {
            out.push(Action::new("pattern.row_remove", json!({"clip": ed.clip, "row": selected})));
        }
        if ui.button(text("Clear All Steps")).clicked() {
            let gesture = next_gesture(view);
            for r in &ed.data.pattern.rows {
                out.push(Action { id: "pattern.clear_row", params: json!({"clip": ed.clip, "row": r.id}), gesture: Some(gesture) });
            }
        }
        ui.separator();
        if ui.button(text("Turn Pattern into Notes")).clicked() {
            out.push(Action::new("pattern.to_midi", json!({"clip": ed.clip})));
        }
    });
    ui.menu_button(text("Functions"), |ui| functions(app, ui, ed, view, out, selected));
    ui.menu_button(text("View"), |ui| {
        ui.checkbox(&mut view.follow, text("Follow Playhead"));
        ui.checkbox(&mut view.values, text("Show Values in Cells"));
        ui.checkbox(&mut view.compact, text("Compact Rows"));
        if ui.button(text("Open All Rows")).clicked() {
            view.open = ed.data.pattern.rows.iter().map(|r| r.id).collect();
        }
        if ui.button(text("Close All Rows")).clicked() {
            view.open.clear();
            view.cursor.lane = None;
        }
    });
}

fn functions(app: &mut SoundApp, ui: &mut Ui, ed: &Editor<'_>, view: &mut View, out: &mut Vec<Action>, selected: Option<u32>) {
    let row = json!({"clip": ed.clip, "row": selected});
    let with = |key: &str, v: Value| {
        let mut p = row.clone();
        if let Some(m) = p.as_object_mut() {
            m.insert(key.into(), v);
        }
        p
    };
    ui.add_enabled_ui(selected.is_some(), |ui| {
        let randomize = crate::localized_format!("Randomize {mode} of Selected Row", mode = text(param_label(view.mode)));
        if ui.button(randomize).clicked() {
            out.push(Action::new("pattern.randomize_row", with("param", json!(view.mode.id()))));
        }
        if ui.button(text("Rotate Selected Row Left")).clicked() {
            out.push(Action::new("pattern.rotate_row", with("by", json!(-1))));
        }
        if ui.button(text("Rotate Selected Row Right")).clicked() {
            out.push(Action::new("pattern.rotate_row", with("by", json!(1))));
        }
        ui.menu_button(text("Fill Selected Row"), |ui| fill_items(ui, ed, selected, view.cursor.step, out));
    });
    ui.separator();
    let p = &ed.data.pattern;
    if ui.add_enabled(p.length <= 128, egui::Button::new(text("Double Length, Repeating the Steps"))).clicked() {
        let gesture = next_gesture(view);
        let mut steps = Vec::new();
        for r in p.rows.iter().filter(|r| r.length.is_none()) {
            for (i, s) in r.steps.iter().filter(|(i, _)| **i < p.length) {
                let mut v = serde_json::to_value(s).unwrap_or_default();
                if let Some(m) = v.as_object_mut() {
                    m.insert("row".into(), json!(r.id));
                    m.insert("step".into(), json!(i + p.length));
                }
                steps.push(v);
            }
        }
        out.push(Action { id: "pattern.set", params: json!({"clip": ed.clip, "length": p.length * 2}), gesture: Some(gesture) });
        out.push(Action { id: "pattern.set_steps", params: json!({"clip": ed.clip, "steps": steps}), gesture: Some(gesture) });
    }
    if ui.add_enabled(p.length >= 2, egui::Button::new(text("Halve Length"))).clicked() {
        out.push(pattern_action(ed, "length", json!(p.length / 2)));
    }
    ui.separator();
    // A new region after this one with the same pattern, for a variation.
    if ui.button(text("New Pattern After This Region")).clicked()
        && let Some((track, clip)) = app.engine.session().find_clip(soundcraft_model::ClipId(ed.clip))
    {
        out.push(Action::new("pattern.create", json!({"track": track.0, "at": clip.end()})));
    }
}

/// The menu that lights every so many steps of a row, from the step the cursor is at.
pub(super) fn fill_items(ui: &mut Ui, ed: &Editor<'_>, row: Option<u32>, from: u16, out: &mut Vec<Action>) {
    for every in [1_u16, 2, 3, 4, 6, 8] {
        let label = if every == 1 { text("Every Step").to_owned() } else { crate::localized_format!("Every {count} Steps", count = every) };
        if ui.button(label).clicked() {
            out.push(Action::new("pattern.fill_row", json!({"clip": ed.clip, "row": row, "every": every, "from": from})));
            ui.close();
        }
    }
}

/// Above the grid while the pattern is detached: why, and the two ways back.
pub(super) fn detached(ui: &mut Ui, ed: &Editor<'_>, out: &mut Vec<Action>) {
    let (_, mut row) = bar(ui, ed.t.name_field_sel);
    let ink = ed.t.ink_on(ed.t.name_field_sel);
    row.label(egui::RichText::new(text("Detached: the notes were edited by hand, so the pattern no longer writes them.")).color(ink).strong());
    if row.button(text("Write Pattern over Notes")).clicked() {
        out.push(Action::new("pattern.set", json!({"clip": ed.clip, "attached": true})));
    }
    if row.button(text("Make Pattern from Notes")).clicked() {
        out.push(Action::new("pattern.from_midi", json!({"clip": ed.clip})));
    }
}

/// A row's name in the pop-up list of notes: the drum it is on a General MIDI kit, and the note.
pub(super) fn pitch_name(t: Target) -> String {
    match t {
        Target::Note { pitch } => match soundcraft_midi::gm_drum_name(pitch) {
            Some(drum) => format!("{} · {drum}", soundcraft_midi::note_name(pitch)),
            None => soundcraft_midi::note_name(pitch),
        },
        other => soundcraft_engine::pattern::target_name(other),
    }
}
