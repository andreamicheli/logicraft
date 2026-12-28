//! What the Studio layout remembers: which panes show, how large they are and what its tools are.

use super::tools::ArrangeTool;
use soundcraft_model::Tool;

/// Which interface the main window draws (`ui.layout`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LayoutStyle {
    /// One window with the tracks in the middle and panes that open around them.
    Studio,
    /// The Edit and Mix windows with dockable panels.
    #[default]
    Classic,
}

impl LayoutStyle {
    pub const ALL: [Self; 2] = [Self::Studio, Self::Classic];

    /// The layout of the desktop app while no choice is saved. `Default` stays Classic, so a `SoundApp` made without
    /// settings (a test, a tool) is explicit about what it shows.
    pub(crate) const fn for_app() -> Self {
        Self::Studio
    }

    pub const fn id(self) -> &'static str {
        match self {
            Self::Studio => "studio",
            Self::Classic => "classic",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Studio => "Studio",
            Self::Classic => "Classic",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|l| l.id().eq_ignore_ascii_case(s.trim()))
    }
}

/// What the area under the tracks shows; one at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Bottom {
    QuickControls,
    Mixer,
    Editors,
}

/// What the area right of the tracks shows; one at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Right {
    ListEditors,
    Notes,
    LoopBrowser,
    FileBrowser,
}

/// Every pane `studio.toggle_pane` opens and closes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pane {
    Library,
    Inspector,
    Toolbar,
    GlobalTracks,
    Bottom(Bottom),
    Right(Right),
}

impl Pane {
    pub const ALL: [Self; 11] = [
        Self::Library,
        Self::Inspector,
        Self::Toolbar,
        Self::GlobalTracks,
        Self::Bottom(Bottom::QuickControls),
        Self::Bottom(Bottom::Mixer),
        Self::Bottom(Bottom::Editors),
        Self::Right(Right::ListEditors),
        Self::Right(Right::Notes),
        Self::Right(Right::LoopBrowser),
        Self::Right(Right::FileBrowser),
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Library => "library",
            Self::Inspector => "inspector",
            Self::Toolbar => "toolbar",
            Self::GlobalTracks => "global_tracks",
            Self::Bottom(Bottom::QuickControls) => "quick_controls",
            Self::Bottom(Bottom::Mixer) => "mixer",
            Self::Bottom(Bottom::Editors) => "editors",
            Self::Right(Right::ListEditors) => "list_editors",
            Self::Right(Right::Notes) => "notes",
            Self::Right(Right::LoopBrowser) => "loop_browser",
            Self::Right(Right::FileBrowser) => "file_browser",
        }
    }

    /// The pane's name in English, the key of its translation.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Library => "Library",
            Self::Inspector => "Inspector",
            Self::Toolbar => "Toolbar",
            Self::GlobalTracks => "Global Tracks",
            Self::Bottom(Bottom::QuickControls) => "Quick Controls",
            Self::Bottom(Bottom::Mixer) => "Mixer",
            Self::Bottom(Bottom::Editors) => "Editors",
            Self::Right(Right::ListEditors) => "List Editors",
            Self::Right(Right::Notes) => "Notes",
            Self::Right(Right::LoopBrowser) => "Loop Browser",
            Self::Right(Right::FileBrowser) => "File Browser",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.id() == s)
    }
}

/// An edge between panes that a drag moves (`studio.pane_size`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Library,
    Inspector,
    Bottom,
    Right,
    Headers,
    /// The Clip Grid beside the tracks area.
    Grid,
}

impl Edge {
    pub const ALL: [Self; 6] = [Self::Library, Self::Inspector, Self::Bottom, Self::Right, Self::Headers, Self::Grid];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Library => "library",
            Self::Inspector => "inspector",
            Self::Bottom => "bottom",
            Self::Right => "right",
            Self::Headers => "headers",
            Self::Grid => "grid",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Library => "Library width",
            Self::Inspector => "Inspector width",
            Self::Bottom => "Height of the lower pane",
            Self::Right => "Width of the right pane",
            Self::Headers => "Track header width",
            Self::Grid => "Clip Grid width",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|e| e.id() == s)
    }

    /// The sizes the pane takes, in points.
    pub const fn range(self) -> std::ops::RangeInclusive<f32> {
        match self {
            Self::Library => 180.0..=420.0,
            Self::Inspector => 210.0..=360.0,
            Self::Bottom => 160.0..=900.0,
            Self::Right => 220.0..=720.0,
            Self::Headers => 190.0..=420.0,
            Self::Grid => 130.0..=2400.0,
        }
    }
}

/// A dialog's question on its way to the next frame.
#[derive(Clone, Debug)]
pub(crate) struct Asked(std::sync::Arc<dyn std::any::Any + Send + Sync>);

impl Asked {
    pub(super) fn new(what: impl std::any::Any + Send + Sync) -> Self {
        Self(std::sync::Arc::new(what))
    }

    pub(super) fn get<T: 'static>(&self) -> Option<&T> {
        self.0.downcast_ref()
    }
}

impl PartialEq for Asked {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &other.0)
    }
}

/// The Studio layout's own state, saved with the interface settings and read by `ui.get`.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct StudioState {
    pub library: bool,
    pub inspector: bool,
    pub toolbar: bool,
    pub global_tracks: bool,
    /// Global tracks left out of view, and the heights dragged.
    pub global_hidden: Vec<String>,
    pub global_heights: std::collections::BTreeMap<String, f32>,
    pub bottom: Option<Bottom>,
    pub right: Option<Right>,
    pub library_w: f32,
    pub inspector_w: f32,
    pub bottom_h: f32,
    pub right_w: f32,
    /// The width of the track headers.
    pub header_w: f32,
    /// The tool of a plain press. It follows the session's Edit tool when that changes.
    #[serde(rename = "left_tool")]
    pub tool: ArrangeTool,
    /// The tool a press with Command (Ctrl off a Mac) held uses.
    #[serde(rename = "command_click_tool")]
    pub command_tool: ArrangeTool,
    /// Which tab the List Editors show.
    pub list_tab: usize,
    /// Which tab the File Browser shows.
    pub browser_tab: usize,
    /// The mixer pane shows every channel, not only the tracks.
    pub mixer_all: bool,
    /// The channel types the mixer pane leaves out.
    pub mixer_hidden: Vec<String>,
    /// The control bar has a Capture Recording key.
    pub capture_key: bool,
    /// The stack dialog was asked for, on the folder kind when true.
    #[serde(skip)]
    pub(super) stack_dialog: Option<bool>,
    /// The plug-in search was asked for, for this insert.
    #[serde(skip)]
    pub(crate) add_plugin: Option<(soundcraft_model::TrackId, usize)>,
    /// The tracks that were soloed when the button above the headers cleared the solos.
    #[serde(skip)]
    pub(super) solos_before: Vec<soundcraft_model::TrackId>,
    /// The MIDI effect editor windows that are open, by track and effect.
    #[serde(skip)]
    pub fx_open: Vec<(soundcraft_model::TrackId, u64)>,
    /// The Loop Browser's audition level in dB, and whether it plays loops in their own key.
    pub loop_volume: f32,
    pub loop_original_key: bool,
    /// The tracks show the Warp switch, transients and markers.
    pub warp_view: bool,
    /// The editors under the tracks.
    pub editor: super::editors::EditorsState,
    /// The Clip Grid.
    pub grid: super::clip_grid::GridState,
    /// The document and its Edit tool when the shell last looked, so a tool chosen elsewhere is told from the one a
    /// document was saved with.
    #[serde(skip)]
    pub(super) tool_seen: Option<(u64, Tool)>,
    /// The tool menu was asked for from the keyboard (T).
    #[serde(skip)]
    pub(super) tool_menu: bool,
    /// A tool menu is open: the letters are its own.
    #[serde(skip)]
    pub(crate) tool_letters: bool,
    /// The zoom `studio.zoom_fit` set, and the one before it.
    #[serde(skip)]
    pub(super) fitted: Option<((f64, i64), (f64, i64))>,
    /// Whether the MIDI editor was open when the shell last looked, so it can tell who changed it.
    #[serde(skip)]
    pub(super) midi_seen: bool,
    /// The same for the clip list, which the file browser hosts.
    #[serde(skip)]
    pub(super) clips_seen: Option<bool>,
    /// The press going on added its region to the selection, so its click doesn't take it out again.
    #[serde(skip)]
    pub(super) press_added: bool,
    /// What a stretch looks like until its audio is there.
    #[serde(skip)]
    pub(super) stretched: Option<super::gestures::stretch::Held>,
    /// An automation value being typed.
    #[serde(skip)]
    pub(super) entry: Option<super::automation::Entry>,
    /// The last click added an automation point: a second one is not to take it away.
    #[serde(skip)]
    pub(super) point_added: bool,
    /// Playing with the computer keyboard.
    #[serde(skip)]
    pub(super) typing: super::typing::Typing,
    /// The Solo tool is held on a region.
    #[serde(skip)]
    pub(super) holding_solo: bool,
    /// Repeat Multiple was asked for.
    #[serde(skip)]
    pub(super) repeat_asked: bool,
    /// New Tracks was asked for.
    #[serde(skip)]
    pub(super) new_tracks_asked: bool,
    /// What Bounce in Place or Export as Loop was asked with, for the next frame.
    #[serde(skip)]
    pub(super) bounce_asked: Option<Asked>,
    /// New from Template or Backups, asked for.
    #[serde(skip)]
    pub(super) project_asked: Option<Asked>,
    /// The height the focused track had before it was zoomed.
    #[serde(skip)]
    pub(super) unzoomed: Option<f32>,
    /// The Automation Select tool's points.
    #[serde(skip)]
    pub(super) picked: Option<super::auto_select::Picked>,
    /// The views the Zoom tool left, to go back to.
    #[serde(skip)]
    pub(super) zooms: Vec<(f64, i64)>,
}

impl Default for StudioState {
    fn default() -> Self {
        Self {
            library: false,
            inspector: true,
            toolbar: false,
            global_tracks: false,
            global_hidden: Vec::new(),
            global_heights: std::collections::BTreeMap::new(),
            bottom: None,
            right: None,
            library_w: 240.0,
            inspector_w: 236.0,
            bottom_h: 470.0,
            right_w: 320.0,
            header_w: 316.0,
            tool: ArrangeTool::Pointer,
            command_tool: ArrangeTool::Marquee,
            list_tab: 0,
            browser_tab: 0,
            mixer_all: true,
            mixer_hidden: Vec::new(),
            capture_key: false,
            stack_dialog: None,
            add_plugin: None,
            solos_before: Vec::new(),
            fx_open: Vec::new(),
            loop_volume: 0.0,
            loop_original_key: false,
            warp_view: false,
            editor: Default::default(),
            grid: Default::default(),
            tool_seen: None,
            tool_menu: false,
            tool_letters: false,
            fitted: None,
            midi_seen: false,
            clips_seen: None,
            press_added: false,
            stretched: None,
            entry: None,
            point_added: false,
            typing: Default::default(),
            holding_solo: false,
            repeat_asked: false,
            new_tracks_asked: false,
            bounce_asked: None,
            project_asked: None,
            unzoomed: None,
            picked: None,
            zooms: Vec::new(),
        }
    }
}

impl StudioState {
    pub fn shows(&self, pane: Pane) -> bool {
        match pane {
            Pane::Library => self.library,
            Pane::Inspector => self.inspector,
            Pane::Toolbar => self.toolbar,
            Pane::GlobalTracks => self.global_tracks,
            Pane::Bottom(b) => self.bottom == Some(b),
            Pane::Right(r) => self.right == Some(r),
        }
    }

    /// Open or close `pane`. Opening one of the panes that share an area closes the one shown there.
    pub fn set_shown(&mut self, pane: Pane, on: bool) {
        match pane {
            Pane::Library => self.library = on,
            Pane::Inspector => self.inspector = on,
            Pane::Toolbar => self.toolbar = on,
            Pane::GlobalTracks => self.global_tracks = on,
            Pane::Bottom(b) if on => self.bottom = Some(b),
            Pane::Bottom(b) if self.bottom == Some(b) => self.bottom = None,
            Pane::Right(r) if on => self.right = Some(r),
            Pane::Right(r) if self.right == Some(r) => self.right = None,
            Pane::Bottom(_) | Pane::Right(_) => {}
        }
    }

    pub fn size(&self, edge: Edge) -> f32 {
        let (range, size) = (
            edge.range(),
            match edge {
                Edge::Library => self.library_w,
                Edge::Inspector => self.inspector_w,
                Edge::Bottom => self.bottom_h,
                Edge::Right => self.right_w,
                Edge::Headers => self.header_w,
                Edge::Grid => self.grid.width,
            },
        );
        // A saved size may be anything a file can hold.
        if size.is_finite() { size.clamp(*range.start(), *range.end()) } else { *range.start() }
    }

    pub fn set_size(&mut self, edge: Edge, size: f32) {
        let range = edge.range();
        let size = if size.is_finite() { size.clamp(*range.start(), *range.end()) } else { *range.start() };
        match edge {
            Edge::Library => self.library_w = size,
            Edge::Inspector => self.inspector_w = size,
            Edge::Bottom => self.bottom_h = size,
            Edge::Right => self.right_w = size,
            Edge::Headers => self.header_w = size,
            Edge::Grid => self.grid.width = size,
        }
    }
}
