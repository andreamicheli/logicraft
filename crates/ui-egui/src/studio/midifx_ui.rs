//! MIDI effects: the slots of a channel strip and a window per effect. Everything goes through the `midifx.*`
//! commands; which windows are open is the layout's own state (`studio.midifx_window`).

use crate::SoundApp;
use crate::knob::Knob;
use crate::theme::Tokens;
use crate::widgets::show_focus;
use egui::{Align2, Color32, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use serde_json::{Value, json};
use soundcraft_dsp::{ParamInfo, Taper, Unit};
use soundcraft_mix::{FxParam, FxType, FxValue, MAX_MIDI_FX, MIDI_FX_TYPES, MidiFx, midi_fx_type, read_midi_fx};
use soundcraft_model::{Track, TrackId};

/// A slot being dragged to another place in its chain.
#[derive(Clone, Copy)]
struct Dragged {
    track: TrackId,
    fx: u64,
}

pub(super) fn chain(track: &Track) -> Vec<MidiFx> {
    read_midi_fx(&track.extensions)
}

/// How many slots the strip of `track` shows: its effects and an empty one.
pub(super) fn slots(track: &Track) -> usize {
    if matches!(track.kind, soundcraft_model::TrackKind::Instrument | soundcraft_model::TrackKind::Midi) {
        (chain(track).len() + 1).min(MAX_MIDI_FX)
    } else {
        0
    }
}

fn type_label(kind: &str) -> String {
    midi_fx_type(kind).map_or_else(|| kind.to_owned(), |t| crate::localization::text(t.label).to_owned())
}

fn run(app: &mut SoundApp, id: &str, params: Value) {
    if let Err(e) = app.run(id, params) {
        app.ui.say(e);
    }
}

/// The menu that adds an effect to the chain of `track`.
fn add_menu(app: &mut SoundApp, ui: &mut Ui, track: TrackId) {
    for ty in MIDI_FX_TYPES {
        let resp = ui.button(crate::localization::text(ty.label)).on_hover_text(crate::localization::text(ty.about));
        if resp.clicked() {
            if let Ok(made) = app.run("midifx.add", json!({"track": track.0, "type": ty.id}))
                && let Some(id) = made.get("id").and_then(Value::as_u64)
            {
                run(app, "studio.midifx_window", json!({"track": track.0, "id": id, "open": true}));
            }
            ui.close();
        }
    }
}

/// Slot `index` of the chain of `track` in `r`: an effect, or the empty slot after the last.
pub(super) fn slot(app: &mut SoundApp, ui: &mut Ui, track: &Track, index: usize, r: Rect) {
    let t = Tokens::current();
    let text = crate::localization::text;
    let chain = chain(track);
    let Some(fx) = chain.get(index) else {
        let resp = ui.interact(r, ui.scope_id().with(("midifx_add", track.id.0, index)), Sense::click());
        let name = crate::localized_format!("Add a MIDI effect to {track}", track = track.name);
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), &name));
        ui.painter().rect(r, 3.0, t.slot_bg, Stroke::new(1.0, if resp.hovered() { t.text_dim } else { t.border }), StrokeKind::Inside);
        ui.painter().text(r.center(), Align2::CENTER_CENTER, text("MIDI FX"), crate::theme::regular(10.0), t.text_dim);
        show_focus(ui.painter(), r, &resp);
        egui::Popup::menu(&resp).show(|ui| add_menu(app, ui, track.id));
        drop_target(app, ui, &resp, track.id, chain.len());
        return;
    };
    let label = type_label(&fx.kind);
    // The dot bypasses; the name opens the editor.
    let dot = Rect::from_min_size(r.min, vec2(16.0, r.height()));
    let dot_resp = ui.interact(dot, ui.scope_id().with(("midifx_bypass", track.id.0, fx.id)), Sense::click());
    let dot_name = crate::localized_format!("Bypass {name} on {track}", name = label, track = track.name);
    dot_resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), fx.bypass, &dot_name));
    let resp = ui.interact(r.with_min_x(dot.max.x), ui.scope_id().with(("midifx_slot", track.id.0, fx.id)), Sense::click_and_drag());
    let name = crate::localized_format!("MIDI effect {name} of {track}", name = label, track = track.name);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), &name));
    let face = if fx.bypass { t.button } else { t.accent.lerp_to_gamma(t.button, 0.45) };
    let p = ui.painter();
    p.rect(r, 3.0, face, Stroke::new(1.0, if resp.hovered() { t.text_dim } else { t.button_border }), StrokeKind::Inside);
    let ink = if fx.bypass { t.text_dim } else { t.text_on(face) };
    p.circle(dot.center(), 3.5, if fx.bypass { Color32::TRANSPARENT } else { ink }, Stroke::new(1.2, ink));
    p.with_clip_rect(r.with_min_x(dot.max.x).shrink(1.0)).text(
        pos2(dot.max.x + 1.0, r.center().y),
        Align2::LEFT_CENTER,
        &label,
        crate::theme::regular(10.5),
        ink,
    );
    show_focus(ui.painter(), dot, &dot_resp);
    show_focus(ui.painter(), resp.rect, &resp);
    if dot_resp.on_hover_text(&dot_name).clicked() {
        run(app, "midifx.bypass", json!({"track": track.id.0, "id": fx.id}));
    }
    if resp.clicked() {
        run(app, "studio.midifx_window", json!({"track": track.id.0, "id": fx.id, "open": true}));
    }
    if resp.drag_started() {
        egui::DragAndDrop::set_payload(ui.ctx(), Dragged { track: track.id, fx: fx.id });
    }
    let (fx_id, bypass, len) = (fx.id, fx.bypass, chain.len());
    resp.context_menu(|ui| {
        if ui.button(if bypass { text("Turn On") } else { text("Bypass") }).clicked() {
            run(app, "midifx.bypass", json!({"track": track.id.0, "id": fx_id}));
            ui.close();
        }
        for (label, to, ok) in [(text("Move Up"), index.checked_sub(1), index > 0), (text("Move Down"), Some(index + 1), index + 1 < len)] {
            if ui.add_enabled(ok, egui::Button::new(label)).clicked() {
                run(app, "midifx.move", json!({"track": track.id.0, "id": fx_id, "index": to}));
                ui.close();
            }
        }
        if ui.button(text("Remove")).clicked() {
            run(app, "midifx.remove", json!({"track": track.id.0, "id": fx_id}));
            ui.close();
        }
    });
    drop_target(app, ui, &resp, track.id, index);
}

/// A slot takes an effect dragged from another place in the same chain.
fn drop_target(app: &mut SoundApp, ui: &Ui, resp: &egui::Response, track: TrackId, index: usize) {
    if resp.dnd_hover_payload::<Dragged>().is_some_and(|d| d.track == track) {
        ui.painter().rect_stroke(resp.rect, 3.0, Stroke::new(1.5, Tokens::current().accent), StrokeKind::Inside);
    }
    if let Some(d) = resp.dnd_release_payload::<Dragged>()
        && d.track == track
    {
        run(app, "midifx.move", json!({"track": track.0, "id": d.fx, "index": index}));
    }
}

/// The open editor windows. An effect that is gone closes its window.
pub(super) fn windows(app: &mut SoundApp, ctx: &egui::Context) {
    let open = app.ui.studio.fx_open.clone();
    for (track, id) in open {
        let s = app.engine.session_arc();
        let found = s.track(track).and_then(|t| chain(t).into_iter().find(|f| f.id == id).map(|f| (t, f)));
        let Some((t, fx)) = found else {
            app.ui.studio.fx_open.retain(|w| *w != (track, id));
            continue;
        };
        let title = crate::localized_format!("{effect} – {track}", effect = type_label(&fx.kind), track = t.name);
        let mut keep = true;
        egui::Window::new(title)
            .id(egui::Id::unique(("midifx_window", track.0, id)))
            .open(&mut keep)
            .collapsible(false)
            .resizable(false)
            .default_pos(ctx.content_rect().center() - vec2(220.0, 160.0))
            .show(ctx, |ui| editor(app, ui, track, &fx));
        if !keep {
            run(app, "studio.midifx_window", json!({"track": track.0, "id": id, "open": false}));
        }
    }
}

fn number_of(fx: &MidiFx, p: &FxParam, default: i32) -> f32 {
    fx.params.get(p.id).and_then(Value::as_f64).map_or(default as f32, |v| v as f32)
}

fn set(app: &mut SoundApp, track: TrackId, id: u64, key: &str, value: Value) {
    run(app, "midifx.set_params", json!({"track": track.0, "id": id, "params": {key: value}}));
}

fn editor(app: &mut SoundApp, ui: &mut Ui, track: TrackId, fx: &MidiFx) {
    let text = crate::localization::text;
    let t = Tokens::current();
    let Some(ty) = midi_fx_type(&fx.kind) else {
        ui.label(text("This effect is from a newer version. It passes the notes on unchanged."));
        return;
    };
    ui.set_width(440.0);
    ui.horizontal(|ui| {
        let id = ui.scope_id().with(("midifx_on", fx.id));
        if let Some(on) = super::value::tri_check(ui, id, text("On"), text("On"), Some(!fx.bypass)) {
            run(app, "midifx.bypass", json!({"track": track.0, "id": fx.id, "value": !on}));
        }
        ui.label(egui::RichText::new(text(ty.about)).font(crate::theme::regular(11.0)).color(t.text_dim));
    });
    ui.add_space(6.0);
    menus(app, ui, track, fx, ty);
    knobs(app, ui, track, fx, ty);
    if ty.id == "arpeggiator" {
        ui.add_space(6.0);
        arp_view(ui, fx, ty);
    }
}

/// Choices, switches and lists.
fn menus(app: &mut SoundApp, ui: &mut Ui, track: TrackId, fx: &MidiFx, ty: &FxType) {
    let text = crate::localization::text;
    let scale_mode = fx.params.get("mode").and_then(Value::as_str) == Some("scale");
    egui::Grid::new(("midifx_menus", fx.id)).num_columns(2).spacing(vec2(10.0, 4.0)).show(ui, |ui| {
        for p in ty.params {
            // A chord takes intervals or scale steps, by its mode.
            if ty.id == "chord" && ((p.id == "intervals" && scale_mode) || (matches!(p.id, "key" | "scale" | "steps") && !scale_mode)) {
                continue;
            }
            match p.value {
                FxValue::Choice { of, default } => {
                    ui.label(text(p.label));
                    let current = fx.params.get(p.id).and_then(Value::as_str).or_else(|| of.get(default).copied()).unwrap_or_default();
                    let items: Vec<(&str, String)> = of.iter().map(|v| (*v, choice_label(v))).collect();
                    if let Some(v) = super::value::choose(ui, egui::Id::unique(("midifx", fx.id, p.id)), text(p.label), Some(current), &items, 170.0)
                    {
                        set(app, track, fx.id, p.id, v.into());
                    }
                    ui.end_row();
                }
                FxValue::Switch { default } => {
                    ui.label(text(p.label));
                    let now = fx.params.get(p.id).and_then(Value::as_bool).unwrap_or(default);
                    let widget = ui.scope_id().with(("midifx_switch", fx.id, p.id));
                    if let Some(on) = super::value::tri_check(ui, widget, text(p.label), "", Some(now)) {
                        set(app, track, fx.id, p.id, on.into());
                    }
                    ui.end_row();
                }
                FxValue::List { default, .. } => {
                    ui.label(text(p.label));
                    list_field(app, ui, track, fx, p, default);
                    ui.end_row();
                }
                FxValue::Int { .. } => {}
            }
        }
    });
}

fn choice_label(v: &str) -> String {
    let words: Vec<String> = v
        .split('_')
        .map(|w| {
            let mut c = w.chars();
            c.next().map_or_else(String::new, |f| f.to_uppercase().collect::<String>() + c.as_str())
        })
        .collect();
    crate::localization::text(&words.join(" ")).to_owned()
}

/// Numbers separated by commas; Enter applies them.
fn list_field(app: &mut SoundApp, ui: &mut Ui, track: TrackId, fx: &MidiFx, p: &FxParam, default: &[i32]) {
    let shown: Vec<i64> = fx
        .params
        .get(p.id)
        .and_then(Value::as_array)
        .map_or_else(|| default.iter().map(|v| i64::from(*v)).collect(), |a| a.iter().filter_map(Value::as_i64).collect());
    let id = egui::Id::unique(("midifx_list", track.0, fx.id, p.id));
    let joined = shown.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ");
    let mut typed = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| joined.clone());
    let resp = ui.add(egui::TextEdit::singleline(&mut typed).id(id).desired_width(170.0));
    let resp = crate::widgets::named_text_field(resp, crate::localization::text(p.label));
    if resp.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, typed.clone()));
    }
    if resp.lost_focus() {
        ui.data_mut(|d| d.remove::<String>(id));
        if typed != joined {
            let numbers: Option<Vec<i64>> = typed.split([',', ' ']).filter(|s| !s.is_empty()).map(|s| s.parse().ok()).collect();
            match numbers {
                Some(n) => set(app, track, fx.id, p.id, json!(n)),
                None => app.ui.say(crate::localization::text("Type whole numbers separated by commas").to_owned()),
            }
        }
    }
}

/// A knob for each number.
fn knobs(app: &mut SoundApp, ui: &mut Ui, track: TrackId, fx: &MidiFx, ty: &FxType) {
    let t = Tokens::current();
    let text = crate::localization::text;
    ui.horizontal_wrapped(|ui| {
        for p in ty.params {
            let FxValue::Int { min, max, default } = p.value else { continue };
            let (r, _) = ui.allocate_exact_size(vec2(104.0, 84.0), Sense::hover());
            let info = ParamInfo {
                id: p.id,
                name: p.label,
                min: min as f32,
                max: max as f32,
                default: default as f32,
                unit: Unit::None,
                taper: Taper::Linear,
                choices: &[],
                automatable: false,
            };
            let mut v = number_of(fx, p, default);
            let name = text(p.label);
            let resp = Knob::new(&info, name, t.accent, 20.0).show(ui, pos2(r.center().x, r.min.y + 30.0), &mut v);
            ui.painter().text(
                pos2(r.center().x, r.min.y + 62.0),
                Align2::CENTER_CENTER,
                format!("{}", v.round() as i64),
                crate::theme::bold(11.0),
                t.text,
            );
            let caption = ui.painter().layout(name.to_owned(), crate::theme::regular(10.0), t.text_dim, 102.0);
            ui.painter().galley(pos2(r.center().x - caption.size().x * 0.5, r.min.y + 70.0), caption, t.text_dim);
            let step = format!("studio_midifx:{}:{}", fx.id, p.id);
            if resp.changed() {
                let params = json!({"track": track.0, "id": fx.id, "params": {p.id: v.round() as i64}});
                if let Err(e) = app.engine.execute_merged("midifx.set_params", &params, &step) {
                    app.ui.say(e.to_string());
                }
            }
            if resp.drag_stopped() || (resp.changed() && !resp.dragged()) {
                app.engine.end_merge();
            }
        }
    });
}

/// The notes of one pass of the pattern over C, E and G, as keys above the lowest. Random order has no fixed pattern.
fn arp_steps(order: &str, octaves: i64) -> Vec<i64> {
    let up: Vec<i64> = (0..octaves).flat_map(|o| [0, 4, 7].map(|k| k + 12 * o)).collect();
    match order {
        "down" => up.iter().rev().copied().collect(),
        "up_down" => {
            let back = up.iter().rev().skip(1).take(up.len().saturating_sub(2)).copied();
            up.iter().copied().chain(back).collect()
        }
        _ => up,
    }
}

/// A picture of the pattern: sixteen steps, each note as high as its key, as long as the gate, late by the swing.
fn arp_view(ui: &mut Ui, fx: &MidiFx, ty: &FxType) {
    let t = Tokens::current();
    let text = crate::localization::text;
    let get = |key: &str| {
        let default = ty.params.iter().find(|p| p.id == key).map(|p| p.value);
        match default {
            Some(FxValue::Int { default, .. }) => fx.params.get(key).and_then(Value::as_i64).unwrap_or(i64::from(default)),
            _ => 0,
        }
    };
    let order = fx.params.get("order").and_then(Value::as_str).unwrap_or("up");
    let octaves = get("octaves").clamp(1, 4);
    let (gate, swing) = (get("gate").clamp(1, 100) as f32 / 100.0, get("swing").clamp(0, 100) as f32 / 100.0);
    let rate = fx.params.get("rate").and_then(Value::as_str).unwrap_or("1/16");
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 110.0), Sense::hover());
    let steps = arp_steps(order, octaves);
    let said = crate::localized_format!(
        "Pattern for a C major chord: {order}, {octaves} octaves, {rate} steps",
        order = choice_label(order),
        octaves = octaves,
        rate = rate
    );
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &said));
    let p = ui.painter();
    p.rect(r, 4.0, t.counter_bg, Stroke::new(1.0, t.border), StrokeKind::Inside);
    if order == "random" {
        p.text(r.center(), Align2::CENTER_CENTER, text("The order is random"), crate::theme::regular(11.0), t.text_dim);
        return;
    }
    let inner = r.shrink(6.0);
    const COUNT: usize = 16;
    let w = inner.width() / COUNT as f32;
    let top = (steps.iter().copied().max().unwrap_or(12) + 1).max(12) as f32;
    for i in 0..COUNT {
        let x = inner.min.x + i as f32 * w;
        if i % 4 == 0 {
            p.vline(x, inner.y_range(), Stroke::new(1.0, t.border_light));
        }
        let Some(key) = steps.get(i % steps.len().max(1)).copied() else { continue };
        let late = if i % 2 == 1 { swing * w / 3.0 } else { 0.0 };
        let h = (inner.height() / top).clamp(4.0, 10.0);
        let y = inner.max.y - (key as f32 + 1.0) / top * inner.height();
        p.rect_filled(Rect::from_min_size(pos2(x + 1.0 + late, y), vec2((w - 2.0) * gate, h)), 2.0, t.accent);
    }
}

#[cfg(test)]
mod tests {
    use super::arp_steps;

    #[test]
    fn the_picture_follows_the_arpeggio_order() {
        assert_eq!(arp_steps("down", 1), [7, 4, 0]);
        assert_eq!(arp_steps("up_down", 1), [0, 4, 7, 4], "the ends are not played twice");
        assert_eq!(arp_steps("up", 2).len(), 6);
    }
}
