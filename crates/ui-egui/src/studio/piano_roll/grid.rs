//! The ruler, the keyboard, the note grid and what the pointer does on them.

use super::regions::{self, Other};
use super::view::{Part, Rows, View, is_black, velocity_colour};
use super::{Drag, Edited, edited, gestures, note_command, snap_step, snap_to, step_input};
use crate::SoundApp;
use crate::studio::editors::{RollTool, Snap, ZOOM_X, ZOOM_Y};
use crate::theme::Tokens;
use crate::widgets::show_focus;
use egui::{Align2, Color32, CursorIcon, Rect, Sense, Stroke, StrokeKind, Ui, pos2};
use serde_json::json;
use soundcraft_midi::Note;
use soundcraft_model::{ClipContent, ClipId, Session};
use soundcraft_time::TICKS_PER_QUARTER;

const KEYS_W: f32 = 66.0;
/// The names of the drum view take more room.
const NAMES_W: f32 = 118.0;
const CYCLE_H: f32 = 9.0;
const BARS_H: f32 = 17.0;
const HEADERS_H: f32 = 14.0;
const RULER_H: f32 = CYCLE_H + BARS_H + HEADERS_H;
const LANE_H: f32 = 94.0;

/// What the grid was pressed on, kept until the button comes up.
#[derive(Clone, Copy)]
struct Press {
    note: Option<usize>,
    /// The note was selected before the press.
    was_selected: bool,
    tool: RollTool,
}

pub(super) fn show(app: &mut SoundApp, ui: &mut Ui, body: Rect) {
    let lane_h = if app.ui.studio.editor.lane_open { LANE_H.min(body.height() * 0.45) } else { 0.0 };
    let (ruler, rest) = body.split_top_bottom_at_y(body.min.y + RULER_H);
    let (rows, lane) = rest.split_top_bottom_at_y(rest.max.y - lane_h);
    let grid = rows.with_min_x(rows.min.x + if app.ui.studio.editor.drum_view { NAMES_W } else { KEYS_W });
    if grid.width() < 40.0 || grid.height() < 20.0 {
        return;
    }
    let Some(clip) = edited(app) else { return };
    let s = app.engine.session_arc();
    let Some(view) = view_of(app, &s, clip.id, grid) else { return };
    let t = Tokens::current();

    scroll_and_zoom(app, ui, rows.union(lane), grid.min.x, view.rows.count);
    let mut view = view_of(app, &s, clip.id, grid).unwrap_or(view);

    let painter = ui.painter().with_clip_rect(grid);

    // The grid's widget, under the notes it draws.
    let id = ui.scope_id().with("studio_note_grid");
    let resp = ui.interact(grid, id, Sense::click_and_drag() | Sense::focusable_noninteractive());
    let name = grid_name(app, &s, &clip);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Table, true, &name));
    if resp.has_focus() {
        super::focused_keys(app, ui, id);
    }
    // Paste and split apply at the pointer while it is over the roll (see the shortcuts).
    ui.data_mut(|d| d.insert_temp(egui::Id::unique("soundcraft-midi-roll"), grid));
    let mut clip = clip;
    if regions::pick(app, ui, &view, &resp, &clip) {
        let now = edited(app).and_then(|c| view_of(app, &app.engine.session_arc(), c.id, grid).map(|v| (c, v)));
        let Some(now) = now else { return };
        (clip, view) = now;
    }
    pointer(app, ui, &view, &resp, &clip);
    if let Some(clip) = edited(app) {
        super::clipboard_keys(app, ui, &view, &clip, &resp);
    }
    // A command from the pointer may have changed the notes: draw what is there now.
    let Some(clip) = edited(app) else { return };
    let s = app.engine.session_arc();
    let others = regions::others(app, &clip);
    background(&painter, &s, &view, if regions::together(app) { &others } else { &[] });
    if app.ui.studio.editor.chord_tones {
        chord_rows(&painter, &s, &view);
    }
    chosen_time(app, &painter, &view);
    notes(app, &painter, &view, &clip, &others);
    if resp.has_focus() {
        ui.painter().rect_stroke(grid.shrink(1.0), 0.0, Stroke::new(1.5, t.accent), StrokeKind::Inside);
    }

    ruler_row(app, ui, &s, &view, &others, clip.id, Rect::from_min_max(pos2(grid.min.x, ruler.min.y), pos2(grid.max.x, ruler.max.y)));
    let axis = crate::studio::clip_grid::markers::Axis { x: &|tick| view.x(view.base + tick), tick: &|x| view.tick(x) - view.base };
    crate::studio::clip_grid::markers::show(app, ui, clip.id, (ruler.with_min_x(grid.min.x), grid), &axis);
    ui.painter().rect_filled(ruler.with_max_x(grid.min.x), 0.0, t.studio.menu_row);
    keyboard(app, ui, &view, rows.with_max_x(grid.min.x), &clip);
    if lane_h > 0.0 {
        super::lane::show(app, ui, &view, lane, &clip);
    }
    // The playhead over the ruler, the notes and the lane.
    let at = s.tempo.samples_to_ticks(app.position(), s.sample_rate);
    let x = view.x(at);
    if (grid.min.x..=grid.max.x).contains(&x) {
        let bottom = if lane_h > 0.0 { lane.max.y } else { grid.max.y };
        ui.painter().line_segment([pos2(x, ruler.min.y + CYCLE_H), pos2(x, bottom)], Stroke::new(1.0, t.studio.playhead));
    }
    ui.painter().hline(body.x_range(), ruler.max.y - 0.5, Stroke::new(1.0, t.border));
}

/// The time the Time Range tool chose, and where the next step of step input goes.
fn chosen_time(app: &SoundApp, p: &egui::Painter, v: &View) {
    let t = Tokens::current();
    let run = &app.ui.studio.editor.run;
    let range = match &run.drag {
        Some((_, _, Drag::Range { from, to })) => Some((*from.min(to), *from.max(to))),
        _ => run.range,
    };
    let column = |from: i64, to: i64| Rect::from_x_y_ranges(v.x(from)..=v.x(to), v.grid.y_range());
    if let Some((from, to)) = range {
        p.rect(column(from, to), 0.0, t.accent.gamma_multiply(0.18), Stroke::new(1.0, t.accent), StrokeKind::Inside);
    }
    if super::step_input_on(app) {
        let at = step_input::position(app);
        p.rect_filled(column(at, at + step_input::length(app)), 0.0, t.rec.gamma_multiply(0.22));
    }
}

/// The rows: every pitch, or in the drum view the named keys of the instrument and the pitches that have notes.
fn rows_of(app: &SoundApp, s: &Session, id: ClipId) -> Rows {
    if !app.ui.studio.editor.drum_view {
        return Rows::all();
    }
    let Some((track, _)) = s.find_clip(id) else { return Rows::all() };
    let named = s.track(track).map(soundcraft_engine::cmd::key_names).unwrap_or_default().into_iter().map(|n| n.0);
    let with_notes = |id: &ClipId| match s.find_clip(*id).map(|c| &c.1.content) {
        Some(ClipContent::Midi { sequence }) => sequence.notes.iter().map(|n| n.pitch).collect(),
        _ => Vec::new(),
    };
    let shown = regions::together(app).then_some(&s.edit.selected_clips).into_iter().flatten();
    Rows::of(named.chain(std::iter::once(&id).chain(shown).flat_map(with_notes)))
}

/// The geometry this frame, fitting the view to a clip the first time it is shown.
fn view_of(app: &mut SoundApp, s: &Session, id: ClipId, grid: Rect) -> Option<View> {
    let (_, clip) = s.find_clip(id)?;
    let ClipContent::Midi { sequence } = &clip.content else { return None };
    let base = s.tempo.samples_to_ticks(clip.start, s.sample_rate);
    let len = (s.tempo.samples_to_ticks(clip.end(), s.sample_rate) - base).max(1);
    let fit = (app.doc_epoch, id.0);
    let rows = rows_of(app, s, id);
    let ed = &mut app.ui.studio.editor;
    if ed.run.fitted != Some(fit) {
        ed.run.fitted = Some(fit);
        // The whole region across, within a comfortable zoom.
        let across = grid.width() * 0.96 / (len as f32 / TICKS_PER_QUARTER as f32);
        ed.zoom_x = across.clamp(36.0, 160.0);
        ed.run.left = (base as f32 - 8.0 / (ed.zoom_x / TICKS_PER_QUARTER as f32)).max(0.0);
        let hi = sequence.notes.iter().map(|n| n.pitch).max().unwrap_or(72);
        let lo = sequence.notes.iter().map(|n| n.pitch).min().unwrap_or(48);
        let middle = (rows.row(hi) + rows.row(lo) + 1) as f32 * 0.5;
        ed.run.top = middle * ed.zoom_y - grid.height() * 0.5;
    }
    let px = ed.zoom_x / TICKS_PER_QUARTER as f32;
    // A note picked or moved with the keys comes into view.
    if std::mem::take(&mut ed.run.reveal)
        && let Some(n) = app.midi.selected.first().and_then(|&i| sequence.notes.get(i))
    {
        let (from, to) = ((base + n.start) as f32, (base + n.start + n.length) as f32);
        if from < ed.run.left || to > ed.run.left + grid.width() / px {
            ed.run.left = from - grid.width() * 0.25 / px;
        }
        let y = rows.row(n.pitch) as f32 * ed.zoom_y;
        if y < ed.run.top || y + ed.zoom_y > ed.run.top + grid.height() {
            ed.run.top = y - grid.height() * 0.5;
        }
    }
    ed.run.top = ed.run.top.clamp(0.0, (rows.count as f32 * ed.zoom_y - grid.height()).max(0.0));
    ed.run.left = ed.run.left.clamp(0.0, (base + len) as f32);
    Some(View { grid, px, row: ed.zoom_y, left: ed.run.left, top: ed.run.top, base, len, rows })
}

/// The wheel scrolls; a pinch, or the wheel with Command, zooms across, and with Option too, down.
fn scroll_and_zoom(app: &mut SoundApp, ui: &mut Ui, area: Rect, left: f32, rows: usize) {
    if !ui.rect_contains_pointer(area) {
        return;
    }
    let (scroll, zoom, alt) = ui.ctx().input_mut(|i| (std::mem::take(&mut i.smooth_scroll_delta), i.zoom_delta(), i.modifiers.alt));
    let ed = &mut app.ui.studio.editor;
    if (zoom - 1.0).abs() > 0.001 {
        if alt {
            ed.zoom_y = (ed.zoom_y * zoom).clamp(*ZOOM_Y.start(), *ZOOM_Y.end());
        } else {
            // What is under the pointer stays there.
            let at = ui.input(|i| i.pointer.latest_pos()).map_or(0.0, |p| p.x - left);
            let before = ed.zoom_x / TICKS_PER_QUARTER as f32;
            ed.zoom_x = (ed.zoom_x * zoom).clamp(*ZOOM_X.start(), *ZOOM_X.end());
            let after = ed.zoom_x / TICKS_PER_QUARTER as f32;
            ed.run.left += at / before - at / after;
        }
    }
    let px = ed.zoom_x / TICKS_PER_QUARTER as f32;
    ed.run.left -= scroll.x / px;
    // The rows of a drum view may all fit: then there is nothing to scroll.
    ed.run.top = (ed.run.top - scroll.y).clamp(0.0, rows as f32 * ed.zoom_y);
}

fn grid_name(app: &SoundApp, s: &Session, clip: &Edited) -> String {
    let region = s.find_clip(clip.id).map_or("", |(_, c)| c.name.as_str());
    let name = crate::localized_format!(
        "Notes of {region}: {total} notes, {selected} selected",
        region = region,
        total = clip.notes.len(),
        selected = app.midi.selected.len()
    );
    let more: usize = app.ui.studio.editor.run.also.values().map(|a| a.selected.len()).sum();
    let name = if more == 0 { name } else { crate::localized_format!("{name}, {n} more in other regions", name = name, n = more) };
    match app.midi.selected.first().and_then(|&i| clip.notes.get(i)) {
        Some(n) => format!(
            "{name}, {}{}",
            describe(s, s.find_clip(clip.id).map_or(0, |c| s.tempo.samples_to_ticks(c.1.start, s.sample_rate)) + n.start, n.pitch),
            if soundcraft_midi::is_muted(n) { format!(", {}", crate::localization::text("muted")) } else { String::new() }
        ),
        None => name,
    }
}

/// The chord track's tones as tinted rows, with each chord's name where it starts.
fn chord_rows(p: &egui::Painter, s: &Session, v: &View) {
    use soundcraft_model::chords::{Chord, events};
    let t = Tokens::current();
    let g = v.grid;
    for (_, at, len, symbol) in events(&s.extensions) {
        let span = Rect::from_min_max(pos2(v.x(at), g.min.y), pos2(v.x(at.saturating_add(len)), g.max.y)).intersect(g);
        let Some(chord) = Chord::parse(symbol).filter(|_| span.is_positive()) else { continue };
        for pitch in v.pitches() {
            if chord.pitches() & (1 << (pitch % 12)) != 0 {
                let y = v.y(pitch);
                let strength = if pitch % 12 == chord.root.pc { 0.4 } else { 0.22 };
                p.rect_filled(Rect::from_min_max(pos2(span.min.x, y), pos2(span.max.x, y + v.row - 1.0)), 0.0, t.accent.gamma_multiply(strength));
            }
        }
        p.text(pos2(span.min.x + 3.0, g.min.y + 2.0), egui::Align2::LEFT_TOP, symbol, crate::theme::bold(10.5), t.text);
    }
}

/// A pitch and a position as the readout says them.
pub(super) fn describe(s: &Session, tick: i64, pitch: u8) -> String {
    let at = s.tempo.bar_beat_at_tick(tick.max(0));
    format!("{}  {} {} {} {}", soundcraft_midi::note_name(pitch), at.bar, at.beat, at.tick / 240 + 1, at.tick % 240 + 1)
}

fn background(p: &egui::Painter, s: &Session, v: &View, others: &[Other]) {
    let t = Tokens::current();
    let g = v.grid;
    let every = v.rows.count == 128;
    for (k, pitch) in v.pitches().enumerate() {
        let y = v.y(pitch);
        let row = Rect::from_min_max(pos2(g.min.x, y), pos2(g.max.x, y + v.row));
        let dark = if every { is_black(i32::from(pitch)) } else { (k + v.rows.row(v.pitch(g.min.y))) % 2 == 1 };
        p.rect_filled(row, 0.0, if dark { t.studio.roll_row_black } else { t.studio.roll_row });
        if !every {
            p.hline(g.x_range(), y + v.row - 0.5, Stroke::new(1.0, t.studio.roll_line));
            continue;
        }
        let octave = pitch % 12 == 0;
        if octave || pitch % 12 == 5 {
            let colour = if octave { t.studio.roll_bar_line.gamma_multiply(0.7) } else { t.studio.roll_line };
            p.hline(g.x_range(), y + v.row - 0.5, Stroke::new(1.0, colour));
        }
    }
    // Bar lines, the beats between them and the sixteenths, while there is room.
    let first = v.left.max(0.0) as i64;
    let last = v.tick(g.max.x);
    for bar in (s.tempo.bar_beat_at_tick(first).bar..).take(2000) {
        let start = s.tempo.bar_start_tick(bar);
        if start > last {
            break;
        }
        let meter = s.tempo.meter_at_tick(start.max(0));
        let fine = if 240.0 * v.px >= 9.0 { 240 } else { meter.ticks_per_beat() };
        let mut tick = start;
        while tick < start + meter.ticks_per_bar() {
            let x = v.x(tick);
            let colour = if tick == start {
                t.studio.roll_bar_line
            } else if (tick - start) % meter.ticks_per_beat() == 0 {
                t.studio.roll_line
            } else {
                t.studio.roll_line.gamma_multiply(0.55)
            };
            if tick == start || meter.ticks_per_beat() as f32 * v.px >= 7.0 {
                p.vline(x, g.y_range(), Stroke::new(1.0, colour));
            }
            tick += fine.max(1);
        }
    }
    // What lies outside the regions that are edited is not played.
    let shade = Color32::from_black_alpha(55);
    let mut spans: Vec<(i64, i64)> = others.iter().map(|o| (o.base, o.base + o.len)).collect();
    spans.push((v.base, v.base + v.len));
    spans.sort_unstable();
    let mut from = g.min.x;
    for (a, b) in spans {
        let (a, b) = (v.x(a), v.x(b));
        if a > from {
            p.rect_filled(Rect::from_x_y_ranges(from..=a.min(g.max.x), g.y_range()), 0.0, shade);
        }
        from = from.max(b);
    }
    if from < g.max.x {
        p.rect_filled(g.with_min_x(from), 0.0, shade);
    }
    p.vline(v.x(v.base + v.len), g.y_range(), Stroke::new(1.0, t.studio.roll_bar_line));
}

/// How a drag in progress shows note `n` of a region starting at `base`: where it would be, and whether it is chosen.
fn as_dragged(v: &View, base: i64, n: &Note, selected: bool, drag: Option<&Drag>) -> (Note, bool) {
    let mut n = *n;
    let overlaps = |from: i64, to: i64| base + n.start < from.max(to) && base + n.start + n.length > from.min(to);
    let selected = selected
        || match drag {
            Some(Drag::Band { from, to, .. }) => v.note(base, n.start, n.length, n.pitch).intersects(Rect::from_two_pos(*from, *to)),
            Some(Drag::Range { from, to }) => overlaps(*from, *to),
            _ => false,
        };
    if selected {
        match drag {
            Some(Drag::Move { ticks, semitones, .. }) => {
                n.start = (n.start + ticks).max(0);
                n.pitch = (i64::from(n.pitch) + semitones).clamp(0, 127) as u8;
            }
            Some(Drag::Resize { ticks, .. }) => n.length = (n.length + ticks).max(1),
            Some(Drag::ResizeStart { ticks, .. }) => {
                n.start += ticks;
                n.length = (n.length - ticks).max(1);
            }
            Some(Drag::Velocity { add } | Drag::Stems { add, .. }) => {
                n.velocity = (i64::from(n.velocity) + add).clamp(1, 127) as u8;
            }
            _ => {}
        }
    }
    (n, selected)
}

/// The notes of one region: `colour` is its own when several are edited together.
fn region_notes(p: &egui::Painter, v: &View, o: &Other, colour: Option<[u8; 3]>, drag: Option<&Drag>) {
    let t = Tokens::current();
    for (i, was) in o.notes.iter().enumerate() {
        let chosen = o.selected.contains(&i);
        let (mut n, selected) = as_dragged(v, o.base, was, chosen, drag);
        if chosen && matches!(drag, Some(Drag::Move { copy: true, .. })) {
            draw_note(p, v, v.note(o.base, was.start, was.length, was.pitch), was, false, colour);
        }
        let marked = |m: &std::collections::BTreeSet<(u64, usize)>| m.contains(&(o.id.0, i));
        if let Some(Drag::Mute { marked: m, muted }) = drag
            && marked(m)
        {
            n = soundcraft_midi::with_mute(n, *muted);
        }
        let r = v.note(o.base, n.start, n.length, n.pitch);
        if !r.intersects(v.grid) {
            continue;
        }
        draw_note(p, v, r, &n, selected, colour);
        if matches!(drag, Some(Drag::Erase { marked: m }) if marked(m)) {
            p.rect_stroke(r, 2.0, Stroke::new(2.0, t.rec), StrokeKind::Outside);
        }
    }
}

/// The notes as the drag in progress would leave them, the edited region's over the others'.
fn notes(app: &SoundApp, p: &egui::Painter, v: &View, clip: &Edited, others: &[Other]) {
    let t = Tokens::current();
    let drag = app.ui.studio.editor.run.drag.as_ref().map(|d| &d.2);
    let together = regions::together(app) && !others.is_empty();
    for o in others {
        if together {
            region_notes(p, v, o, Some(o.colour), drag);
            continue;
        }
        for n in &o.notes {
            let r = v.note(o.base, n.start, n.length, n.pitch);
            if r.intersects(v.grid) {
                p.rect_filled(r, 2.0, colour32(o.colour).gamma_multiply(0.35));
            }
        }
    }
    let main = Other {
        id: clip.id,
        base: v.base,
        len: v.len,
        colour: regions::colour_of(app.engine.session(), clip.id),
        notes: clip.notes.clone(),
        selected: app.midi.selected.clone(),
    };
    region_notes(p, v, &main, together.then_some(main.colour), drag);
    let velocity = app.ui.studio.editor.run.velocity.unwrap_or(90);
    let new = |pitch: u8, start: i64, length: i64| {
        let note = Note { pitch, velocity, release_velocity: 64, channel: 0, start, length };
        draw_note(p, v, v.note(v.base, start, length, pitch), &note, true, None);
    };
    match drag {
        Some(Drag::Create { pitch, start, length }) => new(*pitch, *start, *length),
        Some(Drag::Brush { cells, by, .. }) => cells.iter().for_each(|(start, pitch)| new(*pitch, *start, *by)),
        Some(Drag::Band { from, to, .. }) => {
            p.rect(Rect::from_two_pos(*from, *to), 0.0, t.accent.gamma_multiply(0.15), Stroke::new(1.0, t.accent), StrokeKind::Inside);
        }
        _ => {}
    }
}

fn colour32([r, g, b]: [u8; 3]) -> Color32 {
    Color32::from_rgb(r, g, b)
}

/// A note, coloured by its velocity or by its region. A muted one is hollow and struck through.
fn draw_note(p: &egui::Painter, v: &View, r: Rect, n: &Note, selected: bool, colour: Option<[u8; 3]>) {
    let t = Tokens::current();
    let own = colour.map_or_else(|| velocity_colour(n.velocity), colour32);
    let muted = soundcraft_midi::is_muted(n);
    let fill = if muted {
        t.studio.roll_row
    } else if selected {
        crate::widgets::shade(own, 0.25)
    } else {
        own
    };
    let ink = t.ink_on(fill);
    let edge = match (selected, muted) {
        (true, _) => Stroke::new(1.5, t.studio.region_edge_on),
        (false, true) => Stroke::new(1.0, ink.gamma_multiply(0.7)),
        (false, false) => Stroke::new(1.0, Color32::from_black_alpha(150)),
    };
    p.rect(r, 2.0, fill, edge, StrokeKind::Inside);
    if muted {
        p.line_segment([r.left_bottom(), r.right_top()], Stroke::new(1.0, ink.gamma_multiply(0.7)));
    } else if r.width() > 9.0 && r.height() >= 6.0 {
        // The velocity, as a line along the middle.
        let room = r.width() - 6.0;
        let y = r.center().y + if v.row >= 16.0 { 3.0 } else { 0.0 };
        let to = r.min.x + 3.0 + room * f32::from(n.velocity) / 127.0;
        p.line_segment([pos2(r.min.x + 3.0, y), pos2(to, y)], Stroke::new(1.5, ink.gamma_multiply(0.75)));
    }
    if v.row >= 16.0 && r.width() > 30.0 {
        p.with_clip_rect(p.clip_rect().intersect(r)).text(
            pos2(r.min.x + 3.0, r.min.y + 1.0),
            Align2::LEFT_TOP,
            soundcraft_midi::note_name(n.pitch),
            crate::theme::regular(9.0),
            ink,
        );
    }
}

/// The drag that begins at `o`, on `note` or beside the notes, with `tool`.
fn begin(
    app: &SoundApp,
    v: &View,
    clip: &Edited,
    snapping: &Snapping<'_>,
    (note, tool): (Option<usize>, RollTool),
    o: egui::Pos2,
    mods: egui::Modifiers,
) -> Option<Drag> {
    let edge = v.hit(&clip.notes, o).map(|h| h.1);
    match (note, tool) {
        (Some(i), RollTool::Pointer | RollTool::Pencil) => Some(match edge {
            Some(Part::End) => Drag::Resize { grabbed: i, ticks: 0 },
            Some(Part::Start) => Drag::ResizeStart { grabbed: i, ticks: 0 },
            _ => Drag::Move { grabbed: i, ticks: 0, semitones: 0, copy: mods.alt },
        }),
        (Some(_), RollTool::Velocity) => Some(Drag::Velocity { add: 0 }),
        (note, RollTool::Eraser) => Some(Drag::Erase { marked: note.map(|i| (clip.id.0, i)).into_iter().collect() }),
        (_, RollTool::Mute) => Some(gestures::start_mute(app, v, clip, o)),
        (_, RollTool::Brush) => Some(gestures::start_brush(app, v, o)),
        (_, RollTool::TimeRange) => {
            let at = snapping.line(app, v.tick(o.x));
            Some(Drag::Range { from: at, to: at })
        }
        (None, RollTool::Pointer | RollTool::Velocity) => Some(Drag::Band { from: o, to: o, add: mods.shift }),
        (None, RollTool::Pencil) => {
            let start = snapping.start_at(app, v.tick(o.x));
            Some(Drag::Create { pitch: v.pitch(o.y), start, length: snapping.step(app, v.tick(o.x)).0 })
        }
        _ => None,
    }
}

/// Everything a press, a click and a drag do on the grid.
fn pointer(app: &mut SoundApp, ui: &Ui, v: &View, resp: &egui::Response, clip: &Edited) {
    let s = app.engine.session_arc();
    let (mods, at, origin, pressed) = ui.input(|i| (i.modifiers, i.pointer.latest_pos(), i.pointer.press_origin(), i.pointer.primary_pressed()));
    let mac = ui.ctx().os() == egui::os::OperatingSystem::Mac;
    let fine = mac && mods.ctrl;
    // The readout under the pointer.
    app.ui.studio.editor.run.pointer = resp.hover_pos().or(resp.interact_pointer_pos()).map(|p| (v.pitch(p.y), v.tick(p.x).max(0)));
    let tool = if mods.mac_cmd && mods.ctrl {
        RollTool::Velocity
    } else if mods.command {
        app.ui.studio.editor.command_tool
    } else {
        app.ui.studio.editor.tool
    };
    let press_id = resp.id.with("press");
    // A tap quicker than a frame is pressed and clicked in the same one.
    if pressed
        && (resp.is_pointer_button_down_on() || resp.clicked())
        && let Some(p) = origin
    {
        let note = v.hit(&clip.notes, p).map(|h| h.0);
        let was_selected = note.is_some_and(|i| app.midi.selected.contains(&i));
        ui.data_mut(|d| d.insert_temp(press_id, Press { note, was_selected, tool }));
        app.midi.pressed = None;
        if let (Some(i), RollTool::Pointer | RollTool::Pencil | RollTool::Velocity) = (note, tool) {
            if mods.shift {
                select_add(app, i);
            } else if !was_selected {
                regions::select_only(app, vec![i]);
            }
            if let Some(n) = clip.notes.get(i) {
                app.ui.studio.editor.run.sounding = Some(n.pitch);
                crate::midi_editor::preview_press(app, clip.track, n.pitch, n.velocity);
            }
        }
    }
    // The note stays heard while the button is down.
    if resp.is_pointer_button_down_on() {
        if let Some(pitch) = app.ui.studio.editor.run.sounding {
            crate::midi_editor::preview_keep(app, clip.track, pitch);
        }
    } else if resp.drag_stopped() || resp.clicked() {
        app.ui.studio.editor.run.sounding = None;
    }
    let press = ui.data(|d| d.get_temp::<Press>(press_id));
    let tool = press.map_or(tool, |p| p.tool);
    let snapping = Snapping { s: &s, view: *v, fine };
    if resp.drag_started_by(egui::PointerButton::Primary)
        && let (Some(o), Some(press)) = (origin, press)
    {
        let drag = begin(app, v, clip, &snapping, (press.note, tool), o, mods);
        if let Some(drag) = drag {
            app.midi.pressed = None;
            app.ui.studio.editor.run.drag = Some((clip.id, clip.notes.clone(), drag));
        }
    }
    // Something else changed the notes under the drag: it no longer means anything.
    if app.ui.studio.editor.run.drag.as_ref().is_some_and(|d| d.0 != clip.id || d.1 != clip.notes) {
        app.ui.studio.editor.run.drag = None;
    }
    if resp.dragged_by(egui::PointerButton::Primary)
        && let (Some(p), Some(o)) = (at, origin)
        && let Some((_, _, mut drag)) = app.ui.studio.editor.run.drag.clone()
    {
        let raw = ((p.x - o.x) / v.px) as i64;
        let (by, free) = snapping.step(app, v.tick(p.x));
        let snapped = |d: i64| if free { d } else { (d + by / 2).div_euclid(by) * by };
        match &mut drag {
            Drag::Move { ticks, semitones, copy, .. } => {
                *copy = mods.alt;
                let mut t = snapped(raw);
                let mut semi = i64::from(v.pitch(p.y)) - i64::from(v.pitch(o.y));
                if mods.shift {
                    if (p.x - o.x).abs() >= (p.y - o.y).abs() {
                        semi = 0;
                    } else {
                        t = 0;
                    }
                }
                let chosen = gestures::chosen(app);
                t = t.max(-chosen.iter().map(|(_, n)| n.start).min().unwrap_or(0));
                let low = chosen.iter().map(|(_, n)| i64::from(n.pitch)).min().unwrap_or(0);
                let high = chosen.iter().map(|(_, n)| i64::from(n.pitch)).max().unwrap_or(127);
                semi = semi.clamp(-low, 127 - high);
                if semi != *semitones
                    && let Some(n) = press.and_then(|p| p.note).and_then(|i| clip.notes.get(i))
                {
                    let pitch = (i64::from(n.pitch) + semi).clamp(0, 127) as u8;
                    app.ui.studio.editor.run.sounding = Some(pitch);
                    crate::midi_editor::preview_press(app, clip.track, pitch, n.velocity);
                }
                *ticks = t;
                *semitones = semi;
            }
            Drag::Resize { grabbed, ticks } => {
                if let Some(n) = clip.notes.get(*grabbed) {
                    let end = n.start + n.length + raw;
                    let end = if free { end } else { snap_to(&s.tempo, v.base + end, by, false) - v.base };
                    let shortest = gestures::chosen(app).iter().map(|(_, n)| n.length).min().unwrap_or(n.length);
                    let least = if free { 1 } else { by.min(shortest) };
                    *ticks = (end - n.start - n.length).max(least - shortest);
                }
            }
            Drag::ResizeStart { grabbed, ticks } => {
                if let Some(n) = clip.notes.get(*grabbed) {
                    let start = n.start + raw;
                    let start = if free { start } else { snap_to(&s.tempo, v.base + start, by, false) - v.base };
                    let chosen = gestures::chosen(app);
                    let shortest = chosen.iter().map(|(_, n)| n.length).min().unwrap_or(n.length);
                    let first = chosen.iter().map(|(_, n)| n.start).min().unwrap_or(0);
                    let least = if free { 1 } else { by.min(shortest) };
                    *ticks = (start - n.start).min(shortest - least).max(-first);
                }
            }
            Drag::Velocity { add } => *add = (o.y - p.y).round() as i64,
            Drag::Create { start, length, .. } => {
                let end = v.tick(p.x) - v.base;
                let end = if free { end } else { snap_to(&s.tempo, v.base + end + by - 1, by, true) - v.base };
                *length = (end - *start).max(if free { 1 } else { by });
            }
            Drag::Erase { marked } | Drag::Mute { marked, .. } => gestures::mark(app, v, clip, (p - resp.drag_delta(), p), marked),
            Drag::Brush { .. } => gestures::brush(&s.tempo, v, (p - resp.drag_delta(), p), mods.shift, &mut drag),
            Drag::Range { to, .. } => *to = snapping.line(app, v.tick(p.x)),
            Drag::Band { to, .. } => *to = p.clamp(v.grid.min, v.grid.max),
            Drag::Stems { .. } | Drag::Draw { .. } => {}
        }
        if let Some(d) = app.ui.studio.editor.run.drag.as_mut() {
            d.2 = drag;
        }
    }
    if resp.drag_stopped()
        && let Some((_, _, drag)) = app.ui.studio.editor.run.drag.take()
    {
        commit(app, v, clip, drag);
    }
    if resp.clicked()
        && let Some(press) = press
    {
        // A click focuses nothing: the keys reach the roll through the pane.
        resp.surrender_focus();
        click(app, ui, resp, clip, press, &snapping);
    }
    super::note_menu::show(app, v, resp, clip);
    cursor(app, ui, v, resp, clip, tool);
}

/// How the pointer's ticks become a note's, this frame.
struct Snapping<'a> {
    s: &'a Session,
    view: View,
    /// Control is held: no grid at all.
    fine: bool,
}

impl Snapping<'_> {
    /// The grid's spacing at `tick`, and whether positions are free of it.
    fn step(&self, app: &SoundApp, tick: i64) -> (i64, bool) {
        let snap = if self.fine { Snap::Off } else { app.ui.studio.editor.snap };
        (snap_step(snap, &self.s.tempo, tick, self.view.px), matches!(snap, Snap::Off | Snap::Ticks))
    }

    /// The grid line nearest `tick`, from the session's start.
    fn line(&self, app: &SoundApp, tick: i64) -> i64 {
        let (by, free) = self.step(app, tick);
        if free { tick.max(0) } else { snap_to(&self.s.tempo, tick, by, false).max(0) }
    }

    /// Where a note starts for a press at `tick`, counted from the clip.
    fn start_at(&self, app: &SoundApp, tick: i64) -> i64 {
        let (by, free) = self.step(app, tick);
        let at = if free { tick } else { snap_to(&self.s.tempo, tick, by, true) };
        (at - self.view.base).clamp(0, (self.view.len - 1).max(0))
    }
}

fn click(app: &mut SoundApp, ui: &Ui, resp: &egui::Response, clip: &Edited, press: Press, snapping: &Snapping) {
    let v = &snapping.view;
    let mods = ui.input(|i| i.modifiers);
    let Some(p) = resp.interact_pointer_pos() else { return };
    let double = resp.double_clicked();
    let tick = v.tick(p.x);
    let create = |app: &mut SoundApp| {
        let run = &app.ui.studio.editor.run;
        let length = run.length.unwrap_or(TICKS_PER_QUARTER / 4).max(1);
        let velocity = run.velocity.unwrap_or(90);
        let pitch = v.pitch(p.y);
        let params =
            json!({"clip": clip.id.0, "pitch": pitch, "start_ticks": snapping.start_at(app, tick), "length_ticks": length, "velocity": velocity});
        if note_command(app, "midi.note_add", params).is_some() {
            crate::midi_editor::preview_tap(app, clip.track, pitch, velocity);
        }
    };
    match press.tool {
        RollTool::Pointer => match press.note {
            Some(i) if double => {
                regions::select_only(app, vec![i]);
                super::delete_selected(app);
            }
            Some(i) if mods.shift && press.was_selected => app.midi.selected.retain(|&x| x != i),
            Some(i) if !mods.shift => regions::select_only(app, vec![i]),
            Some(_) => {}
            None if double => create(app),
            None if !mods.shift => regions::clear(app),
            None => {}
        },
        RollTool::Pencil => {
            if press.note.is_none() {
                create(app);
            }
        }
        RollTool::Eraser => {
            if let Some(i) = press.note {
                if !app.midi.selected.contains(&i) {
                    regions::select_only(app, vec![i]);
                }
                super::delete_selected(app);
            }
        }
        RollTool::Scissors => {
            let Some((i, n)) = press.note.and_then(|i| clip.notes.get(i).map(|n| (i, *n))) else { return };
            let (by, free) = snapping.step(app, tick);
            let mut cut = if free { tick } else { snap_to(&app.engine.session().tempo, tick, by, false) } - v.base;
            // A grid line outside the note is not where the person pointed.
            if cut <= n.start || cut >= n.start + n.length {
                cut = tick - v.base;
            }
            let chosen = if app.midi.selected.contains(&i) { app.midi.selected.clone() } else { vec![i] };
            if mods.alt {
                let every = (cut - n.start).max(1);
                note_command(app, "midi.notes_split_every", json!({"clip": clip.id.0, "indices": chosen, "every_ticks": every}));
            } else {
                note_command(app, "midi.notes_split", json!({"clip": clip.id.0, "indices": chosen, "at_ticks": cut}));
            }
        }
        RollTool::Glue => {
            let Some((i, n)) = press.note.and_then(|i| clip.notes.get(i).map(|n| (i, *n))) else { return };
            let chosen = if app.midi.selected.len() > 1 && app.midi.selected.contains(&i) {
                app.midi.selected.clone()
            } else {
                // With the next note of the pitch.
                let next = clip
                    .notes
                    .iter()
                    .enumerate()
                    .filter(|(j, m)| *j != i && (m.pitch, m.channel) == (n.pitch, n.channel) && m.start >= n.start)
                    .min_by_key(|(_, m)| m.start);
                let Some((j, _)) = next else {
                    app.ui.say(crate::localization::text("No later note of this pitch to glue to").to_owned());
                    return;
                };
                vec![i, j]
            };
            note_command(app, "midi.notes_glue", json!({"clip": clip.id.0, "indices": chosen}));
        }
        RollTool::Velocity => {
            if press.note.is_none() {
                regions::clear(app);
            }
        }
        RollTool::Mute => match press.note {
            Some(i) if app.midi.selected.contains(&i) => super::mute_selected(app),
            Some(i) => regions::keeping_selection(app, |app| {
                regions::command_on(app, "midi.notes_mute", json!({}), [(clip.id.0, i)]);
            }),
            None => regions::clear(app),
        },
        RollTool::Brush => {
            let drag = gestures::start_brush(app, v, p);
            gestures::commit(app, v, clip, drag);
        }
        RollTool::TimeRange => regions::clear(app),
    }
}

fn select_add(app: &mut SoundApp, i: usize) {
    if let Err(at) = app.midi.selected.binary_search(&i) {
        app.midi.selected.insert(at, i);
    }
}

/// What the end of a drag does.
fn commit(app: &mut SoundApp, v: &View, clip: &Edited, drag: Drag) {
    let id = clip.id.0;
    match drag {
        Drag::Move { ticks, semitones, copy, .. } => {
            if ticks != 0 || semitones != 0 {
                regions::command(app, "midi.notes_move", json!({"ticks": ticks, "semitones": semitones, "copy": copy}));
            }
        }
        Drag::Resize { ticks, grabbed } => {
            if ticks != 0 {
                regions::command(app, "midi.notes_set", json!({"length_add": ticks}));
                let grew = app.midi.selected.contains(&grabbed);
                if let Some(n) = clip.notes.get(grabbed).filter(|_| grew) {
                    app.ui.studio.editor.run.length = Some((n.length + ticks).max(1));
                }
            }
        }
        Drag::ResizeStart { ticks, grabbed } => {
            if ticks != 0 {
                regions::command(app, "midi.notes_set", json!({"start_add": ticks}));
                if let Some(n) = clip.notes.get(grabbed) {
                    app.ui.studio.editor.run.length = Some((n.length - ticks).max(1));
                }
            }
        }
        Drag::Velocity { add } | Drag::Stems { add, .. } => {
            if add != 0 {
                regions::command(app, "midi.notes_velocity", json!({"add": add}));
                let last = app.midi.selected.first().and_then(|&i| clip.notes.get(i));
                if let Some(n) = last {
                    app.ui.studio.editor.run.velocity = Some((i64::from(n.velocity) + add).clamp(1, 127) as u8);
                }
            }
        }
        Drag::Create { pitch, start, length } => {
            let velocity = app.ui.studio.editor.run.velocity.unwrap_or(90);
            app.ui.studio.editor.run.length = Some(length);
            let params = json!({"clip": id, "pitch": pitch, "start_ticks": start, "length_ticks": length, "velocity": velocity});
            if note_command(app, "midi.note_add", params).is_some() {
                crate::midi_editor::preview_tap(app, clip.track, pitch, velocity);
            }
        }
        Drag::Band { from, to, add } => {
            let band = Rect::from_two_pos(from, to);
            regions::select_where(app, clip, v.base, add, |base, n| v.note(base, n.start, n.length, n.pitch).intersects(band));
        }
        Drag::Draw { .. } => {}
        other => gestures::commit(app, v, clip, other),
    }
}

fn cursor(app: &SoundApp, ui: &Ui, v: &View, resp: &egui::Response, clip: &Edited, tool: RollTool) {
    let resizing = matches!(app.ui.studio.editor.run.drag, Some((_, _, Drag::Resize { .. } | Drag::ResizeStart { .. })));
    let Some(p) = resp.hover_pos() else {
        if resizing {
            ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
        }
        return;
    };
    let hit = v.hit(&clip.notes, p);
    ui.ctx().set_cursor_icon(match (tool, hit) {
        (RollTool::Pointer | RollTool::Pencil, Some((_, Part::Start | Part::End))) => CursorIcon::ResizeHorizontal,
        _ if resizing => CursorIcon::ResizeHorizontal,
        (RollTool::Pointer, Some(_)) => CursorIcon::Grab,
        (RollTool::Pencil | RollTool::Brush | RollTool::Scissors | RollTool::Glue, _) => CursorIcon::Crosshair,
        (RollTool::Eraser, _) => CursorIcon::NotAllowed,
        (RollTool::Velocity, Some(_)) => CursorIcon::ResizeVertical,
        (RollTool::TimeRange, _) => CursorIcon::Text,
        (RollTool::Mute, Some(_)) => CursorIcon::PointingHand,
        _ => CursorIcon::Default,
    });
}

/// The keyboard beside the grid: a press sounds the key on the track's instrument.
fn keyboard(app: &mut SoundApp, ui: &mut Ui, v: &View, r: Rect, clip: &Edited) {
    let t = Tokens::current();
    let track = clip.track;
    let named: Vec<(u8, String)> = if app.ui.studio.editor.drum_view {
        app.engine.session().track(track).map(soundcraft_engine::cmd::key_names).unwrap_or_default()
    } else {
        Vec::new()
    };
    let name_of = |pitch: u8| named.iter().find(|n| n.0 == pitch).map_or_else(|| soundcraft_midi::note_name(pitch), |n| n.1.clone());
    let choose = |app: &mut SoundApp, pitch: u8, add: bool| regions::select_where(app, clip, v.base, add, |_, n| n.pitch == pitch);
    let p = ui.painter().with_clip_rect(r);
    p.rect_filled(r, 0.0, t.studio.white_key);
    let id = ui.scope_id().with("studio_keyboard");
    let resp = ui.interact(r, id, Sense::click_and_drag());
    let cursor = app.midi.key.unwrap_or(60);
    let name =
        crate::localized_format!("Keyboard, {key}: press a key, or use Up, Down and Enter, to hear it and select its notes", key = name_of(cursor));
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
    if resp.has_focus() {
        ui.memory_mut(|m| m.set_focus_lock_filter(id, egui::EventFilter { vertical_arrows: true, ..Default::default() }));
        let steps = ui.input(|i| i.num_presses(egui::Key::ArrowUp) as i32 - i.num_presses(egui::Key::ArrowDown) as i32);
        if steps != 0 {
            app.midi.key = Some(v.rows.pitch(v.rows.row(cursor).saturating_add_signed(-(steps as isize))));
        }
        if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            crate::midi_editor::preview_tap(app, track, cursor, 100);
            let add = ui.input(|i| i.modifiers.shift);
            choose(app, cursor, add);
        }
    }
    let under = resp.interact_pointer_pos().filter(|_| resp.is_pointer_button_down_on()).map(|q| v.pitch(q.y));
    let was = app.ui.studio.editor.run.sounding;
    match under {
        Some(pitch) if was == Some(pitch) => crate::midi_editor::preview_keep(app, track, pitch),
        Some(pitch) => {
            app.ui.studio.editor.run.sounding = Some(pitch);
            app.midi.key = Some(pitch);
            crate::midi_editor::preview_press(app, track, pitch, 100);
            // Sliding over the keys only sounds them: the first one chooses.
            if was.is_none() {
                let add = ui.input(|i| i.modifiers.shift);
                choose(app, pitch, add);
            }
        }
        None => {
            if resp.drag_stopped() || resp.clicked() {
                app.ui.studio.editor.run.sounding = None;
            }
        }
    }
    let lit = app.midi.audition.sounding(track);
    if app.ui.studio.editor.drum_view {
        p.rect_filled(r, 0.0, t.studio.menu_row);
        for pitch in v.pitches() {
            let row = Rect::from_min_max(pos2(r.min.x, v.y(pitch)), pos2(r.max.x - 1.0, v.y(pitch) + v.row));
            let on = lit == Some(pitch);
            if on {
                p.rect_filled(row, 0.0, t.accent);
            }
            p.hline(r.x_range(), row.max.y - 0.5, Stroke::new(1.0, t.border));
            let ink = if on { t.ink_on(t.accent) } else { t.text };
            let font = crate::theme::regular((v.row - 2.0).clamp(7.0, 11.0));
            p.text(pos2(r.min.x + 6.0, row.center().y), Align2::LEFT_CENTER, name_of(pitch), font, ink);
        }
        ui.painter().vline(r.max.x - 0.5, r.y_range(), Stroke::new(1.0, t.border));
        show_focus(ui.painter(), r, &resp);
        return;
    }
    for pitch in v.pitches() {
        let y = v.y(pitch);
        let row = Rect::from_min_max(pos2(r.min.x, y), pos2(r.max.x - 1.0, y + v.row));
        if is_black(i32::from(pitch)) {
            let key = row.with_max_x(r.min.x + r.width() * 0.62);
            p.hline(r.x_range(), y + v.row * 0.5, Stroke::new(1.0, t.border));
            p.rect_filled(key, 2.0, if lit == Some(pitch) { t.accent } else { t.studio.black_key });
        } else {
            if lit == Some(pitch) {
                p.rect_filled(row, 0.0, t.accent);
            }
            // The white keys meet where two rows of them touch.
            if matches!(pitch % 12, 4 | 11) {
                p.hline(r.x_range(), y, Stroke::new(1.0, t.border));
            }
            if pitch % 12 == 0 && v.row >= 8.0 {
                let ink = if lit == Some(pitch) { t.ink_on(t.accent) } else { t.ink_on(t.studio.white_key) };
                let at = pos2(r.max.x - 4.0, y + v.row * 0.5);
                p.text(at, Align2::RIGHT_CENTER, soundcraft_midi::note_name(pitch), crate::theme::regular((v.row - 1.0).min(10.0)), ink);
            }
        }
    }
    ui.painter().vline(r.max.x - 0.5, r.y_range(), Stroke::new(1.0, t.border));
    show_focus(ui.painter(), r, &resp);
}

/// Bar numbers, the cycle strip over them and the region headers under them.
fn ruler_row(app: &mut SoundApp, ui: &mut Ui, s: &Session, v: &View, others: &[Other], main: ClipId, r: Rect) {
    let t = Tokens::current();
    let p = ui.painter().with_clip_rect(r);
    let (strip, rest) = r.split_top_bottom_at_y(r.min.y + CYCLE_H);
    let (bars, headers) = rest.split_top_bottom_at_y(rest.min.y + BARS_H);
    p.rect_filled(r, 0.0, t.ruler_bg);
    p.rect_filled(strip, 0.0, t.studio.cycle_strip);
    let sample = |tick: i64| s.tempo.tick_to_samples(tick.max(0), s.sample_rate);
    let ticks = |at: i64| s.tempo.samples_to_ticks(at, s.sample_rate);

    if let Some(range) = crate::studio::cycle::range(s) {
        let on = crate::studio::cycle::active(s).is_some();
        let lit = Rect::from_min_max(pos2(v.x(ticks(range.start)), strip.min.y), pos2(v.x(ticks(range.end)), strip.max.y));
        p.rect_filled(lit, 2.0, if on { t.studio.cycle_on } else { t.studio.cycle_off });
    }
    let resp = ui.interact(strip, ui.scope_id().with("studio_roll_cycle"), Sense::click_and_drag());
    let on = crate::studio::cycle::active(s).is_some();
    let name = crate::localization::text("Cycle: click to turn on or off, drag to set the range");
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, name));
    show_focus(ui.painter(), strip, &resp);
    let grid_tick = |app: &SoundApp, x: f32| {
        let tick = v.tick(x);
        let by = snap_step(app.ui.studio.editor.snap, &s.tempo, tick, v.px);
        snap_to(&s.tempo, tick, by, false).max(0)
    };
    if resp.drag_stopped()
        && let (Some(from), Some(to)) = (ui.input(|i| i.pointer.press_origin()), resp.interact_pointer_pos())
    {
        let (a, b) = (grid_tick(app, from.x), grid_tick(app, to.x));
        if a != b {
            let _ = app.run("studio.cycle", json!({"start": sample(a.min(b)), "end": sample(a.max(b)), "on": true}));
        }
    } else if resp.clicked() {
        let _ = app.run("studio.cycle", json!({}));
    }

    // Bar numbers.
    let resp = ui.interact(bars, ui.scope_id().with("studio_roll_ruler"), Sense::click_and_drag());
    let name = crate::localization::text("Piano roll ruler: click to move the playhead");
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    if (resp.is_pointer_button_down_on() || resp.dragged())
        && let Some(q) = resp.interact_pointer_pos()
    {
        let at = sample(grid_tick(app, q.x));
        if at != app.position() {
            let _ = app.run("studio.locate", json!({"at": at}));
        }
    }
    let first = s.tempo.bar_beat_at_tick(v.left.max(0.0) as i64).bar;
    let last = v.tick(r.max.x);
    let bar_px = s.tempo.meter_at_tick(0).ticks_per_bar() as f32 * v.px;
    let every = [1_i64, 2, 4, 8, 16, 32].into_iter().find(|n| bar_px * *n as f32 >= 40.0).unwrap_or(64);
    let mut bar = first - (first - 1).rem_euclid(every);
    for _ in 0..1000 {
        let start = s.tempo.bar_start_tick(bar);
        if start > last {
            break;
        }
        let x = v.x(start);
        p.vline(x, bars.y_range(), Stroke::new(1.0, t.ruler_tick));
        p.text(pos2(x + 4.0, bars.center().y), Align2::LEFT_CENTER, bar.to_string(), crate::theme::regular(10.5), t.ruler_text);
        let beat = s.tempo.meter_at_tick(start.max(0)).ticks_per_beat();
        if beat as f32 * v.px >= 14.0 && every == 1 {
            for k in 1..s.tempo.meter_at_tick(start.max(0)).ticks_per_bar() / beat {
                p.vline(v.x(start + k * beat), bars.max.y - 5.0..=bars.max.y, Stroke::new(1.0, t.ruler_tick));
            }
        }
        bar += every;
    }

    // The regions whose notes are shown.
    let selected = s.edit.selected_clips.clone();
    let shown = others.iter().map(|o| (o.base, o.id)).chain(std::iter::once((v.base, main)));
    for (start, c) in shown.filter_map(|(start, id)| s.find_clip(id).map(|(_, c)| (start, c))) {
        let end = ticks(c.end());
        let block = Rect::from_min_max(pos2(v.x(start), headers.min.y + 1.0), pos2(v.x(end), headers.max.y - 1.0));
        if !block.intersects(headers) {
            continue;
        }
        let here = c.id == main;
        let color = regions::colour_of(s, c.id);
        let (_, name_fill, _) = crate::studio::regions::colours(color, here);
        p.rect_filled(block, 3.0, name_fill);
        if here {
            p.rect_stroke(block, 3.0, Stroke::new(1.0, t.studio.region_edge_on), StrokeKind::Inside);
        }
        p.with_clip_rect(block.intersect(headers)).text(
            pos2(block.min.x.max(headers.min.x) + 5.0, block.center().y),
            Align2::LEFT_CENTER,
            &c.name,
            crate::theme::bold(9.5),
            t.ink_on(name_fill),
        );
        let hit = block.intersect(headers);
        let resp = ui.interact(hit, ui.scope_id().with(("studio_roll_region", c.id.0)), Sense::click());
        let name = crate::localized_format!("Edit the notes of region {name}", name = c.name);
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, here, &name));
        show_focus(ui.painter(), hit, &resp);
        if resp.clicked() && !here {
            let ids: Vec<u64> = std::iter::once(c.id).chain(selected.iter().copied().filter(|x| *x != c.id)).map(|x| x.0).collect();
            let _ = app.run("edit.select", json!({"clips": ids}));
        }
    }
}
