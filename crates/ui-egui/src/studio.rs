//! The Studio layout: one window with the tracks in the middle and panes that open around them.
//!
//! Each pane is a module with a `show(app, ui)` that fills the `Ui` it is given. This one places them, from the sizes and
//! visibility in [`StudioState`], and draws the edges between them. `docs/studio/architecture.md` says which file owns
//! what and how to add a pane, a command or a key.

pub(crate) mod actions;
pub(crate) mod arrange;
pub(crate) mod audio_editor;
pub(crate) mod auto_select;
pub(crate) mod automation;
mod automation_fields;
mod bottom;
pub(crate) mod bounce;
mod chord_track;
pub(crate) mod clip_grid;
pub(crate) mod commands;
mod control_bar;
mod controls;
pub(crate) mod cycle;
pub(crate) mod drop_choice;
mod editors;
pub(crate) mod gestures;
pub(crate) mod global;
pub(crate) mod hardware;
mod icons;
mod inspector;
pub mod keys;
pub(crate) mod lane_menu;
pub(crate) mod lanes;
mod library;
pub(crate) mod loop_browser;
pub(crate) mod menus;
mod midifx_ui;
mod mixer;
pub(crate) mod multi;
pub(crate) mod new_tracks;
mod piano_roll;
pub(crate) mod plugin_bar;
pub(crate) mod pointer;
pub(crate) mod project;
mod quick_controls;
mod region_inspector;
pub(crate) mod regions;
pub(crate) mod repeat;
mod right;
mod setting_menu;
pub(crate) mod slot_clicks;
pub(crate) mod solo;
pub(crate) mod stack_dialog;
mod state;
mod step_sequencer;
pub(crate) mod tools;
pub(crate) mod track_header;
pub(crate) mod track_menu;
pub(crate) use piano_roll::take_key as piano_roll_take_key;
mod strip;
pub(crate) mod takes;
mod track_icons;
mod track_inspector;
mod transport_extras;
pub(crate) mod typing;
mod value;
pub(crate) mod warp;
pub(crate) mod wheel;
pub(crate) use step_sequencer::has_keyboard as step_sequencer_has_keyboard;

pub use clip_grid::GridState;
pub use clip_grid::bounce::GridBounce;
pub use gestures::Drag;
pub use state::{Bottom, Edge, LayoutStyle, Pane, Right, StudioState};
pub use tools::ArrangeTool;

use crate::theme::Tokens;
use crate::{MainWindow, SoundApp};
use egui::{Rect, Sense, Ui, pos2, vec2};
use serde_json::json;

/// The View menu's items for the layouts; the leaf is the layout.
pub(crate) const MENU_ITEMS: &[(&str, &str)] =
    &[("View > Interface Layout > Studio", "ui.layout"), ("View > Interface Layout > Classic", "ui.layout")];

const CONTROL_BAR_H: f32 = 54.0;
const TOOLBAR_H: f32 = 42.0;
/// The tracks never get less than this, whatever the panes around them ask for.
const ARRANGE_MIN: egui::Vec2 = vec2(420.0, 200.0);

/// Record-enables the selected audio or instrument track, when there is exactly one. Whether it did.
pub(crate) fn arm_selected(app: &mut crate::SoundApp) -> bool {
    let session = app.engine.session();
    let [id] = session.edit.selected_tracks[..] else { return false };
    let records = session.track(id).is_some_and(|t| !t.inactive && (t.kind.is_midi() || t.kind == soundcraft_model::TrackKind::Audio));
    records && app.run("mix.record_arm", serde_json::json!({"tracks": [id.0], "value": true})).is_ok()
}

/// Whether the main window draws the Studio layout.
pub(crate) fn on(app: &SoundApp) -> bool {
    app.ui.layout == LayoutStyle::Studio
}

/// Keep the parts of the interface state the layouts share in step, before a frame's keys and widgets.
pub(crate) fn follow(app: &mut SoundApp) {
    // Recording over a region in this layout stacks takes in a folder.
    app.engine.prefers_take_folders = on(app);
    app.engine.pastes_at_playhead = on(app);
    if !on(app) {
        return;
    }
    app.engine.start_studio_session();
    // There is one window: asking for the Mix window opens the mixer in it.
    if app.ui.window == MainWindow::Mix {
        app.ui.window = MainWindow::Edit;
        app.ui.studio.set_shown(Pane::Bottom(Bottom::Mixer), true);
    }
    if app.ui.show_memory_locations {
        app.ui.show_memory_locations = false;
        app.ui.studio.set_shown(Pane::Right(Right::ListEditors), true);
        app.ui.studio.list_tab = right::MARKERS_TAB;
    }
    let clips = app.ui.show_clip_list;
    if app.ui.studio.clips_seen.replace(clips).is_some_and(|seen| seen != clips) {
        app.ui.studio.set_shown(Pane::Right(Right::FileBrowser), clips);
        app.ui.studio.browser_tab = 0;
    }
    // Whatever opens the MIDI editor (a double-click on a region, a menu) opens the editors, and the other way round.
    if app.ui.show_midi_editor != app.ui.studio.midi_seen {
        app.ui.studio.set_shown(Pane::Bottom(Bottom::Editors), app.ui.show_midi_editor);
        app.ui.studio.midi_seen = app.ui.show_midi_editor;
    } else {
        hand_midi_editor_over(app);
    }
    // The left-click tool is the layout's own: a document that opens with another Edit tool takes it, and a tool chosen
    // later, from a menu or a key, is taken over.
    let (document, tool) = (app.doc_epoch, app.engine.session().edit.tool);
    match app.ui.studio.tool_seen {
        Some((seen, before)) if seen == document && before != tool => app.ui.studio.tool = ArrangeTool::of_engine(tool),
        Some((seen, _)) if seen == document => {}
        _ if app.ui.studio.tool.engine() != tool => {
            let _ = app.run("edit.tool", json!({"tool": app.ui.studio.tool.engine().id()}));
        }
        _ => {}
    }
    app.ui.studio.tool_seen = Some((document, app.engine.session().edit.tool));
}

/// The MIDI editor is open exactly while the editors show.
fn hand_midi_editor_over(app: &mut SoundApp) {
    let open = app.ui.studio.bottom == Some(Bottom::Editors);
    app.ui.show_midi_editor = open;
    app.ui.studio.midi_seen = open;
}

pub(crate) fn show(app: &mut SoundApp, ui: &mut Ui) {
    let t = Tokens::current();
    app.docking_context = Some(ui.ctx().clone());
    // Only the frame that draws the editor says where it is.
    ui.ctx().data_mut(|d| d.remove::<Rect>(egui::Id::unique("soundcraft-midi-body")));
    crate::edit_window::drive_drag(app, ui.ctx());
    egui::Panel::top("studio_control_bar").exact_size(CONTROL_BAR_H).frame(egui::Frame::NONE).show(ui, |ui| control_bar::show(app, ui));
    if app.ui.studio.toolbar {
        egui::Panel::top("studio_toolbar")
            .exact_size(TOOLBAR_H)
            .frame(egui::Frame::NONE.fill(t.toolbar_bg))
            .show(ui, |ui| control_bar::toolbar(app, ui));
    }
    crate::edit_window::status_bar(app, ui);
    midifx_ui::windows(app, ui.ctx());
    typing::show(app, ui.ctx());
    let full = ui.available_rect_before_wrap();
    ui.painter().rect_filled(full, 0.0, t.border);
    let p = Places::of(app, full);
    if let Some(r) = p.library {
        pane(ui, "studio_library", r, |ui| library::show(app, ui));
        splitter(app, ui, Edge::Library, r, full);
    }
    if let Some(r) = p.inspector {
        pane(ui, "studio_inspector", r, |ui| inspector::show(app, ui));
        splitter(app, ui, Edge::Inspector, r, full);
    }
    if let Some(r) = p.right {
        pane(ui, "studio_right", r, |ui| right::show(app, ui));
        splitter(app, ui, Edge::Right, r, full);
    }
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt("studio_arrange").max_rect(p.arrange));
    child.set_clip_rect(p.arrange);
    crate::docking::session_canvas(app, &mut child, true, p.arrange, arrange::show);
    if let Some(r) = p.bottom {
        pane(ui, "studio_bottom", r, |ui| bottom::show(app, ui));
        splitter(app, ui, Edge::Bottom, r, full);
    }
    loop_browser::drop_overlay(app, ui);
    clip_grid::drag::overlay(app, ui.ctx());
}

/// Where this frame's panes go: library, inspector and the right pane from the control bar down, the lower pane between
/// them, and the tracks in what is left.
struct Places {
    library: Option<Rect>,
    inspector: Option<Rect>,
    right: Option<Rect>,
    bottom: Option<Rect>,
    arrange: Rect,
}

impl Places {
    fn of(app: &SoundApp, full: Rect) -> Self {
        let st = &app.ui.studio;
        let mut rest = full;
        // Each pane gives way before the tracks do; the gap is the line between them.
        let mut left = |shown: bool, edge: Edge| {
            let w = st.size(edge).min(rest.width() - ARRANGE_MIN.x - 1.0);
            if !shown || w < 80.0 {
                return None;
            }
            let (r, after) = rest.split_left_right_at_x(rest.min.x + w);
            rest = after.with_min_x(after.min.x + 1.0);
            Some(r)
        };
        let library = left(st.library, Edge::Library);
        let inspector = left(st.inspector, Edge::Inspector);
        let right_w = st.size(Edge::Right).min(rest.width() - ARRANGE_MIN.x - 1.0);
        let right = (right::shown(app) && right_w >= 80.0).then(|| {
            let (before, r) = rest.split_left_right_at_x(rest.max.x - right_w);
            rest = before.with_max_x(before.max.x - 1.0);
            r
        });
        let bottom_h = st.size(Edge::Bottom).min(rest.height() - ARRANGE_MIN.y - 1.0);
        let bottom = (st.bottom.is_some() && bottom_h >= 80.0).then(|| {
            let (before, r) = rest.split_top_bottom_at_y(rest.max.y - bottom_h);
            rest = before.with_max_y(before.max.y - 1.0);
            r
        });
        Self { library, inspector, right, bottom, arrange: rest }
    }
}

/// Draw one pane in `r`, on its own ground.
fn pane(ui: &mut Ui, id: &str, r: Rect, body: impl FnOnce(&mut Ui)) {
    ui.painter().rect_filled(r, 0.0, Tokens::current().panel_bg);
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt(id).max_rect(r));
    child.set_clip_rect(r.intersect(ui.clip_rect()));
    body(&mut child);
}

/// The edge of the pane in `r` that changes its size: drag it, or move it with the arrow keys.
fn splitter(app: &mut SoundApp, ui: &mut Ui, edge: Edge, r: Rect, full: Rect) {
    let (hit, grows, vertical) = match edge {
        Edge::Library | Edge::Inspector => (Rect::from_x_y_ranges(r.max.x - 2.0..=r.max.x + 3.0, r.y_range()), 1.0, true),
        Edge::Headers | Edge::Grid => (Rect::from_x_y_ranges(r.max.x - 3.0..=r.max.x + 2.0, r.y_range()), 1.0, true),
        Edge::Right => (Rect::from_x_y_ranges(r.min.x - 3.0..=r.min.x + 2.0, r.y_range()), -1.0, true),
        Edge::Bottom => (Rect::from_x_y_ranges(r.x_range(), r.min.y - 3.0..=r.min.y + 3.0), -1.0, false),
    };
    let resp = ui.interact(hit, ui.scope_id().with(("studio_edge", edge.id())), Sense::DRAG | Sense::focusable_noninteractive());
    let size = app.ui.studio.size(edge);
    let range = edge.range();
    resp.widget_info(|| egui::WidgetInfo::slider(true, f64::from(size), crate::localization::text(edge.label())));
    if resp.hovered() || resp.dragged() || resp.has_focus() {
        ui.ctx().set_cursor_icon(if vertical { egui::CursorIcon::ResizeHorizontal } else { egui::CursorIcon::ResizeVertical });
        let line = if vertical { hit.shrink2(vec2(2.0, 0.0)) } else { hit.shrink2(vec2(0.0, 2.0)) };
        ui.painter().rect_filled(line, 0.0, Tokens::current().accent);
    }
    let mut want = None;
    if resp.dragged()
        && let Some(p) = resp.interact_pointer_pos()
    {
        want = Some(match edge {
            Edge::Library | Edge::Inspector | Edge::Headers | Edge::Grid => p.x - r.min.x,
            Edge::Right => full.max.x - p.x,
            Edge::Bottom => r.max.y - p.y,
        });
    }
    if resp.has_focus() {
        let (less, more) = if vertical { (egui::Key::ArrowLeft, egui::Key::ArrowRight) } else { (egui::Key::ArrowDown, egui::Key::ArrowUp) };
        let filter = egui::EventFilter { horizontal_arrows: vertical, vertical_arrows: !vertical, ..Default::default() };
        ui.memory_mut(|m| m.set_focus_lock_filter(resp.id, filter));
        let grows = if vertical { grows } else { 1.0 };
        let steps = ui.input(|i| i.num_presses(more) as f32 - i.num_presses(less) as f32) * grows;
        if steps != 0.0 {
            want = Some(size + steps * 16.0);
        }
    }
    if let Some(want) = want.map(|w| w.clamp(*range.start(), *range.end())).filter(|w| (w - size).abs() > 0.1) {
        let _ = app.run("studio.pane_size", json!({"pane": edge.id(), "size": want}));
    }
}

/// The bar across a pane's top with its name and the button that closes it. Returns the rectangle left under it.
fn pane_title(app: &mut SoundApp, ui: &mut Ui, pane: Pane) -> Rect {
    let r = ui.max_rect();
    let (bar, rest) = r.split_top_bottom_at_y(r.min.y + 26.0);
    let t = Tokens::current();
    ui.painter().rect_filled(bar, 0.0, t.studio.menu_row);
    ui.painter().hline(bar.x_range(), bar.max.y - 0.5, egui::Stroke::new(1.0, t.border));
    let title = crate::localization::text(pane.label());
    let close = Rect::from_center_size(pos2(bar.max.x - 15.0, bar.center().y), vec2(18.0, 18.0));
    let text = ui.painter().with_clip_rect(bar.with_max_x(close.min.x - 4.0));
    text.text(pos2(bar.min.x + 10.0, bar.center().y), egui::Align2::LEFT_CENTER, title, crate::theme::bold(12.0), t.text);
    let name = crate::localized_format!("Close {pane}", pane = title);
    if controls::flat_icon(ui, close, icons::Icon::Close, &name).clicked() {
        let _ = app.run("studio.toggle_pane", json!({"pane": pane.id(), "value": false}));
    }
    rest
}

/// A pane that has nothing to show yet, and says so.
fn not_available(ui: &mut Ui, area: Rect, icon: icons::Icon, title: &str, what: &str) {
    let t = Tokens::current();
    let c = pos2(area.center().x, area.min.y + (area.height() * 0.4).clamp(50.0, 220.0));
    icons::draw(ui.painter(), Rect::from_center_size(pos2(c.x, c.y - 30.0), vec2(34.0, 34.0)), icon, t.text_dim.gamma_multiply(0.7));
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(Rect::from_min_max(pos2(area.min.x + 16.0, c.y), area.max - vec2(16.0, 8.0)))
            .layout(egui::Layout::top_down(egui::Align::Center)),
    );
    child.label(egui::RichText::new(title).font(crate::theme::bold(13.0)).color(t.text));
    child.add_space(4.0);
    child.label(egui::RichText::new(what).font(crate::theme::regular(12.0)).color(t.text_dim));
}
