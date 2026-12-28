//! The Studio layout's own icons, drawn in code like `crate::icons`, in a unit square.

use egui::{Color32, CornerRadius, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, pos2};
use soundcraft_model::{Track, TrackKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Icon {
    Library,
    Inspector,
    Toolbar,
    QuickControls,
    Mixer,
    Editors,
    ListEditors,
    Notes,
    Loops,
    Browser,
    Cycle,
    Metronome,
    Capture,
    CountIn,
    Automation,
    Global,
    Plus,
    Close,
    Speaker,
    Waveform,
    Keys,
    Fader,
    Sum,
    Folder,
    Film,
    Warp,
    ClipGrid,
    TracksArea,
    Disc,
    ToTracks,
    Play,
    Stop,
}

/// The icon a track shows until it can have one of its own.
pub(super) fn of_track(track: &Track) -> Icon {
    match track.kind {
        TrackKind::Audio => Icon::Waveform,
        TrackKind::Midi | TrackKind::Instrument => Icon::Keys,
        TrackKind::Aux | TrackKind::Vca => Icon::Fader,
        TrackKind::Master => Icon::Sum,
        TrackKind::Folder => Icon::Folder,
        TrackKind::Video => Icon::Film,
    }
}

pub(super) fn draw(painter: &Painter, r: Rect, icon: Icon, c: Color32) {
    let r = Rect::from_center_size(r.center(), egui::Vec2::splat(r.size().min_elem()));
    let at = |x: f32, y: f32| pos2(r.min.x + r.width() * x, r.min.y + r.height() * y);
    let s = Stroke::new((r.width() / 13.0).clamp(1.2, 2.6), c);
    let line = |a: Pos2, b: Pos2| {
        painter.line_segment([a, b], s);
    };
    let frame = |a: Pos2, b: Pos2| {
        painter.rect_stroke(Rect::from_min_max(a, b), CornerRadius::same(2), s, StrokeKind::Middle);
    };
    let fill = |a: Pos2, b: Pos2| {
        painter.rect_filled(Rect::from_min_max(a, b), 1.0, c);
    };
    match icon {
        Icon::Warp => {
            // A wave that gets wider, between two markers.
            let pts = (0..=40).map(|i| {
                let x = i as f32 / 40.0;
                at(0.16 + 0.68 * x, 0.56 - 0.2 * (std::f32::consts::TAU * 2.0 * x.powf(1.7)).sin())
            });
            painter.add(Shape::line(pts.collect(), s));
            for x in [0.16, 0.84] {
                line(at(x, 0.14), at(x, 0.86));
            }
        }
        Icon::Library => {
            for (x, top) in [(0.2, 0.18), (0.38, 0.18), (0.56, 0.26)] {
                frame(at(x, top), at(x + 0.12, 0.82));
            }
            line(at(0.76, 0.24), at(0.88, 0.8));
        }
        Icon::Inspector => {
            painter.circle_stroke(at(0.5, 0.5), r.width() * 0.36, s);
            painter.circle_filled(at(0.5, 0.33), r.width() * 0.055, c);
            line(at(0.5, 0.46), at(0.5, 0.7));
        }
        Icon::Toolbar => {
            frame(at(0.14, 0.24), at(0.86, 0.76));
            line(at(0.14, 0.44), at(0.86, 0.44));
            for x in [0.26, 0.42, 0.58] {
                painter.circle_filled(at(x, 0.34), r.width() * 0.04, c);
            }
        }
        Icon::QuickControls => {
            for (x, turn) in [(0.3, -0.6_f32), (0.7, 0.7)] {
                let o = at(x, 0.5);
                painter.circle_stroke(o, r.width() * 0.17, s);
                line(o, o + egui::Vec2::angled(turn - std::f32::consts::FRAC_PI_2) * r.width() * 0.16);
            }
        }
        Icon::Mixer => {
            for (x, y) in [(0.24, 0.62), (0.5, 0.36), (0.76, 0.54)] {
                line(at(x, 0.16), at(x, 0.84));
                fill(at(x - 0.1, y - 0.06), at(x + 0.1, y + 0.06));
            }
        }
        Icon::Editors => {
            line(at(0.24, 0.76), at(0.3, 0.58));
            line(at(0.3, 0.58), at(0.68, 0.2));
            line(at(0.68, 0.2), at(0.8, 0.32));
            line(at(0.8, 0.32), at(0.42, 0.7));
            line(at(0.42, 0.7), at(0.24, 0.76));
            line(at(0.54, 0.84), at(0.84, 0.84));
        }
        Icon::ListEditors => {
            for y in [0.28, 0.5, 0.72] {
                painter.circle_filled(at(0.2, y), r.width() * 0.05, c);
                line(at(0.34, y), at(0.84, y));
            }
        }
        Icon::Notes => {
            frame(at(0.22, 0.16), at(0.78, 0.84));
            for (y, to) in [(0.36, 0.66), (0.5, 0.66), (0.64, 0.54)] {
                line(at(0.34, y), at(to, y));
            }
        }
        Icon::Loops => {
            // A figure of eight.
            let pts = (0..=40).map(|i| {
                let a = i as f32 / 40.0 * std::f32::consts::TAU;
                at(0.5 + 0.36 * a.sin(), 0.5 + 0.36 * a.sin() * a.cos())
            });
            painter.add(Shape::line(pts.collect(), s));
        }
        Icon::Browser => {
            frame(at(0.16, 0.22), at(0.84, 0.72));
            fill(at(0.24, 0.3), at(0.4, 0.64));
            line(at(0.48, 0.38), at(0.76, 0.38));
            line(at(0.48, 0.54), at(0.76, 0.54));
            line(at(0.34, 0.84), at(0.66, 0.84));
        }
        Icon::Cycle => {
            for (from, sign) in [(0.0, 1.0), (std::f32::consts::PI, -1.0)] {
                let arc = (0..=14).map(|i| {
                    let a = from + 0.35 + i as f32 / 14.0 * 2.3;
                    at(0.5 + 0.34 * a.cos(), 0.5 + 0.28 * a.sin())
                });
                let pts: Vec<Pos2> = arc.collect();
                let tip = pts.last().copied().unwrap_or_else(|| r.center());
                painter.add(Shape::line(pts, s));
                let k = r.width() * 0.13 * sign;
                let points = vec![tip + egui::vec2(-1.4 * k, 0.2 * k), tip + egui::vec2(0.2 * k, 1.3 * k), tip + egui::vec2(0.6 * k, -0.9 * k)];
                painter.add(Shape::convex_polygon(points, c, Stroke::NONE));
            }
        }
        Icon::Metronome => {
            painter.add(Shape::closed_line(vec![at(0.4, 0.16), at(0.6, 0.16), at(0.78, 0.84), at(0.22, 0.84)], s));
            line(at(0.26, 0.66), at(0.74, 0.66));
            line(at(0.5, 0.66), at(0.78, 0.26));
        }
        // A ring round a dot: what was played, taken after the fact.
        Icon::Capture => {
            painter.circle_stroke(at(0.5, 0.5), r.width() * 0.36, egui::Stroke::new(1.5, c));
            painter.circle_filled(at(0.5, 0.5), r.width() * 0.16, c);
        }
        Icon::CountIn => {
            let font = crate::theme::bold(r.height() * 0.56);
            painter.text(at(0.5, 0.5), egui::Align2::CENTER_CENTER, "1234", egui::FontId { size: font.size * 0.8, ..font }, c);
        }
        Icon::Automation => {
            line(at(0.14, 0.72), at(0.38, 0.34));
            line(at(0.38, 0.34), at(0.62, 0.62));
            line(at(0.62, 0.62), at(0.86, 0.26));
            for (x, y) in [(0.14, 0.72), (0.38, 0.34), (0.62, 0.62), (0.86, 0.26)] {
                painter.circle_filled(at(x, y), r.width() * 0.08, c);
            }
        }
        Icon::Global => {
            for (y, x) in [(0.28, 0.3), (0.5, 0.58), (0.72, 0.42)] {
                line(at(0.14, y), at(0.86, y));
                painter.circle_filled(at(x, y), r.width() * 0.08, c);
            }
        }
        Icon::Plus => {
            line(at(0.5, 0.22), at(0.5, 0.78));
            line(at(0.22, 0.5), at(0.78, 0.5));
        }
        Icon::Close => {
            line(at(0.3, 0.3), at(0.7, 0.7));
            line(at(0.7, 0.3), at(0.3, 0.7));
        }
        Icon::Speaker => crate::icons::draw(painter, r, "speaker", c),
        Icon::Waveform => {
            for (i, h) in [0.16, 0.34, 0.62, 0.4, 0.74, 0.5, 0.26, 0.12].into_iter().enumerate() {
                let x = 0.15 + i as f32 * 0.1;
                line(at(x, 0.5 - h * 0.5), at(x, 0.5 + h * 0.5));
            }
        }
        Icon::Keys => {
            frame(at(0.12, 0.24), at(0.88, 0.76));
            for x in [0.31, 0.5, 0.69] {
                line(at(x, 0.24), at(x, 0.76));
                fill(at(x - 0.055, 0.24), at(x + 0.055, 0.54));
            }
        }
        Icon::Fader => {
            line(at(0.5, 0.14), at(0.5, 0.86));
            fill(at(0.32, 0.4), at(0.68, 0.56));
            for y in [0.22, 0.78] {
                line(at(0.26, y), at(0.38, y));
                line(at(0.62, y), at(0.74, y));
            }
        }
        Icon::Sum => {
            painter.add(Shape::line(
                vec![at(0.74, 0.28), at(0.74, 0.18), at(0.28, 0.18), at(0.54, 0.5), at(0.28, 0.82), at(0.74, 0.82), at(0.74, 0.72)],
                s,
            ));
        }
        Icon::Folder => crate::icons::draw(painter, r, "folder", c),
        Icon::ClipGrid => {
            for (x, y) in [(0.16, 0.16), (0.56, 0.16), (0.16, 0.56)] {
                frame(at(x, y), at(x + 0.28, y + 0.28));
            }
            fill(at(0.54, 0.54), at(0.86, 0.86));
        }
        Icon::TracksArea => {
            for (y, a, b) in [(0.16, 0.12, 0.6), (0.42, 0.34, 0.88), (0.68, 0.12, 0.46)] {
                fill(at(a, y), at(b, y + 0.17));
            }
        }
        Icon::Disc => {
            painter.circle_stroke(at(0.5, 0.5), r.width() * 0.36, s);
            painter.circle_filled(at(0.5, 0.5), r.width() * 0.08, c);
            line(at(0.5, 0.5), at(0.5, 0.16));
        }
        Icon::ToTracks => {
            line(at(0.14, 0.5), at(0.6, 0.5));
            painter.add(Shape::convex_polygon(vec![at(0.52, 0.3), at(0.76, 0.5), at(0.52, 0.7)], c, Stroke::NONE));
            line(at(0.86, 0.2), at(0.86, 0.8));
        }
        Icon::Play => {
            painter.add(Shape::convex_polygon(vec![at(0.28, 0.16), at(0.84, 0.5), at(0.28, 0.84)], c, Stroke::NONE));
        }
        Icon::Stop => fill(at(0.22, 0.22), at(0.78, 0.78)),
        Icon::Film => {
            frame(at(0.14, 0.24), at(0.86, 0.76));
            for y in [0.32, 0.68] {
                for x in [0.24, 0.42, 0.6, 0.76] {
                    painter.circle_filled(at(x, y), r.width() * 0.035, c);
                }
            }
        }
    }
}
