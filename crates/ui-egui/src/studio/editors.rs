//! The Editors under the tracks: a tab strip over the Piano Roll, the Step Sequencer, the Score and, for an audio region,
//! the Audio Track view. It also keeps what the editors remember (`studio.roll`).

use super::piano_roll;
use crate::SoundApp;
use crate::theme::Tokens;
use crate::widgets::show_focus;
use egui::{Align2, Rect, Sense, Ui, pos2, vec2};
use serde_json::{Value, json};
use soundcraft_model::{ClipContent, ClipId};

const TABS_H: f32 = 25.0;

/// A tool of the piano roll.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RollTool {
    #[default]
    Pointer,
    Pencil,
    Eraser,
    Scissors,
    Glue,
    Velocity,
    Mute,
}

impl RollTool {
    pub const ALL: [Self; 7] = [Self::Pointer, Self::Pencil, Self::Eraser, Self::Scissors, Self::Glue, Self::Velocity, Self::Mute];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Pointer => "pointer",
            Self::Pencil => "pencil",
            Self::Eraser => "eraser",
            Self::Scissors => "scissors",
            Self::Glue => "glue",
            Self::Velocity => "velocity",
            Self::Mute => "mute",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Pointer => "Pointer Tool",
            Self::Pencil => "Pencil Tool",
            Self::Eraser => "Eraser Tool",
            Self::Scissors => "Scissors Tool",
            Self::Glue => "Glue Tool",
            Self::Velocity => "Velocity Tool",
            Self::Mute => "Mute Tool",
        }
    }

    /// The letter that picks it once the tool menu is open.
    pub const fn letter(self) -> egui::Key {
        match self {
            Self::Pointer => egui::Key::T,
            Self::Pencil => egui::Key::P,
            Self::Eraser => egui::Key::E,
            Self::Scissors => egui::Key::I,
            Self::Glue => egui::Key::G,
            Self::Velocity => egui::Key::V,
            Self::Mute => egui::Key::M,
        }
    }

    /// Whether the tool can do anything: notes can't be muted yet.
    pub const fn available(self) -> bool {
        !matches!(self, Self::Mute)
    }
}

/// How far a moved or new note is held to the grid.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Snap {
    #[default]
    Smart,
    Bar,
    Beat,
    Division,
    Ticks,
    Off,
}

impl Snap {
    pub const ALL: [Self; 6] = [Self::Smart, Self::Bar, Self::Beat, Self::Division, Self::Ticks, Self::Off];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Smart => "smart",
            Self::Bar => "bar",
            Self::Beat => "beat",
            Self::Division => "division",
            Self::Ticks => "ticks",
            Self::Off => "off",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Smart => "Smart",
            Self::Bar => "Bar",
            Self::Beat => "Beat",
            Self::Division => "Division",
            Self::Ticks => "Ticks",
            Self::Off => "Off",
        }
    }
}

/// What the lane under the notes edits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Lane {
    #[default]
    Velocity,
    Sustain,
    Modulation,
    PitchBend,
    Volume,
    Pan,
    Expression,
    ChannelPressure,
}

impl Lane {
    pub const ALL: [Self; 8] =
        [Self::Velocity, Self::Sustain, Self::Modulation, Self::PitchBend, Self::Volume, Self::Pan, Self::Expression, Self::ChannelPressure];

    /// The name `midi.ctrl_set` takes; velocity is not a controller.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Velocity => "velocity",
            Self::Sustain => "sustain",
            Self::Modulation => "modulation",
            Self::PitchBend => "pitch_bend",
            Self::Volume => "volume",
            Self::Pan => "pan",
            Self::Expression => "expression",
            Self::ChannelPressure => "channel_pressure",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Velocity => "Velocity",
            Self::Sustain => "Sustain",
            Self::Modulation => "Modulation",
            Self::PitchBend => "Pitch Bend",
            Self::Volume => "Volume",
            Self::Pan => "Pan",
            Self::Expression => "Expression",
            Self::ChannelPressure => "Channel Pressure",
        }
    }
}

fn parse<T: Copy>(all: &[T], id: fn(T) -> &'static str, name: &str, key: &str) -> Result<T, String> {
    all.iter().copied().find(|x| id(*x) == name).ok_or_else(|| {
        let names: Vec<&str> = all.iter().map(|x| id(*x)).collect();
        format!("`{key}` must be one of {}", names.join(", "))
    })
}

/// What the editors remember between frames, saved with the interface settings.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct EditorsState {
    /// The Score tab is chosen; the piano roll or the step grid is the engine's `midi.editor_view`.
    pub score: bool,
    pub inspector: bool,
    pub tool: RollTool,
    /// The tool a press with Command (Ctrl off a Mac) held uses.
    pub command_tool: RollTool,
    pub snap: Snap,
    /// Horizontal zoom, in points per quarter note.
    pub zoom_x: f32,
    /// Height of a note row, in points.
    pub zoom_y: f32,
    pub lane_open: bool,
    pub lane: Lane,
    pub quantize_grid: String,
    pub strength: f32,
    pub swing: f32,
    pub root: u8,
    pub scale: String,
    /// The pattern region whose notes were asked for: the others open in the step sequencer.
    #[serde(skip)]
    pub(super) pattern_as_notes: Option<ClipId>,
    #[serde(skip)]
    pub(super) run: piano_roll::Run,
}

impl Default for EditorsState {
    fn default() -> Self {
        Self {
            score: false,
            inspector: true,
            tool: RollTool::Pointer,
            command_tool: RollTool::Pencil,
            snap: Snap::Smart,
            zoom_x: 90.0,
            zoom_y: 12.0,
            lane_open: true,
            lane: Lane::Velocity,
            quantize_grid: "1/16".to_owned(),
            strength: 100.0,
            swing: 0.0,
            root: 0,
            scale: "major".to_owned(),
            pattern_as_notes: None,
            run: piano_roll::Run::default(),
        }
    }
}

pub(crate) const ZOOM_X: std::ops::RangeInclusive<f32> = 12.0..=600.0;
pub(crate) const ZOOM_Y: std::ops::RangeInclusive<f32> = 7.0..=28.0;
pub(crate) const QUANTIZE_GRIDS: [&str; 10] = ["1/1", "1/2", "1/4", "1/4t", "1/8", "1/8t", "1/16", "1/16t", "1/32", "1/64"];

/// The `studio.roll` command.
pub(super) fn command(app: &mut SoundApp, p: &Value) -> Result<Value, String> {
    let text = |key: &str| match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_str().map(Some).ok_or_else(|| format!("`{key}` must be a string")),
    };
    let number = |key: &str| match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_f64().filter(|x| x.is_finite()).map(|x| Some(x as f32)).ok_or_else(|| format!("`{key}` must be a number")),
    };
    let flag = |key: &str| match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_bool().map(Some).ok_or_else(|| format!("`{key}` must be true or false")),
    };
    let tool = |key: &str| text(key)?.map(|n| parse(&RollTool::ALL, RollTool::id, n, key)).transpose();
    let (main, command_tool) = (tool("tool")?, tool("command_tool")?);
    if [main, command_tool].iter().flatten().any(|t| !t.available()) {
        return Err("notes can't be muted yet".into());
    }
    let snap = text("snap")?.map(|n| parse(&Snap::ALL, Snap::id, n, "snap")).transpose()?;
    let lane = text("lane")?.map(|n| parse(&Lane::ALL, Lane::id, n, "lane")).transpose()?;
    let grid = text("quantize_grid")?;
    if grid.is_some_and(|g| !QUANTIZE_GRIDS.contains(&g)) {
        return Err(format!("`quantize_grid` must be one of {}", QUANTIZE_GRIDS.join(", ")));
    }
    let scale = text("scale")?;
    if scale.is_some_and(|s| !piano_roll::SCALE_NAMES.iter().any(|x| x.0 == s)) {
        return Err("unknown `scale`".into());
    }
    let tab = text("tab")?;
    if tab.is_some_and(|t| !matches!(t, "piano_roll" | "step_sequencer" | "score")) {
        return Err("`tab` must be piano_roll, step_sequencer or score".into());
    }
    let (zoom_x, zoom_y, strength, swing) = (number("zoom_x")?, number("zoom_y")?, number("strength")?, number("swing")?);
    let (inspector, lane_open) = (flag("inspector")?, flag("lane_open")?);
    let root = number("root")?;
    if root.is_some_and(|r| r.fract() != 0.0 || !(0.0..12.0).contains(&r)) {
        return Err("`root` must be 0-11".into());
    }
    let ed = &mut app.ui.studio.editor;
    if let Some(t) = main {
        ed.tool = t;
    }
    if let Some(t) = command_tool {
        ed.command_tool = t;
    }
    if let Some(s) = snap {
        ed.snap = s;
    }
    if let Some(l) = lane {
        ed.lane = l;
        ed.lane_open = true;
    }
    if let Some(v) = lane_open {
        ed.lane_open = v;
    }
    if let Some(v) = inspector {
        ed.inspector = v;
    }
    if let Some(v) = zoom_x {
        ed.zoom_x = v.clamp(*ZOOM_X.start(), *ZOOM_X.end());
    }
    if let Some(v) = zoom_y {
        ed.zoom_y = v.clamp(*ZOOM_Y.start(), *ZOOM_Y.end());
    }
    if let Some(g) = grid {
        ed.quantize_grid = g.to_owned();
    }
    if let Some(v) = strength {
        ed.strength = v.clamp(0.0, 100.0);
    }
    if let Some(v) = swing {
        ed.swing = v.clamp(0.0, 100.0);
    }
    if let Some(r) = root {
        ed.root = r as u8;
    }
    if let Some(s) = scale {
        ed.scale = s.to_owned();
    }
    if let Some(tab) = tab {
        app.ui.studio.editor.score = tab == "score";
        app.ui.studio.editor.pattern_as_notes = super::step_sequencer::open_pattern(app).filter(|_| tab != "step_sequencer");
        if tab != "score" {
            let view = if tab == "piano_roll" { "piano_roll" } else { "step_grid" };
            app.run("midi.editor_view", json!({"view": view}))?;
        }
    }
    let ed = &app.ui.studio.editor;
    let mut reply = serde_json::to_value(ed).map_err(|e| e.to_string())?;
    reply["tab"] = json!(tab_of(app).id());
    Ok(reply)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tab {
    PianoRoll,
    StepSequencer,
    Score,
    AudioTrack,
}

impl Tab {
    const fn id(self) -> &'static str {
        match self {
            Self::PianoRoll => "piano_roll",
            Self::StepSequencer => "step_sequencer",
            Self::Score => "score",
            Self::AudioTrack => "audio_track",
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::PianoRoll => "Piano Roll",
            Self::StepSequencer => "Step Sequencer",
            Self::Score => "Score",
            Self::AudioTrack => "Audio Track",
        }
    }
}

/// The selected audio region the editors show, when the first region picked is audio.
fn audio_region(app: &SoundApp) -> Option<ClipId> {
    let s = app.engine.session();
    let id = *s.edit.selected_clips.first()?;
    matches!(s.find_clip(id)?.1.content, ClipContent::Audio { .. }).then_some(id)
}

/// Whether the editors show a pattern region in the step sequencer, where it opens unless its notes were asked for.
pub(super) fn pattern_shown(app: &SoundApp) -> bool {
    super::step_sequencer::open_pattern(app).is_some_and(|clip| app.ui.studio.editor.pattern_as_notes != Some(clip)) && audio_region(app).is_none()
}

fn tab_of(app: &SoundApp) -> Tab {
    if audio_region(app).is_some() {
        return Tab::AudioTrack;
    }
    if pattern_shown(app) {
        return Tab::StepSequencer;
    }
    if app.ui.studio.editor.score {
        return Tab::Score;
    }
    match soundcraft_engine::cmd::MidiEditorView::current(app.engine.session()) {
        soundcraft_engine::cmd::MidiEditorView::StepGrid => Tab::StepSequencer,
        _ => Tab::PianoRoll,
    }
}

/// The whole of the Editors pane under its title bar.
pub(super) fn show(app: &mut SoundApp, ui: &mut Ui) {
    let area = ui.max_rect();
    let (tabs, body) = area.split_top_bottom_at_y(area.min.y + TABS_H);
    let shown = tab_of(app);
    piano_roll::note_presses(app, ui, area, shown == Tab::PianoRoll);
    tab_strip(app, ui, tabs, shown);
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt(("editor", shown.id())).max_rect(body));
    child.set_clip_rect(body);
    match shown {
        Tab::PianoRoll => piano_roll::show(app, &mut child),
        Tab::StepSequencer => super::step_sequencer::show(app, &mut child),
        Tab::Score => {
            egui::Frame::NONE.inner_margin(egui::Margin::symmetric(10, 4)).show(&mut child, |ui| crate::score_editor::content(app, ui));
        }
        Tab::AudioTrack => audio_track(app, &mut child),
    }
}

fn tab_strip(app: &mut SoundApp, ui: &mut Ui, r: Rect, shown: Tab) {
    let t = Tokens::current();
    ui.painter().rect_filled(r, 0.0, t.toolbar_bg);
    ui.painter().hline(r.x_range(), r.max.y - 0.5, egui::Stroke::new(1.0, t.border));
    let tabs: &[Tab] = if shown == Tab::AudioTrack { &[Tab::AudioTrack] } else { &[Tab::PianoRoll, Tab::StepSequencer, Tab::Score] };
    let mut x = r.min.x + 8.0;
    for &tab in tabs {
        let name = crate::localization::text(tab.label());
        let w = ui.painter().layout_no_wrap(name.to_owned(), crate::theme::bold(11.5), t.text).size().x + 24.0;
        let at = Rect::from_min_size(pos2(x, r.min.y + 3.0), vec2(w, TABS_H - 6.0));
        x += w + 3.0;
        let on = tab == shown;
        let resp = ui.interact(at, ui.scope_id().with(("studio_editor_tab", tab.id())), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, name));
        let fill = if on {
            t.accent
        } else if resp.hovered() {
            t.button_hi
        } else {
            t.button
        };
        ui.painter().rect_filled(at, 4.0, fill);
        let ink = if on { t.ink_on(t.accent) } else { t.text };
        ui.painter().text(at.center(), Align2::CENTER_CENTER, name, crate::theme::bold(11.5), ink);
        show_focus(ui.painter(), at, &resp);
        if resp.clicked() && tab != Tab::AudioTrack {
            let _ = app.run("studio.roll", json!({"tab": tab.id()}));
        }
    }
}

/// The waveform of the selected audio region, as it lies in the region. Nothing is edited here yet.
fn audio_track(app: &mut SoundApp, ui: &mut Ui) {
    let t = Tokens::current();
    let r = ui.max_rect();
    ui.painter().rect_filled(r, 0.0, t.playlist_bg);
    let Some(id) = audio_region(app) else { return };
    let s = app.engine.session_arc();
    let Some((track, clip)) = s.find_clip(id).and_then(|(tid, c)| s.track(tid).map(|t| (t, c))) else { return };
    let ClipContent::Audio { source, .. } = &clip.content else { return };
    let text = crate::localization::text;
    let note = crate::localized_format!("{name} — waveform only; edit audio regions in the tracks", name = clip.name);
    ui.painter().text(pos2(r.min.x + 10.0, r.min.y + 12.0), Align2::LEFT_CENTER, &note, crate::theme::regular(11.5), t.text_dim);
    let body = Rect::from_min_max(pos2(r.min.x + 10.0, r.min.y + 24.0), r.max - vec2(10.0, 8.0));
    if !body.is_positive() {
        return;
    }
    let resp = ui.interact(body, ui.scope_id().with("studio_audio_track"), Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, &note));
    let Some(audio) = s.pool.get(*source) else {
        ui.painter().text(body.center(), Align2::CENTER_CENTER, text("media offline"), crate::theme::regular(12.0), t.text_dim);
        return;
    };
    // The waveform draws through the session's timeline zoom: a copy zoomed to the region alone.
    let key = egui::Id::unique("studio_audio_track_view");
    let stamp = (app.engine.revision, id.0, body.width().to_bits());
    type View = std::sync::Arc<(u64, u64, u32, soundcraft_model::Session)>;
    let cached = ui.ctx().data(|d| d.get_temp::<View>(key)).filter(|v| (v.0, v.1, v.2) == stamp);
    let view = cached.unwrap_or_else(|| {
        let mut copy = (*s).clone();
        copy.edit.zoom.scroll = clip.start;
        copy.edit.zoom.samples_per_px = (clip.range().len() as f64 / f64::from(body.width().max(1.0))).max(0.01);
        let v: View = std::sync::Arc::new((stamp.0, stamp.1, stamp.2, copy));
        ui.ctx().data_mut(|d| d.insert_temp(key, std::sync::Arc::clone(&v)));
        v
    });
    let (body_fill, _, wave) = super::regions::colours(clip.color.unwrap_or(track.color), false);
    super::regions::draw_body(ui.painter(), body, body_fill);
    let canvas = crate::waveform::Canvas { painter: &ui.painter().with_clip_rect(body), s: &view.3, tl: body };
    crate::waveform::draw(canvas, clip, audio, track.channels(), body.shrink2(vec2(0.0, 4.0)), wave);
}
