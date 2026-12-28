//! The rows of the sequencer: their headers, their cells, the sub-rows of an opened row, and what the pointer and the
//! keyboard do to them.

use super::glyphs::{self, Glyph};
use super::toolbar::{mode_label, param_label, pitch_name};
use super::{Action, Cursor, Drag, Editor, View, focused_key};
use crate::SoundApp;
use crate::localization::text;
use crate::studio::controls;
use crate::widgets::{focus_ring, shade, show_focus};
use egui::{Align2, Color32, Id, Key, Modifiers, Rect, Response, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use serde_json::{Map, Value, json};
use soundcraft_engine::pattern::lanes::{Lane, has_param};
use soundcraft_engine::pattern::{Mode, Param, Rate, Row, Step, Target, clip_ticks};
use soundcraft_model::{AutoParam, ClipId, Track, TrackId, TrackPlugins};

const GAP: f32 = 2.0;
const BEAT_GAP: f32 = 6.0;
const MIN_CELL: f32 = 18.0;
const MAX_CELL: f32 = 60.0;
const HEADER_W: f32 = 318.0;
const RULER_H: f32 = 16.0;
const OVERVIEW_H: f32 = 18.0;
const LANE_H: f32 = 22.0;
/// Colours a row can be given.
const SWATCHES: usize = 16;

/// Which steps the grid shows and where each one stands.
struct Columns {
    left: f32,
    cell: f32,
    first: u16,
    count: u16,
    total: u16,
    per_beat: u16,
}

impl Columns {
    fn of(area: Rect, total: u16, rate: Rate, first: u16) -> Self {
        let per_beat = match (960 / rate.ticks()) as u16 {
            0 | 1 => 4,
            n => n,
        };
        let room = (area.width() - HEADER_W - 10.0).max(60.0);
        let width_of = |n: u16, cell: f32| f32::from(n) * (cell + GAP) + f32::from((n.saturating_sub(1)) / per_beat) * BEAT_GAP;
        let fit = (room - width_of(total, 0.0)) / f32::from(total.max(1));
        let (cell, count) = if fit >= MIN_CELL {
            (fit.min(MAX_CELL).floor(), total)
        } else {
            let mut n = ((room / (MIN_CELL + GAP + BEAT_GAP / f32::from(per_beat))) as u16).clamp(1, total);
            while n > 1 && width_of(n, MIN_CELL) > room {
                n -= 1;
            }
            (MIN_CELL, n)
        };
        let first = first.min(total - count);
        Self { left: area.min.x + HEADER_W, cell, first, count, total, per_beat }
    }

    fn x(&self, step: u16) -> f32 {
        let i = step - self.first;
        let beats = (self.first % self.per_beat + i) / self.per_beat;
        self.left + f32::from(i) * (self.cell + GAP) + f32::from(beats) * BEAT_GAP
    }

    /// Whether `step` lies in an odd beat, which is shaded apart from its neighbours.
    fn odd_beat(&self, step: u16) -> bool {
        (step / self.per_beat) % 2 == 1
    }
}

/// One cell drawn this frame.
struct Cell {
    rect: Rect,
    at: Cursor,
    param: Param,
    down: bool,
    clicked: bool,
    step: Step,
}

pub(super) fn show(app: &mut SoundApp, ui: &mut Ui, ed: &Editor<'_>, view: &mut View, out: &mut Vec<Action>) {
    let area = ui.available_rect_before_wrap();
    let p = &ed.data.pattern;
    if p.rows.iter().all(|r| r.id != view.cursor.row) {
        view.cursor = Cursor { row: p.rows.first().map_or(0, |r| r.id), ..Cursor::default() };
    }
    let total = p.rows.iter().map(|r| p.row_length(r)).max().unwrap_or(p.length).max(1);
    let playing = playing_tick(app, ed);
    if view.follow
        && let Some(tick) = playing
    {
        let at = (tick / p.rate.ticks()).rem_euclid(i64::from(total)) as u16;
        let shown = Columns::of(area, total, p.rate, view.first).count.max(1);
        view.first = at / shown * shown;
    }
    let cols = Columns::of(area, total, p.rate, view.first);
    view.first = cols.first;
    if cols.count < cols.total {
        overview(ui, ed, view, &cols);
    }
    ruler(ui, ed, &cols);
    let session = app.engine.session_arc();
    let track = session.find_clip(ClipId(ed.clip)).and_then(|(t, _)| session.track(t));
    let mut cells = Vec::new();
    let mut lanes = Vec::new();
    egui::ScrollArea::vertical().id_salt("rows").auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = if view.compact { 1.0 } else { 3.0 };
        for row in &p.rows {
            let now = playing.and_then(|tick| p.step_at(row, tick.div_euclid(p.row_rate(row).ticks())));
            let mut paint = RowPaint { ed, cols: &cols, row, now, cells: &mut cells, track };
            paint.row(app, ui, view, out);
            lanes.push((row.id, None));
            if view.open.contains(&row.id) {
                let mode = view.mode;
                for param in Param::ALL.into_iter().filter(|x| *x != Param::On && *x != mode) {
                    paint.lane(ui, view, param);
                    lanes.push((row.id, Some(param)));
                }
            }
        }
        if p.rows.is_empty() {
            ui.label(egui::RichText::new(text("This pattern has no rows. Use Add Row.")).color(ed.t.text_dim));
        }
        gestures(app, ui, ed, view, &cells, out);
    });
    keys(app, ui, ed, view, &lanes, &cells, out);
    let focused = cells.iter().find(|c| c.at == view.cursor).map(|c| cell_id(c.at));
    ui.ctx().data_mut(|d| d.insert_temp(focused_key(), focused));
}

/// Where playback is in the pattern's time, when it is inside this region.
fn playing_tick(app: &SoundApp, ed: &Editor<'_>) -> Option<i64> {
    if !app.is_playing() {
        return None;
    }
    let s = app.engine.session();
    let (_, clip) = s.find_clip(ClipId(ed.clip))?;
    let (start, span) = clip_ticks(s, clip);
    let at = s.tempo.samples_to_ticks(app.position(), s.sample_rate) - start;
    (0..span).contains(&at).then_some(at + ed.data.offset)
}

/// The whole pattern in small, with the part the grid shows; a drag or the arrow keys move that part.
fn overview(ui: &mut Ui, ed: &Editor<'_>, view: &mut View, cols: &Columns) {
    let t = ed.t;
    let (full, _) = ui.allocate_exact_size(vec2(ui.available_width(), OVERVIEW_H), Sense::hover());
    let bar = Rect::from_min_max(pos2(cols.left, full.min.y + 3.0), pos2(full.max.x - 10.0, full.max.y - 1.0));
    let resp = ui.interact(bar, ui.scope_id().with("overview"), Sense::click_and_drag());
    let label = text("Overview: the part of the pattern shown");
    resp.widget_info(|| egui::WidgetInfo::slider(true, f64::from(cols.first + 1), label));
    let p = ui.painter();
    p.rect_filled(bar, 3.0, t.slot_bg);
    let w = bar.width() / f32::from(cols.total);
    for i in 0..cols.total {
        let rows = &ed.data.pattern.rows;
        if let Some(r) = rows.iter().find(|r| i < ed.data.pattern.row_length(r) && r.step(i).on) {
            let cell = Rect::from_min_size(pos2(bar.min.x + f32::from(i) * w, bar.min.y + 4.0), vec2((w - 1.0).max(1.0), bar.height() - 8.0));
            p.rect_filled(cell, 0.0, colour(r.color));
        }
    }
    let shown = Rect::from_min_size(pos2(bar.min.x + f32::from(cols.first) * w, bar.min.y), vec2(f32::from(cols.count) * w, bar.height()));
    p.rect_filled(shown, 3.0, t.accent.gamma_multiply(0.18));
    p.rect_stroke(shown, 3.0, Stroke::new(1.5, t.accent), StrokeKind::Inside);
    show_focus(p, bar, &resp);
    if let Some(at) = resp.interact_pointer_pos() {
        let step = ((at.x - bar.min.x) / w - f32::from(cols.count) / 2.0).max(0.0) as u16;
        view.first = step.min(cols.total - cols.count);
    }
    if resp.has_focus() {
        ui.memory_mut(|m| m.set_focus_lock_filter(resp.id, egui::EventFilter { horizontal_arrows: true, ..Default::default() }));
        let by = ui.input(|i| i.num_presses(Key::ArrowRight) as i32 - i.num_presses(Key::ArrowLeft) as i32) * i32::from(cols.per_beat);
        view.first = (i32::from(cols.first) + by).clamp(0, i32::from(cols.total - cols.count)) as u16;
    }
}

/// The step numbers: each beat's first one, or every one when there is room.
fn ruler(ui: &mut Ui, ed: &Editor<'_>, cols: &Columns) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), RULER_H), Sense::hover());
    for step in cols.first..cols.first + cols.count {
        let beat = step.is_multiple_of(cols.per_beat);
        if !beat && cols.cell < 24.0 {
            continue;
        }
        let at = pos2(cols.x(step) + cols.cell / 2.0, r.center().y);
        let font = if beat { crate::theme::bold(10.0) } else { crate::theme::regular(10.0) };
        ui.painter().text(at, Align2::CENTER_CENTER, step + 1, font, if beat { ed.t.text } else { ed.t.text_dim });
    }
}

fn colour(c: [u8; 3]) -> Color32 {
    Color32::from_rgb(c[0], c[1], c[2])
}

fn cell_id(at: Cursor) -> Id {
    Id::unique("step_sequencer_cell").with((at.row, at.step, at.lane.map(Param::id)))
}

fn icon_button(ui: &mut Ui, r: Rect, id: Id, glyph: Glyph, name: &str, ink: Color32, hover: Color32) -> Response {
    let resp = ui.interact(r, id, Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    if resp.hovered() {
        ui.painter().rect_filled(r, 3.0, hover);
    }
    glyphs::draw(ui.painter(), r, glyph, ink);
    show_focus(ui.painter(), r, &resp);
    resp.on_hover_text(name)
}

/// How one cell is to be drawn.
struct Look {
    rect: Rect,
    index: u16,
    step: Step,
    param: Param,
    hovered: bool,
    values: bool,
}

struct RowPaint<'a, 'b> {
    ed: &'a Editor<'b>,
    cols: &'a Columns,
    row: &'a Row,
    now: Option<u16>,
    cells: &'a mut Vec<Cell>,
    /// The track the region is on.
    track: Option<&'a Track>,
}

impl RowPaint<'_, '_> {
    fn action(&self, id: &'static str, extra: Value) -> Action {
        let mut p = Map::new();
        p.insert("clip".into(), json!(self.ed.clip));
        p.insert("row".into(), json!(self.row.id));
        if let Value::Object(extra) = extra {
            p.extend(extra);
        }
        Action::new(id, Value::Object(p))
    }

    fn set(&self, key: &str, value: Value) -> Action {
        self.action("pattern.row_set", json!({key: value}))
    }

    /// The row's height and its header, then its cells in the edit mode.
    fn row(&mut self, app: &mut SoundApp, ui: &mut Ui, view: &mut View, out: &mut Vec<Action>) {
        let h = if view.compact { 22.0 } else { 30.0 };
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
        if view.cursor.row == self.row.id {
            ui.painter().rect_filled(r.with_max_x(self.cols.left - 4.0), 3.0, self.ed.t.playlist_alt);
        }
        self.header(app, ui, r, view, out);
        let length = self.ed.data.pattern.row_length(self.row);
        for step in (self.cols.first..self.cols.first + self.cols.count).filter(|s| *s < length) {
            let rect = Rect::from_min_size(pos2(self.cols.x(step), r.min.y + 1.0), vec2(self.cols.cell, h - 2.0));
            self.cell(ui, view, rect, Cursor { row: self.row.id, step, lane: None }, view.mode);
        }
    }

    /// An opened row's sub-row for one more value.
    fn lane(&mut self, ui: &mut Ui, view: &mut View, param: Param) {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), LANE_H), Sense::hover());
        let name = text(param_label(param));
        let at = pos2(self.cols.left - 14.0, r.center().y);
        ui.painter().text(at, Align2::RIGHT_CENTER, name, crate::theme::regular(11.0), self.ed.t.text_dim);
        let length = self.ed.data.pattern.row_length(self.row);
        for step in (self.cols.first..self.cols.first + self.cols.count).filter(|s| *s < length) {
            let rect = Rect::from_min_size(pos2(self.cols.x(step), r.min.y + 1.0), vec2(self.cols.cell, LANE_H - 2.0));
            self.cell(ui, view, rect, Cursor { row: self.row.id, step, lane: Some(param) }, param);
        }
    }

    fn cell(&mut self, ui: &mut Ui, view: &mut View, rect: Rect, at: Cursor, param: Param) {
        let step = self.row.step(at.step);
        let id = cell_id(at);
        // One tab stop: only the cursor's cell takes the keyboard, the others still take the pointer.
        let sense = if at == view.cursor { Sense::click_and_drag() } else { Sense::CLICK | Sense::DRAG };
        let resp = ui.interact(rect, id, sense);
        if at == view.cursor && view.want_focus {
            resp.request_focus();
            resp.scroll_to_me(None);
            view.want_focus = false;
        }
        let row_name = &self.row.name;
        resp.widget_info(|| {
            let what = text(param_label(param));
            let label = if param == Param::On {
                crate::localized_format!("{row}, step {step}", row = row_name, step = at.step + 1)
            } else {
                crate::localized_format!("{row}, step {step}, {value}", row = row_name, step = at.step + 1, value = what)
            };
            let selected = if param.is_switch() { step.get(param) != 0 } else { step.on };
            let mut info = egui::WidgetInfo::selected(egui::Role::Cell, true, selected, label);
            if let Some(lane) = self.row.lane.as_ref().filter(|_| matches!(param, Param::On | Param::Velocity)) {
                info.current_text_value = Some(lane_text(self.track, lane, lane.value(step.velocity)));
            } else if !param.is_switch() {
                info.value = Some(f64::from(step.get(param)));
            }
            info
        });
        self.paint(ui, Look { rect, index: at.step, step, param, hovered: resp.hovered(), values: view.values });
        if resp.has_focus() {
            focus_ring(ui.painter(), rect);
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(id, egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() })
            });
        }
        let down = resp.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_down());
        let clicked = resp.clicked();
        if down || clicked {
            resp.request_focus();
        }
        self.cells.push(Cell { rect, at, param, down, clicked, step });
    }

    fn paint(&self, ui: &Ui, look: Look) {
        let Look { rect: r, index, step: s, param, hovered, values } = look;
        let t = self.ed.t;
        let p = ui.painter();
        let ground = shade(t.slot_bg, if self.cols.odd_beat(index) { 0.02 } else { 0.09 });
        let ground = if hovered { shade(ground, 0.08) } else { ground };
        let rowc = colour(self.row.color);
        let lit = t.slot_bg.lerp_to_gamma(rowc, 0.45 + 0.55 * f32::from(s.velocity) / 127.0);
        p.rect_filled(r, 3.0, ground);
        match param {
            // The height is what a value row's step is about.
            Param::On if s.on && !matches!(self.row.target, Target::Note { .. }) => {
                value_bar(p, r, s, Param::Velocity, lit);
                marks(p, r, s, t.text);
            }
            Param::On => {
                if s.on {
                    p.rect_filled(r.shrink(1.0), 3.0, lit);
                    marks(p, r, s, t.ink_on(lit));
                }
            }
            Param::Tie | Param::Skip => {
                if s.on {
                    p.rect_filled(r.shrink(1.0), 3.0, lit.gamma_multiply(0.3));
                }
                if s.get(param) != 0 {
                    p.rect_filled(Rect::from_center_size(r.center(), vec2(r.width() - 6.0, 6.0)), 2.0, rowc);
                }
            }
            // An unlit step shows a bar only for a value someone set on it.
            _ if s.on => value_bar(p, r, s, param, lit),
            _ if s.get(param) != Step::default().get(param) => value_bar(p, r, s, param, t.text_dim.gamma_multiply(0.5)),
            _ => {}
        }
        let shows_value = !param.is_switch() && values && r.width() >= 22.0 && (s.on || s.get(param) != Step::default().get(param));
        if shows_value {
            let v = s.get(param);
            let signed = param.range().0 < 0 && v > 0;
            let label = match self.row.lane.as_ref().filter(|_| param == Param::Velocity) {
                Some(lane) => short(lane.value(s.velocity)),
                None if signed => format!("+{v}"),
                None => v.to_string(),
            };
            p.text(r.center(), Align2::CENTER_CENTER, label, crate::theme::bold(10.0), t.text);
        }
        if s.skip && param != Param::Skip {
            p.rect_filled(r, 3.0, t.playlist_bg.gamma_multiply(0.55));
            p.line_segment([r.left_bottom() + vec2(3.0, -3.0), r.right_top() + vec2(-3.0, 3.0)], Stroke::new(1.5, t.text_dim));
        }
        if self.now == Some(index) {
            p.rect_filled(r, 3.0, t.studio.playhead.gamma_multiply(0.22));
            p.rect_stroke(r, 3.0, Stroke::new(2.0, t.studio.playhead), StrokeKind::Inside);
        }
    }

    fn header(&mut self, app: &mut SoundApp, ui: &mut Ui, r: Rect, view: &mut View, out: &mut Vec<Action>) {
        let t = self.ed.t;
        let row = self.row;
        let id = Id::unique("step_sequencer_row").with(row.id);
        let y = r.center().y;
        let mut x = r.min.x + 4.0;
        let mut next = |w: f32| {
            let out = Rect::from_min_size(pos2(x, y - 10.0), vec2(w, 20.0));
            x += w + 1.0;
            out
        };
        let open = view.open.contains(&row.id);
        let name = crate::localized_format!("Sub-rows of {row}", row = row.name);
        if icon_button(ui, next(16.0), id.with("open"), Glyph::Open(open), &name, t.text_dim, t.button_hi).clicked() {
            if !view.open.remove(&row.id) {
                view.open.insert(row.id);
            } else if view.cursor.row == row.id {
                view.cursor.lane = None;
            }
        }
        let at = next(20.0);
        let audition = ui.interact(at, id.with("audition"), Sense::click());
        let name = crate::localized_format!("Audition {row}", row = row.name);
        audition.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
        glyphs::target(ui.painter(), at, row.target, colour(row.color), t.panel_bg);
        show_focus(ui.painter(), at, &audition);
        if audition.on_hover_text(&name).clicked() {
            view.cursor.row = row.id;
            sound(app, self.ed, row, &Step::default());
        }
        next(1.0);
        self.name_menu(ui, next(96.0), id, view, out);
        let mute = crate::localized_format!("Mute {row}", row = row.name);
        if controls::letter(ui, next(18.0), "M", row.mute, false, t.mute, &mute).clicked() {
            out.push(self.set("mute", json!(!row.mute)));
        }
        let solo = crate::localized_format!("Solo {row}", row = row.name);
        if controls::letter(ui, next(18.0), "S", row.solo, false, t.solo, &solo).clicked() {
            out.push(self.set("solo", json!(!row.solo)));
        }
        next(1.0);
        self.mode_menu(ui, next(20.0), id, out);
        let button = |ui: &mut Ui, r: Rect, key: &str, glyph: Glyph, name: String| {
            icon_button(ui, r, id.with(key), glyph, &name, t.text_dim, t.button_hi).clicked()
        };
        if button(ui, next(17.0), "left", Glyph::RotateLeft, crate::localized_format!("Rotate {row} left", row = row.name)) {
            out.push(self.action("pattern.rotate_row", json!({"by": -1})));
        }
        if button(ui, next(17.0), "right", Glyph::RotateRight, crate::localized_format!("Rotate {row} right", row = row.name)) {
            out.push(self.action("pattern.rotate_row", json!({"by": 1})));
        }
        // In On/Off the minus and plus move the row's note; in a value mode, every lit step's value.
        let what = if view.mode == Param::On { text("Note") } else { text(param_label(view.mode)) };
        if button(ui, next(17.0), "less", Glyph::Minus, crate::localized_format!("Decrease {value} of {row}", value = what, row = row.name)) {
            self.nudge(view.mode, -1, out);
        }
        if button(ui, next(17.0), "more", Glyph::Plus, crate::localized_format!("Increase {value} of {row}", value = what, row = row.name)) {
            self.nudge(view.mode, 1, out);
        }
        if button(ui, next(18.0), "dice", Glyph::Dice, crate::localized_format!("Randomize {row}", row = row.name)) {
            out.push(self.action("pattern.randomize_row", json!({"param": view.mode.id()})));
        }
        if button(ui, next(17.0), "clear", Glyph::Clear, crate::localized_format!("Clear {row}", row = row.name)) {
            out.push(self.action("pattern.clear_row", json!({})));
        }
    }

    fn nudge(&self, mode: Param, by: i32, out: &mut Vec<Action>) {
        if mode.is_switch() {
            if let Target::Note { pitch } = self.row.target {
                let pitch = (i32::from(pitch) + by).clamp(0, 127) as u8;
                out.push(self.set("pitch", json!(pitch)));
                let renamed = soundcraft_engine::pattern::target_name(self.row.target);
                if self.row.name == renamed {
                    out.push(self.set("name", json!(soundcraft_midi::note_name(pitch))));
                }
            }
            return;
        }
        let size = match mode {
            Param::Velocity | Param::Chance => 8,
            Param::Gate => 10,
            Param::StartOffset => 5,
            _ => 1,
        };
        let (lo, hi) = mode.range();
        let steps: Vec<Value> = self
            .row
            .steps
            .iter()
            .filter(|(_, s)| s.on)
            .map(|(i, s)| json!({"row": self.row.id, "step": i, mode.id(): (s.get(mode) + by * size).clamp(lo, hi)}))
            .collect();
        out.push(Action::new("pattern.set_steps", json!({"clip": self.ed.clip, "steps": steps})));
    }

    fn mode_menu(&self, ui: &mut Ui, r: Rect, id: Id, out: &mut Vec<Action>) {
        let t = self.ed.t;
        let shown = self.ed.data.pattern.row_mode(self.row);
        let name = crate::localized_format!("Playback of {row}: {mode}", row = self.row.name, mode = text(mode_label(shown)));
        let ink = if self.row.mode.is_some() { t.accent } else { t.text_dim };
        let resp = icon_button(ui, r, id.with("mode"), Glyph::Mode(Some(shown)), &name, ink, t.button_hi);
        egui::Popup::menu(&resp).show(|ui| {
            if ui.selectable_label(self.row.mode.is_none(), text("Pattern's Own")).clicked() {
                out.push(self.set("mode", Value::Null));
            }
            for m in Mode::ALL {
                if ui.selectable_label(self.row.mode == Some(m), text(mode_label(m))).clicked() {
                    out.push(self.set("mode", json!(m.id())));
                }
            }
        });
    }

    fn name_menu(&self, ui: &mut Ui, r: Rect, id: Id, view: &mut View, out: &mut Vec<Action>) {
        let t = self.ed.t;
        let resp = ui.interact(r, id.with("name"), Sense::click());
        let mut name = crate::localized_format!("Row {row}", row = self.row.name);
        if let Some(why) = self.silent() {
            name = format!("{name}. {why}");
        }
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
        let p = ui.painter();
        p.rect(r, 4.0, if resp.hovered() { t.button_hi } else { t.button }, Stroke::new(1.0, t.button_border), StrokeKind::Inside);
        let inner = r.shrink2(vec2(6.0, 0.0));
        p.with_clip_rect(inner.with_max_x(inner.max.x - 10.0)).text(
            inner.left_center(),
            Align2::LEFT_CENTER,
            &self.row.name,
            crate::theme::regular(12.0),
            t.text,
        );
        if let Some(why) = self.silent() {
            p.hline(inner.min.x..=inner.max.x - 10.0, r.center().y, Stroke::new(1.0, t.text));
            resp.clone().on_hover_text(why);
        }
        crate::edit_window::arrow(p, pos2(r.max.x - 9.0, r.center().y), true, t.text_dim);
        show_focus(p, r, &resp);
        if resp.clicked() {
            view.cursor.row = self.row.id;
        }
        egui::Popup::menu(&resp).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| self.name_items(ui, out));
    }

    fn name_items(&self, ui: &mut Ui, out: &mut Vec<Action>) {
        let row = self.row;
        let key = Id::unique("step_sequencer_name").with((self.ed.clip, row.id));
        let mut name = ui.data_mut(|d| d.get_temp::<String>(key)).unwrap_or_else(|| row.name.clone());
        let label = text("Row name");
        let edit = ui.add(egui::TextEdit::singleline(&mut name).desired_width(150.0));
        edit.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, label));
        if edit.lost_focus() && name != row.name && !name.is_empty() {
            out.push(self.set("name", json!(name)));
        }
        let editing = edit.has_focus();
        ui.data_mut(|d| {
            if editing {
                d.insert_temp(key, name);
            } else {
                d.remove::<String>(key);
            }
        });
        self.target_items(ui, out);
        ui.menu_button(text("Fill"), |ui| super::toolbar::fill_items(ui, self.ed, Some(row.id), 0, out));
        self.timing_items(ui, out);
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            ui.set_max_width(170.0);
            for (i, c) in soundcraft_model::TRACK_COLORS.iter().take(SWATCHES).enumerate() {
                let (r, resp) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::click());
                let name = crate::localized_format!("Colour {number}", number = i + 1);
                resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, row.color == *c, &name));
                ui.painter().rect_filled(r, 3.0, colour(*c));
                if row.color == *c {
                    ui.painter().rect_stroke(r, 3.0, Stroke::new(2.0, self.ed.t.text), StrokeKind::Inside);
                }
                show_focus(ui.painter(), r, &resp);
                if resp.clicked() {
                    out.push(self.set("color", json!(c)));
                }
            }
        });
        ui.separator();
        let at = self.ed.data.pattern.rows.iter().position(|r| r.id == row.id).unwrap_or(0);
        ui.horizontal(|ui| {
            if ui.add_enabled(at > 0, egui::Button::new(text("Move Up"))).clicked() {
                out.push(self.action("pattern.row_move", json!({"to": at - 1})));
            }
            if ui.add_enabled(at + 1 < self.ed.data.pattern.rows.len(), egui::Button::new(text("Move Down"))).clicked() {
                out.push(self.action("pattern.row_move", json!({"to": at + 1})));
            }
        });
        if ui.button(text("Remove Row")).clicked() {
            out.push(self.action("pattern.row_remove", json!({})));
            ui.close();
        }
    }

    fn number(&self, ui: &mut Ui, label: &str, value: i32, range: std::ops::RangeInclusive<i32>, key: &str, out: &mut Vec<Action>) {
        ui.horizontal(|ui| {
            ui.label(label);
            let mut v = value;
            let r = ui.add(egui::DragValue::new(&mut v).range(range).speed(0.15));
            r.widget_info(|| egui::WidgetInfo::slider(true, f64::from(v), label));
            if r.changed() {
                out.push(self.set(key, json!(v)));
            }
        });
    }

    fn target_items(&self, ui: &mut Ui, out: &mut Vec<Action>) {
        let row = self.row;
        match row.target {
            Target::Note { pitch } => {
                ui.label(pitch_name(row.target));
                self.number(ui, text("Note number"), i32::from(pitch), 0..=127, "pitch", out);
                self.number(ui, text("Octave"), i32::from(row.octave), -4..=4, "octave", out);
                self.number(ui, text("Semitones"), i32::from(row.transpose), -48..=48, "transpose", out);
            }
            Target::Cc { number } => self.number(ui, text("Controller"), i32::from(number), 0..=127, "controller", out),
            Target::PitchBend | Target::Pressure => {}
            Target::Automation => return self.lane_items(ui, out),
        }
        self.number(ui, text("MIDI channel"), i32::from(row.channel), 0..=15, "channel", out);
    }

    /// Why an automation row is not heard, when it isn't.
    fn silent(&self) -> Option<&'static str> {
        let (lane, track) = (self.row.lane.as_ref()?, self.track?);
        if !has_param(track, &lane.auto()?) {
            return Some(text("This track has no such control, so the row writes nothing"));
        }
        if self.ed.in_cell {
            return Some(text(soundcraft_engine::cmd::pattern::IN_CELL));
        }
        let off = track.mixer.automation_mode == soundcraft_model::AutomationMode::Off;
        off.then(|| text("The track's automation is off, so the row is written but not played"))
    }

    /// The range an automation row's steps span.
    fn lane_items(&self, ui: &mut Ui, out: &mut Vec<Action>) {
        let Some(lane) = &self.row.lane else { return };
        if let Some(param) = lane.auto() {
            let name = self.track.map_or_else(|| lane.param.clone(), |t| crate::edit_window::param_label(t, &param));
            ui.label(crate::localized_format!("Writes the track's automation: {control}", control = name));
        }
        if let Some(why) = self.silent() {
            ui.label(why);
        }
        for (label, key, value) in [(text("Value at 127"), "high", lane.high), (text("Value at 0"), "low", lane.low)] {
            ui.horizontal(|ui| {
                ui.label(label);
                let mut v = value;
                let speed = (lane.high - lane.low).abs().max(0.01) / 200.0;
                let r =
                    ui.add(egui::DragValue::new(&mut v).speed(speed).max_decimals(2).custom_formatter(|v, _| lane_text(self.track, lane, v as f32)));
                r.widget_info(|| egui::WidgetInfo::slider(true, f64::from(v), label));
                if r.changed() {
                    out.push(self.set(key, json!(v)));
                }
            });
        }
    }

    fn timing_items(&self, ui: &mut Ui, out: &mut Vec<Action>) {
        let row = self.row;
        let p = &self.ed.data.pattern;
        ui.separator();
        self.number(ui, text("Row length"), i32::from(p.row_length(row)), 1..=256, "length", out);
        if row.length.is_some() && ui.button(text("Use Pattern Length")).clicked() {
            out.push(self.set("length", Value::Null));
        }
        ui.menu_button(crate::localized_format!("Row step: {rate}", rate = p.row_rate(row).id()), |ui| {
            if ui.selectable_label(row.rate.is_none(), text("Pattern's Own")).clicked() {
                out.push(self.set("rate", Value::Null));
            }
            for r in Rate::ALL {
                if ui.selectable_label(row.rate == Some(r), r.id()).clicked() {
                    out.push(self.set("rate", json!(r.id())));
                }
            }
        });
    }
}

/// A value of an automation row as its control shows it.
fn lane_text(track: Option<&Track>, lane: &Lane, v: f32) -> String {
    match lane.auto() {
        Some(AutoParam::Volume | AutoParam::SendLevel(_)) => format!("{v:.1} dB"),
        Some(AutoParam::Plugin { slot, param }) => track
            .and_then(|t| t.plugin_at(slot))
            .and_then(|i| crate::mix_window::plugin_info(&i.plugin))
            .and_then(|i| i.param(&param))
            .map_or_else(|| short(v), |p| p.format(v)),
        _ => format!("{v:.2}"),
    }
}

/// A value in the few characters a cell has room for.
fn short(v: f32) -> String {
    match v.abs() {
        a if a >= 10_000.0 => format!("{:.0}k", v / 1000.0),
        a if a >= 1000.0 => format!("{:.1}k", v / 1000.0),
        a if a >= 10.0 => format!("{v:.0}"),
        a if a >= 1.0 => format!("{v:.1}"),
        _ => format!("{v:.2}"),
    }
}

/// The small marks of a lit step in On/Off: repeats at the foot, a corner for chance below certain, a bar at the left
/// for a tie.
fn marks(p: &egui::Painter, r: Rect, s: Step, ink: Color32) {
    if s.repeat > 1 {
        let w = (r.width() - 6.0) / f32::from(s.repeat);
        for i in 0..s.repeat {
            let x = r.min.x + 3.0 + f32::from(i) * w;
            p.rect_filled(Rect::from_min_size(pos2(x, r.max.y - 6.0), vec2((w - 1.5).max(1.0), 3.0)), 0.0, ink);
        }
    }
    if s.chance < 100 {
        let c = r.right_top() + vec2(-2.0, 2.0);
        p.add(egui::Shape::convex_polygon(vec![c, c + vec2(-7.0, 0.0), c + vec2(0.0, 7.0)], ink, Stroke::NONE));
    }
    if s.tie {
        p.rect_filled(Rect::from_min_size(pos2(r.min.x - GAP - 1.0, r.center().y - 2.0), vec2(GAP + 6.0, 4.0)), 1.0, ink);
    }
}

/// A value drawn as a bar: from the foot, or from the middle for one that goes both ways.
fn value_bar(p: &egui::Painter, r: Rect, s: Step, param: Param, fill: Color32) {
    let (lo, hi) = param.range();
    let v = s.get(param);
    let inner = r.shrink(2.0);
    let frac = |v: i32| (v - lo) as f32 / (hi - lo).max(1) as f32;
    let y = |f: f32| inner.max.y - inner.height() * f;
    let base = if lo < 0 { y(frac(0)) } else { inner.max.y };
    let top = y(frac(v));
    let bar = Rect::from_x_y_ranges(inner.x_range(), top.min(base)..=top.max(base).max(top.min(base) + 2.0));
    p.rect_filled(bar, 2.0, fill.gamma_multiply(0.75));
}

/// Play a row's note for a moment.
fn sound(app: &mut SoundApp, ed: &Editor<'_>, row: &Row, step: &Step) {
    if app.is_playing() {
        return;
    }
    let Some(pitch) = ed.data.pattern.pitch_of(row, step) else { return };
    let Some(track): Option<TrackId> = app.engine.session().find_clip(ClipId(ed.clip)).map(|(t, _)| t) else { return };
    crate::midi_editor::preview_tap(app, track, pitch, step.velocity);
}

/// What a press on `cell` sets: the other state of a switch, or the value a drag starts from.
fn begin(cell: &Cell) -> (Param, i32) {
    match cell.param {
        p if p.is_switch() => (p, i32::from(cell.step.get(p) == 0)),
        p => (p, cell.step.get(p)),
    }
}

/// One entry of `pattern.set_steps`: the value, lighting the step where a value only means something lit.
fn change(at: Cursor, param: Param, value: i32) -> Value {
    let mut m = Map::new();
    m.insert("row".into(), json!(at.row));
    m.insert("step".into(), json!(at.step));
    let value = if param.is_switch() { json!(value != 0) } else { json!(value) };
    let lights = match param {
        Param::On | Param::Skip => false,
        Param::Tie => value == json!(true),
        _ => true,
    };
    m.insert(param.id().into(), value);
    if lights {
        m.insert("on".into(), json!(true));
    }
    Value::Object(m)
}

fn set_steps(ed: &Editor<'_>, steps: Vec<Value>, gesture: u64) -> Action {
    Action { id: "pattern.set_steps", params: json!({"clip": ed.clip, "steps": steps}), gesture: Some(gesture) }
}

fn audition_cell(app: &mut SoundApp, ed: &Editor<'_>, cell: &Cell) {
    if !cell.step.on
        && let Some(row) = ed.data.pattern.row(cell.at.row)
    {
        sound(app, ed, row, &cell.step);
    }
}

fn gestures(app: &mut SoundApp, ui: &Ui, ed: &Editor<'_>, view: &mut View, cells: &[Cell], out: &mut Vec<Action>) {
    let pointer = ui.input(|i| i.pointer.interact_pos());
    if view.drag.is_some() {
        match pointer {
            Some(at) if ui.input(|i| i.pointer.primary_down()) => drag(ed, view, cells, at, out),
            _ => release(ed, view, cells, out),
        }
        return;
    }
    if let Some(cell) = cells.iter().find(|c| c.down)
        && let Some(at) = pointer
    {
        press(app, ed, view, cell, at, out);
    } else if let Some(cell) = cells.iter().find(|c| c.clicked) {
        // A click that began and ended within a frame, Enter on the focused cell, or a screen reader's press.
        view.cursor = cell.at;
        toggle(app, ed, view, cell, out);
    }
}

fn press(app: &mut SoundApp, ed: &Editor<'_>, view: &mut View, cell: &Cell, at: egui::Pos2, out: &mut Vec<Action>) {
    view.cursor = cell.at;
    view.gestures += 1;
    let gesture = view.gestures + (u64::from(std::process::id()) << 32);
    let (param, value) = begin(cell);
    view.drag = Some(Drag { gesture, at: cell.at, param, origin: at, last: at, value, moved: false });
    if param.is_switch() {
        out.push(set_steps(ed, vec![change(cell.at, param, value)], gesture));
        if param == Param::On && value == 1 {
            audition_cell(app, ed, cell);
        }
    }
}

fn toggle(app: &mut SoundApp, ed: &Editor<'_>, view: &mut View, cell: &Cell, out: &mut Vec<Action>) {
    let param = if cell.param.is_switch() { cell.param } else { Param::On };
    let value = i32::from(cell.step.get(param) == 0);
    view.gestures += 1;
    out.push(set_steps(ed, vec![change(cell.at, param, value)], view.gestures + (u64::from(std::process::id()) << 32)));
    if param == Param::On && value == 1 {
        audition_cell(app, ed, cell);
    }
}

/// A switch is painted onto every cell the pointer passes; a value follows the pointer's height from where it began.
fn drag(ed: &Editor<'_>, view: &mut View, cells: &[Cell], at: egui::Pos2, out: &mut Vec<Action>) {
    let Some(mut d) = view.drag else { return };
    if d.param.is_switch() {
        let lane = d.at.lane;
        let samples = ((at - d.last).length() / 6.0).ceil().max(1.0) as usize;
        let mut hit: Vec<Cursor> = Vec::new();
        for i in 1..=samples.min(400) {
            let p = d.last.lerp(at, i as f32 / samples.min(400) as f32);
            if let Some(c) = cells.iter().find(|c| c.at.lane == lane && c.rect.expand2(vec2(GAP, 1.0)).contains(p))
                && c.step.get(d.param) != d.value
                && !hit.contains(&c.at)
            {
                hit.push(c.at);
            }
        }
        if !hit.is_empty() {
            out.push(set_steps(ed, hit.into_iter().map(|c| change(c, d.param, d.value)).collect(), d.gesture));
        }
    } else {
        let (lo, hi) = d.param.range();
        let dy = d.origin.y - at.y;
        if dy.abs() > 3.0 {
            d.moved = true;
        }
        if d.moved {
            let v = (d.value + (dy / 130.0 * (hi - lo) as f32).round() as i32).clamp(lo, hi);
            if cells.iter().any(|c| c.at == d.at && (c.step.get(d.param) != v || !c.step.on)) {
                out.push(set_steps(ed, vec![change(d.at, d.param, v)], d.gesture));
            }
        }
    }
    d.last = at;
    view.drag = Some(d);
}

fn release(ed: &Editor<'_>, view: &mut View, cells: &[Cell], out: &mut Vec<Action>) {
    let Some(d) = view.drag.take() else { return };
    // A press on a value that didn't move is a click: it turns the step on or off.
    if !d.param.is_switch()
        && !d.moved
        && let Some(c) = cells.iter().find(|c| c.at == d.at)
    {
        out.push(set_steps(ed, vec![change(d.at, Param::On, i32::from(!c.step.on))], d.gesture));
    }
}

/// The keys for the cursor's whole row: Shift+Left and Shift+Right rotate it, 1 to 9 light every so many steps from
/// the cursor on, 0 clears it.
fn row_keys(ui: &Ui, ed: &Editor<'_>, view: &View, out: &mut Vec<Action>) -> bool {
    const FILL: [Key; 9] = [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8, Key::Num9];
    let took = |m: Modifiers, k: Key| ui.input_mut(|i| i.consume_key(m, k));
    let (clip, row) = (ed.clip, view.cursor.row);
    let action = if took(Modifiers::SHIFT, Key::ArrowLeft) {
        Action::new("pattern.rotate_row", json!({"clip": clip, "row": row, "by": -1}))
    } else if took(Modifiers::SHIFT, Key::ArrowRight) {
        Action::new("pattern.rotate_row", json!({"clip": clip, "row": row, "by": 1}))
    } else if took(Modifiers::NONE, Key::Num0) {
        Action::new("pattern.clear_row", json!({"clip": clip, "row": row}))
    } else if let Some(i) = FILL.iter().position(|k| took(Modifiers::NONE, *k)) {
        Action::new("pattern.fill_row", json!({"clip": clip, "row": row, "every": i + 1, "from": view.cursor.step}))
    } else {
        return false;
    };
    out.push(action);
    true
}

/// Arrows move the cursor, Home and End along the row; plus and minus change the value shown.
fn keys(app: &mut SoundApp, ui: &Ui, ed: &Editor<'_>, view: &mut View, lanes: &[(u32, Option<Param>)], cells: &[Cell], out: &mut Vec<Action>) {
    if !ui.memory(|m| m.focused()).is_some_and(|f| f == cell_id(view.cursor)) {
        return;
    }
    let pressed = |k: Key| ui.input_mut(|i| i.consume_key(Modifiers::NONE, k));
    let p = &ed.data.pattern;
    let length = p.row(view.cursor.row).map_or(1, |r| p.row_length(r));
    let at = lanes.iter().position(|l| *l == (view.cursor.row, view.cursor.lane)).unwrap_or(0);
    if row_keys(ui, ed, view, out) {
        return;
    }
    let mut next = view.cursor;
    if pressed(Key::ArrowLeft) {
        next.step = next.step.saturating_sub(1);
    } else if pressed(Key::ArrowRight) {
        next.step = (next.step + 1).min(length - 1);
    } else if pressed(Key::Home) {
        next.step = 0;
    } else if pressed(Key::End) {
        next.step = length - 1;
    } else {
        let to = if pressed(Key::ArrowUp) {
            at.checked_sub(1)
        } else if pressed(Key::ArrowDown) {
            Some(at + 1)
        } else {
            None
        };
        if let Some((row, lane)) = to.and_then(|i| lanes.get(i)) {
            (next.row, next.lane) = (*row, *lane);
            let length = p.row(next.row).map_or(1, |r| p.row_length(r));
            next.step = next.step.min(length - 1);
        }
    }
    if next != view.cursor {
        view.cursor = next;
        view.want_focus = true;
        // Keep the cursor's step on screen.
        let shown = cells.iter().filter(|c| c.at.row == view.cursor.row && c.at.lane.is_none()).count() as u16;
        if next.step < view.first {
            view.first = next.step;
        } else if shown > 0 && next.step >= view.first + shown {
            view.first = next.step + 1 - shown;
        }
        ui.ctx().request_repaint();
        return;
    }
    let by = i32::from(pressed(Key::Plus) || pressed(Key::Equals)) - i32::from(pressed(Key::Minus));
    if by == 0 {
        return;
    }
    let Some(c) = cells.iter().find(|c| c.at == view.cursor) else { return };
    let param = if c.param.is_switch() { Param::Velocity } else { c.param };
    let size = if matches!(param, Param::Velocity | Param::Gate | Param::Chance) { 5 } else { 1 };
    let (lo, hi) = param.range();
    let v = (c.step.get(param) + by * size).clamp(lo, hi);
    out.push(if c.step.on {
        let params = json!({"clip": ed.clip, "row": c.at.row, "step": c.at.step, "param": param.id(), "value": v});
        Action::new("pattern.set_step_value", params)
    } else {
        view.gestures += 1;
        set_steps(ed, vec![change(c.at, param, v)], view.gestures + (u64::from(std::process::id()) << 32))
    });
    if let Some(row) = p.row(c.at.row) {
        sound(app, ed, row, &c.step);
    }
}
