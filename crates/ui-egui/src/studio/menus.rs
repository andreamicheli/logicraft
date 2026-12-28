//! The main menu bar of the Studio layout: the classic menus' items under File, Edit, Track, Navigate, Record, Mix,
//! View, Window and Help, with this layout's own commands among them.
//!
//! An item keeps the path it has in the classic menus, by which its command, its state and `ui.menu.invoke` find it, and
//! only hangs elsewhere. [`PLAN`] says where; what it doesn't name goes with the rest of its classic menu, so an item
//! added there is never lost here.

use super::state::Pane;
use crate::SoundApp;
use crate::menus::MenuNode;
use std::collections::HashMap;

enum Item {
    /// A command of this layout: its label and id.
    Own(&'static str, &'static str),
    /// An item or a submenu of the classic menus, by its path.
    Classic(&'static str),
    /// The items of a classic menu that no other place names.
    Rest(&'static str),
    Sub(&'static str, &'static [Item]),
}
use Item::{Classic, Own, Rest, Sub};

const PLAN: &[(&str, &[Item])] = &[
    (
        "File",
        &[
            Own("New from Template...", "studio.new_from_template"),
            Own("Backups...", "studio.backups"),
            Rest("File"),
            Sub("Project Settings", &[Rest("Setup")]),
        ],
    ),
    (
        "Edit",
        &[
            Classic("Edit > Can't Undo"),
            Classic("Edit > Can't Redo"),
            Classic("Edit > Cut"),
            Classic("Edit > Copy"),
            Classic("Edit > Paste"),
            Classic("Edit > Clear"),
            Classic("Edit > Select All"),
            Sub(
                "Select Regions",
                &[
                    Own("All Following", "studio.select_following"),
                    Own("Following on the Same Track", "studio.select_following_on_track"),
                    Own("In the Cycle", "studio.select_in_cycle"),
                    Own("Muted", "studio.select_muted"),
                    Own("Overlapped", "studio.select_overlapped"),
                    Own("Empty", "studio.select_empty"),
                    Own("Same Color", "studio.select_same_colour"),
                    Own("Invert", "studio.select_invert"),
                ],
            ),
            Own("Split at Playhead", "studio.split"),
            Own("Join", "arrange.join"),
            Own("Repeat Once", "studio.repeat"),
            Own("Loop", "studio.loop_regions"),
            Own("Remove Overlaps", "arrange.remove_overlaps"),
            Own("Close Gaps", "arrange.close_gaps"),
            Rest("Edit"),
            Sub("Regions", &[Rest("Clip")]),
            Sub("MIDI", &[Rest("Event")]),
            Sub("Process Audio", &[Rest("AudioSuite")]),
        ],
    ),
    (
        "Track",
        &[
            Classic("Track > New..."),
            Own("New Audio Track", "studio.new_audio_track"),
            Own("New Software Instrument Track", "studio.new_instrument_track"),
            Own("New MIDI Track", "studio.new_midi_track"),
            Own("New Track with the Same Setup", "studio.duplicate_track"),
            Own("New Track with the Same Setup and Content", "studio.duplicate_track_content"),
            Own("Rename Track", "studio.rename_track"),
            Own("New Track Stack...", "studio.new_stack"),
            Own("Unpack Track Stack", "track.unpack_stack"),
            Own("Search and Add Plug-in...", "studio.add_plugin"),
            Classic("Track > Delete"),
            Own("Delete Unused Tracks", "studio.delete_unused_tracks"),
            Rest("Track"),
        ],
    ),
    (
        "Navigate",
        &[
            Own("Back One Bar", "studio.bar_back"),
            Own("Forward One Bar", "studio.bar_forward"),
            Own("Cycle", "studio.cycle"),
            Own("Set Cycle to Selection", "studio.cycle_selection"),
            Own("Move Cycle Back", "studio.cycle_back"),
            Own("Move Cycle Forward", "studio.cycle_forward"),
            Own("Previous Region", "studio.previous_region"),
            Own("Next Region", "studio.next_region"),
            Own("Track Above", "studio.track_above"),
            Own("Track Below", "studio.track_below"),
            Classic("Track > Scroll to Track..."),
            Classic("Window > Memory Locations"),
            Classic("View > Marker Displays"),
            Classic("Edit > Snap to"),
            Classic("Event > Time Operations"),
            Classic("Event > Tempo Operations"),
            Classic("Event > Identify Beat..."),
            Classic("Event > Renumber Bars..."),
            Classic("Event > Add Key Change..."),
            Classic("Options > Insertion Follows Playback"),
            Classic("Options > Markers Follow Edit"),
            Classic("Options > Marker Target Follows First Selected Track"),
            Classic("Options > Loop Playback"),
        ],
    ),
    (
        "Record",
        &[
            Own("Record", "transport.record"),
            Classic("Event > Retrospective Record"),
            Classic("Options > Click"),
            Classic("Setup > Click/Countoff..."),
            Classic("Options > Pre/Post-Roll"),
            Classic("Options > Loop Record"),
            Classic("Options > QuickPunch"),
            Classic("Options > TrackPunch"),
            Classic("Options > DestructivePunch"),
            Classic("Options > Destructive Record"),
            Classic("Options > Low Latency Monitoring"),
            Classic("Options > Monitor Input on Record-Enabled Tracks"),
            Classic("Track > Set Record Tracks to Input Only"),
            Classic("Track > Set Record Tracks to Auto Input"),
            Classic("Track > Create Click Track"),
            Rest("Options"),
        ],
    ),
    (
        "Mix",
        &[
            Own("Show Automation", "studio.automation_view"),
            Own("Show Warp", "studio.warp_view"),
            Classic("Options > Automation Follows Edit"),
            Sub(
                "Delete Automation",
                &[
                    Own("Visible, on the Selected Tracks", "automation.delete_visible"),
                    Own("All, on the Selected Tracks", "automation.delete_lanes"),
                    Own("Visible, on All Tracks", "automation.delete_visible_everywhere"),
                    Own("All, on All Tracks", "automation.delete_everywhere"),
                ],
            ),
            Classic("Edit > Automation"),
            Classic("Window > Automation"),
            Classic("View > Automation"),
            Classic("Options > Solo Mode"),
            Classic("Options > Delay Compensation"),
            Classic("Options > Pre-Fader Metering"),
            Classic("Track > Bypass Inserts"),
            Classic("Track > Mute Sends"),
            Classic("Track > Clear All Clip Indicators"),
            Classic("Track > Clear Trim Automation"),
            Classic("Track > Coalesce Trim Automation"),
            Classic("Track > Coalesce VCA Controller Automation"),
            Classic("View > Mix Window Views"),
            Classic("View > Expanded Sends"),
            Classic("View > Narrow Mix"),
        ],
    ),
    (
        "View",
        &[
            Own("Library", "studio.library"),
            Own("Inspector", "studio.inspector"),
            Own("Toolbar", "studio.toolbar"),
            Own("Quick Controls", "studio.quick_controls"),
            Own("Mixer", "studio.mixer"),
            Own("Editors", "studio.editors"),
            Own("List Editors", "studio.list_editors"),
            Own("Notes", "studio.notes"),
            Own("Loop Browser", "studio.loop_browser"),
            Own("File Browser", "studio.file_browser"),
            Own("All Files", "studio.all_files"),
            Own("Global Tracks", "studio.global_tracks"),
            Own("Clip Grid", "studio.clip_grid"),
            Own("Tracks Area", "studio.tracks_area"),
            Own("Zoom to Fit", "studio.zoom_fit"),
            Own("Taller Waveforms", "studio.waveforms_taller"),
            Own("Lower Waveforms", "studio.waveforms_lower"),
            Own("Snap to Grid", "studio.snap"),
            Classic("View > Interface Layout"),
            Rest("View"),
        ],
    ),
    ("Window", &[Own("Musical Typing", "studio.musical_typing"), Rest("Window")]),
    ("Help", &[Classic("Setup > Keyboard Shortcuts..."), Own("About SoundCraft", "window.about"), Own("Check for Updates…", "app.checkForUpdates")]),
];

fn path_of(menu: &str, label: &str) -> String {
    format!("Studio > {menu} > {label}")
}

/// This layout's own items with their commands, as [`crate::menus::ui_aliases`] lists them.
pub(crate) fn aliases() -> &'static [(&'static str, &'static str)] {
    static ALIASES: std::sync::LazyLock<Vec<(&str, &str)>> = std::sync::LazyLock::new(|| {
        fn add(out: &mut Vec<(&'static str, &'static str)>, menu: &str, items: &[Item]) {
            for item in items {
                match item {
                    // Once for the life of the program: the menus are named by static paths.
                    Own(label, id) => out.push((Box::leak(path_of(menu, label).into_boxed_str()), id)),
                    Sub(_, items) => add(out, menu, items),
                    Classic(_) | Rest(_) => {}
                }
            }
        }
        let mut out = Vec::new();
        for (menu, items) in PLAN {
            add(&mut out, menu, items);
        }
        out
    });
    &ALIASES
}

/// Take the node at `path` out of the tree.
fn take(nodes: &mut Vec<MenuNode>, path: &str) -> Option<MenuNode> {
    if let Some(i) = nodes.iter().position(|n| n.path == path) {
        return Some(nodes.remove(i));
    }
    nodes.iter_mut().find(|n| path.strip_prefix(&n.path).is_some_and(|rest| rest.starts_with(" > "))).and_then(|n| take(&mut n.children, path))
}

/// The menus, made of the classic ones.
pub(crate) fn tree(mut classic: Vec<MenuNode>) -> Vec<MenuNode> {
    fn named(classic: &mut Vec<MenuNode>, items: &[Item], out: &mut HashMap<&'static str, MenuNode>) {
        for item in items {
            match item {
                Classic(path) => out.extend(take(classic, path).map(|n| (*path, n))),
                Sub(_, items) => named(classic, items, out),
                Own(..) | Rest(_) => {}
            }
        }
    }
    fn build(menu: &str, items: &[Item], moved: &mut HashMap<&'static str, MenuNode>, classic: &mut Vec<MenuNode>) -> Vec<MenuNode> {
        let mut out = Vec::new();
        for item in items {
            match item {
                Own(label, _) => out.push(MenuNode { label: (*label).to_owned(), path: path_of(menu, label), children: Vec::new() }),
                Classic(path) => out.extend(moved.remove(path)),
                Rest(path) => out.extend(take(classic, path).into_iter().flat_map(|n| n.children).filter(|n| !emptied(n))),
                Sub(label, items) => {
                    let children = build(menu, items, moved, classic);
                    out.push(MenuNode { label: (*label).to_owned(), path: path_of(menu, label), children });
                }
            }
        }
        out
    }
    let mut moved = HashMap::new();
    for (_, items) in PLAN {
        named(&mut classic, items, &mut moved);
    }
    let mut roots: Vec<MenuNode> = PLAN
        .iter()
        .map(|(menu, items)| MenuNode { label: (*menu).to_owned(), path: (*menu).to_owned(), children: build(menu, items, &mut moved, &mut classic) })
        .collect();
    // A classic menu the plan doesn't know keeps a place of its own.
    let at = roots.len().saturating_sub(1);
    roots.splice(at..at, classic);
    roots
}

/// A submenu whose items all went elsewhere. A leaf's path always runs something or is a placeholder, so only a node
/// that had children counts, which its path tells: some alias or catalog line begins with it.
fn emptied(node: &MenuNode) -> bool {
    let inside = |line: &str| line.strip_prefix(&node.path).is_some_and(|rest| rest.starts_with(" > "));
    node.children.is_empty() && soundcraft_engine::catalog::catalog().into_iter().any(inside)
}

/// Whether the item of command `id` is ticked.
pub(crate) fn ticked(app: &SoundApp, id: &str) -> bool {
    match id {
        "studio.cycle" => super::cycle::active(app.engine.session()).is_some(),
        "studio.automation_view" => super::commands::shows_automation(app),
        "studio.warp_view" => app.ui.studio.warp_view,
        "studio.snap" => super::actions::snaps(app.engine.session()),
        "studio.clip_grid" => app.ui.studio.grid.shown,
        "studio.tracks_area" => app.ui.studio.grid.tracks(),
        _ => id.strip_prefix("studio.").and_then(Pane::parse).is_some_and(|pane| app.ui.studio.shows(pane)),
    }
}
