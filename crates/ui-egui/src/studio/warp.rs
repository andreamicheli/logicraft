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
use soundcraft_model::{Clip, Session, Track, TrackKind};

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

/// Warp over the regions in a track's lane, after the lane's own drawing and input. Under the names and between the
/// edges the Pointer is Warp's while the tracks show it; every other tool goes on doing what it does to regions.
pub(crate) fn lane(app: &mut SoundApp, ui: &mut Ui, s: &Session, track: &Track, lane: Rect, tl: Rect) {
    if !in_header(app, track) || warp::algorithm(track).is_none() || app.gesture.is_some() {
        return;
    }
    let edits = app.ui.studio.tool == super::ArrangeTool::Pointer;
    for c in track.clips() {
        let r = Rect::from_x_y_ranges(crate::edit_window::x_of(s, tl, c.start)..=crate::edit_window::x_of(s, tl, c.end()), lane.y_range());
        if r.intersects(lane) {
            points::show(app, ui, track, c, points::Place { view: s, tl, body: super::regions::below_name(r), edits }, "studio_warp");
        }
    }
}

/// Whether Warp plays `clip`: it is audio on a track with Warp on, and follows the bars. Such a region takes Quantize.
pub(super) fn follows(s: &Session, clip: &Clip) -> bool {
    on_track(s, clip) && warp::WarpClip::of(s, clip).is_some_and(|w| !w.off)
}

fn on_track(s: &Session, clip: &Clip) -> bool {
    clip.is_audio() && !warp::in_folder(clip) && s.find_clip(clip.id).and_then(|(t, _)| s.track(t)).is_some_and(|t| warp::algorithm(t).is_some())
}

/// The inspector's Warp row for those of `clips` that are on tracks with Warp on.
pub(super) fn follow_row(app: &mut SoundApp, ui: &mut Ui, clips: &[&Clip]) {
    let text = crate::localization::text;
    let s = app.engine.session_arc();
    let warpable: Vec<&Clip> = clips.iter().copied().filter(|c| on_track(&s, c)).collect();
    if warpable.is_empty() {
        return;
    }
    let ids: Vec<u64> = warpable.iter().map(|c| c.id.0).collect();
    super::inspector::field(ui, text("Warp"), |ui| {
        let on = super::region_inspector::common(warpable.iter().map(|c| follows(&s, c)));
        let id = ui.scope_id().with("region_follow");
        if let Some(on) = super::value::tri_check(ui, id, text("Follow bars"), text("Follow bars"), on) {
            run(app, "warp.region", &json!({"clips": ids, "on": on}));
        }
    });
}
