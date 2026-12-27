//! The tools of the tracks area: what they are called, how they are drawn and which of the engine's Edit tools each one
//! stands for. What a press does with them is in `gestures`.

use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, pos2, vec2};
use soundcraft_model::Tool;

/// A tool of the tracks area.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArrangeTool {
    #[default]
    Pointer,
    Pencil,
    Eraser,
    Text,
    Scissors,
    Glue,
    Solo,
    Mute,
    Zoom,
    Fade,
    AutomationSelect,
    AutomationCurve,
    Marquee,
    Gain,
    /// Not in the tool menu: the Edit window's Scrubber, while the session has it.
    Scrub,
}

impl ArrangeTool {
    /// The tool menu's, in its order.
    pub const ALL: [Self; 14] = [
        Self::Pointer,
        Self::Pencil,
        Self::Eraser,
        Self::Text,
        Self::Scissors,
        Self::Glue,
        Self::Solo,
        Self::Mute,
        Self::Zoom,
        Self::Fade,
        Self::AutomationSelect,
        Self::AutomationCurve,
        Self::Marquee,
        Self::Gain,
    ];

    /// The letter that chooses it while the tool menu is open.
    pub(crate) const fn key(self) -> egui::Key {
        use egui::Key;
        match self {
            Self::Pointer | Self::Scrub => Key::T,
            Self::Pencil => Key::P,
            Self::Eraser => Key::E,
            Self::Text => Key::X,
            Self::Scissors => Key::I,
            Self::Glue => Key::G,
            Self::Solo => Key::S,
            Self::Mute => Key::M,
            Self::Zoom => Key::Z,
            Self::Fade => Key::A,
            Self::AutomationSelect => Key::U,
            Self::AutomationCurve => Key::W,
            Self::Marquee => Key::R,
            Self::Gain => Key::N,
        }
    }

    pub const fn id(self) -> &'static str {
        match self {
            Self::Pointer => "pointer",
            Self::Pencil => "pencil",
            Self::Eraser => "eraser",
            Self::Text => "text",
            Self::Scissors => "scissors",
            Self::Glue => "glue",
            Self::Solo => "solo",
            Self::Mute => "mute",
            Self::Zoom => "zoom",
            Self::Fade => "fade",
            Self::AutomationSelect => "automation_select",
            Self::AutomationCurve => "automation_curve",
            Self::Marquee => "marquee",
            Self::Gain => "gain",
            Self::Scrub => "scrub",
        }
    }

    /// The tool's name in English, the key of its translation.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Pointer => "Pointer Tool",
            Self::Pencil => "Pencil Tool",
            Self::Eraser => "Eraser Tool",
            Self::Text => "Text Tool",
            Self::Scissors => "Scissors Tool",
            Self::Glue => "Glue Tool",
            Self::Solo => "Solo Tool",
            Self::Mute => "Mute Tool",
            Self::Zoom => "Zoom Tool",
            Self::Fade => "Fade Tool",
            Self::AutomationSelect => "Automation Select Tool",
            Self::AutomationCurve => "Automation Curve Tool",
            Self::Marquee => "Marquee Tool",
            Self::Gain => "Gain Tool",
            Self::Scrub => "Scrub Tool",
        }
    }

    /// Why the tool can't be used, in English, for the ones that do nothing yet.
    pub const fn refusal(self) -> Option<&'static str> {
        match self {
            Self::Solo => Some("A region can't be played without the others of its track yet: solo the track instead"),
            Self::AutomationSelect => {
                Some("Automation can't be selected apart from its track yet: Shift-drag with the Pointer selects a range of it")
            }
            _ => None,
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.id() == s).or_else(|| Tool::from_id(s).map(Self::of_engine))
    }

    /// The Edit tool that comes nearest, which the engine keeps with the session.
    pub const fn engine(self) -> Tool {
        match self {
            Self::Pencil => Tool::Pencil,
            Self::Zoom => Tool::Zoom,
            Self::Marquee => Tool::Selector,
            Self::Scrub => Tool::Scrubber,
            _ => Tool::Smart,
        }
    }

    /// The tool for an Edit tool that was chosen elsewhere.
    pub const fn of_engine(tool: Tool) -> Self {
        match tool {
            Tool::Pencil => Self::Pencil,
            Tool::Zoom => Self::Zoom,
            Tool::Selector => Self::Marquee,
            Tool::Scrubber => Self::Scrub,
            Tool::Smart | Tool::Trim | Tool::Grabber => Self::Pointer,
        }
    }
}

/// Draw the tool's icon in `r`.
pub(crate) fn draw(p: &Painter, r: Rect, tool: ArrangeTool, c: Color32) {
    let s = Stroke::new((r.width() / 13.0).clamp(1.2, 2.0), c);
    let at = |x: f32, y: f32| pos2(r.min.x + r.width() * x, r.min.y + r.height() * y);
    let line = |pts: &[(f32, f32)]| {
        p.add(Shape::line(pts.iter().map(|(x, y)| at(*x, *y)).collect(), s));
    };
    let closed = |pts: &[(f32, f32)]| {
        p.add(Shape::closed_line(pts.iter().map(|(x, y)| at(*x, *y)).collect(), s));
    };
    let ring = |x: f32, y: f32, k: f32| {
        p.circle_stroke(at(x, y), r.width() * k, s);
    };
    match tool {
        ArrangeTool::Pointer => crate::icons::draw(p, r, "arrow", c),
        ArrangeTool::Pencil => crate::icons::draw(p, r, "pencil", c),
        ArrangeTool::Zoom => crate::icons::draw(p, r, "zoom", c),
        ArrangeTool::Scrub => crate::icons::draw(p, r, "scrubber", c),
        ArrangeTool::Eraser => {
            closed(&[(0.14, 0.62), (0.52, 0.2), (0.86, 0.46), (0.5, 0.86), (0.3, 0.86)]);
            line(&[(0.34, 0.4), (0.68, 0.66)]);
        }
        ArrangeTool::Text => {
            line(&[(0.22, 0.32), (0.22, 0.2), (0.78, 0.2), (0.78, 0.32)]);
            line(&[(0.5, 0.2), (0.5, 0.82)]);
            line(&[(0.38, 0.82), (0.62, 0.82)]);
        }
        ArrangeTool::Scissors => {
            ring(0.28, 0.76, 0.12);
            ring(0.72, 0.76, 0.12);
            line(&[(0.36, 0.66), (0.7, 0.14)]);
            line(&[(0.64, 0.66), (0.3, 0.14)]);
        }
        ArrangeTool::Glue => {
            closed(&[(0.3, 0.48), (0.7, 0.48), (0.7, 0.88), (0.3, 0.88)]);
            line(&[(0.38, 0.48), (0.46, 0.14), (0.54, 0.14), (0.62, 0.48)]);
        }
        ArrangeTool::Solo => {
            closed(&[(0.16, 0.38), (0.32, 0.38), (0.54, 0.18), (0.54, 0.82), (0.32, 0.62), (0.16, 0.62)]);
            line(&[(0.66, 0.36), (0.72, 0.5), (0.66, 0.64)]);
            line(&[(0.78, 0.26), (0.88, 0.5), (0.78, 0.74)]);
        }
        ArrangeTool::Mute => {
            closed(&[(0.16, 0.38), (0.32, 0.38), (0.54, 0.18), (0.54, 0.82), (0.32, 0.62), (0.16, 0.62)]);
            line(&[(0.66, 0.38), (0.88, 0.62)]);
            line(&[(0.88, 0.38), (0.66, 0.62)]);
        }
        ArrangeTool::Fade => {
            line(&[(0.12, 0.8), (0.88, 0.8), (0.88, 0.2)]);
            let curve = (0..=10).map(|i| {
                let x = i as f32 / 10.0;
                (0.12 + 0.76 * x, 0.8 - 0.6 * x * x)
            });
            line(&curve.collect::<Vec<_>>());
        }
        ArrangeTool::AutomationSelect => {
            line(&[(0.1, 0.7), (0.36, 0.7), (0.62, 0.32), (0.9, 0.32)]);
            for x in [0.28, 0.7] {
                line(&[(x, 0.12), (x, 0.24)]);
                line(&[(x, 0.42), (x, 0.58)]);
                line(&[(x, 0.76), (x, 0.88)]);
            }
        }
        ArrangeTool::AutomationCurve => {
            let curve = (0..=10).map(|i| {
                let x = i as f32 / 10.0;
                (0.16 + 0.68 * x, 0.8 - 0.6 * x.powi(3))
            });
            line(&curve.collect::<Vec<_>>());
            ring(0.16, 0.8, 0.07);
            ring(0.84, 0.2, 0.07);
        }
        ArrangeTool::Marquee => {
            line(&[(0.5, 0.1), (0.5, 0.9)]);
            line(&[(0.1, 0.5), (0.9, 0.5)]);
            closed(&[(0.28, 0.28), (0.72, 0.28), (0.72, 0.72), (0.28, 0.72)]);
        }
        ArrangeTool::Gain => {
            line(&[(0.5, 0.12), (0.5, 0.88)]);
            line(&[(0.34, 0.3), (0.5, 0.12), (0.66, 0.3)]);
            line(&[(0.34, 0.7), (0.5, 0.88), (0.66, 0.7)]);
        }
    }
}

/// Show `tool` in place of the pointer, or beside it where only its icon tells it.
pub(crate) fn cursor(ctx: &egui::Context, at: Pos2, tool: ArrangeTool) {
    let icon = match tool {
        ArrangeTool::Pointer | ArrangeTool::Scrub => egui::CursorIcon::Default,
        ArrangeTool::Pencil => {
            crate::icons::pencil_cursor(ctx, at);
            return;
        }
        ArrangeTool::Text => egui::CursorIcon::Text,
        ArrangeTool::Zoom => egui::CursorIcon::ZoomIn,
        ArrangeTool::Marquee => egui::CursorIcon::Crosshair,
        _ => {
            badge(ctx, at, |p, r, c| draw(p, r, tool, c));
            egui::CursorIcon::Default
        }
    };
    ctx.set_cursor_icon(icon);
}

/// A small icon beside the pointer, light on a dark edge so it reads on any region.
pub(super) fn badge(ctx: &egui::Context, at: Pos2, icon: impl Fn(&Painter, Rect, Color32)) {
    let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("studio_tool_cursor")));
    let r = Rect::from_min_size(at + vec2(11.0, 9.0), vec2(17.0, 17.0));
    for by in [vec2(-1.0, 0.0), vec2(1.0, 0.0), vec2(0.0, -1.0), vec2(0.0, 1.0)] {
        icon(&p, r.translate(by), Color32::BLACK);
    }
    icon(&p, r, Color32::WHITE);
}
