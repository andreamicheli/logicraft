//! The Sampler's editor: the waveform with its markers and slices, a tab for each way of playing,
//! the key and velocity map, pitch, filter, envelope and LFO controls and a keyboard to try them.
//! Every change goes through a command (`mix.instrument_param`, `sampler.*`), so it undoes and
//! scripts like any edit.

mod controls;
mod keys;
mod map;
mod tempo;
mod wave;

use egui::{Ui, vec2};
use serde_json::{Value, json};
use soundcraft_model::{Insert, SamplerProgram, TrackId};

use crate::SoundApp;
use crate::localization::text;
use crate::theme::{Tokens, mono, regular};

/// How wide the editor is.
pub const WIDTH: f32 = 920.0;

/// The tabs: the three ways to play the sample, and the zone map.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tab {
    Classic,
    OneShot,
    Slice,
    Map,
}

const TABS: [(Tab, &str); 4] = [(Tab::Classic, "Classic"), (Tab::OneShot, "One Shot"), (Tab::Slice, "Slice"), (Tab::Map, "Map")];

/// What the editor shows of one track's Sampler this frame.
pub(crate) struct Cx {
    pub track: TrackId,
    pub ins: Insert,
    pub program: SamplerProgram,
    pub tab: Tab,
}

impl Cx {
    /// A parameter's value: the insert's, else its default.
    pub fn get(&self, id: &str) -> f32 {
        let default = soundcraft_dsp::plugin_info("sampler").and_then(|i| i.param(id)).map_or(0.0, |p| p.default);
        self.ins.params.get(id).copied().unwrap_or(default)
    }

    /// Sets a parameter. The ticks of one drag merge into one undo step.
    pub fn set(&self, app: &mut SoundApp, id: &str, value: f32) {
        let params = json!({"track": self.track.0, "param": id, "value": value});
        run_merged(app, "mix.instrument_param", &params, &format!("instrument_param:{}:{id}", self.track.0));
    }
}

/// Runs a command whose repeats under `key` are one undo step, and says why when it is refused.
pub(crate) fn run_merged(app: &mut SoundApp, command: &str, params: &Value, key: &str) {
    if let Err(e) = app.engine.execute_merged(command, params, key) {
        app.ui.say(crate::localization::error_text(&e.to_string()));
    }
}

fn tab_of(ui: &Ui, cx_track: TrackId, ins: &Insert, program: &SamplerProgram) -> Tab {
    let map_open = ui.data(|d| d.get_temp::<bool>(map_id(cx_track))).unwrap_or(!program.zones.is_empty());
    if map_open {
        return Tab::Map;
    }
    match ins.params.get("play_mode").copied().unwrap_or(0.0).round() as i32 {
        1 => Tab::OneShot,
        2 => Tab::Slice,
        _ => Tab::Classic,
    }
}

fn map_id(track: TrackId) -> egui::Id {
    egui::Id::unique(("sampler_map_tab", track.0))
}

/// The editor in the Sampler's instrument window.
pub fn show(app: &mut SoundApp, ui: &mut Ui, track: TrackId, ins: &Insert) {
    ui.set_min_width(WIDTH);
    let program = app.engine.session().track(track).map(|t| SamplerProgram::of(&t.extensions)).unwrap_or_default();
    let tab = tab_of(ui, track, ins, &program);
    let cx = Cx { track, ins: ins.clone(), program, tab };
    let room = ui.ctx().content_rect().height() - 140.0;
    egui::ScrollArea::vertical().max_height(room.max(240.0)).auto_shrink([false, true]).show(ui, |ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        header(app, ui, &cx);
        if cx.tab == Tab::Map {
            map::show(app, ui, &cx);
        } else {
            wave::sample(app, ui, &cx);
            mode_bar(app, ui, &cx);
        }
        controls::show(app, ui, &cx);
        keys::show(app, ui, &cx);
    });
}

/// Tabs, what the sample is, and the buttons that change it.
fn header(app: &mut SoundApp, ui: &mut Ui, cx: &Cx) {
    let t = Tokens::current();
    ui.horizontal(|ui| {
        for (tab, label) in TABS {
            let on = cx.tab == tab;
            let button = egui::Button::selectable(on, egui::RichText::new(text(label)).font(regular(13.0))).min_size(vec2(78.0, 24.0));
            let resp = ui.add(button);
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, on, text(label)));
            if resp.clicked() {
                ui.data_mut(|d| d.insert_temp(map_id(cx.track), tab == Tab::Map));
                let mode = match tab {
                    Tab::Classic => Some("classic"),
                    Tab::OneShot => Some("one_shot"),
                    Tab::Slice => Some("slice"),
                    Tab::Map => None,
                };
                if let Some(mode) = mode {
                    let _ = app.run("sampler.set", json!({"track": cx.track.0, "mode": mode}));
                }
            }
        }
        ui.add_space(12.0);
        let can_pick = app.services.pick_open.is_some();
        let load = ui.add_enabled(can_pick, egui::Button::new(text("Load Sample…")));
        let load = if can_pick { load } else { load.on_disabled_hover_text(text("Drop an audio file on this window")) };
        if load.clicked()
            && let Some(path) = pick(app, "mix.sampler_load")
        {
            let _ = app.run("sampler.load", json!({"track": cx.track.0, "path": path}));
        }
        if cx.ins.sample.is_some() && ui.button(text("Clear")).clicked() {
            let _ = app.run("mix.sampler_clear", json!({"track": cx.track.0}));
        }
        ui.label(egui::RichText::new(describe(app, &cx.ins)).font(mono(11.0)).color(t.text_dim));
    });
}

/// The file the person picks, as text a command takes.
pub(crate) fn pick(app: &mut SoundApp, command: &str) -> Option<String> {
    let path = app.services.pick_open.as_ref().and_then(|pick| pick(command, craft_audio::DECODE_EXTENSIONS))?;
    match crate::dialogs::unicode(&path) {
        Ok(path) => Some(path.to_string()),
        Err(e) => {
            app.ui.say(crate::localization::error_text(&e.to_string()));
            None
        }
    }
}

/// Name, length, channels and rate of the sample.
fn describe(app: &SoundApp, ins: &Insert) -> String {
    let s = app.engine.session();
    let source = ins.sample.and_then(|id| s.source(id));
    match (source, ins.sample.and_then(|id| s.pool.get(id))) {
        (Some(src), Some(a)) => {
            let rate = a.buffer.sample_rate.max(1);
            let secs = a.frames() as f64 / f64::from(rate);
            let width = match a.buffer.num_channels() {
                1 => "mono".to_string(),
                2 => "stereo".to_string(),
                n => format!("{n} ch"),
            };
            format!("{} · {secs:.2} s · {width} · {:.1} kHz", src.name, f64::from(rate) / 1000.0)
        }
        (Some(src), None) => format!("{}: {}", src.name, text("missing")),
        _ => text("No sample").to_string(),
    }
}

/// The controls that belong to the current way of playing.
fn mode_bar(app: &mut SoundApp, ui: &mut Ui, cx: &Cx) {
    controls::card(ui, None, |ui| {
        ui.horizontal(|ui| match cx.tab {
            Tab::Classic => {
                controls::choice(app, ui, cx, "loop_mode", "Loop");
                controls::toggle(app, ui, cx, "reverse", "Reverse");
                controls::small_knob(app, ui, cx, "crossfade", "Loop Crossfade");
            }
            Tab::OneShot => {
                controls::toggle(app, ui, cx, "reverse", "Reverse");
                ui.label(
                    egui::RichText::new(text("A note plays the sample to its end, however short the key press.")).color(Tokens::current().text_dim),
                );
            }
            Tab::Slice => slice_bar(app, ui, cx),
            Tab::Map => {}
        });
        if cx.tab == Tab::Slice || cx.program.zones.is_empty() {
            tempo::show(app, ui, cx);
        }
    });
    if !cx.program.zones.is_empty() && cx.tab != Tab::Slice {
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(text("This sampler plays its zones, not this sample.")).color(Tokens::current().text).strong());
            if ui.button(text("Remove All Zones")).clicked() {
                let _ = app.run("sampler.remove_zone", json!({"track": cx.track.0, "all": true}));
            }
        });
    }
}

#[derive(Debug, Clone, Copy)]
struct SliceSetup {
    by: usize,
    sensitivity: f32,
    division: usize,
    count: u32,
    bars: u32,
}

impl Default for SliceSetup {
    fn default() -> Self {
        Self { by: 0, sensitivity: 0.5, division: 1, count: 16, bars: 0 }
    }
}

const SLICE_BY: [(&str, &str); 3] = [("transients", "Transients"), ("beats", "Beats"), ("equal", "Equal Parts")];
const DIVISIONS: [&str; 4] = ["1/4", "1/8", "1/16", "1/32"];

fn slice_bar(app: &mut SoundApp, ui: &mut Ui, cx: &Cx) {
    let id = egui::Id::unique(("sampler_slicing", cx.track.0));
    let mut set = ui.data(|d| d.get_temp::<SliceSetup>(id)).unwrap_or_default();
    ui.vertical(|ui| {
        ui.horizontal(|ui| {
            let label = ui.label(text("Slice by"));
            egui::ComboBox::from_id_salt((id, "by"))
                .selected_text(text(SLICE_BY.get(set.by).map_or("", |x| x.1)))
                .show_ui(ui, |ui| {
                    for (i, (_, name)) in SLICE_BY.iter().enumerate() {
                        ui.selectable_value(&mut set.by, i, text(name));
                    }
                })
                .response
                .labelled_by(label.id);
            let by = SLICE_BY.get(set.by).map_or("transients", |x| x.0);
            match by {
                "transients" => {
                    let label = ui.label(text("Sensitivity"));
                    ui.add(egui::Slider::new(&mut set.sensitivity, 0.0..=1.0).fixed_decimals(2)).labelled_by(label.id);
                }
                "beats" => {
                    let label = ui.label(text("Every"));
                    egui::ComboBox::from_id_salt((id, "division"))
                        .selected_text(DIVISIONS.get(set.division).copied().unwrap_or("1/8"))
                        .show_ui(ui, |ui| {
                            for (i, name) in DIVISIONS.iter().enumerate() {
                                ui.selectable_value(&mut set.division, i, *name);
                            }
                        })
                        .response
                        .labelled_by(label.id);
                }
                _ => {
                    let label = ui.label(text("Parts"));
                    ui.add(egui::DragValue::new(&mut set.count).range(1..=64)).labelled_by(label.id);
                }
            }
            if ui.add_enabled(cx.ins.sample.is_some(), egui::Button::new(text("Slice"))).clicked() {
                let mut p = json!({"track": cx.track.0, "by": by});
                if let Some(o) = p.as_object_mut() {
                    match by {
                        "transients" => o.insert("sensitivity".into(), json!(set.sensitivity)),
                        "beats" => o.insert("division".into(), json!(DIVISIONS.get(set.division))),
                        _ => o.insert("count".into(), json!(set.count)),
                    };
                }
                let _ = app.run("sampler.slice", p);
            }
            if ui.add_enabled(!cx.program.slices.is_empty(), egui::Button::new(text("Clear Slices"))).clicked() {
                let _ = app.run("sampler.slice", json!({"track": cx.track.0, "clear": true}));
            }
            ui.label(egui::RichText::new(crate::localized_format!("{n} slices", n = cx.program.slices.len())).color(Tokens::current().text_dim));
        });
        ui.horizontal(|ui| {
            controls::toggle(app, ui, cx, "slice_gate", "Gated");
            let mut first = cx.get("slice_root").round() as u8;
            let label = ui.label(text("First key"));
            let shown = ui
                .add(egui::DragValue::new(&mut first).range(0..=127).custom_formatter(|v, _| soundcraft_midi::note_name(v as u8)))
                .labelled_by(label.id);
            if shown.changed() {
                cx.set(app, "slice_root", f32::from(first));
            }
            ui.separator();
            let label = ui.label(text("Fit to bars"));
            ui.add(
                egui::DragValue::new(&mut set.bars)
                    .range(0..=64)
                    .custom_formatter(|v, _| if v < 1.0 { text("Off").to_string() } else { format!("{v:.0}") }),
            )
            .labelled_by(label.id)
            .on_hover_text(text("Spreads the slices over this many bars at the session tempo. Follow Tempo stretches the audio itself."));
            if ui.add_enabled(!cx.program.slices.is_empty(), egui::Button::new(text("Slices to MIDI Region"))).clicked() {
                let mut p = json!({"track": cx.track.0});
                if let (Some(o), true) = (p.as_object_mut(), set.bars > 0) {
                    o.insert("bars".into(), json!(set.bars));
                }
                if let Ok(v) = app.run("sampler.slices_to_region", p) {
                    let n = v.get("notes").and_then(Value::as_u64).unwrap_or(0);
                    app.ui.say(crate::localized_format!("MIDI region with {n} notes made at the playhead", n = n));
                }
            }
        });
    });
    ui.data_mut(|d| d.insert_temp(id, set));
}
