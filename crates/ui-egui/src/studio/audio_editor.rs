//! The Audio Track editor: one audio region with its own zoom. It shows the waveform to trim and fade ([`wave`]), Warp's
//! transients and markers ([`super::warp::points`]) or Tune's notes over a keyboard ([`notes`]), with an inspector
//! beside them ([`side`]). Its other tab shows the file behind the region ([`file`]). Everything it changes is an engine command.

pub(crate) mod file;
mod notes;
mod side;
mod wave;

use super::controls::{letter, menu_button};
use super::editors::parse;
use super::warp::{points, run};
use crate::SoundApp;
use crate::edit_window::{sample_at, x_of};
use crate::theme::Tokens;
use crate::widgets::show_focus;
use egui::{Align2, Pos2, Rect, Sense, Stroke, Ui, pos2, vec2};
use serde_json::{Value, json};
use soundcraft_model::{Clip, ClipId, Session, Track};
use soundcraft_time::Samples;
use std::sync::Arc;

const SIDE_W: f32 = 184.0;
const MENU_H: f32 = 25.0;
const RULER_H: f32 = 19.0;
/// Points kept free on both sides of a region that is shown whole.
const MARGIN: f32 = 14.0;

/// What the editor shows of the region.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Region,
    Warp,
    Tune,
}

impl Mode {
    const ALL: [Self; 3] = [Self::Region, Self::Warp, Self::Tune];

    const fn id(self) -> &'static str {
        match self {
            Self::Region => "region",
            Self::Warp => "warp",
            Self::Tune => "tune",
        }
    }
}

/// What the editor remembers, saved with the editors' settings.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct AudioEditor {
    pub show: Mode,
    pub inspector: bool,
    /// Trims and fades go to the nearest zero crossing.
    pub zero_crossings: bool,
    /// What Quantize to Scale does in Tune.
    pub scale: String,
    pub root: u8,
    pub amount: f64,
    /// The file behind the region is shown.
    pub file: bool,
    /// What the file's operations take.
    pub gain_db: f64,
    pub peak_db: f64,
    /// The selected part of the file, in samples of it.
    #[serde(skip)]
    selection: Option<(Samples, Samples)>,
    /// The operation whose audio is being made, by the ticket of its edit.
    #[serde(skip)]
    processing: Option<(u64, &'static str)>,
    #[serde(skip)]
    run: Run,
    #[serde(skip)]
    file_run: Run,
}

impl Default for AudioEditor {
    fn default() -> Self {
        Self {
            show: Mode::Region,
            inspector: true,
            zero_crossings: false,
            scale: "chromatic".to_owned(),
            root: 0,
            amount: 100.0,
            file: false,
            gain_db: 3.0,
            peak_db: -0.1,
            selection: None,
            processing: None,
            run: Run::default(),
            file_run: Run::default(),
        }
    }
}

impl AudioEditor {
    /// The view of the tab shown.
    fn view(&self) -> &Run {
        if self.file { &self.file_run } else { &self.run }
    }

    fn view_mut(&mut self) -> &mut Run {
        if self.file { &mut self.file_run } else { &mut self.run }
    }
}

/// Where the view is; not saved.
#[derive(Clone, Debug, Default, PartialEq)]
struct Run {
    /// The document and region the view was fitted to, and the room it had.
    fitted: Option<(u64, u64, u32)>,
    /// The whole region is shown: it stays so when the room or the region changes.
    whole: bool,
    left: f64,
    per_px: f64,
    notes: notes::NotesView,
}

fn state(app: &mut SoundApp) -> &mut AudioEditor {
    &mut app.ui.studio.editor.audio
}

pub(super) const PARAMS: &str = concat!(
    "{tab?: \"track\"|\"file\", show?: \"region\"|\"warp\"|\"tune\", inspector?: bool, zero_crossings?: bool, zoom?: samples per point (0: the whole region), ",
    "scale?: \"chromatic\"|a scale of tune.quantize, root?: 0-11, amount?: 0..100} — the Audio Track editor, which the selected ",
    "audio region opens in; `{}` reads it. Reply: the settings"
);

/// The `studio.audio_editor` command.
pub(super) fn command(app: &mut SoundApp, p: &Value) -> Result<Value, String> {
    let given = |key: &str| p.get(key).filter(|v| !v.is_null());
    let flag = |key: &str| given(key).map(|v| v.as_bool().ok_or_else(|| format!("`{key}` must be true or false"))).transpose();
    let number = |key: &str, max: f64| {
        let ok = |v: &Value| v.as_f64().filter(|v| (0.0..=max).contains(v)).ok_or_else(|| format!("`{key}` must be a number from 0 to {max}"));
        given(key).map(ok).transpose()
    };
    let show = given("show").map(|v| parse(&Mode::ALL, Mode::id, v.as_str().unwrap_or(""), "show")).transpose()?;
    let file = match given("tab").map(|v| v.as_str().unwrap_or("")) {
        None => None,
        Some("track") => Some(false),
        Some("file") => Some(true),
        Some(_) => return Err("`tab` must be track or file".into()),
    };
    let (inspector, zero) = (flag("inspector")?, flag("zero_crossings")?);
    let (zoom, root, amount) = (number("zoom", 1e9)?, number("root", 11.0)?, number("amount", 100.0)?);
    let scale = given("scale").and_then(Value::as_str);
    if given("scale").is_some() && !scale.is_some_and(|s| side::scales().any(|x| x.0 == s)) {
        return Err("unknown `scale`".into());
    }
    let ed = state(app);
    ed.show = show.unwrap_or(ed.show);
    ed.file = file.unwrap_or(ed.file);
    ed.inspector = inspector.unwrap_or(ed.inspector);
    ed.zero_crossings = zero.unwrap_or(ed.zero_crossings);
    ed.root = root.map_or(ed.root, |r| r as u8);
    ed.amount = amount.unwrap_or(ed.amount);
    if let Some(s) = scale {
        ed.scale = s.to_owned();
    }
    if let Some(z) = zoom {
        let run = ed.view_mut();
        run.whole = z == 0.0;
        run.per_px = z.max(MOST_IN);
    }
    serde_json::to_value(&*ed).map_err(|e| e.to_string())
}

/// The closest zoom, in samples a point.
const MOST_IN: f64 = 0.05;

/// The region and how it is shown this frame.
struct Shown<'a> {
    track: &'a Track,
    clip: &'a Clip,
    /// The session with the editor's zoom: what draws waveforms reads it.
    view: &'a Session,
    /// The region's rows, right of any keyboard.
    body: Rect,
}

impl Shown<'_> {
    fn x(&self, at: Samples) -> f32 {
        x_of(self.view, self.body, at)
    }

    fn at(&self, x: f32) -> Samples {
        sample_at(self.view, self.body, x)
    }
}

/// The session at the zoom of the editor, copied again only when the document changed.
type View = Option<Arc<((u64, u64), Session)>>;

fn view(app: &SoundApp, ui: &Ui) -> Arc<((u64, u64), Session)> {
    let key = egui::Id::unique("studio_audio_editor_view");
    let stamp = (app.doc_epoch, crate::rendering::shown(app));
    let known = ui.ctx().data_mut(|d| {
        let slot = d.get_temp_mut_or_default::<View>(key);
        slot.take()
    });
    let mut view = known.filter(|v| v.0 == stamp).unwrap_or_else(|| Arc::new((stamp, crate::studio::gestures::shown(app).as_ref().clone())));
    let run = app.ui.studio.editor.audio.view();
    if let Some((_, s)) = Arc::get_mut(&mut view) {
        s.edit.zoom.scroll = run.left.round() as Samples;
        s.edit.zoom.samples_per_px = run.per_px.max(MOST_IN);
    }
    ui.ctx().data_mut(|d| d.insert_temp::<View>(key, Some(Arc::clone(&view))));
    view
}

pub(super) fn show(app: &mut SoundApp, ui: &mut Ui, id: ClipId) {
    let t = Tokens::current();
    let area = ui.max_rect();
    ui.painter().rect_filled(area, 0.0, t.studio.roll_row);
    let s = crate::studio::gestures::shown(app);
    let Some((track, clip)) = s.find_clip(id).and_then(|(tid, c)| s.track(tid).map(|t| (t, c))) else { return };
    let (menu, mut rest) = area.split_top_bottom_at_y(area.min.y + MENU_H);
    menu_row(app, ui, menu, track, clip);
    if app.ui.studio.editor.audio.inspector && rest.width() > SIDE_W + 260.0 {
        let (left, right) = rest.split_left_right_at_x(rest.min.x + SIDE_W);
        side::show(app, ui, left, track, clip);
        ui.painter().vline(left.max.x + 0.5, left.y_range(), Stroke::new(1.0, t.border));
        rest = right.with_min_x(right.min.x + 1.0);
    }
    let whole = file::whole(&s, clip);
    if app.ui.studio.editor.audio.file {
        let (ruler, body) = rest.split_top_bottom_at_y(rest.min.y + RULER_H);
        match whole.filter(|_| body.width() >= 60.0 && body.height() >= 24.0) {
            Some(whole) => file_view(app, ui, track, clip, &whole, (ruler, body)),
            None => file::missing(ui, body),
        }
        return;
    }
    let mode = app.ui.studio.editor.audio.show;
    let (ruler, mut body) = rest.split_top_bottom_at_y(rest.min.y + RULER_H);
    let keys = body.with_max_x(body.min.x + notes::KEYS_W);
    if mode == Mode::Tune {
        body.min.x = keys.max.x;
    }
    if body.width() < 60.0 || body.height() < 24.0 {
        return;
    }
    if !clip.source().is_some_and(|x| s.pool.get(x).is_some()) {
        let say = crate::localization::text("media offline");
        ui.painter().text(body.center(), Align2::CENTER_CENTER, say, crate::theme::regular(12.0), t.text_dim);
        return;
    }
    fit(app, clip, body.width());
    scroll_and_zoom(app, ui, clip, body);
    let view = view(app, ui);
    let shown = Shown { track, clip, view: &view.1, body };
    background(ui, &shown, mode);
    match mode {
        Mode::Region => wave::show(app, ui, &shown),
        Mode::Warp => warp(app, ui, &shown),
        Mode::Tune => notes::show(app, ui, &shown, keys),
    }
    ruler_row(app, ui, &shown, ruler);
    let tempo = &view.1.tempo;
    let rate = view.1.sample_rate;
    let axis = super::clip_grid::markers::Axis {
        x: &|tick| shown.x(clip.start.saturating_add(tempo.tick_to_samples(tick, rate))),
        tick: &|x| tempo.samples_to_ticks(shown.at(x).saturating_sub(clip.start), rate),
    };
    super::clip_grid::markers::show(app, ui, id, (ruler.with_min_x(body.min.x), body), &axis);
    let x = shown.x(app.position());
    if body.x_range().contains(x) {
        ui.painter().line_segment([pos2(x, ruler.min.y), pos2(x, body.max.y)], Stroke::new(1.0, t.studio.playhead));
    }
}

/// The tab with the file behind `clip`; `whole` is that file as a region of its own.
fn file_view(app: &mut SoundApp, ui: &mut Ui, track: &Track, clip: &Clip, whole: &Clip, (ruler, body): (Rect, Rect)) {
    fit(app, whole, body.width());
    scroll_and_zoom(app, ui, whole, body);
    let view = view(app, ui);
    let shown = Shown { track, clip: whole, view: &view.1, body };
    ui.painter().rect_filled(body, 0.0, Tokens::current().studio.roll_row_black);
    file::show(app, ui, &shown, clip);
    file::ruler(ui, &shown, ruler);
}

/// Shows the whole region the first time, and as long as nobody zooms or scrolls.
fn fit(app: &mut SoundApp, clip: &Clip, width: f32) {
    let stamp = (app.doc_epoch, clip.id.0, width.to_bits());
    let ed = state(app);
    let run = ed.view_mut();
    if run.fitted.is_none_or(|f| (f.0, f.1) != (stamp.0, stamp.1)) {
        run.whole = true;
        run.notes = notes::NotesView::default();
        ed.selection = None;
    }
    let run = ed.view_mut();
    run.fitted = Some(stamp);
    let room = f64::from((width - 2.0 * MARGIN).max(1.0));
    if run.whole {
        run.per_px = (clip.length as f64 / room).max(MOST_IN);
        run.left = clip.start as f64 - f64::from(MARGIN) * run.per_px;
    }
}

/// The wheel scrolls; a pinch, or the wheel with Command, zooms. Over notes the wheel also goes up and down.
fn scroll_and_zoom(app: &mut SoundApp, ui: &Ui, clip: &Clip, body: Rect) {
    if !ui.rect_contains_pointer(body) {
        return;
    }
    let (scroll, zoom, alt) = ui.ctx().input_mut(|i| (std::mem::take(&mut i.smooth_scroll_delta), i.zoom_delta(), i.modifiers.alt));
    let at = ui.input(|i| i.pointer.latest_pos()).map_or(0.0, |p| p.x - body.min.x);
    let tune = state(app).show == Mode::Tune && !state(app).file;
    let run = state(app).view_mut();
    if tune {
        run.notes.scroll(scroll.y, if alt { zoom } else { 1.0 });
    }
    if (zoom - 1.0).abs() > 0.001 && !alt {
        zoom_to(run, clip, run.per_px / f64::from(zoom), f64::from(at), body.width());
    }
    if scroll.x != 0.0 {
        run.whole = false;
        run.left -= f64::from(scroll.x) * run.per_px;
    }
    let (from, room) = (clip.start as f64, f64::from(body.width()) * run.per_px);
    if !run.whole {
        run.left = run.left.clamp(from - room * 0.5, clip.end() as f64 - room * 0.5);
    }
}

/// Zooms to `per_px`; what is `at` points from the left stays there.
fn zoom_to(run: &mut Run, clip: &Clip, per_px: f64, at: f64, width: f32) {
    let most = clip.length as f64 / f64::from((width - 2.0 * MARGIN).max(1.0));
    run.whole = per_px >= most;
    let per_px = per_px.clamp(MOST_IN, most.max(MOST_IN));
    run.left += at * (run.per_px - per_px);
    run.per_px = per_px;
}

/// Bars and beats behind the region, and what lies outside it darker.
fn background(ui: &Ui, v: &Shown<'_>, mode: Mode) {
    let t = Tokens::current();
    let p = ui.painter().with_clip_rect(v.body);
    if mode == Mode::Tune {
        return;
    }
    p.rect_filled(v.body, 0.0, t.studio.roll_row_black);
    time_lines(&p, v);
}

/// Bar lines, and the beats between them while there is room.
fn time_lines(p: &egui::Painter, v: &Shown<'_>) {
    let t = Tokens::current();
    let (s, r) = (v.view, v.body);
    let tick = |x: f32| s.tempo.samples_to_ticks(v.at(x).max(0), s.sample_rate);
    let last = tick(r.max.x);
    for bar in (s.tempo.bar_beat_at_tick(tick(r.min.x)).bar..).take(2000) {
        let start = s.tempo.bar_start_tick(bar);
        if start > last {
            break;
        }
        let meter = s.tempo.meter_at_tick(start.max(0));
        let x = |tick: i64| v.x(s.tempo.tick_to_samples(tick, s.sample_rate));
        let beats = x(start + meter.ticks_per_beat()) - x(start) >= 9.0;
        for k in 0..if beats { meter.ticks_per_bar() / meter.ticks_per_beat() } else { 1 } {
            let color = if k == 0 { t.studio.roll_bar_line } else { t.studio.roll_line };
            p.vline(x(start + k * meter.ticks_per_beat()), r.y_range(), Stroke::new(1.0, color));
        }
    }
}

/// Bar numbers, or beats when a bar is wider than the view. A press moves the playhead.
fn ruler_row(app: &mut SoundApp, ui: &Ui, v: &Shown<'_>, r: Rect) {
    let t = Tokens::current();
    ui.painter().rect_filled(r, 0.0, t.ruler_bg);
    let r = r.with_min_x(v.body.min.x);
    let p = ui.painter().with_clip_rect(r);
    let s = v.view;
    let resp = ui.interact(r, ui.scope_id().with("studio_audio_ruler"), Sense::click_and_drag());
    let name = crate::localization::text("Audio editor ruler: click to move the playhead");
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    if (resp.is_pointer_button_down_on() || resp.dragged())
        && let Some(q) = resp.interact_pointer_pos()
    {
        let at = v.at(q.x).max(0);
        if at != app.position() {
            run(app, "studio.locate", &json!({"at": at}));
        }
    }
    let tick = |x: f32| s.tempo.samples_to_ticks(v.at(x).max(0), s.sample_rate);
    let (first, last) = (s.tempo.bar_beat_at_tick(tick(r.min.x)).bar, tick(r.max.x));
    let x = |tick: i64| v.x(s.tempo.tick_to_samples(tick, s.sample_rate));
    let wide = x(s.tempo.bar_start_tick(first + 1)) - x(s.tempo.bar_start_tick(first));
    let every = [1_i64, 2, 4, 8, 16, 32].into_iter().find(|n| wide * *n as f32 >= 40.0).unwrap_or(64);
    let mut bar = first - (first - 1).rem_euclid(every);
    for _ in 0..1000 {
        let start = s.tempo.bar_start_tick(bar);
        if start > last {
            break;
        }
        let label = |at: f32, text: String| {
            p.vline(at, r.y_range(), Stroke::new(1.0, t.ruler_tick));
            p.text(pos2(at + 4.0, r.center().y), Align2::LEFT_CENTER, text, crate::theme::regular(10.5), t.ruler_text);
        };
        label(x(start), bar.to_string());
        let meter = s.tempo.meter_at_tick(start.max(0));
        for k in 1..meter.ticks_per_bar() / meter.ticks_per_beat() {
            let at = x(start + k * meter.ticks_per_beat());
            if wide > 220.0 {
                label(at, format!("{bar} {}", k + 1));
            } else if wide > 56.0 {
                p.vline(at, r.max.y - 5.0..=r.max.y, Stroke::new(1.0, t.ruler_tick));
            }
        }
        bar += every;
    }
    ui.painter().hline(r.x_range(), r.max.y - 0.5, Stroke::new(1.0, t.border));
    show_focus(ui.painter(), r, &resp);
}

/// The waveform of the region in the whole of the body, and its colours.
fn waveform(app: &SoundApp, ui: &Ui, v: &Shown<'_>, clip: &Clip, faded: bool) {
    let r = Rect::from_x_y_ranges(v.x(clip.start)..=v.x(clip.end()), v.body.y_range());
    let (fill, _, wave) = super::regions::colours(clip.color.unwrap_or(v.track.color), false);
    let dim = if faded { 0.25 } else { 1.0 };
    let p = ui.painter().with_clip_rect(v.body);
    p.rect_filled(r, 0.0, fill.gamma_multiply(dim));
    if let Some(audio) = clip.source().and_then(|id| app.engine.session().pool.get(id)) {
        let canvas = crate::waveform::Canvas { painter: &p.with_clip_rect(r.intersect(v.body)), s: v.view, tl: v.body };
        crate::waveform::draw(canvas, clip, audio, v.track.channels(), r.shrink2(vec2(0.0, 5.0)), wave.gamma_multiply(dim));
    }
}

/// The waveform with Warp's transients and markers, or how to get them.
fn warp(app: &mut SoundApp, ui: &mut Ui, v: &Shown<'_>) {
    waveform(app, ui, v, v.clip, false);
    if soundcraft_engine::warp::algorithm(v.track).is_none() {
        hint(ui, v.body, crate::localization::text("Warp is off for this track. Pick an algorithm above to stretch its regions."));
        return;
    }
    if soundcraft_engine::warp::in_folder(v.clip) {
        hint(ui, v.body, crate::localization::text("This region is part of a take folder. Flatten the folder to warp it."));
        return;
    }
    let r = Rect::from_x_y_ranges(v.x(v.clip.start)..=v.x(v.clip.end()), v.body.y_range());
    points::show(app, ui, v.track, v.clip, points::Place { view: v.view, tl: v.body, body: r, edits: true }, "studio_audio_warp");
}

/// A line of text over the middle of the editor.
fn hint(ui: &Ui, r: Rect, say: &str) {
    let t = Tokens::current();
    let p = ui.painter().with_clip_rect(r);
    let galley = p.layout(say.to_owned(), crate::theme::regular(12.0), t.text, (r.width() - 40.0).max(40.0));
    let at = Rect::from_center_size(r.center(), galley.size() + vec2(20.0, 12.0));
    p.rect(at, 5.0, t.panel_bg, Stroke::new(1.0, t.border), egui::StrokeKind::Inside);
    p.galley(at.min + vec2(10.0, 6.0), galley, t.text);
    ui.interact(at, ui.scope_id().with("studio_audio_hint"), Sense::hover()).widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, say));
}

fn menu_row(app: &mut SoundApp, ui: &mut Ui, r: Rect, track: &Track, clip: &Clip) {
    let t = Tokens::current();
    let text = crate::localization::text;
    ui.painter().rect_filled(r, 0.0, t.studio.menu_row);
    ui.painter().hline(r.x_range(), r.max.y - 0.5, Stroke::new(1.0, t.border));
    let inner = r.shrink2(vec2(6.0, 3.0));
    let mut left =
        ui.new_child(egui::UiBuilder::new().id_salt("audio_menu").max_rect(inner).layout(egui::Layout::left_to_right(egui::Align::Center)));
    left.set_clip_rect(r);
    left.spacing_mut().item_spacing.x = 3.0;
    let ed = &app.ui.studio.editor.audio;
    let (mode, inspector, zero, in_file) = (ed.show, ed.inspector, ed.zero_crossings, ed.file);
    let toggle = |ui: &mut Ui, w: f32, label: &str, on: bool, name: &str| {
        let (at, _) = ui.allocate_exact_size(vec2(w, 19.0), Sense::hover());
        letter(ui, at, label, on, false, t.accent, name).on_hover_text(name).clicked()
    };
    if side::toggle(&mut left, inspector) {
        run(app, "studio.audio_editor", &json!({"inspector": !inspector}));
    }
    left.add_space(3.0);
    menu_button(&mut left, text("Functions"), text("Functions menu of the audio editor"), |ui| {
        if in_file { file::functions(app, ui, clip) } else { functions(app, ui, clip, mode) }
    });
    left.add_space(6.0);
    let modes: &[_] =
        if in_file { &[] } else { &[(Mode::Warp, "Warp", "Show transients and Warp markers"), (Mode::Tune, "Tune", "Show the notes of one voice")] };
    for &(own, label, name) in modes {
        if toggle(&mut left, 48.0, text(label), mode == own, text(name)) {
            let next = if mode == own { Mode::Region } else { own };
            run(app, "studio.audio_editor", &json!({"show": next.id()}));
        }
    }
    left.add_space(6.0);
    if mode != Mode::Region && !in_file {
        let shown = soundcraft_engine::warp::algorithm(track).map_or(text("Off"), |a| text(a.label()));
        let name = crate::localized_format!("Warp algorithm of {track}: {algorithm}", track = track.name, algorithm = shown);
        menu_button(&mut left, &crate::localized_format!("Warp: {algorithm}", algorithm = shown), &name, |ui| {
            super::warp::algorithms(app, ui, track)
        });
    } else if toggle(&mut left, 100.0, text("Zero Crossings"), zero, text("Trims, fades and selections go to the nearest zero crossing")) {
        run(app, "studio.audio_editor", &json!({"zero_crossings": !zero}));
    }
    let taken = left.min_rect().max.x + 10.0;
    let mut right = ui.new_child(
        egui::UiBuilder::new().id_salt("audio_zoom").max_rect(inner.with_min_x(taken)).layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    right.set_clip_rect(r.with_min_x(taken));
    let whole = if in_file { file::whole(app.engine.session(), clip) } else { None };
    zoom_slider(app, &mut right, whole.as_ref().unwrap_or(clip));
    let room = r.with_min_x(taken).with_max_x((right.min_rect().min.x - 10.0).max(taken));
    let p = ui.painter().with_clip_rect(room);
    p.text(pos2(taken, r.center().y), Align2::LEFT_CENTER, whole.as_ref().map_or(&clip.name, |w| &w.name), crate::theme::regular(11.5), t.text_dim);
}

/// The zoom, from the whole region to 64 samples a point.
fn zoom_slider(app: &mut SoundApp, ui: &mut Ui, clip: &Clip) {
    let Some((.., width)) = app.ui.studio.editor.audio.view().fitted else { return };
    let width = f32::from_bits(width);
    let least = (clip.length as f64 / f64::from((width - 2.0 * MARGIN).max(1.0))).max(1.0);
    let most = 4.0f64.min(least * 0.5);
    let run = state(app).view_mut();
    let mut v = (least / run.per_px.max(MOST_IN)).max(1.0);
    ui.spacing_mut().slider_width = 90.0;
    let name = crate::localization::text("Audio editor zoom");
    let slider = egui::Slider::new(&mut v, 1.0..=least / most).show_value(false).logarithmic(true);
    if crate::widgets::add_slider(ui, slider).accessible_name(name).on_hover_text(name).changed() {
        zoom_to(run, clip, least / v, f64::from(width) * 0.5, width);
    }
}

/// An item that runs a command.
fn item(app: &mut SoundApp, ui: &mut Ui, enabled: bool, label: &str, key: &str, command: &str, params: &Value) {
    if ui.add_enabled(enabled, egui::Button::new(crate::localization::text(label)).shortcut_text(key)).clicked() {
        run(app, command, params);
        ui.close();
    }
}

fn functions(app: &mut SoundApp, ui: &mut Ui, clip: &Clip, mode: Mode) {
    let c = json!({"clip": clip.id.0});
    match mode {
        Mode::Region => {
            let at = app.position();
            let inside = at > clip.start && at < clip.end();
            item(app, ui, inside, "Trim Start to Playhead", "", "edit.trim_clip", &json!({"clip": clip.id.0, "start": at}));
            item(app, ui, inside, "Trim End to Playhead", "", "edit.trim_clip", &json!({"clip": clip.id.0, "end": at}));
        }
        Mode::Warp => {
            item(app, ui, true, "Detect Transients Again", "", "warp.detect", &c);
            item(app, ui, true, "Slice at Transients", "", "warp.slice", &c);
            item(app, ui, true, "Remove All Warp Markers", "", "warp.reset", &c);
        }
        Mode::Tune => notes::functions(app, ui, clip),
    }
}

/// `at`, on a zero crossing of the region when the editor snaps to them.
fn on_zero(app: &SoundApp, clip: &Clip, at: Samples) -> Samples {
    if !app.ui.studio.editor.audio.zero_crossings {
        return at;
    }
    soundcraft_engine::cmd::source_file::zero_crossing(app.engine.session(), clip, at).unwrap_or(at)
}

/// Whether `p` is near the vertical line at `x`.
fn near(p: Pos2, x: f32) -> bool {
    (p.x - x).abs() <= 6.0
}
