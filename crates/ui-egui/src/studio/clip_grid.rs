//! The Clip Grid beside or in place of the tracks area: a column of cells for each scene, in the rows of the tracks. What
//! is in it and what plays are the engine's (`grid.*` commands); this draws it and says where it goes.

pub(crate) mod bounce;
mod cell;
pub(crate) mod drag;
mod face;
pub(crate) mod files;
pub(super) mod inspector;
pub(super) mod markers;
mod menu;
pub(crate) mod pads;
mod scenes;

use super::controls::menu_button;
use super::icons::{self, Icon};
use super::state::Edge;
use crate::SoundApp;
use crate::edit_window::Column;
use crate::theme::Tokens;
use crate::widgets::show_focus;
use egui::{Align2, Color32, Id, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use serde_json::{Value, json};
use soundcraft_engine::grid::{cell_in, scenes};
use soundcraft_mix::{Quantize, TrackState, global_quantize, has_cells};
use soundcraft_model::{ClipId, Session, Track, TrackId};

/// The width of a scene's column, with the gap to the next.
const CELL_W: f32 = 92.0;
/// The scene triggers under the cells.
const FOOT_H: f32 = 36.0;
/// The buttons beside the cells that switch each track.
const SIDE_W: f32 = 30.0;
/// The lanes are out of sight there while the tracks area is hidden.
const ASIDE: f32 = 20_000.0;

/// What the Studio layout remembers of the grid.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct GridState {
    pub shown: bool,
    /// The grid takes the place of the tracks area.
    pub alone: bool,
    /// Its width beside the tracks area.
    pub width: f32,
    /// Cells are drawn as waveforms and notes, not as discs.
    pub waveforms: bool,
    #[serde(skip)]
    scroll: f32,
    /// Where the last frame drew the cells.
    #[serde(skip)]
    cells: Option<Rect>,
    /// The track and scene the arrow keys go on from.
    #[serde(skip)]
    cursor: Option<(TrackId, u64)>,
    /// The widget of the cell there, once it has the keyboard.
    #[serde(skip)]
    keyboard: Option<Id>,
    /// The cursor's cell takes the keyboard when it is drawn next.
    #[serde(skip)]
    take_focus: bool,
    /// The cell being dragged.
    #[serde(skip)]
    dragged: Option<ClipId>,
    /// The cells that were pressed, while one of them plays only as long as it is held.
    #[serde(skip)]
    held: Vec<ClipId>,
    /// The scene whose name is being typed.
    #[serde(skip)]
    renaming: Option<(u64, String)>,
    /// What the next pad that is hit is for.
    #[serde(skip)]
    learning: Option<(Option<TrackId>, Option<u64>)>,
}

impl Default for GridState {
    fn default() -> Self {
        Self {
            shown: false,
            alone: false,
            width: 420.0,
            waveforms: false,
            scroll: 0.0,
            cells: None,
            cursor: None,
            keyboard: None,
            take_focus: false,
            dragged: None,
            held: Vec::new(),
            renaming: None,
            learning: None,
        }
    }
}

impl GridState {
    /// Whether the tracks area shows.
    pub fn tracks(&self) -> bool {
        !(self.shown && self.alone)
    }
}

/// Where the parts of the grid go in the tracks area's body.
pub(super) struct Place {
    pub tracks: bool,
    shown: bool,
    /// The whole body, and where the headers end and the lanes would begin.
    body: Rect,
    left: f32,
    right: f32,
    top: f32,
}

impl Place {
    pub(super) fn of(app: &SoundApp, body: Rect, header_w: f32, ruler_h: f32) -> Self {
        let st = &app.ui.studio;
        let (shown, tracks) = (st.grid.shown, st.grid.tracks());
        let left = body.min.x + header_w;
        let right = match (shown, tracks) {
            (false, _) => left,
            // The tracks keep some room.
            (true, true) => left + st.size(Edge::Grid).min(body.width() - header_w - 160.0).max(0.0),
            (true, false) => body.max.x - 12.0,
        };
        Self { tracks, shown, body, left, right, top: body.min.y + ruler_h }
    }

    /// `body` without the scene triggers under it.
    pub(super) fn over_foot(&self, body: Rect) -> Rect {
        body.with_max_y(body.max.y - if self.shown { FOOT_H - 14.0 } else { 0.0 })
    }

    /// The lanes in `body`, over their scrollbar.
    pub(super) fn lanes(&self, body: Rect) -> Rect {
        let lanes = Rect::from_min_max(pos2(self.right, self.top), body.max - vec2(12.0, 14.0));
        if self.tracks { lanes } else { lanes.with_min_x(self.left).translate(vec2(ASIDE, 0.0)) }
    }

    /// The columns between the headers and the lanes: the one the grid is drawn over.
    pub(super) fn column(&self) -> Vec<Column> {
        let w = if self.tracks { self.right - self.left } else { ASIDE };
        if self.shown { vec![("grid", "", "", w)] } else { Vec::new() }
    }
}

fn run(app: &mut SoundApp, id: &str, params: Value) -> Option<Value> {
    app.run(id, params).map_err(|e| app.ui.say(crate::localization::error_text(&e))).ok()
}

/// Whether a cell has the keyboard: Space still plays then, and Enter starts the cell.
pub(crate) fn has_keyboard(ctx: &egui::Context) -> bool {
    ctx.memory(|m| m.focused()).is_some_and(|id| ctx.data(|d| d.get_temp::<Id>(cell::focused_key())) == Some(id))
}

/// Runs an Edit command on the cell that has the keyboard. False when it isn't the grid's.
pub(crate) fn takes(app: &mut SoundApp, id: &str) -> bool {
    let grid = &app.ui.studio.grid;
    let focused = app.docking_context.as_ref().is_some_and(|ctx| ctx.memory(|m| m.focused()) == grid.keyboard);
    let Some((track, scene)) = grid.cursor.filter(|_| grid.shown && grid.keyboard.is_some() && focused) else { return false };
    let here = app.engine.session().track(track).and_then(|t| cell_in(t, scene)).map(|(c, _)| c.id);
    match id {
        "edit.copy" | "edit.cut" | "edit.clear" | "edit.paste" => menu::edit(app, id, track, scene, here),
        "edit.duplicate" => menu::duplicate(app, track, scene, here),
        // The key that imports audio adds it to the cell here.
        "file.import_audio" => drop(run(app, "studio.cell_file_dialog", json!({}))),
        _ => return false,
    }
    true
}

pub(super) fn params_doc(id: &str) -> Option<&'static str> {
    Some(match id {
        "studio.clip_grid" => "{value?: bool} — shows the Clip Grid, or hides it; toggles without `value`. Reply: {grid, tracks}",
        "studio.tracks_area" => "{value?: bool} — hides the tracks area, so that the Clip Grid takes its place, or shows it. Reply: {grid, tracks}",
        "studio.cell_file_dialog" => "{} — asks for an audio or MIDI file for the selected cell of the Clip Grid. Reply: {cell}",
        "studio.clip_grid_style" => "{style?: \"disc\"|\"waveform\"} — how cells are drawn; the other way without `style`. Reply: {style}",
        _ => return None,
    })
}

pub(super) fn command(app: &mut SoundApp, id: &str, p: &Value) -> Option<Result<Value, String>> {
    let value = p.get("value").and_then(Value::as_bool);
    if id == "studio.cell_file_dialog" {
        return Some(files::ask(app));
    }
    let grid = &mut app.ui.studio.grid;
    match id {
        "studio.clip_grid" => {
            grid.shown = value.unwrap_or(!grid.shown);
            grid.alone &= grid.shown;
        }
        "studio.tracks_area" => {
            grid.alone = !value.unwrap_or(!grid.tracks());
            grid.shown |= grid.alone;
        }
        "studio.clip_grid_style" => {
            grid.waveforms = match p.get("style").map(|s| s.as_str()) {
                None => !grid.waveforms,
                Some(Some("disc")) => false,
                Some(Some("waveform")) => true,
                Some(_) => return Some(Err("`style` must be \"disc\" or \"waveform\"".into())),
            };
            return Some(Ok(json!({"style": if grid.waveforms { "waveform" } else { "disc" }})));
        }
        _ => return None,
    }
    Some(Ok(json!({"grid": grid.shown, "tracks": grid.tracks()})))
}

/// The two switches in the local bar.
pub(super) fn view_buttons(app: &mut SoundApp, ui: &mut Ui) {
    let t = Tokens::current();
    let (grid, tracks) = (app.ui.studio.grid.shown, app.ui.studio.grid.tracks());
    for (icon, on, label, id) in
        [(Icon::ClipGrid, grid, "Show Clip Grid", "studio.clip_grid"), (Icon::TracksArea, tracks, "Show Tracks Area", "studio.tracks_area")]
    {
        let (r, resp) = ui.allocate_exact_size(vec2(26.0, 19.0), Sense::click());
        let name = crate::localization::text(label);
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, name));
        if on || resp.hovered() {
            ui.painter().rect_filled(r, 4.0, if on { t.accent } else { t.button });
        }
        icons::draw(ui.painter(), r.shrink(1.0), icon, if on { t.ink_on(t.accent) } else { t.text });
        show_focus(ui.painter(), r, &resp);
        let tip = super::keys::chord_of(id, &json!({})).map_or_else(|| name.to_owned(), |keys| format!("{name} ({keys})"));
        if resp.on_hover_text(tip).clicked() {
            run(app, id, json!({}));
        }
    }
    ui.add_space(8.0);
}

/// The scene a region of the tracks area is copied to: the cursor's, or the first one that is empty on its track.
pub(super) fn free_scene(app: &SoundApp) -> Option<u64> {
    let s = app.engine.session();
    let track = s.edit.selected_clips.first().and_then(|c| s.find_clip(*c)).and_then(|(t, _)| s.track(t))?;
    if !has_cells(track.kind) {
        return None;
    }
    scenes(s).iter().map(|x| x.id).find(|x| cell_in(track, *x).is_none())
}

/// How a track stands in the grid.
fn state(app: &SoundApp, t: TrackId) -> TrackState {
    app.engine.grid_feed().track(t).unwrap_or_default()
}

/// Whether what waits is lit now, in its blinking.
fn blink(ui: &Ui) -> bool {
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(60));
    ui.input(|i| i.time).rem_euclid(0.5) < 0.25
}

/// Draws the grid over the rows the timeline laid out, and marks the lanes of the tracks that play their cells.
pub(super) fn show(app: &mut SoundApp, ui: &mut Ui, place: &Place, tl: Rect) {
    cell::release(app, ui);
    let s = app.engine.session_arc();
    let rows: Vec<(TrackId, Rect)> = app.edit_layout.rows.iter().map(|(id, r)| (TrackId(*id), crate::edit_window::rect(*r))).collect();
    if place.tracks {
        lanes(app, ui, &s, &rows, tl);
    }
    if !place.shown {
        app.ui.studio.grid.cells = None;
        return;
    }
    let t = Tokens::current();
    let all = Rect::from_min_max(pos2(place.left, tl.min.y), pos2(place.right, tl.max.y));
    let (cells, side) = all.split_left_right_at_x((all.max.x - SIDE_W).max(all.min.x));
    let columns = scenes(&s);
    app.ui.studio.grid.cells = Some(cells);
    let width = columns.len() as f32 * CELL_W + scenes::ADD_W;
    scroll(app, ui, all, (width - cells.width()).max(0.0));
    head(app, ui, &s, Rect::from_min_max(pos2(all.min.x, place.body.min.y), pos2(place.right, all.min.y)));

    let mut child = ui.new_child(egui::UiBuilder::new().id_salt("clip_grid").max_rect(all));
    child.set_clip_rect(all.intersect(ui.clip_rect()));
    let ui_cells = &mut child;
    ui_cells.painter().rect_filled(all, 0.0, t.playlist_bg);
    if rows.is_empty() {
        let hint = crate::localization::text("Tracks have their cells here. Add a track to begin.");
        let galley = ui_cells.painter().layout(hint.to_owned(), crate::theme::regular(12.0), t.text_dim, all.width() - 24.0);
        ui_cells.painter().galley(all.min + vec2(12.0, 16.0), galley, t.text_dim);
    }
    cell::keep_cursor(app, &s, &rows, &columns);
    let x0 = cells.min.x - app.ui.studio.grid.scroll;
    for (id, row) in &rows {
        let Some(track) = s.track(*id).filter(|_| row.max.y > all.min.y && row.min.y < all.max.y) else { continue };
        let row = row.with_max_y(row.min.y + app.engine.shown_height(track).points().min(row.height()));
        ui_cells.painter().hline(all.x_range(), row.max.y + 0.5, Stroke::new(1.0, t.border));
        if !has_cells(track.kind) {
            ui_cells.painter().rect_filled(row.with_min_x(all.min.x).with_max_x(all.max.x), 0.0, t.panel_bg);
            continue;
        }
        let state = state(app, *id);
        let mut inner = ui_cells.new_child(egui::UiBuilder::new().id_salt(("row", id.0)).max_rect(cells));
        inner.set_clip_rect(cells.intersect(ui_cells.clip_rect()));
        for (i, scene) in columns.iter().enumerate() {
            let r = Rect::from_min_size(pos2(x0 + i as f32 * CELL_W, row.min.y), vec2(CELL_W, row.height()));
            if r.max.x > cells.min.x && r.min.x < cells.max.x {
                let title = scenes::title(&columns, scene.id);
                cell::show(app, &mut inner, &cell::Here { s: &s, track, scene: scene.id, title: &title, r: r.shrink2(vec2(2.0, 2.5)), state });
            }
        }
        side_buttons(app, ui_cells, track, state, Rect::from_x_y_ranges(side.x_range(), row.y_range()));
    }
    ui.painter().vline(side.min.x - 0.5, all.y_range(), Stroke::new(1.0, t.border));
    ui.painter().vline(place.left - 0.5, all.y_range(), Stroke::new(1.0, t.border));
    let foot = Rect::from_min_max(pos2(place.body.min.x, tl.max.y), place.body.max);
    scenes::foot(app, ui, &columns, foot, cells);
    if place.tracks {
        super::splitter(app, ui, Edge::Grid, Rect::from_min_max(pos2(place.left, place.body.min.y), pos2(place.right, foot.max.y)), place.body);
    } else {
        let bar = Rect::from_min_max(pos2(place.right, tl.min.y), pos2(place.body.max.x, tl.max.y));
        crate::edit_window::vscrollbar(app, ui, bar, tl.height());
    }
}

/// The wheel along the scenes. What it takes, the timeline under the same wheel doesn't get in the next frame.
fn scroll(app: &mut SoundApp, ui: &Ui, area: Rect, most: f32) {
    let grid = &mut app.ui.studio.grid;
    if ui.rect_contains_pointer(area) {
        grid.scroll -= ui.input(|i| i.smooth_scroll_delta.x);
    }
    grid.scroll = grid.scroll.clamp(0.0, most);
}

/// Whether the wheel's sideways part is the grid's, so that the timeline stays.
pub(crate) fn has_wheel(app: &SoundApp, p: egui::Pos2) -> bool {
    app.ui.studio.grid.cells.is_some_and(|r| crate::studio::on(app) && r.x_range().contains(p.x))
}

/// Over the cells: when they start, how they look, and recording what is played.
fn head(app: &mut SoundApp, ui: &mut Ui, s: &Session, r: Rect) {
    let t = Tokens::current();
    let text = crate::localization::text;
    ui.painter().rect_filled(r, 0.0, t.studio.menu_row);
    ui.painter().hline(r.x_range(), r.max.y - 0.5, Stroke::new(1.0, t.border));
    ui.painter().vline(r.min.x - 0.5, r.y_range(), Stroke::new(1.0, t.border));
    let mut bar = ui.new_child(
        egui::UiBuilder::new().id_salt("grid_head").max_rect(r.shrink2(vec2(6.0, 4.0))).layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    bar.set_clip_rect(r.intersect(ui.clip_rect()));
    bar.spacing_mut().item_spacing.x = 4.0;
    let ui = &mut bar;
    let now = global_quantize(s);
    let name = crate::localized_format!("Quantize start: {value}", value = quantize_text(now, now));
    menu_button(ui, &crate::localized_format!("Start: {value}", value = quantize_text(now, now)), &name, |ui| {
        for (id, q) in Quantize::ALL {
            if ui.selectable_label(q == now, quantize_text(q, now)).clicked() {
                run(app, "grid.set_quantize", json!({"quantize": id}));
                ui.close();
            }
        }
    });
    let waveforms = app.ui.studio.grid.waveforms;
    if switch(ui, Icon::Disc, !waveforms, t.accent, text("Show cells as discs")) {
        run(app, "studio.clip_grid_style", json!({}));
    }
    menu_button(ui, text("Pads"), text("Pads of a MIDI controller"), |ui| pads::whole(app, ui));
    let on = app.engine.grid_recording();
    let (dot, resp) = ui.allocate_exact_size(vec2(24.0, 22.0), Sense::click());
    let name = text("Record the performance into the tracks area");
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, name));
    if on || resp.hovered() {
        ui.painter().rect_filled(dot, 4.0, if on { t.studio.record_on } else { t.button_hi });
    }
    let ink = if on { t.ink_on(t.studio.record_on) } else { t.studio.record_on };
    ui.painter().circle_stroke(dot.center(), 6.5, Stroke::new(1.5, ink));
    ui.painter().circle_filled(dot.center(), 3.5, ink);
    show_focus(ui.painter(), dot, &resp);
    if resp.on_hover_text(name).clicked()
        && let Some(done) = run(app, "grid.record", json!({}))
    {
        let n = done["clips"].as_array().map_or(0, Vec::len);
        let told = match done["recording"].as_bool() {
            Some(true) => text("Recording what the Clip Grid plays").to_owned(),
            _ if n == 0 => text("No cell played, so nothing was written").to_owned(),
            _ => crate::localized_format!("Regions written into the tracks area: {n}", n = n),
        };
        app.ui.say(told);
    }
}

/// A small icon button that is on or off.
fn switch(ui: &mut Ui, icon: Icon, on: bool, lit: Color32, name: &str) -> bool {
    let t = Tokens::current();
    let (r, resp) = ui.allocate_exact_size(vec2(24.0, 22.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, name));
    if on || resp.hovered() {
        ui.painter().rect_filled(r, 4.0, if on { lit } else { t.button_hi });
    }
    icons::draw(ui.painter(), r.shrink2(vec2(3.0, 2.0)), icon, if on { t.ink_on(lit) } else { t.text });
    show_focus(ui.painter(), r, &resp);
    resp.on_hover_text(name).clicked()
}

/// What a quantize is called; the session's own names `global`.
fn quantize_text(q: Quantize, global: Quantize) -> String {
    let text = crate::localization::text;
    match q {
        Quantize::Off => text("Off").to_owned(),
        Quantize::CellEnd => text("At Cell End").to_owned(),
        Quantize::Bars(1) => text("1 Bar").to_owned(),
        Quantize::Bars(n) => crate::localized_format!("{n} Bars", n = n),
        Quantize::Note(_) => q.id().to_owned(),
        Quantize::Global => crate::localized_format!("Global ({value})", value = quantize_text(global, Quantize::Off)),
    }
}

/// Beside a track's cells: what it plays, and its stop.
fn side_buttons(app: &mut SoundApp, ui: &mut Ui, track: &Track, state: TrackState, r: Rect) {
    let t = Tokens::current();
    ui.painter().rect_filled(r, 0.0, t.panel_bg2);
    let two = r.height() >= 52.0;
    let at = |k: f32| Rect::from_center_size(pos2(r.center().x, r.min.y + r.height() * k), vec2(24.0, 24.0));
    let lit = state.cells != (state.switching && blink(ui));
    let name = if state.cells {
        crate::localized_format!("{track} plays its cells: switch to its regions", track = track.name)
    } else {
        crate::localized_format!("{track} plays its regions: switch to its cells", track = track.name)
    };
    let place = at(if two { 0.28 } else { 0.5 });
    let resp = ui.interact(place, ui.scope_id().with(("grid_plays", track.id.0)), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, state.cells, &name));
    let fill = if lit {
        t.accent
    } else if resp.hovered() {
        t.button_hi
    } else {
        t.button
    };
    ui.painter().rect(place, 4.0, fill, Stroke::new(1.0, t.button_border), StrokeKind::Inside);
    let icon = if state.cells { Icon::ClipGrid } else { Icon::TracksArea };
    icons::draw(ui.painter(), place.shrink(4.0), icon, if lit { t.ink_on(t.accent) } else { t.text });
    show_focus(ui.painter(), place, &resp);
    if resp.on_hover_text(name).clicked() {
        run(app, "grid.activate", json!({"track": track.id.0}));
    }
    if two {
        let r = at(0.72);
        let name = crate::localized_format!("Stop the cell of {track}", track = track.name);
        let resp = ui.interact(r, ui.scope_id().with(("grid_stop", track.id.0)), Sense::click());
        let busy = state.playing.is_some() || state.queued.is_some() || state.held.is_some();
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, busy, &name));
        if resp.hovered() && busy {
            ui.painter().rect_filled(r, 4.0, t.button_hi);
        }
        icons::draw(ui.painter(), r.shrink(6.0), Icon::Stop, if busy { t.text } else { t.text_dim.gamma_multiply(0.5) });
        show_focus(ui.painter(), r, &resp);
        if resp.clicked() && busy {
            run(app, "grid.stop", json!({"track": track.id.0}));
        }
        resp.context_menu(|ui| pads::items(app, ui, (Some(track.id), None)));
        resp.on_hover_text(name);
    }
}

/// Dims the regions of the tracks that play their cells, with a button that brings them back.
fn lanes(app: &mut SoundApp, ui: &mut Ui, s: &Session, rows: &[(TrackId, Rect)], tl: Rect) {
    let t = Tokens::current();
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt("grid_lanes").max_rect(tl));
    child.set_clip_rect(tl.intersect(ui.clip_rect()));
    for (id, row) in rows {
        let lane = row.with_min_x(tl.min.x).with_max_x(tl.max.x);
        if !lane.intersects(tl) || !state(app, *id).cells {
            continue;
        }
        let Some(track) = s.track(*id) else { continue };
        let veil = t.playlist_bg;
        child.painter().rect_filled(lane, 0.0, Color32::from_rgba_unmultiplied(veil.r(), veil.g(), veil.b(), 170));
        let high = (lane.height() - 2.0).clamp(12.0, 24.0);
        let r = Rect::from_min_size(lane.min + vec2(6.0, ((lane.height() - high) * 0.5).min(4.0)), vec2(24.0, high));
        let name = crate::localized_format!("{track} plays its cells: switch to its regions", track = track.name);
        let resp = child.interact(r, child.scope_id().with(("grid_back", id.0)), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
        let fill = if resp.hovered() { t.button_hi } else { t.button };
        child.painter().rect(r, 4.0, fill, Stroke::new(1.0, t.button_border), StrokeKind::Inside);
        icons::draw(child.painter(), r.shrink(3.0), Icon::ToTracks, t.text);
        show_focus(child.painter(), r, &resp);
        if resp.on_hover_text(name).clicked() {
            run(app, "grid.activate", json!({"track": id.0, "plays": "regions"}));
        }
    }
}

/// A line of text in `r`, as much of it as fits.
fn line(ui: &Ui, r: Rect, text: &str, font: egui::FontId, ink: Color32) {
    let shown = crate::name_fit::fit_to(ui.painter(), text, &font, r.width());
    ui.painter().with_clip_rect(r.intersect(ui.clip_rect())).text(pos2(r.min.x, r.center().y), Align2::LEFT_CENTER, shown, font, ink);
}
