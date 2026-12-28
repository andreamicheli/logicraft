//! What the pointer does on a lane of the tracks area: what it is over, what a press, a click and a drag do there with
//! each tool, and what is drawn while a drag is held.
//!
//! A drag changes nothing until its release, which runs one engine command. Until then the lanes draw [`shown`]: a copy
//! of the session that the command's own function has changed, so the drop leaves what was drawn.

pub(super) mod stretch;

use super::automation::{self, Change, Edit, Grab, Line, Pull};
use super::tools::{self, ArrangeTool};
use super::{icons, regions};
use crate::edit_window::{lane_rect, midi_clip_span, new_midi_clip, param_label, rect, sample_at, shown_automation, snap_to, value_at, x_of};
use crate::theme::Tokens;
use crate::{Gesture, SoundApp};
use egui::{Align2, CursorIcon, Modifiers, PointerButton, Pos2, Rect, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};
use serde_json::{Value, json};
use soundcraft_engine::arrange::{self as ops, DragMode, Move, Resize};
use soundcraft_model::{Clip, ClipId, Session, Track, TrackId};
use soundcraft_time::{Range, Samples, TICKS_PER_QUARTER, TimeFormat};
use std::sync::Arc;

/// How wide the zones at a region's edges are, in points.
const EDGE: f32 = 7.0;
/// A lane at least this high has zones in the upper half of an edge apart from those in the lower half.
const TWO_ZONES: f32 = 28.0;
/// The side of the square at a fade's handle, at the top of an audio region, that the Pointer fades from.
const CORNER: f32 = 12.0;

/// A drag held in the tracks area.
#[derive(Clone, Debug)]
pub struct Drag {
    kind: Kind,
    origin: Pos2,
    p: Pos2,
    /// Where the press was in the song.
    pressed: Samples,
    /// The session the preview was made from, and what the release would run then.
    base: Option<Arc<Session>>,
    made: Option<(&'static str, Value)>,
    preview: Option<Arc<Session>>,
    /// Why the release would do nothing.
    refused: Option<String>,
    tag: String,
}

#[derive(Clone, Debug)]
enum Kind {
    /// The regions a box from empty space covers; `y` counts from the top of the tracks.
    Band {
        track: TrackId,
        y: f32,
        kept: Vec<ClipId>,
    },
    /// A time range on the tracks it spans.
    Marquee {
        track: TrackId,
    },
    Move {
        clips: Vec<ClipId>,
        clip: ClipId,
        from: TrackId,
        to: TrackId,
        part: Option<Range>,
        by: Samples,
        copy: bool,
    },
    Resize {
        clips: Vec<ClipId>,
        clip: ClipId,
        start: bool,
        to: Samples,
        same: bool,
    },
    /// An edge with Option: what is in the regions is stretched up to it.
    Stretch {
        clips: Vec<ClipId>,
        clip: ClipId,
        start: bool,
        to: Samples,
    },
    Junction {
        left: ClipId,
        right: ClipId,
        to: Samples,
    },
    Loop {
        clips: Vec<ClipId>,
        clip: ClipId,
        until: Samples,
    },
    Fade(Fading),
    Gain {
        clips: Vec<ClipId>,
        was: f32,
        by: f32,
    },
    Erase(Vec<ClipId>),
    Split {
        clips: Vec<ClipId>,
        at: Samples,
        repeat: bool,
    },
    /// A new MIDI region.
    Create {
        track: TrackId,
        to: Samples,
    },
    Automation {
        line: Line,
        extra: Option<usize>,
        edit: Edit,
        change: Option<Change>,
    },
    Zoom,
}

#[derive(Clone, Copy, Debug)]
enum Fading {
    Side { clip: ClipId, fade_in: bool, len: Samples },
    Curve { clip: ClipId, fade_in: bool, len: Samples, was: f32, curvature: f32 },
    Cross { left: ClipId, right: ClipId, start: Samples, end: Samples },
}

/// The session as the held drag leaves it, or as it is.
pub(crate) fn shown(app: &SoundApp) -> Arc<Session> {
    let now = app.engine.session_arc();
    match &app.gesture {
        Some(Gesture::Studio(d)) => match &d.preview {
            // A view that scrolled since is drawn as it is now.
            Some(s) if s.edit.zoom == now.edit.zoom => Arc::clone(s),
            _ => now,
        },
        // An edit whose audio is still being rendered shows as it will be.
        _ => stretch::shown(app).or_else(|| app.engine.promised().cloned()).unwrap_or(now),
    }
}

/// The tool a press uses now: Command takes the other one, and Control with Option the Zoom tool.
fn tool_in_force(app: &SoundApp, m: Modifiers) -> ArrangeTool {
    let st = &app.ui.studio;
    if m.command {
        st.command_tool
    } else if m.ctrl && m.alt {
        ArrangeTool::Zoom
    } else {
        st.tool
    }
}

/// What the pointer is over on a lane.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Zone {
    Empty,
    Body(ClipId),
    /// An edge that trims: the start or the end.
    Edge(ClipId, bool),
    /// The end that loops.
    Loop(ClipId),
    /// The edge two regions share.
    Junction(ClipId, ClipId),
    /// An upper corner of an audio region, where its fade in (true) or fade out is drawn.
    Fade(ClipId, bool),
}

impl Zone {
    fn clip(self) -> Option<ClipId> {
        match self {
            Zone::Empty => None,
            Zone::Body(c) | Zone::Edge(c, _) | Zone::Loop(c) | Zone::Junction(c, _) | Zone::Fade(c, _) => Some(c),
        }
    }
}

fn clip_at(track: &Track, at: Samples) -> Option<&Clip> {
    track.clips().iter().rev().find(|c| c.range().contains(at))
}

fn zone_at(s: &Session, track: &Track, tl: Rect, lane: Rect, p: Pos2, m: Modifiers, automated: bool) -> Zone {
    let at = sample_at(s, tl, p.x).max(0);
    // Just past a region's end still is its edge, where nothing else begins.
    let past = || track.clips().iter().find(|c| (0.0..EDGE * 0.6).contains(&(p.x - x_of(s, tl, c.end()))));
    let Some(c) = clip_at(track, at).or_else(past) else { return Zone::Empty };
    let (a, b) = (x_of(s, tl, c.start), x_of(s, tl, c.end()));
    let reach = EDGE.min((b - a) * 0.3);
    // With automation shown only the name's strip is left of the region, so its end trims, or loops with Option.
    let upper = if automated { m.alt } else { lane.height() >= TWO_ZONES && p.y < lane.center().y };
    let (first, last) = (p.x - a < reach, b - p.x < reach);
    let gap = s.edit.zoom.samples_per_px.max(1.0) as Samples;
    if upper && (first || last) {
        let beside = |o: &&Clip| {
            let d = if last { o.start.saturating_sub(c.end()) } else { c.start.saturating_sub(o.end()) };
            o.id != c.id && (0..=gap).contains(&d)
        };
        if let Some(o) = track.clips().iter().find(beside) {
            return if last { Zone::Junction(c.id, o.id) } else { Zone::Junction(o.id, c.id) };
        }
        if last {
            return Zone::Loop(c.id);
        }
        return Zone::Body(c.id);
    }
    if first {
        Zone::Edge(c.id, true)
    } else if last {
        Zone::Edge(c.id, false)
    } else {
        Zone::Body(c.id)
    }
}

/// The fade handle under `p`: it sits at the inner end of the fade, so at the corner while there is none. Lanes too low
/// to tell the corner from the rest, and regions too narrow to leave a body between two corners, have no handles.
fn fade_corner(s: &Session, track: &Track, tl: Rect, lane: Rect, p: Pos2) -> Option<Zone> {
    if lane.height() < CORNER * 3.0 || p.y >= lane.min.y + CORNER {
        return None;
    }
    let c = clip_at(track, sample_at(s, tl, p.x).max(0)).filter(|c| c.is_audio())?;
    let (a, b) = (x_of(s, tl, c.start), x_of(s, tl, c.end()));
    if b - a < CORNER * 3.0 {
        return None;
    }
    let from_in = (p.x - x_of(s, tl, c.start.saturating_add(c.fade_in.len))).abs();
    let from_out = (p.x - x_of(s, tl, c.end().saturating_sub(c.fade_out.len))).abs();
    (from_in.min(from_out) <= CORNER).then_some(Zone::Fade(c.id, from_in <= from_out))
}

/// `clip` with the other repeats of its loop: they go together.
fn whole(track: &Track, clip: ClipId) -> Vec<ClipId> {
    let mut clips: Vec<&Clip> = track.clips().iter().collect();
    clips.sort_by_key(|c| c.start);
    let Some(i) = clips.iter().position(|c| c.id == clip) else { return Vec::new() };
    let Some(id) = clips.get(i).and_then(|c| c.loop_id) else { return vec![clip] };
    let joined = |w: &[&Clip]| w.iter().all(|c| c.loop_id == Some(id)) && matches!(w, [a, b] if a.end() == b.start);
    clips
        .chunk_by(|a, b| joined(&[a, b]))
        .find(|run| run.iter().any(|c| c.id == clip))
        .map(|run| run.iter().map(|c| c.id).collect())
        .unwrap_or_default()
}

fn ids(clips: &[ClipId]) -> Vec<u64> {
    clips.iter().map(|c| c.0).collect()
}

/// Run a command and say why when it is refused.
fn act(app: &mut SoundApp, id: &str, params: Value) {
    if let Err(e) = crate::dialogs::run_or_ask(app, id, params) {
        app.ui.say(e);
    }
}

fn select(app: &mut SoundApp, clips: &[ClipId]) {
    // A take folder is picked whole.
    let clips = soundcraft_engine::takes::with_folders(app.engine.session(), clips);
    act(app, "edit.select", json!({"clips": ids(&clips)}));
}

/// The selected regions when `clip` is one of them, else `clip` with its loops.
fn targets(s: &Session, track: &Track, clip: ClipId) -> Vec<ClipId> {
    if s.edit.selected_clips.contains(&clip) { s.edit.selected_clips.clone() } else { whole(track, clip) }
}

/// The automation line under the main lane's names, while the track shows one.
fn main_line(track: &Track) -> Option<Line> {
    shown_automation(track).map(|param| Line { track: track.id, param })
}

/// What the frame knows about the lane it is asked about.
struct At<'a> {
    s: &'a Session,
    track: &'a Track,
    tl: Rect,
    p: Pos2,
    m: Modifiers,
    tool: ArrangeTool,
    zone: Zone,
    /// The automation the pointer is over.
    line: Option<(Line, Grab, Rect)>,
}

impl At<'_> {
    fn sample(&self) -> Samples {
        sample_at(self.s, self.tl, self.p.x).max(0)
    }
    /// The selected range, when the pointer is in it.
    fn marquee(&self) -> Option<Range> {
        let e = &self.s.edit;
        let r = e.selection;
        (e.selected_clips.is_empty() && r.contains(self.sample()) && !r.is_empty() && e.selected_tracks.contains(&self.track.id)).then_some(r)
    }
}

/// Run the lane of `track`. False leaves it to the Edit window's own handling.
pub(crate) fn lane(app: &mut SoundApp, ui: &mut Ui, resp: &egui::Response, track: &Track, lane: Rect, tl: Rect, then: &Session) -> bool {
    if track.is_folder() || matches!(track.view.as_str(), "clip_gain" | "playlists") {
        return false;
    }
    if matches!(app.gesture, Some(Gesture::Studio(_))) {
        return true;
    }
    let m = ui.input(|i| i.modifiers);
    let tool = tool_in_force(app, m);
    if tool == ArrangeTool::Scrub {
        return false;
    }
    // The picked points are ringed wherever the pointer is.
    if let Some(line) = main_line(track) {
        let area = regions::line_area(track, lane);
        let painter = ui.painter().with_clip_rect(area.expand(5.0).intersect(ui.clip_rect()));
        super::auto_select::draw(app, &painter, &shown(app), &line, area, tl);
    }
    let press = ui.input(|i| i.pointer.press_origin()).filter(|_| resp.drag_started());
    let Some(p) = press.or_else(|| resp.interact_pointer_pos()).or_else(|| resp.hover_pos()) else { return true };
    let line = main_line(track).map(|line| (line, regions::line_area(track, lane))).filter(|(_, area)| p.y >= area.min.y);
    let line = line.map(|(line, area)| {
        let grab = automation::hit(then, track, &line.param, tl, area, p);
        (line, grab, area)
    });
    let line = line.filter(|_| edits_automation(tool));
    let automated = shown_automation(track).is_some();
    let zone = if line.is_some() { Zone::Empty } else { zone_at(then, track, tl, lane, p, m, automated) };
    let corner = (tool == ArrangeTool::Pointer && line.is_none() && !automated).then(|| fade_corner(then, track, tl, lane, p)).flatten();
    let zone = corner.unwrap_or(zone);
    let here = At { s: then, track, tl, p, m, tool, zone, line };
    if resp.hovered() {
        cursor(ui, &here);
    }
    if resp.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_pressed()) {
        pressed(app, &here);
    }
    if resp.drag_started_by(PointerButton::Primary) {
        if let Some(kind) = start(app, &here) {
            hold(app, ui, kind, p, here.sample());
        }
    } else if resp.clicked() {
        clicked(app, &here, resp.double_clicked());
    }
    true
}

const fn edits_automation(tool: ArrangeTool) -> bool {
    matches!(tool, ArrangeTool::Pointer | ArrangeTool::Pencil | ArrangeTool::Eraser | ArrangeTool::AutomationCurve | ArrangeTool::AutomationSelect)
}

/// The drag that begins on an automation line.
fn on_line(app: &mut SoundApp, s: &Session, line: &Line, grab: &Grab, (tool, p, add): (ArrangeTool, Pos2, bool)) -> Option<Edit> {
    if super::auto_select::takes(app, tool, line, grab, add) {
        return Some(super::auto_select::begin(app, line, grab, add));
    }
    app.ui.studio.picked = None;
    automation::begin(s, line, grab, tool, p)
}

/// Run an extra automation lane: `extra` is its place in its track's order and its line.
pub(super) fn automation_lane(app: &mut SoundApp, ui: &mut Ui, resp: &egui::Response, track: &Track, extra: (usize, Line), area: Rect, tl: Rect) {
    let (index, line) = extra;
    let painter = ui.painter().with_clip_rect(area.expand(5.0).intersect(ui.clip_rect()));
    super::auto_select::draw(app, &painter, &shown(app), &line, area, tl);
    lane_menu(app, ui, resp, track, &line, (tl, area));
    if matches!(app.gesture, Some(Gesture::Studio(_))) {
        return;
    }
    let m = ui.input(|i| i.modifiers);
    let tool = Some(tool_in_force(app, m)).filter(|t| edits_automation(*t)).unwrap_or_default();
    let press = ui.input(|i| i.pointer.press_origin()).filter(|_| resp.drag_started());
    let (s, up) = if press.is_some() { app.edit_layout.at_press(&app.engine) } else { (app.engine.session_arc(), 0.0) };
    let area = area.translate(vec2(0.0, up));
    let Some(p) = press.or_else(|| resp.interact_pointer_pos()).or_else(|| resp.hover_pos()) else { return };
    let grab = automation::hit(&s, track, &line.param, tl, area, p);
    let here = At { s: &s, track, tl, p, m, tool, zone: Zone::Empty, line: Some((line.clone(), grab.clone(), area)) };
    if resp.hovered() {
        cursor(ui, &here);
    }
    if resp.drag_started_by(PointerButton::Primary) {
        if let Some(edit) = on_line(app, &s, &line, &grab, (tool, p, m.shift)) {
            hold(app, ui, Kind::Automation { line, extra: Some(index), edit, change: None }, p, here.sample());
        }
    } else if resp.clicked() && tool == ArrangeTool::AutomationSelect {
        super::auto_select::click(app, &line, &grab, m.shift, resp.double_clicked());
    } else if resp.clicked() {
        automation::click(app, &line, &grab, area, &automation::Click { at: here.sample(), p: here.p, tool, double: resp.double_clicked(), m });
    }
}

/// The automation the menu of a lane is about, when it was opened on its line.
pub(crate) fn menu_on_line(app: &SoundApp, track: &Track, lane: Rect, tl: Rect, p: Pos2) -> Option<automation::MenuAt> {
    let line = main_line(track)?;
    let area = regions::line_area(track, lane);
    (crate::studio::on(app) && p.y >= area.min.y).then(|| automation::menu_at(app.engine.session(), track, line, (tl, area), p, false))?
}

/// The menu of an extra lane.
fn lane_menu(app: &mut SoundApp, ui: &Ui, resp: &egui::Response, track: &Track, line: &Line, (tl, area): (Rect, Rect)) {
    let key = resp.id.with("menu_at");
    if resp.secondary_clicked()
        && let Some(p) = resp.interact_pointer_pos()
        && let Some(on) = automation::menu_at(app.engine.session(), track, line.clone(), (tl, area), p, true)
    {
        ui.data_mut(|d| d.insert_temp(key, on));
    }
    resp.context_menu(|ui| {
        if let Some(on) = ui.data(|d| d.get_temp::<automation::MenuAt>(key)) {
            automation::menu(app, ui, &on);
        }
    });
}

fn hold(app: &mut SoundApp, ui: &Ui, kind: Kind, origin: Pos2, pressed: Samples) {
    let drag = Drag { kind, origin, p: origin, pressed, base: None, made: None, preview: None, refused: None, tag: String::new() };
    app.gesture = Some(Gesture::Studio(Box::new(drag)));
    ui.ctx().request_repaint();
}

/// The pointer over each zone.
fn cursor(ui: &Ui, here: &At<'_>) {
    let ctx = ui.ctx();
    if let Some((_, grab, _)) = &here.line {
        match (here.tool, grab) {
            (ArrangeTool::Pencil | ArrangeTool::AutomationCurve, _) => tools::cursor(ctx, here.p, here.tool),
            (ArrangeTool::Eraser, _) => tools::cursor(ctx, here.p, here.tool),
            (_, Grab::Point(_)) => ctx.set_cursor_icon(CursorIcon::PointingHand),
            (_, Grab::Line | Grab::Selected(_)) => ctx.set_cursor_icon(CursorIcon::ResizeVertical),
            (_, Grab::Area) => ctx.set_cursor_icon(CursorIcon::Default),
        }
        return;
    }
    if !matches!(here.tool, ArrangeTool::Pointer | ArrangeTool::Pencil) || here.tool == ArrangeTool::Pencil && !matches!(here.zone, Zone::Edge(..)) {
        if here.tool == ArrangeTool::Marquee && here.marquee().is_some() {
            ctx.set_cursor_icon(if here.m.alt { CursorIcon::Copy } else { CursorIcon::Grab });
        } else {
            tools::cursor(ctx, here.p, here.tool);
        }
        return;
    }
    match here.zone {
        Zone::Edge(..) if here.m.alt && !here.m.shift => stretch::cursor(ctx, here.p),
        Zone::Edge(..) => ctx.set_cursor_icon(CursorIcon::ResizeHorizontal),
        Zone::Fade(..) => {
            ctx.set_cursor_icon(CursorIcon::ResizeHorizontal);
            tools::badge(ctx, here.p, |p, r, c| tools::draw(p, r, ArrangeTool::Fade, c));
        }
        Zone::Junction(..) => ctx.set_cursor_icon(CursorIcon::ResizeColumn),
        Zone::Loop(_) => {
            ctx.set_cursor_icon(CursorIcon::Default);
            tools::badge(ctx, here.p, |p, r, c| icons::draw(p, r, icons::Icon::Cycle, c));
        }
        Zone::Body(_) if here.m.alt => ctx.set_cursor_icon(CursorIcon::Copy),
        Zone::Body(_) | Zone::Empty => ctx.set_cursor_icon(CursorIcon::Default),
    }
}

/// The button went down: what it is on gets selected.
fn pressed(app: &mut SoundApp, here: &At<'_>) {
    app.ui.studio.press_added = false;
    let track = here.track.id.0;
    // Beside the points a press lets go of them; on the line, what is done there says.
    if here.tool == ArrangeTool::Pointer && !here.m.shift && here.line.as_ref().is_none_or(|l| l.1 == Grab::Area) {
        app.ui.studio.picked = None;
    }
    if let Some((_, grab, _)) = &here.line {
        if *grab == Grab::Area && !here.m.shift {
            act(app, "edit.select", json!({"tracks": [track], "clips": []}));
        }
        return;
    }
    if here.tool == ArrangeTool::Solo {
        if let Some(clip) = here.zone.clip() {
            super::solo::press(app, clip, here.sample());
        }
        return;
    }
    if !matches!(here.tool, ArrangeTool::Pointer | ArrangeTool::Pencil | ArrangeTool::Text | ArrangeTool::Gain | ArrangeTool::Fade) {
        return;
    }
    let selected = app.engine.session().edit.selected_clips.clone();
    match here.zone.clip() {
        Some(clip) if selected.contains(&clip) => {}
        Some(clip) => {
            let mut to = if here.m.shift { selected } else { Vec::new() };
            to.extend(whole(here.track, clip));
            app.ui.studio.press_added = true;
            select(app, &to);
        }
        None if here.m.shift => {}
        None => act(app, "edit.select", json!({"tracks": [track], "clips": []})),
    }
}

/// The drag that begins on `here`.
fn start(app: &mut SoundApp, here: &At<'_>) -> Option<Kind> {
    let s = app.engine.session_arc();
    let (track, at) = (here.track, here.sample());
    if let Some((line, grab, _)) = &here.line {
        if let Some(edit) = on_line(app, here.s, line, grab, (here.tool, here.p, here.m.shift)) {
            return Some(Kind::Automation { line: line.clone(), extra: None, edit, change: None });
        }
        return (*grab == Grab::Area).then(|| Kind::Band {
            track: track.id,
            y: here.p.y - here.tl.min.y + app.edit_layout.scroll_y,
            kept: Vec::new(),
        });
    }
    let band = |app: &SoundApp| {
        let kept = if here.m.shift { s.edit.selected_clips.clone() } else { Vec::new() };
        Some(Kind::Band { track: track.id, y: here.p.y - here.tl.min.y + app.edit_layout.scroll_y, kept })
    };
    match here.tool {
        ArrangeTool::Pencil if here.zone == Zone::Empty && track.kind.is_midi() => Some(Kind::Create { track: track.id, to: at }),
        // Option-drag from empty space zooms to the box, as the Zoom tool does.
        ArrangeTool::Pointer if here.m.alt && here.zone == Zone::Empty => Some(Kind::Zoom),
        ArrangeTool::Pointer | ArrangeTool::Pencil => match here.zone {
            Zone::Empty => band(app),
            Zone::Body(clip) => {
                let clips = targets(&s, track, clip);
                Some(Kind::Move { clips, clip, from: track.id, to: track.id, part: None, by: 0, copy: here.m.alt })
            }
            Zone::Fade(clip, fade_in) => {
                let c = here.s.find_clip(clip)?.1;
                Some(Kind::Fade(Fading::Side { clip, fade_in, len: if fade_in { c.fade_in.len } else { c.fade_out.len } }))
            }
            Zone::Edge(clip, start) => {
                let clips = if s.edit.selected_clips.contains(&clip) { s.edit.selected_clips.clone() } else { vec![clip] };
                let to = here.s.find_clip(clip).map(|(_, c)| if start { c.start } else { c.end() })?;
                if here.m.alt && !here.m.shift {
                    return Some(Kind::Stretch { clips, clip, start, to });
                }
                Some(Kind::Resize { clips, clip, start, to, same: here.m.alt && here.m.shift })
            }
            Zone::Loop(clip) => Some(Kind::Loop { clips: targets(&s, track, clip), clip, until: here.s.find_clip(clip)?.1.end() }),
            Zone::Junction(left, right) => Some(Kind::Junction { left, right, to: here.s.find_clip(right)?.1.start }),
        },
        ArrangeTool::Text | ArrangeTool::Glue | ArrangeTool::Mute | ArrangeTool::Solo => None,
        ArrangeTool::Eraser => Some(Kind::Erase(here.zone.clip().map(|c| targets(&s, track, c)).unwrap_or_default())),
        ArrangeTool::Scissors => here.zone.clip().map(|c| Kind::Split { clips: targets(&s, track, c), at, repeat: here.m.alt }),
        ArrangeTool::Zoom => Some(Kind::Zoom),
        ArrangeTool::Fade => fading(here, at).map(Kind::Fade),
        ArrangeTool::Gain => {
            let clip = here.zone.clip().filter(|c| here.s.find_clip(*c).is_some_and(|(_, c)| c.is_audio()));
            let Some(clip) = clip else {
                app.ui.say(crate::localization::text("Only audio regions have a gain").to_owned());
                return None;
            };
            Some(Kind::Gain { clips: targets(&s, track, clip), was: here.s.find_clip(clip)?.1.gain_db, by: 0.0 })
        }
        ArrangeTool::Marquee => match here.marquee().filter(|_| !here.m.shift) {
            Some(r) => {
                let tracks = &s.edit.selected_tracks;
                let inside = |t: &Track| t.clips().iter().filter(|c| c.range().overlaps(&r)).map(|c| c.id).collect::<Vec<_>>();
                let clips: Vec<ClipId> = s.tracks.iter().filter(|t| tracks.contains(&t.id)).flat_map(inside).collect();
                let clip = *clips.first()?;
                Some(Kind::Move { clips, clip, from: track.id, to: track.id, part: Some(r), by: 0, copy: here.m.alt })
            }
            None => Some(Kind::Marquee { track: track.id }),
        },
        ArrangeTool::AutomationCurve | ArrangeTool::AutomationSelect => {
            app.ui.say(crate::localization::text("Show automation first (A)").to_owned());
            None
        }
        ArrangeTool::Scrub => None,
    }
}

/// What the Fade tool grabs: the curve of a fade that is there, else a region's nearer end.
fn fading(here: &At<'_>, at: Samples) -> Option<Fading> {
    let c = clip_at(here.track, at).filter(|c| c.is_audio());
    let near = |a: Samples| (x_of(here.s, here.tl, a) - here.p.x).abs() < EDGE;
    if let Some(c) = c {
        for (fade_in, f, inner) in
            [(true, c.fade_in, c.start.saturating_add(c.fade_in.len)), (false, c.fade_out, c.end().saturating_sub(c.fade_out.len))]
        {
            let inside = if fade_in { at < inner } else { at >= inner };
            if f.len > 0 && inside && !near(inner) && !near(if fade_in { c.start } else { c.end() }) {
                return Some(Fading::Curve { clip: c.id, fade_in, len: f.len, was: f.curvature, curvature: f.curvature });
            }
        }
        let fade_in = at.saturating_sub(c.start) < c.length / 2;
        let len = if fade_in { c.fade_in.len } else { c.fade_out.len };
        return Some(Fading::Side { clip: c.id, fade_in, len });
    }
    // From the empty lane beside a region, over its edge.
    let c = here.track.clips().iter().filter(|c| c.is_audio()).min_by_key(|c| (c.start - at).abs().min((c.end() - at).abs()))?;
    Some(Fading::Side { clip: c.id, fade_in: at <= c.start, len: 0 })
}

/// A press that was let go where it was.
fn clicked(app: &mut SoundApp, here: &At<'_>, double: bool) {
    let s = app.engine.session_arc();
    let (track, at) = (here.track, here.sample());
    if let Some((line, grab, area)) = &here.line {
        if here.tool == ArrangeTool::AutomationSelect {
            super::auto_select::click(app, line, grab, here.m.shift, double);
            return;
        }
        automation::click(app, line, grab, *area, &automation::Click { at, p: here.p, tool: here.tool, double, m: here.m });
        return;
    }
    let clip = here.zone.clip();
    let regions = |c: ClipId| targets(&s, track, c);
    match (here.tool, clip) {
        (ArrangeTool::Solo, _) => {}
        (ArrangeTool::Pointer | ArrangeTool::Pencil, Some(c)) if double => {
            select(app, &whole(track, c));
            act(app, "studio.toggle_pane", json!({"pane": "editors", "value": true}));
        }
        (ArrangeTool::Pencil, None) if track.kind.is_midi() => new_midi_clip(app, &s, track.id, at, at),
        (ArrangeTool::Pencil, None) => app.ui.say(crate::localization::text("The Pencil makes regions on MIDI and instrument tracks").to_owned()),
        (ArrangeTool::Pointer | ArrangeTool::Pencil, Some(c)) => {
            let part = whole(track, c);
            if !here.m.shift {
                if s.edit.selected_clips != part {
                    select(app, &part);
                }
            } else if !std::mem::take(&mut app.ui.studio.press_added) {
                let rest: Vec<ClipId> = s.edit.selected_clips.iter().copied().filter(|x| !part.contains(x)).collect();
                select(app, &rest);
            }
        }
        (ArrangeTool::Eraser, Some(c)) => act(app, "arrange.delete", json!({"clips": ids(&regions(c))})),
        (ArrangeTool::Text, Some(c)) => {
            let name = s.find_clip(c).map(|(_, c)| c.name.clone()).unwrap_or_default();
            app.dialogs.open_rename_clip(c, &name);
        }
        (ArrangeTool::Scissors, Some(c)) => {
            let at = snap_to(&s, at, here.m.ctrl);
            act(app, "arrange.split", json!({"clips": ids(&regions(c)), "at": at, "repeat": here.m.alt}));
        }
        (ArrangeTool::Glue, Some(c)) => act(app, "arrange.join", json!({"clips": ids(&regions(c))})),
        (ArrangeTool::Mute, Some(c)) => act(app, "edit.mute_clips", json!({"clips": ids(&regions(c))})),
        (ArrangeTool::Gain, Some(c)) if here.m.alt => act(app, "clip.gain", json!({"clips": ids(&regions(c)), "db": 0.0})),
        (ArrangeTool::Fade, Some(c)) if here.m.alt => {
            if let Some((_, c)) = s.find_clip(c) {
                let first = at.saturating_sub(c.start) < c.length / 2;
                let side = if first { "in" } else { "out" };
                act(app, "arrange.fade", json!({"clips": ids(&regions(c.id)), "side": side, "length": 0}));
            }
        }
        (ArrangeTool::Zoom, Some(_)) => {
            remember_zoom(app);
            act(app, "view.zoom_by", json!({"factor": 2.0, "x": here.p.x - here.tl.min.x}));
        }
        (ArrangeTool::Pointer, None) if here.m.shift => {
            let at = super::arrange::snap_at(app, here.m, at);
            act(app, "studio.locate", json!({"at": at}));
        }
        (ArrangeTool::Zoom, None) => zoom_back(app),
        (ArrangeTool::Pointer, None) if here.m.alt => zoom_back(app),
        (ArrangeTool::Marquee, _) => marquee_click(app, here, &s, at, clip, double),
        _ => {}
    }
}

/// A click with the Marquee: in the selection it cuts the regions at its ends, with Shift it moves the nearer end or
/// takes the track in or out, and elsewhere it clears it. A double-click takes a region's time.
fn marquee_click(app: &mut SoundApp, here: &At<'_>, s: &Session, at: Samples, clip: Option<ClipId>, double: bool) {
    let track = here.track;
    let at = snap_to(s, at, here.m.ctrl);
    let set = |app: &mut SoundApp, tracks: &[TrackId], r: Range| {
        let tracks: Vec<u64> = tracks.iter().map(|t| t.0).collect();
        act(app, "edit.select", json!({"tracks": tracks, "start": r.start, "end": r.end, "exact": true}));
    };
    let e = &s.edit;
    if double && let Some((_, c)) = clip.and_then(|c| s.find_clip(c)) {
        set(app, &[track.id], c.range());
    } else if here.m.shift && e.selected_clips.is_empty() && !e.selection.is_empty() {
        let mut tracks = e.selected_tracks.clone();
        let mut r = e.selection;
        if !tracks.contains(&track.id) {
            tracks.push(track.id);
        } else if r.contains(here.sample()) && tracks.len() > 1 {
            tracks.retain(|t| *t != track.id);
        } else if (at - r.start).abs() < (at - r.end).abs() {
            r = Range::new(at.min(r.end), r.end);
        } else {
            r = Range::new(r.start, at.max(r.start));
        }
        set(app, &tracks, r);
    } else if let Some(r) = here.marquee() {
        let inside = |t: &&Track| e.selected_tracks.contains(&t.id);
        let clips: Vec<ClipId> = s.tracks.iter().filter(inside).flat_map(|t| t.clips()).filter(|c| c.range().overlaps(&r)).map(|c| c.id).collect();
        if !clips.is_empty() {
            act(app, "arrange.split", json!({"clips": ids(&clips), "at": r.start, "end": r.end}));
        }
    } else {
        act(app, "edit.select", json!({"tracks": [track.id.0], "start": at, "clips": []}));
    }
}

/// Back to the zoom before the last one the pointer made.
fn zoom_back(app: &mut SoundApp) {
    if let Some((spp, scroll)) = app.ui.studio.zooms.pop() {
        act(app, "view.zoom_set", json!({"samples_per_px": spp}));
        act(app, "view.scroll", json!({"to": scroll}));
    }
}

fn remember_zoom(app: &mut SoundApp) {
    let z = app.engine.session().edit.zoom;
    app.ui.studio.zooms.push((z.samples_per_px, z.scroll));
}

/// The track whose row `y` is in.
fn row_at(app: &SoundApp, y: f32) -> Option<TrackId> {
    app.edit_layout.rows.iter().find(|(_, r)| r[1] <= y && y < r[3]).map(|(id, _)| TrackId(*id))
}

/// Take the held drag to the pointer, and on its release run what it does. Runs before the frame is painted.
pub(crate) fn drive(app: &mut SoundApp, ctx: &egui::Context, tl: Rect, p: Option<Pos2>, released: Option<Pos2>, held: bool) {
    let mut d = match app.gesture.take() {
        Some(Gesture::Studio(d)) => d,
        other => {
            app.gesture = other;
            return;
        }
    };
    // Escape, and a button that is up without a release, let go without doing anything.
    if crate::framework::take_escape(ctx) || released.is_none() && !held {
        ctx.stop_dragging();
        ctx.request_repaint();
        return;
    }
    let m = ctx.input(|i| i.modifiers);
    if let (Kind::Move { clips, .. }, Some(at)) = (&d.kind, released.or(p))
        && super::clip_grid::drag::regions_over(app, ctx, clips, at, released.is_some())
    {
        (d.p, d.preview, d.made, d.tag) = (at, None, None, String::new());
        app.gesture = released.is_none().then_some(Gesture::Studio(d));
        return;
    }
    if let Some(p) = released.or(p) {
        d.p = p;
        d.follow(app, tl, m);
        d.look(app);
    }
    if released.is_some() {
        d.finish(app, tl);
        app.end_idle_merge();
        ctx.request_repaint();
        return;
    }
    let inside = pos2(d.p.x.max(tl.min.x).min(tl.max.x), d.p.y.max(tl.min.y).min(tl.max.y));
    let out = match d.kind {
        Kind::Band { .. } | Kind::Marquee { .. } | Kind::Move { .. } => d.p - inside,
        Kind::Resize { .. } | Kind::Stretch { .. } | Kind::Loop { .. } | Kind::Junction { .. } | Kind::Create { .. } | Kind::Split { .. } => {
            vec2(d.p.x - inside.x, 0.0)
        }
        _ => Vec2::ZERO,
    };
    if out != Vec2::ZERO {
        let k = 12.0 * ctx.input(|i| i.stable_dt).min(0.1);
        if out.x != 0.0 {
            let _ = app.engine.execute("view.scroll", &json!({"by_px": out.x * k}));
        }
        app.edit_layout.scroll_by(out.y * k, tl.height());
        d.look(app);
        ctx.request_repaint();
    }
    app.gesture = Some(Gesture::Studio(d));
}

impl Drag {
    /// Work out what the pointer's place means.
    fn follow(&mut self, app: &mut SoundApp, tl: Rect, m: Modifiers) {
        let s = app.engine.session_arc();
        let (p, origin, pressed) = (self.p, self.origin, self.pressed);
        let at = sample_at(&s, tl, p.x).max(0);
        // As far as the pointer went; the view may have scrolled under it.
        let raw = sample_at(&s, tl, p.x).saturating_sub(pressed);
        let fine = m.ctrl;
        let tick = m.ctrl && m.shift;
        let to_grid = |x: Samples| if tick { x } else { snap_to(&s, x, fine) };
        // An edge goes as far as the pointer, from where it was.
        let edge = |was: Samples| if raw == 0 { was } else { to_grid(was.saturating_add(raw)).max(0) };
        match &mut self.kind {
            Kind::Band { track, y, kept } => {
                let top = tl.min.y - app.edit_layout.scroll_y;
                let ys = (top + *y).min(p.y)..=(top + *y).max(p.y);
                let span = Range::new(at.min(pressed), at.max(pressed).saturating_add(1));
                let mut to = kept.clone();
                for (id, r) in &app.edit_layout.rows {
                    if r[3] <= *ys.start() || r[1] >= *ys.end() {
                        continue;
                    }
                    let Some(t) = s.track(TrackId(*id)) else { continue };
                    for c in t.clips().iter().filter(|c| c.range().overlaps(&span)) {
                        to.extend(whole(t, c.id).into_iter().filter(|c| !to.contains(c)).collect::<Vec<_>>());
                    }
                }
                if to != s.edit.selected_clips {
                    let track = track.0;
                    act(app, "edit.select", json!({"tracks": [track], "clips": ids(&to)}));
                }
            }
            Kind::Marquee { track } => {
                let row = |id: TrackId| app.edit_layout.rows.iter().position(|(r, _)| *r == id.0);
                let to = row_at(app, p.y.clamp(tl.min.y, tl.max.y - 1.0)).and_then(row);
                if let Some(a) = row(*track) {
                    let b = to.unwrap_or(a);
                    let tracks: Vec<u64> = app.edit_layout.rows.iter().take(a.max(b) + 1).skip(a.min(b)).map(|r| r.0).collect();
                    let (a, b) = (to_grid(pressed), to_grid(at));
                    let r = Range::new(a.min(b), a.max(b));
                    if r != s.edit.selection || !s.edit.selected_tracks.iter().map(|t| t.0).eq(tracks.iter().copied()) {
                        act(app, "edit.select", json!({"tracks": tracks, "start": r.start, "end": r.end, "exact": true}));
                    }
                }
            }
            Kind::Move { clip, from, to, part, by, copy, clips } => {
                *copy = m.alt;
                *to = row_at(app, p.y.clamp(tl.min.y, tl.max.y - 1.0)).unwrap_or(*to);
                let was = part.map_or_else(|| s.find_clip(*clip).map_or(0, |(_, c)| c.start), |r| r.start);
                let mut far = raw;
                // Shift keeps to the direction the drag has gone further in.
                if m.shift && !m.ctrl {
                    if (p.x - origin.x).abs() >= (p.y - origin.y).abs() { *to = *from } else { far = 0 }
                }
                *by = if far == 0 {
                    0
                } else if s.edit.edit_mode == soundcraft_model::EditMode::GridRelative && !tick {
                    // As many steps of the grid as the pointer went, whatever the region's distance from it.
                    let line = to_grid(was);
                    to_grid(line.saturating_add(far)).saturating_sub(line)
                } else {
                    to_grid(was.saturating_add(far)).saturating_sub(was)
                };
                let first = clips.iter().filter_map(|c| s.find_clip(*c)).map(|(_, c)| c.start).min().unwrap_or(0);
                let first = part.map_or(first, |r| r.start);
                *by = (*by).max(-first);
            }
            Kind::Resize { clip, start, to, same, .. } => {
                *same = m.alt && m.shift;
                if let Some((_, c)) = s.find_clip(*clip) {
                    *to = edge(if *start { c.start } else { c.end() });
                }
            }
            Kind::Stretch { clip, start, to, .. } => {
                if let Some((_, c)) = s.find_clip(*clip) {
                    *to = edge(if *start { c.start } else { c.end() });
                }
            }
            Kind::Junction { right, to, .. } => {
                if let Some((_, c)) = s.find_clip(*right) {
                    *to = edge(c.start);
                }
            }
            Kind::Loop { clip, until, .. } => {
                if let Some((_, c)) = s.find_clip(*clip) {
                    *until = edge(c.end());
                }
            }
            Kind::Fade(f) => f.follow(&s, tl, pressed, at, origin, p),
            Kind::Gain { was, by, .. } => {
                let k = if fine { 0.02 } else { 0.15 };
                *by = (((origin.y - p.y) * k + *was) * 10.0).round() / 10.0 - *was;
            }
            Kind::Erase(clips) => {
                if let Some(t) = row_at(app, p.y).and_then(|t| s.track(t))
                    && let Some(c) = clip_at(t, at)
                    && !clips.contains(&c.id)
                {
                    clips.extend(whole(t, c.id));
                }
            }
            Kind::Split { at: to, repeat, .. } => {
                *to = to_grid(at);
                *repeat = m.alt;
            }
            Kind::Create { to, .. } => *to = at,
            Kind::Automation { line, extra, edit, change } => {
                if let Some(area) = line_rect(app, &s, tl, line, *extra) {
                    if let Edit::Band { kept } = edit {
                        super::auto_select::band(app, line, area, tl, origin, p, kept);
                    } else if let Edit::Erase { marked, last } = edit {
                        automation::erase(&s, line, (tl, area), p, marked, last);
                    }
                    *change = edit.change(&s, line, area, &Pull { origin, p, pressed, at, fine });
                }
            }
            Kind::Zoom => {}
        }
    }

    /// The command the release runs, if it changes something.
    fn command(&self, s: &Session) -> Option<(&'static str, Value)> {
        Some(match &self.kind {
            Kind::Band { .. } | Kind::Marquee { .. } | Kind::Create { .. } | Kind::Zoom => return None,
            Kind::Move { clips, clip, from, to, part, by, copy } => {
                if *by == 0 && from == to {
                    return None;
                }
                let mut p = json!({"clips": ids(clips), "by": by, "from": from.0, "to": to.0, "copy": copy, "clip": clip.0});
                if let Some(r) = part {
                    p["start"] = json!(r.start);
                    p["end"] = json!(r.end);
                }
                ("arrange.move", p)
            }
            Kind::Resize { clips, clip, start, to, same } => {
                let (_, c) = s.find_clip(*clip)?;
                if !same && *to == if *start { c.start } else { c.end() } {
                    return None;
                }
                let edge = if *start { "start" } else { "end" };
                ("arrange.resize", json!({"clip": clip.0, "clips": ids(clips), "edge": edge, "to": to, "same_length": same}))
            }
            Kind::Stretch { clips, clip, start, to } => {
                let (_, c) = s.find_clip(*clip)?;
                if *to == if *start { c.start } else { c.end() } {
                    return None;
                }
                let edge = if *start { "start" } else { "end" };
                ("arrange.stretch", json!({"clip": clip.0, "clips": ids(clips), "edge": edge, "to": to}))
            }
            Kind::Junction { left, right, to } => {
                if s.find_clip(*right).is_none_or(|(_, c)| c.start == *to) {
                    return None;
                }
                ("arrange.junction", json!({"left": left.0, "right": right.0, "to": to}))
            }
            Kind::Loop { clips, clip, until } => {
                if s.find_clip(*clip).is_none_or(|(_, c)| c.end() == *until) {
                    return None;
                }
                ("arrange.loop", json!({"clips": ids(clips), "until": until}))
            }
            Kind::Fade(f) => f.command(),
            Kind::Gain { clips, by, .. } if *by != 0.0 => ("clip.gain", json!({"clips": ids(clips), "delta_db": by})),
            Kind::Erase(clips) if !clips.is_empty() => ("arrange.delete", json!({"clips": ids(clips)})),
            Kind::Split { clips, at, repeat } => ("arrange.split", json!({"clips": ids(clips), "at": at, "repeat": repeat})),
            Kind::Automation { line, change: Some(change), .. } => ("arrange.automation", change.params(line)),
            Kind::Gain { .. } | Kind::Erase(_) | Kind::Automation { .. } => return None,
        })
    }

    /// Bring the preview and the tag up to date with where the pointer is.
    fn look(&mut self, app: &SoundApp) {
        let now = app.engine.session_arc();
        let made = self.command(&now);
        let same = self.base.as_ref().is_some_and(|b| Arc::ptr_eq(b, &now)) && self.made == made;
        if !same {
            (self.preview, self.refused) = (None, None);
            if made.is_some() {
                let mut s = Session::clone(&now);
                match self.apply(&mut s) {
                    Ok(true) => self.preview = Some(Arc::new(s)),
                    Ok(false) => {}
                    Err(why) => self.refused = Some(why),
                }
            }
            (self.made, self.base) = (made, Some(Arc::clone(&now)));
        }
        self.tag = self.says(self.preview.as_deref().unwrap_or(&now));
    }

    /// Do to `s` what the command will do. False where the drag draws its own preview.
    fn apply(&self, s: &mut Session) -> Result<bool, String> {
        let mode = DragMode::of(s);
        match &self.kind {
            Kind::Move { clips, clip, from, to, part, by, copy } => {
                let clips = part.map_or_else(|| clips.clone(), |r| ops::cut_out(s, clips, r));
                let anchor = part.is_none().then_some(*clip);
                let landed = ops::move_regions(s, &Move { clips, by: *by, track: Some((*from, *to)), anchor, copy: *copy, mode })?;
                s.edit.selected_clips = landed;
            }
            Kind::Resize { clips, clip, start, to, same } => {
                ops::resize(s, &Resize { clips: clips.clone(), clip: *clip, start: *start, to: *to, same_length: *same, mode })?;
            }
            Kind::Stretch { clips, clip, start, to } => stretch::apply(s, clips, *clip, *start, (*to, mode))?,
            Kind::Junction { left, right, to } => {
                ops::move_junction(s, *left, *right, *to)?;
            }
            Kind::Fade(Fading::Side { clip, fade_in, len }) => {
                ops::fade(s, &[*clip], *fade_in, *len, None);
            }
            Kind::Fade(Fading::Curve { clip, fade_in, len, curvature, .. }) => {
                ops::fade(s, &[*clip], *fade_in, *len, Some(*curvature));
            }
            Kind::Gain { clips, by, .. } => {
                for id in clips {
                    if let Some(c) = s.find_clip_mut(*id) {
                        c.gain_db += by;
                    }
                }
            }
            Kind::Erase(clips) => {
                ops::delete(s, clips, mode);
            }
            Kind::Automation { line, change: Some(change), .. } => change.apply(s, line),
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// What the tag beside the pointer says.
    fn says(&self, s: &Session) -> String {
        let place = |at| s.format_position(at, TimeFormat::BarsBeats);
        let region = |id: &ClipId| s.find_clip(*id).map(|(_, c)| c.range());
        if let Some(why) = &self.refused {
            return crate::localization::error_text(why);
        }
        match &self.kind {
            Kind::Automation { edit: Edit::Band { .. } | Edit::Erase { .. }, .. } => String::new(),
            Kind::Move { clip, part, by, copy, .. } => {
                let now = part.or_else(|| region(clip)).map_or(0, |r| r.start);
                let there = if self.preview.is_some() && part.is_none() && !copy { now } else { now.saturating_add(*by) };
                let was = there.saturating_sub(*by);
                let by = signed(*by, &length(s, was.min(there), was.max(there)));
                crate::localized_format!("Position {position}\n{by}", position = place(there), by = by)
            }
            Kind::Resize { clip, .. } => region(clip).map_or_else(String::new, |r| {
                crate::localized_format!("Position {position}\nLength {length}", position = place(r.start), length = length(s, r.start, r.end))
            }),
            Kind::Stretch { clip, start, .. } => {
                let was = self.base.as_ref().and_then(|b| b.find_clip(*clip)).map(|(_, c)| c.range());
                region(clip).zip(was).map_or_else(String::new, |(now, was)| stretch::says(s, was, now, *start))
            }
            Kind::Junction { right, .. } => region(right).map_or_else(String::new, |r| place(r.start)),
            Kind::Loop { clip, until, .. } => {
                // The loops stop at the next region, however far the pointer goes.
                let next = |(t, c): (soundcraft_model::TrackId, &Clip)| s.track(t)?.clips().iter().map(|o| o.start).filter(|at| *at >= c.end()).min();
                let next = s.find_clip(*clip).and_then(next);
                crate::localized_format!("Loop to {position}", position = place(next.map_or(*until, |at| at.min(*until))))
            }
            Kind::Fade(Fading::Side { len, .. }) => {
                crate::localized_format!("Fade {length}", length = crate::localized_format!("{ms} ms", ms = ms(s, *len)))
            }
            Kind::Fade(Fading::Curve { curvature, .. }) => crate::localized_format!("Curve {value}", value = format!("{:+.0}", curvature * 100.0)),
            Kind::Fade(Fading::Cross { start, end, .. }) => {
                let length = crate::localized_format!("{ms} ms", ms = ms(s, end.saturating_sub(*start)));
                crate::localized_format!("Crossfade {length}", length = length)
            }
            Kind::Gain { was, by, .. } => crate::localized_format!("Gain {gain}", gain = format!("{:+.1} dB", was + by)),
            Kind::Split { at, repeat, .. } => {
                let at = place(*at);
                if *repeat {
                    crate::localized_format!("Equal pieces from {position}", position = at)
                } else {
                    crate::localized_format!("Split at {position}", position = at)
                }
            }
            Kind::Create { track, to } => midi_clip_span(s, *track, self.pressed, *to).map_or_else(String::new, |r| {
                crate::localized_format!("Position {position}\nLength {length}", position = place(r.start), length = length(s, r.start, r.end))
            }),
            Kind::Marquee { .. } => {
                let r = s.edit.selection;
                crate::localized_format!("From {start} to {end}", start = place(r.start), end = place(r.end))
            }
            Kind::Automation { line, change, .. } => {
                let point = change.as_ref().and_then(|c| c.points.last().or(c.points.first()));
                let Some(track) = s.track(line.track) else { return String::new() };
                let (at, value) = point.copied().unwrap_or((self.pressed, value_at(track, &line.param, self.pressed)));
                format!("{} {}\n{}", param_label(track, &line.param), super::track_header::value_text(&line.param, value), place(at))
            }
            Kind::Band { .. } | Kind::Erase(_) | Kind::Zoom => String::new(),
        }
    }

    fn finish(mut self: Box<Self>, app: &mut SoundApp, tl: Rect) {
        if let Some(why) = self.refused.take() {
            app.ui.say(crate::localization::error_text(&why));
            return;
        }
        match &self.kind {
            Kind::Automation { edit: Edit::Band { .. }, .. } => super::auto_select::announce(app),
            Kind::Automation { line, edit: Edit::Picked { to, .. }, .. } => {
                let done = self.command(app.engine.session()).map(|(id, params)| app.run(id, params));
                match done {
                    Some(Ok(_)) => super::auto_select::landed(app, line, to.clone()),
                    Some(Err(e)) => app.ui.say(crate::localization::error_text(&e)),
                    None => {}
                }
            }
            Kind::Create { track, to } => {
                let s = app.engine.session_arc();
                new_midi_clip(app, &s, *track, self.pressed, *to);
            }
            Kind::Zoom => {
                let s = app.engine.session_arc();
                let (a, b) = (sample_at(&s, tl, self.origin.x.min(self.p.x)), sample_at(&s, tl, self.origin.x.max(self.p.x)));
                if (self.p.x - self.origin.x).abs() > 4.0 && b > a {
                    remember_zoom(app);
                    act(app, "view.zoom_set", json!({"samples_per_px": ((b - a) as f64 / f64::from(tl.width())).max(0.25)}));
                    act(app, "view.scroll", json!({"to": a.max(0)}));
                }
            }
            _ => {
                if let Some((id, params)) = self.command(app.engine.session()) {
                    act(app, id, params);
                    if let (Kind::Stretch { .. }, Some(preview)) = (&self.kind, self.preview.take()) {
                        stretch::keep(app, preview);
                    }
                }
            }
        }
    }
}

impl Fading {
    fn follow(&mut self, s: &Session, tl: Rect, pressed: Samples, at: Samples, origin: Pos2, p: Pos2) {
        if let Fading::Curve { was, curvature, .. } = self {
            *curvature = (*was + (origin.y - p.y) / 60.0).clamp(-1.0, 1.0);
            return;
        }
        let (a, b) = (pressed.min(at), pressed.max(at));
        let (Fading::Side { clip, .. } | Fading::Cross { left: clip, .. } | Fading::Curve { clip, .. }) = *self;
        let Some((track, c)) = s.find_clip(clip) else { return };
        // Drawn over the place two regions meet, it fades one into the other.
        let gap = (s.edit.zoom.samples_per_px * 2.0) as Samples;
        let clips = || s.track(track).into_iter().flat_map(|t| t.clips()).filter(|c| c.is_audio());
        let pair = clips().find_map(|l| {
            let r = clips().find(|r| r.id != l.id && r.start > l.start && (r.start - l.end()).abs() <= gap.max(l.fade_out.len))?;
            (a < r.start && r.start < b).then_some((l.id, r.id))
        });
        if let Some((left, right)) = pair {
            *self = Fading::Cross { left, right, start: a, end: b };
            return;
        }
        let fade_in = match self {
            Fading::Side { fade_in, .. } => *fade_in,
            _ => (at - c.start).abs() < (c.end() - at).abs(),
        };
        // Up to the pointer, or to the press where that is the inner end.
        let inner = if x_of(s, tl, pressed).max(p.x) - x_of(s, tl, pressed).min(p.x) < 1.0 {
            at
        } else if fade_in {
            if a <= c.start { b } else { at.max(c.start) }
        } else if b >= c.end() {
            a
        } else {
            at.min(c.end())
        };
        let len = if fade_in { inner.saturating_sub(c.start) } else { c.end().saturating_sub(inner) };
        *self = Fading::Side { clip, fade_in, len: len.clamp(0, c.length) };
    }

    fn command(&self) -> (&'static str, Value) {
        let side = |fade_in: bool| if fade_in { "in" } else { "out" };
        match *self {
            Fading::Side { clip, fade_in, len } => ("arrange.fade", json!({"clips": [clip.0], "side": side(fade_in), "length": len})),
            Fading::Curve { clip, fade_in, len, curvature, .. } => {
                ("arrange.fade", json!({"clips": [clip.0], "side": side(fade_in), "length": len, "curvature": curvature}))
            }
            Fading::Cross { left, right, start, end } => ("arrange.crossfade", json!({"left": left.0, "right": right.0, "start": start, "end": end})),
        }
    }
}

pub(super) fn ms(s: &Session, len: Samples) -> i64 {
    (len as f64 * 1000.0 / s.sample_rate.as_f64()).round() as i64
}

/// The time from `a` to `b` in bars, beats and ticks.
pub(super) fn length(s: &Session, a: Samples, b: Samples) -> String {
    let ticks = |at| s.tempo.samples_to_ticks(at, s.sample_rate);
    let n = ticks(b).saturating_sub(ticks(a));
    let meter = s.tempo.meter_at_tick(ticks(a));
    let beat = (TICKS_PER_QUARTER * 4 / i64::from(meter.denominator).max(1)).max(1);
    let bar = beat * i64::from(meter.numerator).max(1);
    format!("{}|{}|{:03}", n / bar, n % bar / beat, n % beat)
}

fn signed(by: Samples, text: &str) -> String {
    let sign = if by < 0 { "−" } else { "+" };
    format!("{sign}{text}")
}

/// Where the line of `line` runs on the screen now: on its track's lane, or its extra lane `extra`.
fn line_rect(app: &SoundApp, s: &Session, tl: Rect, line: &Line, extra: Option<usize>) -> Option<Rect> {
    let track = s.track(line.track)?;
    let row = app.edit_layout.rows.iter().find(|(id, _)| *id == line.track.0).map(|(_, r)| rect(*r))?;
    match extra {
        None => Some(regions::line_area(track, lane_rect(s, track, row, tl))),
        Some(i) => super::lanes::area(s, track, row, tl, i),
    }
}

/// What a held drag draws over the lanes: its box, its loops, where it cuts, and the tag beside the pointer.
pub(super) fn overlay(app: &SoundApp, ui: &Ui, tl: Rect) {
    let Some(Gesture::Studio(d)) = &app.gesture else { return };
    let t = Tokens::current();
    let s = shown(app);
    let p = ui.painter().with_clip_rect(tl);
    let lane_of = |id: TrackId| -> Option<Rect> {
        let row = app.edit_layout.rows.iter().find(|(r, _)| *r == id.0).map(|(_, r)| rect(*r))?;
        Some(lane_rect(&s, s.track(id)?, row, tl))
    };
    let ctx = ui.ctx();
    let line = Stroke::new(1.5, t.studio.region_edge_on);
    match &d.kind {
        Kind::Automation { edit: Edit::Band { .. }, .. } => {
            let r = Rect::from_two_pos(d.origin, d.p);
            p.rect(r, 0.0, t.accent.gamma_multiply(0.18), Stroke::new(1.0, t.accent), StrokeKind::Inside);
        }
        Kind::Band { y, .. } => {
            let from = pos2(x_of(&s, tl, d.pressed), tl.min.y - app.edit_layout.scroll_y + y);
            let r = Rect::from_two_pos(from, d.p);
            p.rect(r, 0.0, t.accent.gamma_multiply(0.18), Stroke::new(1.0, t.accent), StrokeKind::Inside);
        }
        Kind::Zoom => {
            let r = Rect::from_two_pos(d.origin, d.p);
            p.rect(r, 0.0, t.accent.gamma_multiply(0.18), Stroke::new(1.0, t.accent), StrokeKind::Inside);
            ctx.set_cursor_icon(CursorIcon::ZoomIn);
        }
        Kind::Marquee { .. } => ctx.set_cursor_icon(CursorIcon::Crosshair),
        Kind::Move { copy, .. } => ctx.set_cursor_icon(match (d.refused.is_some(), copy) {
            (true, _) => CursorIcon::NotAllowed,
            (_, true) => CursorIcon::Copy,
            _ => CursorIcon::Grabbing,
        }),
        Kind::Resize { .. } | Kind::Junction { .. } => ctx.set_cursor_icon(CursorIcon::ResizeHorizontal),
        Kind::Stretch { .. } => stretch::cursor(ctx, d.p),
        Kind::Loop { clips, until, .. } => {
            for id in clips {
                let Some((track, c)) = s.find_clip(*id) else { continue };
                let (Some(lane), Some(tr)) = (lane_of(track), s.track(track)) else { continue };
                let run = whole(tr, *id);
                if run.first() != Some(id) {
                    continue;
                }
                let next = tr.clips().iter().filter(|o| !run.contains(&o.id) && o.start >= c.end()).map(|o| o.start).min();
                let end = next.map_or(*until, |n| n.min(*until));
                let r = Rect::from_x_y_ranges(x_of(&s, tl, c.end())..=x_of(&s, tl, end), lane.y_range().shrink(1.0));
                if end > c.end() {
                    p.rect(r, 4.0, t.studio.region_edge_on.gamma_multiply(0.12), line, StrokeKind::Inside);
                    let mut at = c.end().saturating_add(c.length);
                    let step = x_of(&s, tl, at) - x_of(&s, tl, c.end());
                    while at < end && step > 2.0 {
                        let x = x_of(&s, tl, at);
                        p.vline(x, r.y_range().shrink(3.0), line);
                        at = at.saturating_add(c.length);
                    }
                }
            }
            tools::badge(ctx, d.p, |p, r, c| icons::draw(p, r, icons::Icon::Cycle, c));
        }
        Kind::Split { clips, at, repeat } => {
            for x in ops::split_points(&s, clips, *at, *repeat).into_iter().map(|at| x_of(&s, tl, at)) {
                for (track, c) in clips.iter().filter_map(|c| s.find_clip(*c)) {
                    if let Some(lane) = lane_of(track).filter(|_| x > x_of(&s, tl, c.start) && x < x_of(&s, tl, c.end())) {
                        p.vline(x, lane.y_range(), line);
                    }
                }
            }
            tools::cursor(ctx, d.p, ArrangeTool::Scissors);
        }
        Kind::Create { track, to } => {
            if let (Some(r), Some(lane)) = (midi_clip_span(&s, *track, d.pressed, *to), lane_of(*track)) {
                let r = Rect::from_x_y_ranges(x_of(&s, tl, r.start)..=x_of(&s, tl, r.end), lane.y_range().shrink(1.0));
                p.rect(r, 4.0, t.studio.region_edge_on.gamma_multiply(0.12), line, StrokeKind::Inside);
            }
            tools::cursor(ctx, d.p, ArrangeTool::Pencil);
        }
        Kind::Fade(f) => {
            if let Fading::Cross { left, start, end, .. } = f
                && let Some(lane) = s.find_clip(*left).and_then(|(t, _)| lane_of(t))
            {
                let r = Rect::from_x_y_ranges(x_of(&s, tl, *start)..=x_of(&s, tl, *end), lane.y_range().shrink(1.0));
                p.rect(r, 0.0, t.studio.region_edge_on.gamma_multiply(0.12), line, StrokeKind::Inside);
                p.line_segment([r.left_bottom(), r.right_top()], line);
                p.line_segment([r.left_top(), r.right_bottom()], line);
            }
            tools::cursor(ctx, d.p, ArrangeTool::Fade);
        }
        Kind::Gain { .. } => tools::cursor(ctx, d.p, ArrangeTool::Gain),
        Kind::Erase(_) => tools::cursor(ctx, d.p, ArrangeTool::Eraser),
        Kind::Automation { edit: Edit::Draw(_), .. } => tools::cursor(ctx, d.p, ArrangeTool::Pencil),
        Kind::Automation { edit: Edit::Erase { .. }, .. } => tools::cursor(ctx, d.p, ArrangeTool::Eraser),
        Kind::Automation { edit: Edit::Curve, .. } => tools::cursor(ctx, d.p, ArrangeTool::AutomationCurve),
        Kind::Automation { .. } => ctx.set_cursor_icon(CursorIcon::Grabbing),
    }
    help_tag(ctx, d.p, &d.tag);
}

/// The help tag beside the pointer while a drag is held.
pub(super) fn help_tag(ctx: &egui::Context, at: Pos2, text: &str) {
    if text.is_empty() {
        return;
    }
    let t = Tokens::current();
    let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("studio_help_tag")));
    let galley = p.layout(text.to_owned(), crate::theme::regular(11.5), t.text, 320.0);
    let size = galley.size() + vec2(14.0, 8.0);
    let screen = ctx.content_rect();
    let mut min = at + vec2(18.0, 26.0);
    if min.y + size.y > screen.max.y {
        min.y = at.y - 14.0 - size.y;
    }
    min.x = min.x.min(screen.max.x - size.x - 4.0).max(screen.min.x + 4.0);
    let r = Rect::from_min_size(min, size);
    p.rect(r, 4.0, t.panel_bg, Stroke::new(1.0, t.border), StrokeKind::Outside);
    p.galley(Align2::CENTER_CENTER.align_size_within_rect(galley.size(), r).min, galley, t.text);
}
