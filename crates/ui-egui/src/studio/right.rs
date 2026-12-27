//! The area right of the tracks: list editors, notes, loop browser or file browser, one at a time; and, while one is
//! open, a panel of the other layout that has no pane of its own here (the plugin browser, the undo history).

use super::icons::Icon;
use super::state::{Pane, Right};
use crate::SoundApp;
use crate::theme::Tokens;
use egui::{Rect, Ui, vec2};
use serde_json::json;

/// The tab of the list editors that lists the markers.
pub(super) const MARKERS_TAB: usize = 0;

/// A panel that opens here because it has no pane: its title, whether it is open, the command that toggles it and what
/// draws it.
struct Guest {
    title: &'static str,
    open: fn(&SoundApp) -> bool,
    command: &'static str,
    show: fn(&mut SoundApp, &mut Ui),
}

const GUESTS: [Guest; 4] = [
    Guest { title: "Plugin", open: |a| a.ui.show_plugin_slot, command: "ui.plugin_slot", show: crate::plugin_slot::show },
    Guest { title: "Plugin Browser", open: |a| a.ui.show_plugin_browser, command: "window.plugin_browser", show: crate::plugin_browser::show },
    Guest { title: "Plugin Manager", open: |a| a.ui.show_plugins, command: "window.plugins", show: crate::plugin_manager::show },
    Guest { title: "Undo History", open: |a| a.ui.show_undo_history, command: "window.undo_history", show: crate::panels::undo_history },
];

pub(super) fn shown(app: &SoundApp) -> bool {
    app.ui.studio.right.is_some() || GUESTS.iter().any(|g| (g.open)(app))
}

pub(super) fn show(app: &mut SoundApp, ui: &mut Ui) {
    if let Some(guest) = GUESTS.iter().find(|g| (g.open)(app)) {
        return show_guest(app, ui, guest);
    }
    let Some(right) = app.ui.studio.right else { return };
    let pane = Pane::Right(right);
    let area = super::pane_title(app, ui, pane);
    let text = crate::localization::text;
    match right {
        Right::ListEditors => {
            let rest = tabs(ui, area, &["Marker", "Event"], &mut app.ui.studio.list_tab);
            let mut body = child(ui, rest);
            if app.ui.studio.list_tab == MARKERS_TAB {
                crate::panels::memory_locations(app, &mut body);
            } else {
                body.add_space(10.0);
                body.label(text("The events of a region open in a window of their own for now."));
                if body.button(text("Open the MIDI Event List")).clicked() {
                    let _ = app.run("window.event_list", json!({"value": true}));
                }
            }
        }
        Right::Notes => notes(app, ui, area),
        Right::LoopBrowser => {
            super::not_available(
                ui,
                area,
                Icon::Loops,
                text("Not available yet"),
                text("Loops to audition and drag onto a track will be listed here."),
            );
        }
        Right::FileBrowser => {
            let rest = tabs(ui, area, &["Project", "All Files"], &mut app.ui.studio.browser_tab);
            let mut body = child(ui, rest);
            if app.ui.studio.browser_tab == 0 {
                crate::panels::clip_list(app, &mut body);
            } else {
                body.add_space(10.0);
                body.label(text("The files on this computer open in a window of their own for now."));
                if body.button(text("Open the Workspace")).clicked() {
                    let _ = app.run("window.workspace", json!({"value": true}));
                }
            }
        }
    }
}

fn child(ui: &mut Ui, r: Rect) -> Ui {
    let mut body = ui.new_child(egui::UiBuilder::new().id_salt("body").max_rect(r.shrink2(vec2(6.0, 4.0))));
    body.set_clip_rect(r);
    body
}

/// A row of tabs across the top of `r`; returns what is under it.
fn tabs(ui: &mut Ui, r: Rect, names: &[&'static str], shown: &mut usize) -> Rect {
    let (row, rest) = r.split_top_bottom_at_y(r.min.y + 26.0);
    let t = Tokens::current();
    *shown = (*shown).min(names.len().saturating_sub(1));
    ui.painter().rect_filled(row, 0.0, t.studio.menu_row);
    let mut bar = ui.new_child(
        egui::UiBuilder::new().id_salt("tabs").max_rect(row.shrink2(vec2(8.0, 3.0))).layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    for (i, name) in names.iter().enumerate() {
        if bar.selectable_label(*shown == i, crate::localization::text(name)).clicked() {
            *shown = i;
        }
    }
    rest
}

/// The selected track's comments, as a note pad.
fn notes(app: &mut SoundApp, ui: &mut Ui, area: Rect) {
    let t = Tokens::current();
    let text = crate::localization::text;
    let mut body = child(ui, area);
    let track = app.engine.session().edit.selected_tracks.first().and_then(|id| app.engine.session().track(*id));
    let Some((id, name, before)) = track.map(|x| (x.id, x.name.clone(), x.comments.clone())) else {
        body.add_space(10.0);
        body.label(egui::RichText::new(text("Select a track to write notes about it.")).color(t.text_dim));
        return;
    };
    body.label(egui::RichText::new(crate::localized_format!("Notes on {track}", track = name)).font(crate::theme::bold(12.0)));
    let mut now = before.clone();
    let field = egui::TextEdit::multiline(&mut now).id_salt(("studio_notes", id.0)).char_limit(4096).desired_width(f32::INFINITY).desired_rows(14);
    let resp = crate::widgets::named_text_field(body.add(field), text("Track notes"));
    let step = "studio_notes";
    if resp.changed() && now != before {
        let _ = app.engine.execute_merged("track.comments", &json!({"track": id.0, "comments": now}), step);
    }
    crate::widgets::end_value_edit(&mut app.engine, &resp, step);
}

fn show_guest(app: &mut SoundApp, ui: &mut Ui, guest: &Guest) {
    let t = Tokens::current();
    let r = ui.max_rect();
    let (bar, rest) = r.split_top_bottom_at_y(r.min.y + 26.0);
    let title = crate::localization::text(guest.title);
    ui.painter().rect_filled(bar, 0.0, t.studio.menu_row);
    ui.painter().text(bar.left_center() + vec2(10.0, 0.0), egui::Align2::LEFT_CENTER, title, crate::theme::bold(12.0), t.text);
    let close = Rect::from_center_size(bar.right_center() - vec2(15.0, 0.0), vec2(18.0, 18.0));
    if super::controls::flat_icon(ui, close, Icon::Close, &crate::localized_format!("Close {pane}", pane = title)).clicked() {
        let _ = app.run(guest.command, json!({"value": false}));
    }
    let mut body = child(ui, rest);
    (guest.show)(app, &mut body);
}
