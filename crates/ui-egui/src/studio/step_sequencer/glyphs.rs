//! The sequencer's small drawings, made for it.

use egui::{Color32, Painter, Rect, Shape, Stroke, pos2, vec2};
use soundcraft_engine::pattern::{Mode, Target};

#[derive(Clone, Copy)]
pub(super) enum Glyph {
    Open(bool),
    Mode(Option<Mode>),
    RotateLeft,
    RotateRight,
    Minus,
    Plus,
    Dice,
    Clear,
}

pub(super) fn draw(p: &Painter, r: Rect, g: Glyph, c: Color32) {
    let m = r.center();
    let s = Stroke::new(1.5, c);
    let line = |a: (f32, f32), b: (f32, f32)| {
        p.line_segment([m + vec2(a.0, a.1), m + vec2(b.0, b.1)], s);
    };
    let head = |tip: (f32, f32), dir: f32| {
        let tip = m + vec2(tip.0, tip.1);
        p.add(Shape::convex_polygon(vec![tip, tip + vec2(-4.0 * dir, -3.0), tip + vec2(-4.0 * dir, 3.0)], c, Stroke::NONE));
    };
    match g {
        Glyph::Open(open) => {
            let pts = if open { [(-4.0, -2.0), (4.0, -2.0), (0.0, 3.0)] } else { [(-2.0, -4.0), (3.0, 0.0), (-2.0, 4.0)] };
            p.add(Shape::convex_polygon(pts.iter().map(|(x, y)| m + vec2(*x, *y)).collect(), c, Stroke::NONE));
        }
        Glyph::Mode(None) | Glyph::Mode(Some(Mode::Forward)) => {
            line((-6.0, 0.0), (3.0, 0.0));
            head((7.0, 0.0), 1.0);
        }
        Glyph::Mode(Some(Mode::Backward)) => {
            line((6.0, 0.0), (-3.0, 0.0));
            head((-7.0, 0.0), -1.0);
        }
        Glyph::Mode(Some(Mode::PingPong)) => {
            line((-3.0, 0.0), (3.0, 0.0));
            head((7.0, 0.0), 1.0);
            head((-7.0, 0.0), -1.0);
        }
        Glyph::Mode(Some(Mode::Random)) => {
            line((-6.0, -3.0), (4.0, 3.0));
            line((-6.0, 3.0), (4.0, -3.0));
            head((7.0, 3.5), 1.0);
            head((7.0, -3.5), 1.0);
        }
        Glyph::RotateLeft => {
            line((-2.0, 0.0), (5.0, 0.0));
            head((-6.0, 0.0), -1.0);
            line((5.0, -4.0), (5.0, 4.0));
        }
        Glyph::RotateRight => {
            line((-5.0, 0.0), (2.0, 0.0));
            head((6.0, 0.0), 1.0);
            line((-5.0, -4.0), (-5.0, 4.0));
        }
        Glyph::Minus => line((-4.0, 0.0), (4.0, 0.0)),
        Glyph::Plus => {
            line((-4.0, 0.0), (4.0, 0.0));
            line((0.0, -4.0), (0.0, 4.0));
        }
        Glyph::Dice => {
            p.rect_stroke(Rect::from_center_size(m, vec2(12.0, 12.0)), 3.0, s, egui::StrokeKind::Inside);
            for d in [(-3.0, -3.0), (0.0, 0.0), (3.0, 3.0)] {
                p.circle_filled(m + vec2(d.0, d.1), 1.2, c);
            }
        }
        Glyph::Clear => {
            line((-4.0, -4.0), (4.0, 4.0));
            line((-4.0, 4.0), (4.0, -4.0));
        }
    }
}

/// What a row plays, drawn in its colour: a drum head for a drum note, a key for another note, a knob for a
/// controller, a bent line for pitch bend.
pub(super) fn target(p: &Painter, r: Rect, t: Target, color: Color32, ground: Color32) {
    let m = r.center();
    p.rect_filled(Rect::from_center_size(m, vec2(18.0, 18.0)), 4.0, color);
    let s = Stroke::new(1.4, ground);
    match t {
        Target::Note { pitch } if (35..=82).contains(&pitch) && soundcraft_midi::gm_drum_name(pitch).is_some() => {
            p.circle_stroke(m, 5.5, s);
            p.circle_filled(m, 2.0, ground);
        }
        Target::Note { .. } => {
            p.rect_stroke(Rect::from_center_size(m, vec2(10.0, 11.0)), 1.0, s, egui::StrokeKind::Inside);
            p.rect_filled(Rect::from_center_size(pos2(m.x, m.y - 2.5), vec2(3.0, 6.0)), 0.0, ground);
        }
        Target::PitchBend => {
            p.line(vec![m + vec2(-6.0, 4.0), m + vec2(-1.0, 3.0), m + vec2(2.0, -3.0), m + vec2(6.0, -4.0)], s);
        }
        Target::Automation => {
            let points = [vec2(-6.0, 4.0), vec2(-1.0, -4.0), vec2(6.0, 1.0)].map(|v| m + v);
            p.line(points.to_vec(), s);
            for at in points {
                p.circle_filled(at, 1.8, ground);
            }
        }
        Target::Cc { .. } | Target::Pressure => {
            p.circle_stroke(m, 5.5, s);
            p.line_segment([m, m + vec2(3.0, -4.0)], s);
        }
    }
}
