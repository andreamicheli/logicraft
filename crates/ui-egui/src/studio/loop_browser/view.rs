//! The pane: search, filters and tags on top, the table of loops, and how to listen at the bottom. It only draws and
//! asks for commands.

use super::super::controls::{Level, level_slider, menu_button};
use super::super::icons::{self, Icon};
use super::super::state::{Pane, Right};
use super::{Browser, beats_text, key_text, tempo_text};
use crate::SoundApp;
use crate::theme::Tokens;
use crate::widgets::show_focus;
use egui::{Align2, Color32, Rect, Sense, Shape, Stroke, StrokeKind, Ui, pos2, vec2};
use serde_json::{Value, json};
use soundcraft_engine::loops::{ItemKind, Row, View};
use std::path::Path;

const ROW: f32 = 22.0;
const HEADER: f32 = 22.0;
const FOOTER: f32 = 60.0;
const CHIP: f32 = 20.0;
const CAPTION: f32 = 14.0;
const KIND_W: f32 = 22.0;
const BEATS_W: f32 = 38.0;
const KEY_W: f32 = 36.0;
const BPM_W: f32 = 42.0;
const FAVORITE_W: f32 = 24.0;

/// What the pane was asked for this frame; run after it is drawn.
enum Action {
    Command(&'static str, Value),
    Insert(String),
    Step(i64),
    /// One more loop, or one less, for a scene.
    Mark(String),
    /// To another row, which is chosen as well.
    Extend(i64),
    PickFolder,
    TypeFolder,
    Drag(super::drag::Drag),
}

fn set(params: Value) -> Action {
    Action::Command("studio.loops", params)
}

pub(crate) fn show(app: &mut SoundApp, ui: &mut Ui) {
    let area = super::super::pane_title(app, ui, Pane::Right(Right::LoopBrowser));
    let view = super::results(app);
    let mut actions = Vec::new();
    let mut body = ui.new_child(egui::UiBuilder::new().id_salt("loops").max_rect(area));
    body.set_clip_rect(area);
    if view.folders.is_empty() {
        empty_library(app, &mut body, area, &mut actions);
    } else {
        browser(app, &mut body, area, &view, &mut actions);
    }
    for action in actions {
        act(app, action);
    }
}

fn act(app: &mut SoundApp, action: Action) {
    let run = |app: &mut SoundApp, id: &str, params: Value| {
        if let Err(e) = app.run(id, params) {
            app.loop_browser.notice = Some(crate::localization::error_text(&e));
        }
    };
    match action {
        Action::Command(id, params) => run(app, id, params),
        Action::Insert(path) => {
            let at = app.position();
            super::insert(app, (&path, false), None, at);
        }
        Action::Step(step) => run(app, "studio.loops_audition", json!({"step": step})),
        Action::Mark(path) => app.loop_browser.mark(path),
        Action::Extend(step) => {
            let before = app.loop_browser.chosen();
            run(app, "studio.loops_audition", json!({"step": step}));
            let now = app.loop_browser.selected.clone();
            app.loop_browser.marked = before.into_iter().filter(|p| Some(p) != now.as_ref()).chain(now.clone()).collect();
        }
        Action::TypeFolder => app.loop_browser.typing_folder = !app.loop_browser.typing_folder,
        Action::PickFolder => {
            let picked = app.services.pick_folder.as_ref().and_then(|pick| pick(Path::new("")));
            if let Some(folder) = picked {
                match crate::dialogs::unicode(&folder) {
                    Ok(path) => {
                        let path = path.to_owned();
                        run(app, "studio.loops_add_folder", json!({"path": path}));
                    }
                    Err(e) => app.loop_browser.notice = Some(crate::localization::error_text(&e.to_string())),
                }
            }
        }
        Action::Drag(drag) => app.loop_browser.drag = Some(drag),
    }
}

fn add_folder_action(app: &SoundApp) -> Action {
    if app.services.pick_folder.is_some() { Action::PickFolder } else { Action::TypeFolder }
}

/// Before there is a folder: what the pane is for, and the button that starts it.
fn empty_library(app: &mut SoundApp, ui: &mut Ui, area: Rect, actions: &mut Vec<Action>) {
    let t = Tokens::current();
    let text = crate::localization::text;
    let top = area.min.y + (area.height() * 0.28).clamp(40.0, 200.0);
    let icon = Rect::from_center_size(pos2(area.center().x, top), vec2(40.0, 40.0));
    icons::draw(ui.painter(), icon, Icon::Loops, t.text_dim);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("empty")
            .max_rect(Rect::from_min_max(pos2(area.min.x + 20.0, top + 32.0), area.max - vec2(20.0, 8.0)))
            .layout(egui::Layout::top_down(egui::Align::Center)),
    );
    child.label(egui::RichText::new(text("No loop folders yet")).font(crate::theme::bold(14.0)).color(t.text));
    child.add_space(4.0);
    let what = text("Add a folder of audio and MIDI files to search them by tempo, key and tags, listen to them and drag them onto tracks.");
    child.label(egui::RichText::new(what).font(crate::theme::regular(12.0)).color(t.text_dim));
    child.add_space(12.0);
    if child.add(crate::widgets::primary_button(text("Add Folder"))).clicked() {
        actions.push(add_folder_action(app));
    }
    folder_field(app, &mut child, actions);
    scan_status(app, &mut child, actions);
    notice(app, &mut child);
}

/// Where there is no folder dialog, the folder's path is typed.
fn folder_field(app: &mut SoundApp, ui: &mut Ui, actions: &mut Vec<Action>) {
    if !app.loop_browser.typing_folder {
        return;
    }
    let text = crate::localization::text;
    ui.add_space(6.0);
    let field = egui::TextEdit::singleline(&mut app.loop_browser.folder_text).hint_text(text("Path of a folder")).desired_width(f32::INFINITY);
    let resp = crate::widgets::named_text_field(ui.add(field), text("Path of a folder"));
    let entered = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    if (ui.button(text("Add")).clicked() || entered) && !app.loop_browser.folder_text.trim().is_empty() {
        actions.push(Action::Command("studio.loops_add_folder", json!({"path": app.loop_browser.folder_text.trim()})));
        app.loop_browser.typing_folder = false;
    }
}

fn scan_status(app: &SoundApp, ui: &mut Ui, actions: &mut Vec<Action>) {
    let Some(seen) = app.loop_browser.scanning() else { return };
    let text = crate::localization::text;
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.add(egui::Spinner::new().size(14.0));
        ui.label(egui::RichText::new(crate::localized_format!("Scanning… {n} files", n = seen)).font(crate::theme::regular(12.0)));
        if ui.button(text("Cancel")).clicked() {
            actions.push(Action::Command("studio.loops_scan", json!({"cancel": true})));
        }
    });
}

fn notice(app: &SoundApp, ui: &mut Ui) {
    if let Some(notice) = &app.loop_browser.notice {
        let t = Tokens::current();
        ui.label(egui::RichText::new(notice).font(crate::theme::regular(11.0)).color(t.text_dim));
    }
}

fn browser(app: &mut SoundApp, ui: &mut Ui, area: Rect, view: &View, actions: &mut Vec<Action>) {
    let footer = area.with_min_y(area.max.y - FOOTER);
    let inner = area.shrink2(vec2(8.0, 0.0)).with_min_y(area.min.y + 6.0).with_max_y(footer.min.y);
    let mut top = ui.new_child(egui::UiBuilder::new().id_salt("filters").max_rect(inner));
    top.spacing_mut().item_spacing = vec2(4.0, 4.0);
    filters(app, &mut top, view, actions);
    tag_grid(&app.loop_browser, &mut top, view, (area.height() * 0.34).max(80.0), actions);
    scan_status(app, &mut top, actions);
    folder_field(app, &mut top, actions);
    notice(app, &mut top);
    let table_top = top.min_rect().max.y + 6.0;
    let table = Rect::from_min_max(pos2(area.min.x, table_top), pos2(area.max.x, footer.min.y));
    if table.height() > HEADER + ROW {
        table_view(app, ui, table, view, actions);
    }
    footer_bar(app, ui, footer, view, actions);
}

fn filters(app: &mut SoundApp, ui: &mut Ui, view: &View, actions: &mut Vec<Action>) {
    let text = crate::localization::text;
    let folder_name = |f: &str| Path::new(f).file_name().map_or_else(|| f.to_owned(), |n| n.to_string_lossy().into_owned());
    ui.horizontal(|ui| {
        let folder = app.loop_browser.folder.clone();
        let label = folder.as_deref().map_or_else(|| text("All Folders").to_owned(), folder_name);
        let label = crate::name_fit::fit_to(ui.painter(), &label, &crate::theme::regular(12.0), 90.0);
        let name = crate::localized_format!("Loop folder: {folder}", folder = label);
        menu_button(ui, &label, &name, |ui| {
            if ui.selectable_label(folder.is_none(), text("All Folders")).clicked() {
                actions.push(set(json!({"folder": "any"})));
            }
            for f in &view.folders {
                if ui.selectable_label(folder.as_deref() == Some(f), folder_name(f)).on_hover_text(f).clicked() {
                    actions.push(set(json!({"folder": f})));
                }
            }
            ui.separator();
            if ui.button(text("Add Folder")).clicked() {
                actions.push(add_folder_action(app));
                ui.close();
            }
            if ui.button(text("Rescan Folders")).clicked() {
                actions.push(Action::Command("studio.loops_scan", json!({})));
                ui.close();
            }
            for f in &view.folders {
                let remove = crate::localized_format!("Remove {folder}", folder = folder_name(f));
                if ui.button(remove).on_hover_text(f).clicked() {
                    actions.push(Action::Command("loops.folders_remove", json!({"path": f})));
                    actions.push(set(json!({"folder": "any"})));
                    ui.close();
                }
            }
        });
        let mut typed = app.loop_browser.text.clone();
        let field = egui::TextEdit::singleline(&mut typed).hint_text(text("Search loops")).char_limit(200).desired_width(ui.available_width() - 8.0);
        let resp = crate::widgets::named_text_field(ui.add(field), text("Search loops"));
        if resp.changed() {
            actions.push(set(json!({"text": typed})));
        }
        if resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::ArrowDown)) {
            actions.push(Action::Step(0));
        }
    });
    ui.horizontal(|ui| {
        let b = &app.loop_browser;
        let kind = match b.kind {
            Some("audio") => text("Audio"),
            Some("midi") => text("MIDI"),
            _ => text("Any"),
        };
        let label = crate::localized_format!("Kind: {kind}", kind = kind);
        menu_button(ui, &label, &label, |ui| {
            for (name, id) in [("Any", "any"), ("Audio", "audio"), ("MIDI", "midi")] {
                if ui.selectable_label(b.kind.unwrap_or("any") == id, text(name)).clicked() {
                    actions.push(set(json!({"kind": id})));
                    ui.close();
                }
            }
        });
        let scale = match b.scale {
            Some("major") => text("Major"),
            Some("minor") => text("Minor"),
            _ => text("Any"),
        };
        let label = crate::localized_format!("Scale: {scale}", scale = scale);
        menu_button(ui, &label, &label, |ui| {
            for (name, id) in [("Any", "any"), ("Major", "major"), ("Minor", "minor")] {
                if ui.selectable_label(b.scale.unwrap_or("any") == id, text(name)).clicked() {
                    actions.push(set(json!({"scale": id})));
                    ui.close();
                }
            }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let reset = ui.add_enabled(b.filtered(), egui::Button::new(text("Reset")).small());
            if reset.clicked() {
                actions.push(set(json!({"reset": true})));
            }
        });
    });
    ui.horizontal(|ui| {
        let key = super::project_key(app);
        let b = &app.loop_browser;
        let label = key.as_deref().map_or_else(|| text("Compatible Keys").to_owned(), |k| crate::localized_format!("Keys that fit {key}", key = k));
        let resp = ui.add_enabled(key.is_some(), egui::Button::selectable(b.compatible, label));
        if resp.on_disabled_hover_text(text("The session's key signature can't be read")).clicked() {
            actions.push(set(json!({"compatible": !b.compatible})));
        }
        let resp = ui.add(egui::Button::selectable(b.favorites, text("Favorites only")));
        if resp.clicked() {
            actions.push(set(json!({"favorites": !b.favorites})));
        }
    });
}

/// The words the loop analysis tags files with, as buttons show them.
fn tag_label(tag: &str) -> &str {
    let source = match tag {
        "kick" => "Kick",
        "snare" => "Snare",
        "hat" => "Hi-Hat",
        "clap" => "Clap",
        "tom" => "Tom",
        "cymbal" => "Cymbal",
        "percussion" => "Percussion",
        "drums" => "Drums",
        "bass" => "Bass",
        "guitar" => "Guitar",
        "keys" => "Keys",
        "synth" => "Synth",
        "strings" => "Strings",
        "brass" => "Brass",
        "woodwind" => "Woodwind",
        "mallet" => "Mallet",
        "vocal" => "Vocal",
        "fx" => "FX",
        "house" => "House",
        "techno" => "Techno",
        "trance" => "Trance",
        "drum and bass" => "Drum and Bass",
        "dubstep" => "Dubstep",
        "trap" => "Trap",
        "hip hop" => "Hip Hop",
        "lo-fi" => "Lo-Fi",
        "ambient" => "Ambient",
        "rock" => "Rock",
        "metal" => "Metal",
        "pop" => "Pop",
        "jazz" => "Jazz",
        "blues" => "Blues",
        "funk" => "Funk",
        "soul" => "Soul",
        "disco" => "Disco",
        "reggae" => "Reggae",
        "latin" => "Latin",
        "country" => "Country",
        "cinematic" => "Cinematic",
        "dark" => "Dark",
        "bright" => "Bright",
        "happy" => "Happy",
        "sad" => "Sad",
        "chill" => "Chill",
        "aggressive" => "Aggressive",
        "dreamy" => "Dreamy",
        "epic" => "Epic",
        "mellow" => "Mellow",
        "uplifting" => "Uplifting",
        "tense" => "Tense",
        "warm" => "Warm",
        other => return other,
    };
    crate::localization::text(source)
}

/// The tags the library has, in three groups. A tag no listed file carries is greyed, unless it is chosen.
fn tag_grid(b: &Browser, ui: &mut Ui, view: &View, max_height: f32, actions: &mut Vec<Action>) {
    let text = crate::localization::text;
    let t = Tokens::current();
    let groups = [("Instrument", "instrument"), ("Genre", "genre"), ("Mood", "mood")];
    let has_any = groups.iter().any(|(_, g)| view.all[*g].as_object().is_some_and(|m| !m.is_empty()));
    if !has_any {
        return;
    }
    let gap = 3.0;
    let width = ui.available_width() - 10.0;
    let columns = ((width + gap) / (92.0 + gap)).floor().max(2.0);
    let chip = vec2((width - gap * (columns - 1.0)) / columns, CHIP);
    // End on a whole row of buttons, so none looks cut off; the rest scrolls.
    let mut bottoms = Vec::new();
    let mut y = 0.0;
    for (_, group) in groups {
        let tags = view.all[group].as_object().map_or(0, |m| m.len());
        if tags == 0 {
            continue;
        }
        y += CAPTION + gap;
        for _ in 0..tags.div_ceil(columns as usize) {
            y += CHIP;
            bottoms.push(y);
            y += gap;
        }
    }
    let fits = bottoms.iter().copied().take_while(|b| *b <= max_height).last().unwrap_or(max_height);
    egui::ScrollArea::vertical().id_salt("loop_tags").max_height(fits).min_scrolled_height(fits).auto_shrink([false, true]).show(ui, |ui| {
        ui.spacing_mut().item_spacing = vec2(gap, gap);
        for (title, group) in groups {
            let Some(all) = view.all[group].as_object().filter(|m| !m.is_empty()) else { continue };
            let (caption, _) = ui.allocate_exact_size(vec2(width, CAPTION), Sense::hover());
            let font = crate::theme::bold(10.5);
            let shown = ui.painter().text(caption.left_center(), Align2::LEFT_CENTER, text(title), font, t.text_dim);
            ui.interact(shown, ui.scope_id().with(("tag_group", group)), Sense::hover())
                .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text(title)));
            ui.horizontal_wrapped(|ui| {
                ui.set_max_width(width + 1.0);
                ui.spacing_mut().item_spacing = vec2(gap, gap);
                ui.spacing_mut().interact_size.y = CHIP;
                for tag in all.keys() {
                    let count = view.facets[group][tag].as_u64().unwrap_or(0);
                    let on = b.tags.contains(tag);
                    let enabled = on || count > 0;
                    let (r, _) = ui.allocate_exact_size(chip, Sense::hover());
                    let resp = ui.interact(r, ui.scope_id().with(("tag", group, tag)), if enabled { Sense::click() } else { Sense::hover() });
                    let label = tag_label(tag);
                    let name = crate::localized_format!("{tag}, {n} loops", tag = label, n = count);
                    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, on, &name));
                    let fill = if on {
                        t.accent
                    } else if resp.hovered() && enabled {
                        t.button_hi
                    } else {
                        t.button
                    };
                    let ink = if on {
                        t.ink_on(t.accent)
                    } else if enabled {
                        t.text
                    } else {
                        t.text_dim.gamma_multiply(0.6)
                    };
                    let p = ui.painter();
                    p.rect(r, 4.0, fill, Stroke::new(1.0, t.button_border), StrokeKind::Inside);
                    let number = p.layout_no_wrap(count.to_string(), crate::theme::regular(10.0), ink);
                    let room = r.width() - number.size().x - 16.0;
                    let font = crate::theme::regular(11.5);
                    let fitted = crate::name_fit::fit_to(p, label, &font, room);
                    p.text(pos2(r.min.x + 6.0, r.center().y), Align2::LEFT_CENTER, fitted, font, ink);
                    p.galley(pos2(r.max.x - 5.0 - number.size().x, r.center().y - number.size().y / 2.0), number, ink);
                    show_focus(p, r, &resp);
                    if resp.clicked() {
                        actions.push(set(json!({"toggle_tag": tag})));
                    }
                }
            });
        }
    });
}

/// The columns' left and right edges across `r`, in the order of [`super::SORTS`].
fn columns(r: Rect) -> [Rect; 6] {
    let widths = [KIND_W, 0.0, BEATS_W, KEY_W, BPM_W, FAVORITE_W];
    let name = (r.width() - widths.iter().sum::<f32>()).max(40.0);
    let mut x = r.min.x;
    widths.map(|w| {
        let w = if w == 0.0 { name } else { w };
        let cell = Rect::from_min_max(pos2(x, r.min.y), pos2(x + w, r.max.y));
        x += w;
        cell
    })
}

pub(in crate::studio) fn star(p: &egui::Painter, centre: egui::Pos2, on: bool, colour: Color32) {
    let points: Vec<egui::Pos2> = (0..10)
        .map(|i| {
            let a = i as f32 * std::f32::consts::PI / 5.0 - std::f32::consts::FRAC_PI_2;
            centre + egui::Vec2::angled(a) * if i % 2 == 0 { 6.5 } else { 2.8 }
        })
        .collect();
    if on {
        // A star is not convex: a fan of triangles round its centre fills it.
        for (i, a) in points.iter().enumerate() {
            let b = points[(i + 1) % points.len()];
            p.add(Shape::convex_polygon(vec![centre, *a, b], colour, Stroke::NONE));
        }
    }
    p.add(Shape::closed_line(points, Stroke::new(1.0, colour)));
}

fn header(b: &Browser, ui: &mut Ui, r: Rect, actions: &mut Vec<Action>) {
    let t = Tokens::current();
    let text = crate::localization::text;
    ui.painter().rect_filled(r, 0.0, t.studio.menu_row);
    ui.painter().hline(r.x_range(), r.max.y - 0.5, Stroke::new(1.0, t.border));
    let names = ["Kind", "Name", "Beats", "Key", "BPM", "Favorite"];
    for ((cell, id), name) in columns(r).into_iter().zip(super::SORTS).zip(names) {
        let sorted = b.sort() == id;
        let resp = ui.interact(cell, ui.scope_id().with(("loop_sort", id)), Sense::click());
        let order = match (sorted, b.descending) {
            (false, _) => "",
            (true, false) => text("ascending"),
            (true, true) => text("descending"),
        };
        let said = crate::localized_format!("Sort by {column} {order}", column = text(name), order = order);
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, sorted, said.trim_end()));
        if resp.hovered() {
            ui.painter().rect_filled(cell, 0.0, t.button_hi);
        }
        let p = ui.painter().with_clip_rect(cell);
        let ink = if sorted { t.text } else { t.text_dim };
        let mut arrow_x = None;
        match id {
            "kind" => icons::draw(&p, Rect::from_center_size(cell.center(), vec2(13.0, 13.0)), Icon::Waveform, ink),
            "favorite" => star(&p, cell.center(), sorted, ink),
            "name" => {
                let shown = p.text(pos2(cell.min.x + 4.0, cell.center().y), Align2::LEFT_CENTER, text(name), crate::theme::bold(11.0), ink);
                arrow_x = Some(shown.max.x + 7.0);
            }
            _ => {
                let font = crate::theme::bold(11.0);
                let shown = p.text(pos2(cell.min.x + 2.0, cell.center().y), Align2::LEFT_CENTER, text(name), font, ink);
                arrow_x = Some(shown.max.x + 6.0);
            }
        }
        // Which way: the point is up from the smallest, down from the largest.
        if sorted && let Some(x) = arrow_x {
            let tip = if b.descending { 2.5 } else { -2.5 };
            let y = cell.center().y;
            let points = vec![pos2(x - 3.0, y - tip), pos2(x + 3.0, y - tip), pos2(x, y + tip)];
            p.add(Shape::convex_polygon(points, t.text, Stroke::NONE));
        }
        show_focus(ui.painter(), cell, &resp);
        if resp.clicked() {
            actions.push(set(json!({"sort": id, "descending": sorted && !b.descending})));
        }
    }
}

fn table_view(app: &mut SoundApp, ui: &mut Ui, r: Rect, view: &View, actions: &mut Vec<Action>) {
    let t = Tokens::current();
    let text = crate::localization::text;
    let mut table = ui.new_child(egui::UiBuilder::new().id_salt("loop_table").max_rect(r));
    table.set_clip_rect(r);
    table.spacing_mut().item_spacing = vec2(0.0, 0.0);
    table.spacing_mut().scroll = egui::style::ScrollStyle::solid();
    let bar = table.spacing().scroll.allocated_width();
    let head = r.with_max_y(r.min.y + HEADER);
    header(&app.loop_browser, &mut table, head.with_max_x(head.max.x - bar), actions);
    table.painter().rect_filled(Rect::from_min_max(pos2(head.max.x - bar, head.min.y), head.max), 0.0, t.studio.menu_row);
    let body = r.with_min_y(head.max.y);
    if view.rows.is_empty() {
        let message = if app.loop_browser.scanning().is_some() {
            text("Looking for loops…")
        } else if view.all["total"].as_u64() == Some(0) {
            text("No loops found in these folders")
        } else {
            text("No loops match the filters")
        };
        table.painter().text(body.center_top() + vec2(0.0, 24.0), Align2::CENTER_CENTER, message, crate::theme::regular(12.0), t.text_dim);
        return;
    }
    let offset_id = table.scope_id().with("loop_offset");
    let shown_at: f32 = table.data(|d| d.get_temp(offset_id)).unwrap_or(0.0);
    let mut area = egui::ScrollArea::vertical()
        .id_salt("loop_rows")
        .max_height(body.height())
        .auto_shrink([false, false])
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible);
    if let Some(row) = app.loop_browser.scroll_to.take() {
        let top = row as f32 * ROW;
        if top < shown_at {
            area = area.vertical_scroll_offset(top);
        } else if top + ROW > shown_at + body.height() {
            area = area.vertical_scroll_offset(top + ROW - body.height());
        }
    }
    let mut rows_ui = table.new_child(egui::UiBuilder::new().id_salt("rows").max_rect(body));
    rows_ui.set_clip_rect(body);
    let out = area.show_rows(&mut rows_ui, ROW, view.rows.len(), |ui, range| {
        for (i, row) in range.clone().zip(view.rows.get(range).unwrap_or_default()) {
            table_row(app, ui, i, row, actions);
        }
    });
    table.data_mut(|d| d.insert_temp(offset_id, out.state.clamped_offset().y));
}

fn table_row(app: &mut SoundApp, ui: &mut Ui, i: usize, row: &Row, actions: &mut Vec<Action>) {
    let t = Tokens::current();
    let text = crate::localization::text;
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
    let id = ui.scope_id().with(("loop_row", &row.path));
    let resp = ui.interact(r, id, Sense::click_and_drag());
    let selected = app.loop_browser.selected.as_deref() == Some(row.path.as_str()) || app.loop_browser.marked.contains(&row.path);
    let heard = app.loop_browser.auditioning() == Some(row.path.as_str());
    let kind = if row.kind == ItemKind::Midi { text("MIDI") } else { text("Audio") };
    let beats = beats_text(row.beats);
    let key = key_text(row.key);
    let tempo = tempo_text(row.tempo);
    let mut said = crate::localized_format!(
        "{name}, {kind} loop, {beats} beats, key {key}, {tempo} BPM",
        name = row.name,
        kind = kind,
        beats = beats,
        key = key,
        tempo = tempo
    );
    if heard {
        said = crate::localized_format!("{said}, playing", said = said);
    }
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, &said));
    if app.loop_browser.focus.as_deref() == Some(row.path.as_str()) {
        app.loop_browser.focus = None;
        resp.request_focus();
    }
    let fill = if selected {
        t.accent_dark
    } else if resp.hovered() {
        t.button
    } else if i % 2 == 1 {
        t.panel_bg2
    } else {
        t.panel_bg
    };
    ui.painter().rect_filled(r, 0.0, fill);
    let ink = if selected { t.on_selection } else { t.text };
    let cells = columns(r);
    let [kind_cell, name_cell, beats_cell, key_cell, tempo_cell, favorite_cell] = cells;
    let colour = if row.kind == ItemKind::Midi { t.studio.play_on } else { t.accent };
    let plate = Rect::from_center_size(kind_cell.center(), vec2(18.0, 16.0));
    ui.painter().rect_filled(plate, 3.0, colour);
    let glyph = if row.kind == ItemKind::Midi { Icon::Keys } else { Icon::Waveform };
    icons::draw(ui.painter(), plate.shrink(1.5), if heard { Icon::Speaker } else { glyph }, t.ink_on(colour));
    let font = crate::theme::regular(12.0);
    // A file name cut short keeps its start as it is written.
    let mut name = egui::text::LayoutJob::simple_singleline(row.name.clone(), font.clone(), ink);
    name.wrap = egui::text::TextWrapping::truncate_at_width(name_cell.width() - 8.0);
    let name = ui.painter().layout_job(name);
    ui.painter().galley(pos2(name_cell.min.x + 4.0, r.center().y - name.size().y / 2.0), name, ink);
    let dim = if selected { t.on_selection } else { t.text_dim };
    for (cell, value) in [(beats_cell, &beats), (key_cell, &key), (tempo_cell, &tempo)] {
        ui.painter().text(pos2(cell.min.x + 2.0, r.center().y), Align2::LEFT_CENTER, value, font.clone(), dim);
    }
    show_focus(ui.painter(), r, &resp);

    let fav = ui.interact(favorite_cell, id.with("favorite"), Sense::click());
    let label = crate::localized_format!("Favorite {name}", name = row.name);
    fav.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, row.favorite, &label));
    let gold = if row.favorite {
        t.studio.cycle_on
    } else if fav.hovered() {
        ink
    } else {
        dim.gamma_multiply(0.6)
    };
    star(ui.painter(), favorite_cell.center(), row.favorite, gold);
    show_focus(ui.painter(), favorite_cell, &fav);
    if fav.clicked() {
        actions.push(Action::Command("loops.favorite", json!({"path": row.path, "favorite": !row.favorite})));
    }

    if resp.has_focus() {
        ui.memory_mut(|m| m.set_focus_lock_filter(id, egui::EventFilter { vertical_arrows: true, ..Default::default() }));
        let step = ui.input(|i| {
            let n = |k| i.num_presses(k) as i64;
            n(egui::Key::ArrowDown) - n(egui::Key::ArrowUp) + 10 * (n(egui::Key::PageDown) - n(egui::Key::PageUp))
        });
        if step != 0 {
            actions.push(if ui.input(|i| i.modifiers.shift) { Action::Extend(step) } else { Action::Step(step) });
        }
    }
    let entered = resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    if entered || resp.double_clicked() {
        actions.push(Action::Insert(row.path.clone()));
    } else if resp.clicked() {
        resp.request_focus();
        if ui.input(|i| i.modifiers.command) {
            actions.push(Action::Mark(row.path.clone()));
            return;
        }
        actions.push(Action::Command("studio.loops_audition", json!({"path": row.path})));
    }
    if resp.drag_started_by(egui::PointerButton::Primary) {
        let all = app.loop_browser.chosen();
        let all = if all.len() > 1 && all.contains(&row.path) { all } else { Vec::new() };
        actions.push(Action::Drag(super::drag::Drag { path: row.path.clone(), name: row.name.clone(), kind: row.kind, all, plain: false }));
    }
    resp.on_hover_text(&row.path);
}

fn footer_bar(app: &mut SoundApp, ui: &mut Ui, r: Rect, view: &View, actions: &mut Vec<Action>) {
    let t = Tokens::current();
    let text = crate::localization::text;
    ui.painter().rect_filled(r, 0.0, t.studio.menu_row);
    ui.painter().hline(r.x_range(), r.min.y + 0.5, Stroke::new(1.0, t.border));
    let inner = r.shrink2(vec2(8.0, 5.0));
    let mut bar = ui.new_child(egui::UiBuilder::new().id_salt("loop_footer").max_rect(inner));
    bar.spacing_mut().item_spacing = vec2(4.0, 4.0);
    bar.horizontal(|ui| {
        ui.label(egui::RichText::new(text("Play in:")).font(crate::theme::regular(12.0)).color(t.text_dim));
        let original = app.ui.studio.loop_original_key;
        for (label, id, on) in [("Project Key", "project", !original), ("Original Key", "original", original)] {
            if ui.add(egui::Button::selectable(on, text(label)).small()).clicked() {
                actions.push(set(json!({"play_in": id})));
            }
        }
    });
    let (row, _) = bar.allocate_exact_size(vec2(inner.width(), 20.0), Sense::hover());
    let speaker = Rect::from_center_size(pos2(row.min.x + 8.0, row.center().y), vec2(14.0, 14.0));
    icons::draw(bar.painter(), speaker, Icon::Speaker, t.text_dim);
    let total = view.all["total"].as_u64().unwrap_or(0);
    let shown = view.rows.len() as u64;
    let count = if shown != total {
        crate::localized_format!("{n} of {total} loops", n = shown, total = total)
    } else if total == 1 {
        text("1 loop").to_owned()
    } else {
        crate::localized_format!("{n} loops", n = total)
    };
    let count = bar.painter().text(pos2(row.max.x, row.center().y), Align2::RIGHT_CENTER, count, crate::theme::regular(11.0), t.text_dim);
    let slider = Rect::from_min_max(pos2(speaker.max.x + 6.0, row.min.y), pos2((count.min.x - 10.0).max(speaker.max.x + 40.0), row.max.y));
    let db = app.ui.studio.loop_volume;
    let id = bar.scope_id().with("loop_volume");
    match level_slider(&mut bar, slider, id, db, 0.0, text("Audition volume")) {
        Some(Level::Drag(_, to)) => actions.push(set(json!({"volume": to}))),
        Some(Level::Set(to)) => actions.push(set(json!({"volume": to}))),
        None => {}
    }
}
