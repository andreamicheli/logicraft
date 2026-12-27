//! Warp in the Studio layout: the switch and algorithm in the track headers and the inspector, and, while the tracks show
//! Warp (`studio.warp_view`), the transients and markers on the waveforms ([`points`]).

pub(crate) mod points;

use super::controls::letter;
use super::icons::{self, Icon};
use crate::SoundApp;
use crate::theme::Tokens;
use egui::{Rect, Sense, Ui, vec2};
use serde_json::{Value, json};
use soundcraft_dsp::warp::Algorithm;
use soundcraft_engine::warp;
use soundcraft_mix::RegionParams;
use soundcraft_model::{Clip, Session, Track, TrackKind};

/// The grids Quantize offers: ticks and what they are called.
const GRIDS: [(i64, &str); 9] =
    [(3840, "1/1"), (1920, "1/2"), (960, "1/4"), (640, "1/4t"), (480, "1/8"), (320, "1/8t"), (240, "1/16"), (160, "1/16t"), (120, "1/32")];

fn algorithm_name(a: Algorithm) -> &'static str {
    crate::localization::text(a.label())
}

/// `studio.warp_view`: whether the tracks show Warp's switch, transients and markers.
pub(super) fn view_command(app: &mut SoundApp, p: &Value) -> Result<Value, String> {
    let on = p.get("value").and_then(Value::as_bool).unwrap_or(!app.ui.studio.warp_view);
    if on && super::commands::shows_automation(app) {
        app.run("studio.automation_view", json!({"value": false}))?;
    }
    app.ui.studio.warp_view = on;
    Ok(json!({"value": on}))
}

/// The button in the tracks' menu row.
pub(super) fn view_button(app: &mut SoundApp, ui: &mut Ui) {
    let t = Tokens::current();
    let on = app.ui.studio.warp_view;
    let (r, _) = ui.allocate_exact_size(vec2(26.0, 19.0), Sense::hover());
    let resp = ui.interact(r, ui.scope_id().with("warp"), Sense::click());
    let name = crate::localization::text("Show Warp");
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, name));
    if on || resp.hovered() {
        ui.painter().rect_filled(r, 4.0, if on { t.accent } else { t.button });
    }
    icons::draw(ui.painter(), r.shrink(1.0), Icon::Warp, if on { t.ink_on(t.accent) } else { t.text });
    crate::widgets::show_focus(ui.painter(), r, &resp);
    let chord = super::keys::chord_of("studio.warp_view", &json!({})).unwrap_or_default();
    if resp.on_hover_text(format!("{name} ({chord})")).clicked() {
        run(app, "studio.warp_view", &json!({}));
    }
}

pub(super) fn run(app: &mut SoundApp, id: &str, p: &Value) {
    if let Err(e) = app.run(id, p.clone()) {
        app.ui.say(crate::localization::error_text(&e));
    }
}

/// Whether `track`'s header has a row for Warp.
pub(super) fn in_header(app: &SoundApp, track: &Track) -> bool {
    app.ui.studio.warp_view && track.kind == TrackKind::Audio
}

/// The header's row for Warp: its switch, and a menu with the algorithms.
pub(super) fn header(app: &mut SoundApp, ui: &mut Ui, track: &Track, r: Rect) {
    let r = r.shrink2(vec2(0.0, 1.5));
    let (switch, menu) = r.split_left_right_at_x(r.min.x + 46.0);
    let now = warp::algorithm(track);
    let name = crate::localized_format!("Warp on {track}", track = track.name);
    let lit = Tokens::current().accent;
    let resp = letter(ui, switch, crate::localization::text("Warp"), now.is_some(), false, lit, &name);
    if resp.on_hover_text(name).clicked() {
        run(app, "warp.track", &json!({"tracks": [track.id.0], "on": now.is_none()}));
    }
    let shown = now.map_or_else(|| crate::localization::text("Off"), algorithm_name);
    let name = crate::localized_format!("Warp algorithm of {track}: {algorithm}", track = track.name, algorithm = shown);
    let id = egui::Id::unique(("studio_warp_algorithm", track.id.0));
    super::track_header::menu_box(ui, menu.with_min_x(menu.min.x + 4.0), id, shown, &name, |ui| algorithms(app, ui, track));
}

pub(super) fn algorithms(app: &mut SoundApp, ui: &mut Ui, track: &Track) {
    let now = warp::algorithm(track);
    let id = track.id.0;
    if ui.selectable_label(now.is_none(), crate::localization::text("Off")).clicked() {
        run(app, "warp.track", &json!({"tracks": [id], "on": false}));
    }
    ui.separator();
    for a in Algorithm::ALL {
        let suits = match a {
            Algorithm::Slicing => "Drums and percussion: cuts at transients, stretches nothing",
            Algorithm::Rhythmic => "Rhythmic parts: guitars, keyboards and drums with a tail",
            Algorithm::Monophonic => "One voice or instrument, one note at a time",
            Algorithm::Polyphonic => "Chords and whole mixes",
            Algorithm::Speed => "Like tape: the pitch changes with the speed",
        };
        let resp = ui.selectable_label(now == Some(a), algorithm_name(a)).on_hover_text(crate::localization::text(suits));
        if resp.clicked() {
            run(app, "warp.track", &json!({"tracks": [id], "algorithm": a.id()}));
        }
    }
}

/// Warp over the regions in a track's lane, after the lane's own drawing and input.
pub(crate) fn lane(app: &mut SoundApp, ui: &mut Ui, s: &Session, track: &Track, lane: Rect, tl: Rect) {
    if !in_header(app, track) || warp::algorithm(track).is_none() || app.gesture.is_some() {
        return;
    }
    for c in track.clips() {
        let r = Rect::from_x_y_ranges(crate::edit_window::x_of(s, tl, c.start)..=crate::edit_window::x_of(s, tl, c.end()), lane.y_range());
        if r.intersects(lane) {
            points::show(app, ui, track, c, points::Place { view: s, tl, body: super::regions::below_name(r) }, "studio_warp");
        }
    }
}

/// The inspector's rows for the selected regions, when they are audio on tracks with Warp on.
pub(super) fn region_fields(app: &mut SoundApp, ui: &mut Ui, clips: &[&Clip]) {
    use super::inspector::field;
    let text = crate::localization::text;
    let s = app.engine.session_arc();
    let warpable = |c: &&Clip| c.is_audio() && s.find_clip(c.id).and_then(|(t, _)| s.track(t)).is_some_and(|t| warp::algorithm(t).is_some());
    if clips.is_empty() || !clips.iter().all(warpable) {
        return;
    }
    let ids: Vec<u64> = clips.iter().map(|c| c.id.0).collect();
    let mut on = clips.iter().all(|c| warp::WarpClip::of(&s, c).is_some_and(|w| !w.off));
    field(ui, text("Warp"), |ui| {
        if crate::widgets::checkbox(ui, &mut on, text("Follow the bars")).changed() {
            run(app, "warp.region", &json!({"clips": ids, "on": on}));
        }
    });
    if !on {
        return;
    }
    let Some(params) = clips.first().map(|c| RegionParams::of(&c.extensions)) else { return };
    let grid = match GRIDS.iter().find(|g| g.0 == params.grid) {
        Some((_, name)) => (*name).to_owned(),
        None if params.grid == 0 => text("Off").to_owned(),
        None => crate::localized_format!("{n} ticks", n = params.grid),
    };
    field(ui, text("Quantize"), |ui| {
        let name = crate::localized_format!("Region quantize: {grid}", grid = grid);
        super::controls::menu_button(ui, &grid, &name, |ui| {
            for (ticks, name) in std::iter::once((0, text("Off"))).chain(GRIDS) {
                if ui.selectable_label(ticks == params.grid, name).clicked() {
                    run(app, "region.set_params", &json!({"clips": ids, "grid": ticks}));
                }
            }
        });
    });
    if params.grid == 0 {
        return;
    }
    for (label, name, key, mut value) in
        [("Swing", "Region quantize swing", "swing", params.swing), ("Strength", "Region quantize strength", "strength", params.strength)]
    {
        field(ui, text(label), |ui| {
            let step = format!("studio_region_{key}");
            let resp = ui.add(egui::DragValue::new(&mut value).range(0..=100).suffix("%").update_while_editing(false));
            let resp = resp.accessible_name(text(name));
            if resp.changed() {
                let _ = app.engine.execute_merged("region.set_params", &json!({"clips": ids, key: value}), &step);
            }
            crate::widgets::end_value_edit(&mut app.engine, &resp, &step);
        });
    }
}
