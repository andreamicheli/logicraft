//! The icons a track can have (`track.icon`), drawn in code in a unit square like `super::icons`.

use super::icons::{self, Icon};
use egui::{Color32, CornerRadius, Painter, Rect, Shape, Stroke, StrokeKind, pos2};
use soundcraft_engine::cmd::track_icon::TRACK_ICON_KEY;
use soundcraft_model::Track;

/// The icon's name in English, the key of its translation.
pub(super) fn label(id: &str) -> &'static str {
    match id {
        "waveform" => "Waveform",
        "keys" => "Keyboard",
        "fader" => "Fader",
        "sum" => "Sum",
        "folder" => "Folder",
        "film" => "Film",
        "speaker" => "Speaker",
        "microphone" => "Microphone",
        "drum" => "Drum",
        "guitar" => "Guitar",
        "synth" => "Synthesizer",
        "note" => "Note",
        "headphones" => "Headphones",
        _ => "Star",
    }
}

/// The icon `track` was given, if it has one this version draws.
pub(super) fn chosen(track: &Track) -> Option<&str> {
    let id = track.extensions.get(TRACK_ICON_KEY)?.as_str()?;
    soundcraft_engine::cmd::track_icon::TRACK_ICONS.iter().find(|i| **i == id).copied()
}

/// Draw the track's icon: its own, or the one of its kind.
pub(super) fn draw_for(painter: &Painter, r: Rect, track: &Track, color: Color32) {
    match chosen(track) {
        Some(id) => draw(painter, r, id, color),
        None => icons::draw(painter, r, icons::of_track(track), color),
    }
}

pub(super) fn draw(painter: &Painter, r: Rect, id: &str, c: Color32) {
    let r = Rect::from_center_size(r.center(), egui::Vec2::splat(r.size().min_elem()));
    let at = |x: f32, y: f32| pos2(r.min.x + r.width() * x, r.min.y + r.height() * y);
    let s = Stroke::new((r.width() / 13.0).clamp(1.2, 2.6), c);
    let line = |a: (f32, f32), b: (f32, f32)| {
        painter.line_segment([at(a.0, a.1), at(b.0, b.1)], s);
    };
    let ring = |x: f32, y: f32, radius: f32| {
        painter.circle_stroke(at(x, y), r.width() * radius, s);
    };
    let dot = |x: f32, y: f32, radius: f32| {
        painter.circle_filled(at(x, y), r.width() * radius, c);
    };
    let shared = match id {
        "waveform" => Some(Icon::Waveform),
        "keys" => Some(Icon::Keys),
        "fader" => Some(Icon::Fader),
        "sum" => Some(Icon::Sum),
        "folder" => Some(Icon::Folder),
        "film" => Some(Icon::Film),
        "speaker" => Some(Icon::Speaker),
        _ => None,
    };
    if let Some(icon) = shared {
        return icons::draw(painter, r, icon, c);
    }
    match id {
        "microphone" => {
            let body = Rect::from_min_max(at(0.36, 0.12), at(0.64, 0.56));
            painter.rect_stroke(body, CornerRadius::same((body.width() * 0.5) as u8), s, StrokeKind::Middle);
            let cup: Vec<_> =
                (0..=16).map(|i| i as f32 / 16.0 * std::f32::consts::PI).map(|a| at(0.5 + 0.25 * a.cos(), 0.44 + 0.25 * a.sin())).collect();
            painter.add(Shape::line(cup, s));
            line((0.5, 0.69), (0.5, 0.86));
            line((0.34, 0.86), (0.66, 0.86));
        }
        "drum" => {
            let ellipse = |y: f32| {
                (0..=32).map(|i| i as f32 / 32.0 * std::f32::consts::TAU).map(|a| at(0.5 + 0.34 * a.cos(), y + 0.11 * a.sin())).collect::<Vec<_>>()
            };
            painter.add(Shape::line(ellipse(0.42), s));
            line((0.16, 0.42), (0.16, 0.7));
            line((0.84, 0.42), (0.84, 0.7));
            painter.add(Shape::line(ellipse(0.7).into_iter().take(17).collect(), s));
            line((0.2, 0.12), (0.45, 0.38));
            line((0.8, 0.12), (0.55, 0.38));
        }
        "guitar" => {
            ring(0.38, 0.66, 0.23);
            ring(0.52, 0.48, 0.14);
            line((0.56, 0.44), (0.82, 0.18));
            line((0.78, 0.14), (0.86, 0.22));
            dot(0.4, 0.64, 0.06);
        }
        "synth" => {
            painter.rect_stroke(Rect::from_min_max(at(0.12, 0.22), at(0.88, 0.78)), CornerRadius::same(2), s, StrokeKind::Middle);
            for x in [0.3, 0.5, 0.7] {
                ring(x, 0.4, 0.07);
            }
            for x in [0.28, 0.42, 0.56, 0.7] {
                line((x, 0.58), (x, 0.78));
            }
        }
        "note" => {
            line((0.62, 0.16), (0.62, 0.68));
            line((0.62, 0.16), (0.82, 0.34));
            dot(0.48, 0.7, 0.14);
        }
        "headphones" => {
            let band: Vec<_> =
                (0..=20).map(|i| std::f32::consts::PI * (1.0 + i as f32 / 20.0)).map(|a| at(0.5 + 0.32 * a.cos(), 0.56 + 0.38 * a.sin())).collect();
            painter.add(Shape::line(band, s));
            for x in [0.18, 0.82] {
                painter.rect_filled(Rect::from_center_size(at(x, 0.66), egui::vec2(r.width() * 0.16, r.height() * 0.3)), 2.0, c);
            }
        }
        _ => {
            let points: Vec<_> = (0..10)
                .map(|i| {
                    let a = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 5.0;
                    let radius = if i % 2 == 0 { 0.38 } else { 0.16 };
                    at(0.5 + radius * a.cos(), 0.52 + radius * a.sin())
                })
                .collect();
            painter.add(Shape::closed_line(points, s));
        }
    }
}
