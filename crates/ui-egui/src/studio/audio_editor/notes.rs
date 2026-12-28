//! Tune: the notes of one voice as bars over a keyboard. A bar goes up and down for its pitch and sideways for its time,
//! its ends stretch it, and the spots around it change the rest. Drags show what they will do and run one command on
//! release, because each change renders the region anew.

use super::{Shown, hint, item, state};
use crate::SoundApp;
use crate::studio::warp::run;
use crate::theme::Tokens;
use egui::{Align2, Color32, CursorIcon, Key, Modifiers, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui, pos2, vec2};
use serde_json::{Value, json};
use soundcraft_dsp::tune::Note;
use soundcraft_engine::tune::Tuned;
use soundcraft_model::{Clip, ClipId, Track};
use soundcraft_time::Samples;
use std::sync::{Arc, OnceLock};

pub(super) const KEYS_W: f32 = 56.0;
const ROWS: std::ops::RangeInclusive<f32> = 6.0..=40.0;

/// Where the keyboard is scrolled to, and which notes are selected: the source samples they begin at.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct NotesView {
    row: f32,
    top: f32,
    selected: Vec<i64>,
}

impl NotesView {
    /// The row `at` points below the top stays there when the rows zoom.
    pub(super) fn scroll(&mut self, by: f32, zoom: f32, at: f32) {
        self.top -= by;
        if zoom != 1.0 {
            let row = (self.row * zoom).clamp(*ROWS.start(), *ROWS.end());
            self.top = (self.top + at) * row / self.row.max(1.0) - at;
            self.row = row;
        }
    }
}

fn name(n: &Note) -> i64 {
    n.from.round() as i64
}

/// A pitch as a note and the cents beside it.
pub(super) fn pitch_name(pitch: f64) -> String {
    let near = pitch.round().clamp(0.0, 127.0);
    let cents = ((pitch - near) * 100.0).round() as i32;
    let note = soundcraft_midi::note_name(near as u8);
    if cents == 0 { note } else { format!("{note} {cents:+}¢") }
}

/// What is known of the region's notes.
enum Heard {
    Ready(Arc<Tuned>),
    Listening,
    Failed(String),
}

type Cached = Option<((u64, u64, u64), Result<Arc<Tuned>, String>)>;
type Work = Option<(u64, Arc<OnceLock<Option<String>>>)>;

/// The notes of `clip`. The first look at a recording takes seconds and happens on a thread of its own.
fn heard(app: &SoundApp, ctx: &egui::Context, track: &Track, clip: &Clip) -> Heard {
    let stamp = (app.doc_epoch, crate::rendering::shown(app), clip.id.0);
    let key = egui::Id::unique("studio_tune_notes");
    let known = ctx.data(|d| d.get_temp::<Cached>(key)).flatten().filter(|c| c.0 == stamp);
    if let Some((_, r)) = known {
        return r.map_or_else(Heard::Failed, Heard::Ready);
    }
    let s = crate::studio::gestures::shown(app);
    if cfg!(target_arch = "wasm32") || Tuned::heard(&s, clip) {
        let r = Tuned::of(&s, track, clip).map(Arc::new);
        ctx.data_mut(|d| d.insert_temp::<Cached>(key, Some((stamp, r.clone()))));
        return r.map_or_else(Heard::Failed, Heard::Ready);
    }
    let key = key.with("work");
    let work = ctx.data(|d| d.get_temp::<Work>(key)).flatten().filter(|w| w.0 == clip.id.0);
    if let Some((_, done)) = work {
        match done.get() {
            None => return Heard::Listening,
            Some(Some(why)) => return Heard::Failed(why.clone()),
            // Heard since, and let go of again: once more.
            Some(None) => {}
        }
    }
    let done = Arc::new(OnceLock::new());
    ctx.data_mut(|d| d.insert_temp::<Work>(key, Some((clip.id.0, Arc::clone(&done)))));
    let (id, ctx) = (clip.id, ctx.clone());
    let listen = move || {
        let r = s.find_clip(id).and_then(|(t, c)| Some((s.track(t)?, c))).map(|(t, c)| Tuned::of(&s, t, c));
        let _ = done.set(r.and_then(Result::err));
        ctx.request_repaint();
    };
    match std::thread::Builder::new().name("tune-notes".into()).spawn(listen) {
        Ok(_) => Heard::Listening,
        Err(e) => Heard::Failed(e.to_string()),
    }
}

/// The selected notes that are there, or all of them: the first one, how many, and whether that is all.
pub(super) fn chosen(app: &SoundApp, ui: &Ui, clip: &Clip) -> Option<(Note, usize, bool)> {
    let s = crate::studio::gestures::shown(app);
    let track = s.find_clip(clip.id).and_then(|(t, _)| s.track(t))?;
    let Heard::Ready(tuned) = heard(app, ui.ctx(), track, clip) else { return None };
    let selected = &app.ui.studio.editor.audio.run.notes.selected;
    let picked: Vec<&Note> = tuned.notes.iter().filter(|n| tuned.shown(n) && selected.contains(&name(n))).collect();
    match picked.first() {
        Some(n) => Some((**n, picked.len(), false)),
        None => {
            let mut all = tuned.notes.iter().filter(|n| tuned.shown(n));
            let first = *all.next()?;
            Some((first, all.count() + 1, true))
        }
    }
}

/// `params` on the selected notes, or on all when none are.
fn with_chosen(app: &SoundApp, clip: ClipId, mut params: Value) -> Value {
    params["clip"] = json!(clip.0);
    let selected = &app.ui.studio.editor.audio.run.notes.selected;
    if !selected.is_empty() {
        params["notes"] = json!(selected);
    }
    params
}

pub(super) fn on_chosen(app: &mut SoundApp, clip: &Clip, command: &str) {
    let p = with_chosen(app, clip.id, json!({}));
    run(app, command, &p);
}

pub(super) fn set(app: &mut SoundApp, clip: &Clip, key: &str, v: f64) {
    let p = with_chosen(app, clip.id, json!({key: v}));
    run(app, "tune.set", &p);
}

pub(super) fn quantize(app: &mut SoundApp, clip: &Clip) {
    let ed = &app.ui.studio.editor.audio;
    let p = with_chosen(app, clip.id, json!({"scale": ed.scale, "root": ed.root, "amount": ed.amount}));
    run(app, "tune.quantize", &p);
}

pub(super) fn functions(app: &mut SoundApp, ui: &mut Ui, clip: &Clip) {
    let some = !app.ui.studio.editor.audio.run.notes.selected.is_empty();
    let chosen = with_chosen(app, clip.id, json!({}));
    item(app, ui, true, "Set to Perfect Pitch", "", "tune.perfect", &chosen);
    let ed = &app.ui.studio.editor.audio;
    let scale = with_chosen(app, clip.id, json!({"scale": ed.scale, "root": ed.root, "amount": ed.amount}));
    item(app, ui, true, "Quantize to Scale", "Q", "tune.quantize", &scale);
    item(app, ui, some, "Revert Selected Notes", "", "tune.revert", &chosen);
    item(app, ui, true, "Revert All Notes", "", "tune.revert", &json!({"clip": clip.id.0}));
    ui.separator();
    if ui.add_enabled(some, egui::Button::new(crate::localization::text("Merge Notes"))).clicked() {
        merge(app, clip);
        ui.close();
    }
    let at = app.position();
    item(app, ui, true, "Split Note at Playhead", "", "tune.split", &json!({"clip": clip.id.0, "at": at}));
    ui.separator();
    item(app, ui, true, "Make MIDI Region", "", "tune.to_midi", &json!({"clip": clip.id.0}));
}

fn merge(app: &mut SoundApp, clip: &Clip) {
    let notes = app.ui.studio.editor.audio.run.notes.selected.clone();
    match app.run("tune.merge", json!({"clip": clip.id.0, "notes": notes})) {
        Ok(v) => state(app).run.notes.selected = v["note"].as_i64().into_iter().collect(),
        Err(e) => app.ui.say(crate::localization::error_text(&e)),
    }
}

/// What a spot around a note changes, and by how much for each point the pointer goes up.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Spot {
    /// The parameter of `tune.set`.
    key: &'static str,
    name: &'static str,
    /// Across the bar, 0 to 1, and whether it is over it or under it.
    across: f32,
    over: bool,
    step: f64,
    range: (f64, f64),
    unit: &'static str,
}

const SPOTS: [Spot; 6] = [
    Spot { key: "drift_in", name: "Drift In", across: 0.0, over: true, step: 1.0, range: (-100.0, 300.0), unit: "%" },
    Spot { key: "by", name: "Fine Pitch", across: 0.5, over: true, step: 0.01, range: (-24.0, 24.0), unit: "" },
    Spot { key: "drift_out", name: "Drift Out", across: 1.0, over: true, step: 1.0, range: (-100.0, 300.0), unit: "%" },
    Spot { key: "gain_db", name: "Gain", across: 0.0, over: false, step: 0.1, range: (-60.0, 24.0), unit: " dB" },
    Spot { key: "vibrato", name: "Vibrato", across: 0.5, over: false, step: 1.0, range: (0.0, 300.0), unit: "%" },
    Spot { key: "formant", name: "Formant Shift", across: 1.0, over: false, step: 0.05, range: (-12.0, 12.0), unit: "" },
];

impl Spot {
    fn of(&self, n: &Note) -> f64 {
        match self.key {
            "drift_in" => n.drift_in * 100.0,
            "drift_out" => n.drift_out * 100.0,
            "vibrato" => n.vibrato * 100.0,
            "gain_db" => n.gain_db,
            "formant" => n.formant,
            _ => 0.0,
        }
    }

    fn put(&self, n: &mut Note, v: f64) {
        match self.key {
            "drift_in" => n.drift_in = v / 100.0,
            "drift_out" => n.drift_out = v / 100.0,
            "vibrato" => n.vibrato = v / 100.0,
            "gain_db" => n.gain_db = v,
            "formant" => n.formant = v,
            _ => n.pitch += v,
        }
    }

    fn moved(&self, n: &Note, up: f32) -> f64 {
        (self.of(n) + f64::from(up) * self.step).clamp(self.range.0, self.range.1)
    }

    fn at(&self, bar: Rect) -> Pos2 {
        let room = bar.width().max(54.0);
        let left = bar.center().x - room * 0.5;
        let y = if self.over { bar.min.y - 9.0 } else { bar.max.y + 9.0 };
        pos2(left + 7.0 + (room - 14.0) * self.across, y)
    }

    fn say(&self, n: &Note, v: f64) -> String {
        let name = crate::localization::text(self.name);
        if self.key == "by" {
            return format!("{name}  {}", pitch_name(n.pitch + v));
        }
        let digits = usize::from(self.step < 1.0);
        format!("{name}  {v:.digits$}{}", self.unit)
    }
}

/// What a press took hold of.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Grab {
    /// The bar; which way it goes shows once the pointer has moved.
    Bar,
    Pitch,
    Time,
    Start,
    End,
    Spot(Spot),
    /// Nothing: a frame that selects.
    Band,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Drag {
    revision: u64,
    /// The note under the press.
    note: Option<Note>,
    grab: Grab,
    from: Pos2,
    to: Pos2,
    fine: bool,
}

/// Where pitches are on the screen, over [`Shown`]'s times.
struct Grid<'a> {
    v: &'a Shown<'a>,
    tuned: &'a Tuned,
    row: f32,
    top: f32,
}

impl Grid<'_> {
    fn y(&self, pitch: f64) -> f32 {
        self.v.body.min.y + (127.5 - pitch) as f32 * self.row - self.top
    }

    fn x(&self, src: f64) -> f32 {
        self.v.x(self.tuned.layout.time(src).round() as Samples)
    }

    fn bar(&self, n: &Note) -> Rect {
        let l = &self.tuned.layout;
        let (a, b) = (self.x(n.from.max(l.from)), self.x(n.to.min(l.to)));
        let half = self.row.min(18.0) * 0.5 - 0.5;
        Rect::from_x_y_ranges(a..=b.max(a + 3.0), self.y(n.pitch) - half..=self.y(n.pitch) + half)
    }

    fn under(&self, p: Pos2) -> Option<Note> {
        self.tuned.notes.iter().rev().filter(|n| self.tuned.shown(n)).find(|n| self.bar(n).expand2(vec2(0.0, 2.0)).contains(p)).copied()
    }

    fn grab(&self, p: Pos2, focus: Option<Note>) -> (Option<Note>, Grab) {
        if let Some(n) = focus
            && let Some(spot) = SPOTS.iter().find(|s| s.at(self.bar(&n)).distance(p) <= 8.0)
        {
            return (Some(n), Grab::Spot(*spot));
        }
        let Some(n) = self.under(p) else { return (None, Grab::Band) };
        let bar = self.bar(&n);
        let edge = (bar.width() / 3.0).min(6.0);
        let grab = if p.x < bar.min.x + edge {
            Grab::Start
        } else if p.x > bar.max.x - edge {
            Grab::End
        } else {
            Grab::Bar
        };
        (Some(n), grab)
    }
}

/// How many semitones a drag of the bar is.
fn semitones(d: &Drag, row: f32) -> f64 {
    let up = f64::from((d.from.y - d.to.y) / row);
    if d.fine { (up * 10.0).round() / 100.0 } else { up.round() }
}

pub(super) fn show(app: &mut SoundApp, ui: &mut Ui, v: &Shown<'_>, keys: Rect) {
    let ready = match heard(app, ui.ctx(), v.track, v.clip) {
        Heard::Ready(t) => Ok(t),
        Heard::Listening => Err(crate::localization::text("Listening for notes…").to_owned()),
        Heard::Failed(why) => Err(crate::localization::error_text(&why)),
    };
    if let Ok(tuned) = &ready {
        place(app, tuned, v.body);
    }
    let run = &app.ui.studio.editor.audio.run.notes;
    let (row, top) = (if run.row > 0.0 { run.row } else { 14.0 }, run.top);
    let painter = ui.painter().with_clip_rect(v.body);
    rows(&painter, v.body, row, top);
    super::time_lines(&painter, v);
    keyboard(ui, keys, row, top);
    let tuned = match ready {
        Ok(t) => t,
        Err(say) => {
            if app.ui.studio.editor.audio.run.notes.row == 0.0 {
                super::waveform(app, ui, v, v.clip, true);
            }
            hint(ui, v.body, &say);
            return;
        }
    };
    let g = Grid { v, tuned: &tuned, row, top };
    app.ui.studio.editor.audio.run.notes.selected.retain(|k| tuned.notes.iter().any(|n| name(n) == *k));
    let id = ui.scope_id().with("studio_tune_notes");
    let resp = ui.interact(v.body, id, Sense::click_and_drag());
    let said = spoken(app, &g);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Table, true, &said));

    let focus = focused(app, ui, &g, &resp);
    let drag = drag(app, ui, &g, &resp, focus);
    draw(app, &painter, &g, drag.as_ref(), focus.map(|n| name(&n)));
    if let Some(n) = focus.filter(|_| drag.is_none_or(|d| matches!(d.grab, Grab::Spot(_)))) {
        spots(ui, &painter, &g, n, drag, resp.hover_pos());
    }
    if drag.is_none() {
        hover(ui, &g, &resp, focus);
        clicks(app, ui, &g, &resp);
    }
    menu(app, ui, &g, &resp);
    if resp.has_focus() {
        crate::widgets::focus_ring(&painter, v.body.shrink(1.0));
        keyed(app, ui, &g, id);
    }
    if !tuned.notes.iter().any(|n| tuned.shown(n)) {
        hint(ui, v.body, crate::localization::text("No notes found. Tune needs one voice or instrument at a time, not chords or drums."));
    }
}

/// Scrolls to the notes the first time, and keeps the keyboard in range.
fn place(app: &mut SoundApp, tuned: &Tuned, body: Rect) {
    let run = &mut state(app).run.notes;
    if run.row == 0.0 {
        let shown = || tuned.notes.iter().filter(|n| tuned.shown(n)).flat_map(|n| [n.pitch, n.sung]);
        let (lo, hi) = (shown().fold(f64::INFINITY, f64::min), shown().fold(f64::NEG_INFINITY, f64::max));
        let (lo, hi) = if lo <= hi { (lo, hi) } else { (55.0, 67.0) };
        run.row = (body.height() / (hi - lo + 5.0) as f32).clamp(9.0, 20.0);
        run.top = (127.5 - (lo + hi) * 0.5) as f32 * run.row - body.height() * 0.5;
    }
    run.top = run.top.clamp(0.0, (128.0 * run.row - body.height()).max(0.0));
}

fn black(pitch: i32) -> bool {
    matches!(pitch.rem_euclid(12), 1 | 3 | 6 | 8 | 10)
}

fn visible(r: Rect, row: f32, top: f32) -> impl Iterator<Item = (i32, Rect)> {
    let first = 127 - (top / row).floor() as i32;
    let count = (r.height() / row).ceil() as i32 + 1;
    (0..count).map(move |i| first - i).filter(|p| (0..=127).contains(p)).map(move |p| {
        let y = r.min.y + (127 - p) as f32 * row - top;
        (p, Rect::from_x_y_ranges(r.x_range(), y..=y + row))
    })
}

fn rows(p: &egui::Painter, body: Rect, row: f32, top: f32) {
    let t = Tokens::current();
    for (pitch, r) in visible(body, row, top) {
        p.rect_filled(r, 0.0, if black(pitch) { t.studio.roll_row_black } else { t.studio.roll_row });
        if matches!(pitch % 12, 0 | 5) {
            p.hline(r.x_range(), r.max.y - 0.5, Stroke::new(1.0, t.studio.roll_line));
        }
    }
}

fn keyboard(ui: &Ui, keys: Rect, row: f32, top: f32) {
    let t = Tokens::current();
    let p = ui.painter().with_clip_rect(keys);
    p.rect_filled(keys, 0.0, t.studio.white_key);
    for (pitch, r) in visible(keys, row, top) {
        if black(pitch) {
            p.hline(r.x_range(), r.center().y, Stroke::new(1.0, t.border));
            p.rect_filled(r.with_max_x(r.min.x + r.width() * 0.62), 2.0, t.studio.black_key);
        } else if matches!(pitch % 12, 4 | 11) {
            p.hline(r.x_range(), r.min.y, Stroke::new(1.0, t.border));
        }
        if pitch % 12 == 0 && row >= 8.0 {
            let font = crate::theme::regular((row - 1.0).min(10.0));
            let name = soundcraft_midi::note_name(pitch as u8);
            p.text(pos2(r.max.x - 4.0, r.center().y), Align2::RIGHT_CENTER, name, font, t.ink_on(t.studio.white_key));
        }
    }
    p.vline(keys.max.x - 0.5, keys.y_range(), Stroke::new(1.0, t.border));
}

fn is_selected(app: &SoundApp, n: &Note) -> bool {
    app.ui.studio.editor.audio.run.notes.selected.contains(&name(n))
}

fn spoken(app: &SoundApp, g: &Grid<'_>) -> String {
    let selected = &app.ui.studio.editor.audio.run.notes.selected;
    let total = g.tuned.notes.iter().filter(|n| g.tuned.shown(n)).count();
    let all = crate::localized_format!(
        "Notes of {region}: {total} notes, {selected} selected",
        region = g.v.clip.name,
        total = total,
        selected = selected.len()
    );
    match g.tuned.notes.iter().find(|n| is_selected(app, n)) {
        Some(n) => format!("{all}, {}", describe(app, g, n)),
        None => all,
    }
}

fn describe(app: &SoundApp, g: &Grid<'_>, n: &Note) -> String {
    let s = app.engine.session();
    let at = s.format_position(g.tuned.layout.time(n.from.max(g.tuned.layout.from)).round() as Samples, s.edit.main_counter);
    crate::localized_format!("{pitch} at {position}, sung {sung}", pitch = pitch_name(n.pitch), position = at, sung = pitch_name(n.sung))
}

/// The note that shows its spots: the one under the pointer or, while that is near them, the last one.
fn focused(app: &SoundApp, ui: &Ui, g: &Grid<'_>, resp: &egui::Response) -> Option<Note> {
    let key = resp.id.with("focus");
    let last: Option<i64> = ui.data(|d| d.get_temp(key)).flatten();
    let last = last.and_then(|k| g.tuned.notes.iter().find(|n| name(n) == k)).copied();
    let around = |n: &Note| {
        let bar = g.bar(n);
        Rect::from_center_size(bar.center(), vec2(bar.width().max(54.0) + 8.0, bar.height() + 34.0))
    };
    let now = match resp.hover_pos().or_else(|| resp.interact_pointer_pos()) {
        Some(_) if resp.dragged() || resp.drag_stopped() => last,
        Some(p) => last.filter(|n| around(n).contains(p)).or_else(|| g.under(p)),
        None => g.tuned.notes.iter().find(|n| resp.has_focus() && is_selected(app, n)).copied(),
    };
    ui.data_mut(|d| d.insert_temp(key, now.map(|n| name(&n))));
    now
}

fn drag(app: &mut SoundApp, ui: &Ui, g: &Grid<'_>, resp: &egui::Response, focus: Option<Note>) -> Option<Drag> {
    let key = resp.id.with("drag");
    if resp.drag_started_by(egui::PointerButton::Primary)
        && let Some(from) = ui.input(|i| i.pointer.press_origin())
    {
        let (note, grab) = g.grab(from, focus);
        if let Some(n) = note.filter(|n| !is_selected(app, n)) {
            state(app).run.notes.selected = vec![name(&n)];
        }
        let d = Drag { revision: app.engine.revision, note, grab, from, to: from, fine: false };
        ui.data_mut(|m| m.insert_temp(key, Some(d)));
    }
    let mut d = ui.data(|m| m.get_temp::<Option<Drag>>(key))??;
    let over = resp.drag_stopped();
    if !over && !resp.dragged() || d.revision != app.engine.revision || crate::framework::take_escape(ui.ctx()) {
        ui.data_mut(|m| m.insert_temp(key, None::<Drag>));
        ui.ctx().stop_dragging();
        return None;
    }
    d.to = resp.interact_pointer_pos().unwrap_or(d.to);
    d.fine = ui.input(|i| i.modifiers.alt);
    if d.grab == Grab::Bar {
        let by = d.to - d.from;
        if by.length() >= 4.0 {
            d.grab = if by.y.abs() >= by.x.abs() { Grab::Pitch } else { Grab::Time };
        }
    }
    ui.ctx().set_cursor_icon(match d.grab {
        Grab::Start | Grab::End | Grab::Time => CursorIcon::ResizeHorizontal,
        Grab::Pitch | Grab::Spot(_) => CursorIcon::ResizeVertical,
        _ => CursorIcon::Default,
    });
    ui.data_mut(|m| m.insert_temp(key, (!over).then_some(d)));
    if over {
        commit(app, g, &d, ui.input(|i| i.modifiers.shift));
        ui.ctx().request_repaint();
    }
    Some(d)
}

/// The time an edge or a bar is dragged to, on a line of the grid that is near. `at` is where it was.
fn time_to(app: &SoundApp, g: &Grid<'_>, d: &Drag, at: f64) -> Samples {
    let to = at + f64::from(d.to.x - d.from.x) * g.v.view.edit.zoom.samples_per_px;
    let to = to.round() as Samples;
    let line = app.engine.session().snap_to_grid(to.max(0));
    if !d.fine && (g.v.x(line) - g.v.x(to)).abs() <= 5.0 { line } else { to }
}

fn commit(app: &mut SoundApp, g: &Grid<'_>, d: &Drag, add: bool) {
    let clip = g.v.clip;
    let time = |src: f64| g.tuned.layout.time(src);
    match (d.grab, d.note) {
        (Grab::Band, _) => {
            let band = Rect::from_two_pos(d.from, d.to);
            let hit: Vec<i64> = g.tuned.notes.iter().filter(|n| g.tuned.shown(n) && g.bar(n).intersects(band)).map(name).collect();
            let selected = &mut state(app).run.notes.selected;
            if !add {
                selected.clear();
            }
            selected.extend(hit.into_iter().filter(|k| !add || !selected.contains(k)).collect::<Vec<_>>());
        }
        (Grab::Pitch, Some(_)) => {
            let by = semitones(d, g.row);
            if by != 0.0 {
                set(app, clip, "by", by);
            }
        }
        (Grab::Spot(spot), Some(n)) => {
            let v = spot.moved(&n, d.from.y - d.to.y);
            if (v - spot.of(&n)).abs() > 1e-9 {
                set(app, clip, spot.key, v);
            }
        }
        (Grab::Start, Some(n)) => {
            let to = time_to(app, g, d, time(n.from));
            run(app, "tune.move", &json!({"clip": clip.id.0, "note": name(&n), "start": to}));
        }
        (Grab::End, Some(n)) => {
            let to = time_to(app, g, d, time(n.to));
            run(app, "tune.move", &json!({"clip": clip.id.0, "note": name(&n), "end": to}));
        }
        (Grab::Time, Some(n)) => {
            let to = time_to(app, g, d, time(n.from));
            let end = to + (time(n.to) - time(n.from)).round() as Samples;
            run(app, "tune.move", &json!({"clip": clip.id.0, "note": name(&n), "start": to, "end": end}));
        }
        _ => {}
    }
}

/// `n` as `drag` would leave it, and its bar.
fn dragged(app: &SoundApp, g: &Grid<'_>, n: &Note, drag: Option<&Drag>) -> (Note, Rect) {
    let mut now = *n;
    let Some(d) = drag else { return (now, g.bar(n)) };
    let own = d.note.is_some_and(|o| o.from == n.from);
    match d.grab {
        Grab::Pitch if is_selected(app, n) => now.pitch += semitones(d, g.row),
        Grab::Spot(spot) if is_selected(app, n) => {
            let v = d.note.map_or(0.0, |o| spot.moved(&o, d.from.y - d.to.y));
            spot.put(&mut now, v);
        }
        _ => {}
    }
    let mut bar = g.bar(&now);
    if own {
        let l = &g.tuned.layout;
        let x = |src: f64| g.v.x(time_to(app, g, d, l.time(src)));
        match d.grab {
            Grab::Start => bar.min.x = x(n.from).min(bar.max.x - 3.0),
            Grab::End => bar.max.x = x(n.to).max(bar.min.x + 3.0),
            Grab::Time => bar = bar.translate(vec2(x(n.from) - g.x(n.from), 0.0)),
            _ => {}
        }
    }
    (now, bar)
}

fn draw(app: &SoundApp, p: &egui::Painter, g: &Grid<'_>, drag: Option<&Drag>, spotted: Option<i64>) {
    let t = Tokens::current();
    let clip = g.v.clip;
    // What is not in the region.
    let (a, b) = (g.v.x(clip.start), g.v.x(clip.end()));
    for r in [g.v.body.with_max_x(a), g.v.body.with_min_x(b)].into_iter().filter(|r| r.width() > 0.0) {
        p.rect_filled(r, 0.0, Color32::from_black_alpha(55));
    }
    let base = crate::theme::RegionColours::of(clip.color.unwrap_or(g.v.track.color), false);
    let on_screen = |r: Rect| r.expand(4.0).x_range().intersects(g.v.body.x_range());
    for n in g.tuned.notes.iter().filter(|n| g.tuned.shown(n)) {
        let (now, bar) = dragged(app, g, n, drag);
        if !on_screen(bar) {
            continue;
        }
        let selected = is_selected(app, n);
        // Where it was sung, when it is no longer there.
        if (now.pitch - n.sung).abs() > 0.02 {
            let sung = g.bar(&Note { pitch: n.sung, ..*n });
            p.rect_stroke(sung, 3.0, Stroke::new(1.0, t.text_dim.gamma_multiply(0.6)), StrokeKind::Inside);
        }
        let fill = if selected { t.accent } else { base.body };
        p.rect(
            bar,
            3.0,
            fill,
            Stroke::new(if selected { 1.5 } else { 1.0 }, if selected { t.studio.region_edge_on } else { t.border }),
            StrokeKind::Inside,
        );
        loudness(p, g, n, bar, t.ink_on(fill).gamma_multiply(0.22));
        curve(p, g, &now, bar, if selected { t.text } else { base.wave });
        // Its name over it, where the curve is not.
        if g.row >= 9.0 && !spotted.is_some_and(|k| k == name(n)) && drag.is_none_or(|d| d.note.is_none_or(|o| o.from != n.from)) {
            p.text(pos2(bar.min.x + 1.0, bar.min.y - 1.0), Align2::LEFT_BOTTOM, pitch_name(now.pitch), crate::theme::regular(9.5), t.text);
        }
    }
    if let Some(d) = drag.filter(|d| d.grab == Grab::Band) {
        p.rect(Rect::from_two_pos(d.from, d.to), 0.0, t.accent.gamma_multiply(0.15), Stroke::new(1.0, t.accent), StrokeKind::Inside);
    }
    if let Some((d, n)) = drag.and_then(|d| Some((d, d.note?)))
        && d.grab == Grab::Pitch
    {
        let (now, bar) = dragged(app, g, &n, drag);
        label(p, pos2(bar.center().x, bar.min.y - 14.0), &pitch_name(now.pitch));
    }
}

/// How loud the note is along its bar.
fn loudness(p: &egui::Painter, g: &Grid<'_>, n: &Note, bar: Rect, color: Color32) {
    let track = &g.tuned.voice.track;
    let hop = track.hop.max(1) as f64;
    let levels = track.level.get((n.from / hop) as usize..((n.to / hop) as usize).min(track.level.len())).unwrap_or(&[]);
    let most = track.level.iter().copied().fold(1e-6, f32::max);
    let count = (bar.width() / 2.0).ceil().clamp(1.0, 2000.0) as usize;
    for i in 0..count {
        let level = levels.get(i * levels.len() / count).copied().unwrap_or(0.0) / most;
        let half = bar.height() * 0.5 * level.sqrt().min(1.0);
        let x = bar.min.x + (i as f32 + 0.5) * bar.width() / count as f32;
        p.vline(x, bar.center().y - half..=bar.center().y + half, Stroke::new(bar.width() / count as f32, color));
    }
}

/// The pitch through the note, as it will be.
fn curve(p: &egui::Painter, g: &Grid<'_>, n: &Note, bar: Rect, color: Color32) {
    let whole = g.bar(n);
    let scale = bar.width() / whole.width().max(1.0);
    let mut line: Vec<Pos2> = Vec::new();
    for (at, _, now) in n.curve(&g.tuned.voice.track) {
        let q = pos2(bar.min.x + (g.x(at) - whole.min.x) * scale, g.y(now));
        // One point for each point of the screen is enough.
        if line.last().is_none_or(|l| q.x - l.x >= 1.0) {
            line.push(q);
        }
    }
    p.add(Shape::line(line, Stroke::new(1.6, color)));
}

fn label(p: &egui::Painter, at: Pos2, say: &str) {
    let t = Tokens::current();
    let galley = p.layout_no_wrap(say.to_owned(), crate::theme::bold(11.0), t.text);
    let r = Rect::from_center_size(at, galley.size() + vec2(10.0, 4.0));
    let r = r.translate(vec2((p.clip_rect().min.x - r.min.x).max(0.0), (p.clip_rect().min.y - r.min.y).max(0.0)));
    p.rect(r, 4.0, t.panel_bg, Stroke::new(1.0, t.border), StrokeKind::Inside);
    p.galley(r.min + vec2(5.0, 2.0), galley, t.text);
}

/// The spots around `n`, with the value of the one in hand.
fn spots(ui: &Ui, p: &egui::Painter, g: &Grid<'_>, n: Note, drag: Option<Drag>, pointer: Option<Pos2>) {
    let t = Tokens::current();
    let held = drag.and_then(|d| if let Grab::Spot(s) = d.grab { Some((s, s.moved(&n, d.from.y - d.to.y))) } else { None });
    for spot in SPOTS {
        let at = spot.at(g.bar(&n));
        let changed = if spot.key == "by" {
            (n.pitch - n.pitch.round()).abs() > 0.005
        } else {
            (spot.of(&n) - spot.of(&Note::new(0.0, 1.0, 0.0))).abs() > 1e-6
        };
        let hot = held.is_some_and(|h| h.0 == spot) || held.is_none() && pointer.is_some_and(|q| q.distance(at) <= 8.0);
        let fill = if hot || changed { t.accent } else { t.panel_bg };
        p.circle(at, if hot { 5.5 } else { 4.5 }, fill, Stroke::new(1.2, t.text));
        if hot {
            let v = held.map_or(spot.of(&n), |h| h.1);
            let y = if spot.over { at.y - 16.0 } else { at.y + 16.0 };
            label(p, pos2(at.x, y), &spot.say(&n, v));
            ui.ctx().set_cursor_icon(CursorIcon::ResizeVertical);
        }
    }
}

fn hover(ui: &Ui, g: &Grid<'_>, resp: &egui::Response, focus: Option<Note>) {
    let Some(p) = resp.hover_pos() else { return };
    let icon = match g.grab(p, focus).1 {
        Grab::Start | Grab::End => CursorIcon::ResizeHorizontal,
        Grab::Bar => CursorIcon::Grab,
        Grab::Spot(_) => CursorIcon::ResizeVertical,
        _ => CursorIcon::Default,
    };
    ui.ctx().set_cursor_icon(icon);
}

fn clicks(app: &mut SoundApp, ui: &Ui, g: &Grid<'_>, resp: &egui::Response) {
    let Some(p) = resp.interact_pointer_pos().filter(|_| resp.clicked()) else { return };
    resp.request_focus();
    let add = ui.input(|i| i.modifiers.shift || i.modifiers.command);
    let hit = g.under(p).map(|n| name(&n));
    let selected = &mut state(app).run.notes.selected;
    match hit {
        Some(k) if add && selected.contains(&k) => selected.retain(|x| *x != k),
        Some(k) if add => selected.push(k),
        Some(k) => *selected = vec![k],
        None => selected.clear(),
    }
}

fn menu(app: &mut SoundApp, ui: &Ui, g: &Grid<'_>, resp: &egui::Response) {
    let key = resp.id.with("menu");
    if resp.secondary_clicked()
        && let Some(p) = resp.interact_pointer_pos()
    {
        let hit = g.under(p);
        if let Some(n) = hit.filter(|n| !is_selected(app, n)) {
            state(app).run.notes.selected = vec![name(&n)];
        }
        ui.data_mut(|d| d.insert_temp(key, hit.map(|_| g.v.at(p.x))));
    }
    let at = ui.data(|d| d.get_temp::<Option<Samples>>(key)).flatten();
    let clip = g.v.clip;
    resp.context_menu(|ui| {
        if let Some(at) = at {
            item(app, ui, true, "Split Note Here", "", "tune.split", &json!({"clip": clip.id.0, "at": at}));
            ui.separator();
        }
        functions(app, ui, clip);
    });
}

/// Left and Right go from note to note, with Shift they move the note in time. Up and Down change the pitch by a
/// semitone, with Shift by ten cents. Q quantizes to the scale, Delete reverts.
fn keyed(app: &mut SoundApp, ui: &Ui, g: &Grid<'_>, id: egui::Id) {
    let arrows = egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() };
    ui.memory_mut(|m| m.set_focus_lock_filter(id, arrows));
    let pressed = |mods: Modifiers, key: Key| ui.input_mut(|i| i.consume_key(mods, key));
    let step = |mods: Modifiers, more: Key, less: Key| i32::from(pressed(mods, more)) - i32::from(pressed(mods, less));
    let clip = g.v.clip;
    let fine = step(Modifiers::SHIFT, Key::ArrowUp, Key::ArrowDown);
    let slide = step(Modifiers::SHIFT, Key::ArrowRight, Key::ArrowLeft);
    let up = step(Modifiers::NONE, Key::ArrowUp, Key::ArrowDown);
    let go = step(Modifiers::NONE, Key::ArrowRight, Key::ArrowLeft);
    let notes: Vec<&Note> = g.tuned.notes.iter().filter(|n| g.tuned.shown(n)).collect();
    let here = notes.iter().position(|n| is_selected(app, n));
    let picked = here.and_then(|i| notes.get(i)).copied();
    if go != 0 && !notes.is_empty() {
        let last = notes.len() - 1;
        let next = here.map_or(if go > 0 { 0 } else { last }, |i| i.saturating_add_signed(go as isize).min(last));
        if let Some(n) = notes.get(next) {
            state(app).run.notes.selected = vec![name(n)];
            let said = describe(app, g, n);
            app.ui.say(said);
        }
        return;
    }
    let Some(n) = picked else { return };
    let by = f64::from(up) + f64::from(fine) * 0.1;
    if by != 0.0 {
        set(app, clip, "by", by);
        app.ui.say(pitch_name(n.pitch + by));
    }
    if slide != 0 {
        let by = f64::from(slide) * 0.01 * app.engine.session().sample_rate.as_f64();
        let at = |src: f64| (g.tuned.layout.time(src) + by).round() as Samples;
        let params = json!({"clip": clip.id.0, "note": name(n), "start": at(n.from), "end": at(n.to)});
        if let Err(e) = app.engine.execute_merged("tune.move", &params, "studio:tune_slide") {
            app.ui.say(crate::localization::error_text(&e.to_string()));
        }
    }
    if pressed(Modifiers::NONE, Key::Q) {
        quantize(app, clip);
    }
    if pressed(Modifiers::NONE, Key::Delete) || pressed(Modifiers::NONE, Key::Backspace) {
        on_chosen(app, clip, "tune.revert");
    }
    if pressed(Modifiers::NONE, Key::Escape) {
        state(app).run.notes.selected.clear();
    }
}
