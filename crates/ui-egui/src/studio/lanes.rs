//! More automation lanes under a track, one parameter each, opened by the triangle in its header. The session keeps
//! which are open (`arrange.automation_lane`); they show while the track shows automation.

use super::automation::Line;
use super::controls::flat_icon;
use super::icons::Icon;
use super::track_header::menu_box;
use crate::SoundApp;
use crate::edit_window::{automation_id, draw_automation_line, param_label, shown_automation};
use crate::theme::Tokens;
use egui::{Rect, Sense, Shape, Stroke, Ui, pos2, vec2};
use serde_json::json;
use soundcraft_engine::arrange::open_lanes;
use soundcraft_model::{INSTRUMENT_AUTO_SLOT, Session, Track, parse_auto_param};

const LANE_H: f32 = 48.0;

/// The parameters of the lanes open under `track`, without the one its main lane shows.
fn params(s: &Session, track: &Track) -> Vec<String> {
    if parse_auto_param(&track.view).is_none() {
        return Vec::new();
    }
    open_lanes(s, track.id).into_iter().filter(|p| *p != track.view && parse_auto_param(p).is_some()).collect()
}

/// How much of the track's row they take, at its bottom.
pub(crate) fn height(s: &Session, track: &Track) -> f32 {
    if s.edit.flags.is_empty() { 0.0 } else { params(s, track).len() as f32 * LANE_H + super::takes::height(s, track) }
}

/// Where lane `index` is.
pub(super) fn area(s: &Session, track: &Track, row: Rect, tl: Rect, index: usize) -> Option<Rect> {
    let n = params(s, track).len();
    (index < n).then(|| {
        let top = row.max.y - (n - index) as f32 * LANE_H;
        Rect::from_min_max(pos2(tl.min.x, top + 1.0), pos2(tl.max.x, top + LANE_H))
    })
}

/// Draw the lanes of `track` with their headers and run what is done on them.
pub(crate) fn show(app: &mut SoundApp, ui: &mut Ui, s: &Session, track: &Track, row: Rect, tl: Rect) {
    let t = Tokens::current();
    super::takes::show(app, ui, s, track, row, tl, params(s, track).len() as f32 * LANE_H);
    for (i, id) in params(s, track).into_iter().enumerate() {
        let (Some(area), Some(param)) = (area(s, track, row, tl, i), parse_auto_param(&id)) else { continue };
        let head = Rect::from_min_max(pos2(row.min.x, area.min.y), pos2(tl.min.x, area.max.y));
        ui.painter().rect_filled(area.union(head), 0.0, t.playlist_lane);
        ui.painter().hline(row.min.x..=tl.max.x, area.min.y - 0.5, Stroke::new(1.0, t.border));
        ui.painter().vline(tl.min.x - 0.5, area.y_range(), Stroke::new(1.0, t.border));
        header(app, ui, track, &id, &param, head);
        let painter = ui.painter().with_clip_rect(area.intersect(ui.clip_rect()));
        draw_automation_line(&painter, s, track, &param, tl, area, None);
        let resp = ui.interact(area, ui.scope_id().with(("automation_lane", track.id.0, i)), Sense::CLICK | Sense::DRAG);
        let line = Line { track: track.id, param };
        super::gestures::automation_lane(app, ui, &resp, track, (i, line), area, tl);
    }
}

fn header(app: &mut SoundApp, ui: &mut Ui, track: &Track, id: &str, param: &soundcraft_model::AutoParam, r: Rect) {
    ui.painter().rect_filled(r.with_max_x(r.min.x + 4.0), 0.0, crate::theme::rgb(track.color));
    let y = r.center().y;
    let shown = param_label(track, param);
    let name = crate::localized_format!("Automation lane of {track}: {parameter}", track = track.name, parameter = shown);
    let (right, left) = (r.max.x - 10.0, r.min.x + 40.0);
    let button = |x: f32| Rect::from_center_size(pos2(x, y), vec2(18.0, 18.0));
    let close = crate::localized_format!("Close the lane of {parameter}", parameter = shown);
    let track_id = track.id.0;
    if flat_icon(ui, button(right - 9.0), Icon::Close, &close).clicked() {
        let _ = app.run("arrange.automation_lane", json!({"track": track_id, "param": id, "open": false}));
    }
    if flat_icon(ui, button(right - 29.0), Icon::Plus, crate::localization::text("One more automation lane")).clicked() {
        open_next(app, track);
    }
    let fields = super::automation_fields::width(right - 42.0 - left - 62.0);
    let well = Rect::from_min_max(pos2(right - 42.0 - fields, y - 10.0), pos2(right - 42.0, y + 10.0));
    super::automation_fields::show(app, ui, track, param, well);
    let choice = Rect::from_min_max(pos2(left, y - 10.0), pos2(well.min.x - 4.0, y + 10.0));
    if choice.width() > 30.0 {
        let key = egui::Id::unique(("studio_lane_param", track_id, id.to_owned()));
        menu_box(ui, choice, key, &shown, &name, |ui| {
            parameters(app, ui, track, id, |app, to| {
                let _ = app.run("arrange.automation_lane", json!({"track": track_id, "param": id, "open": false}));
                let _ = app.run("arrange.automation_lane", json!({"track": track_id, "param": to, "open": true}));
            });
        });
    }
}

/// The triangle that opens a lane under the track, or closes them all. Option opens one for everything automated.
pub(super) fn disclosure(app: &mut SoundApp, ui: &mut Ui, track: &Track, r: Rect) {
    let t = Tokens::current();
    let open = params(app.engine.session(), track);
    let resp = ui.interact(r, ui.scope_id().with(("lanes", track.id.0)), Sense::click());
    let name = crate::localized_format!("Automation lanes of {track}", track = track.name);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, !open.is_empty(), &name));
    let c = r.center();
    let points = if open.is_empty() {
        vec![pos2(c.x - 2.5, c.y - 4.0), pos2(c.x + 3.5, c.y), pos2(c.x - 2.5, c.y + 4.0)]
    } else {
        vec![pos2(c.x - 4.0, c.y - 2.5), pos2(c.x + 4.0, c.y - 2.5), pos2(c.x, c.y + 3.5)]
    };
    ui.painter().add(Shape::convex_polygon(points, if resp.hovered() { t.text } else { t.text_dim }, Stroke::NONE));
    crate::widgets::show_focus(ui.painter(), r, &resp);
    if resp.clicked() && ui.input(|i| i.modifiers.alt) {
        open_automated(app, track);
    } else if resp.clicked() {
        if open.is_empty() {
            open_next(app, track);
        } else {
            for id in open {
                let _ = app.run("arrange.automation_lane", json!({"track": track.id.0, "param": id, "open": false}));
            }
        }
    }
    resp.on_hover_text(crate::localized_format!("{name}. With Option: all that have automation", name = name));
}

/// Open a lane for every parameter with automation, or close them all when they are open.
fn open_automated(app: &mut SoundApp, track: &Track) {
    let open = params(app.engine.session(), track);
    let used = track.automation.iter().filter(|l| !l.points.is_empty()).map(|l| automation_id(&l.param));
    let used: Vec<String> = used.filter(|id| *id != track.view && parse_auto_param(id).is_some()).collect();
    let to_open: Vec<&String> = used.iter().filter(|id| !open.contains(id)).collect();
    let (ids, value) = if to_open.is_empty() { (open.iter().collect(), false) } else { (to_open, true) };
    for id in ids {
        if let Err(e) = app.run("arrange.automation_lane", json!({"track": track.id.0, "param": id, "open": value})) {
            app.ui.say(crate::localization::error_text(&e));
        }
    }
}

/// Open a lane for the next parameter that has automation and isn't shown, or else the next of volume, pan and mute.
fn open_next(app: &mut SoundApp, track: &Track) {
    let s = app.engine.session();
    let shown = |id: &String| params(s, track).contains(id) || *id == track.view || shown_automation(track).is_some_and(|p| automation_id(&p) == *id);
    let automated = track.automation.iter().filter(|l| !l.points.is_empty()).map(|l| automation_id(&l.param));
    let next = automated.chain(["volume", "pan", "mute"].map(String::from)).find(|id| !shown(id));
    let Some(id) = next.or_else(|| choices(s, track).into_iter().flat_map(|(_, list)| list).map(|(id, _)| id).find(|id| !shown(id))) else {
        return;
    };
    let _ = app.run("arrange.automation_lane", json!({"track": track.id.0, "param": id, "open": true}));
}

/// What the parameters of a track are called and their ids, in groups; the first group has no name.
type Choices = Vec<(String, Vec<(String, String)>)>;

fn choices(s: &Session, track: &Track) -> Choices {
    let named = |id: &str| parse_auto_param(id).map(|p| (id.to_owned(), crate::localization::text(&param_label(track, &p)).to_owned()));
    let pans = track.mixer.pan.len();
    let main = ["volume", "pan", "pan2", "mute"].into_iter().filter(|id| match *id {
        "pan" => pans > 0,
        "pan2" => pans > 1 && soundcraft_mix::has_pan_and_sends(track.kind),
        _ => true,
    });
    let mut out = vec![(String::new(), main.filter_map(named).collect())];
    let from = soundcraft_mix::strip_processing_format(track, soundcraft_mix::main_channels(s));
    for (letter, send) in ('a'..='j').zip(&track.mixer.sends) {
        let Some(soundcraft_model::Route::Bus(bus)) = send.as_ref().map(|x| &x.target) else { continue };
        let Some(to) = s.busses.iter().find(|b| b.id == *bus).map(|b| b.format) else { continue };
        let panned = from.channels() == 1 && to == soundcraft_model::ChannelFormat::Stereo;
        let list = [("level", "Level", true), ("pan", "Pan", panned), ("mute", "Mute", !from.is_ambisonic() && !to.is_ambisonic())];
        let list =
            list.into_iter().filter(|x| x.2).map(|(what, label, _)| (format!("send_{letter}_{what}"), crate::localization::text(label).to_owned()));
        out.push((crate::localized_format!("Send {letter}", letter = letter.to_ascii_uppercase()), list.collect()));
    }
    let slots = track.mixer.inserts.iter().enumerate().filter_map(|(i, ins)| Some((u8::try_from(i).ok()?, ins.as_ref()?)));
    for (slot, ins) in track.instrument.iter().map(|i| (INSTRUMENT_AUTO_SLOT, i)).chain(slots) {
        let Some(info) = crate::mix_window::plugin_info(&ins.plugin) else { continue };
        let id = |p: &str| automation_id(&soundcraft_model::AutoParam::Plugin { slot, param: p.to_owned() });
        out.push((info.name.to_string(), info.params.iter().filter(|p| p.automatable).map(|p| (id(p.id), p.name.to_string())).collect()));
    }
    out
}

/// The menu of what can be automated on `track`, plug-in parameters included; `pick` gets the one chosen.
pub(super) fn parameters(app: &mut SoundApp, ui: &mut Ui, track: &Track, now: &str, mut pick: impl FnMut(&mut SoundApp, &str)) {
    let groups = choices(app.engine.session(), track);
    for (group, list) in groups {
        let mut items = |app: &mut SoundApp, ui: &mut Ui| {
            for (id, label) in &list {
                let has = parse_auto_param(id).and_then(|p| track.lane(&p)).is_some_and(|l| !l.points.is_empty());
                let label = if has { format!("{label} •") } else { label.clone() };
                if ui.selectable_label(id == now, label).clicked() {
                    pick(app, id);
                    ui.close();
                }
            }
        };
        if group.is_empty() {
            items(app, ui);
        } else if !list.is_empty() {
            ui.menu_button(group, |ui| {
                let max_h = (ui.ctx().content_rect().height() - 40.0).max(120.0);
                egui::ScrollArea::vertical().max_height(max_h).show(ui, |ui| items(app, ui));
            });
        }
    }
}
