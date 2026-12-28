//! What is drawn in a cell: its sound or its notes, round a disc or along a strip, and how far it has played.

use crate::SoundApp;
use crate::theme::RegionColours;
use egui::{Color32, Id, Painter, Pos2, Rect, Shape, Stroke, Vec2, pos2, vec2};
use soundcraft_mix::Cell;
use soundcraft_model::{Clip, ClipContent, Session};
use soundcraft_time::Range;
use std::collections::HashMap;
use std::sync::Arc;

/// The parts a sound is summed up in.
const PARTS: usize = 72;
/// The most notes a thumbnail draws.
const NOTES: usize = 400;

/// What a cell has to draw, over its length.
pub(super) enum Look {
    /// How loud each part is, 0 to 1.
    Sound(Vec<f32>),
    /// Start and end, 0 to 1 of the length, and height, 0 to 1 of the pitches.
    Notes(Vec<[f32; 3]>),
    Missing,
}

/// The looks of a document, until it changes.
#[derive(Clone, Default)]
struct Looks {
    of: (u64, u64),
    looks: HashMap<u64, Arc<Look>>,
}

pub(super) fn look(app: &SoundApp, ctx: &egui::Context, s: &Session, clip: &Clip, cell: &Cell) -> Arc<Look> {
    let key = Id::unique("clip_grid_looks");
    let now = (app.doc_epoch, app.engine.revision);
    let kept = ctx.data(|d| d.get_temp::<Arc<std::sync::Mutex<Looks>>>(key)).unwrap_or_default();
    ctx.data_mut(|d| d.insert_temp(key, Arc::clone(&kept)));
    let mut kept = kept.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if kept.of != now {
        *kept = Looks { of: now, looks: HashMap::new() };
    }
    Arc::clone(kept.looks.entry(clip.id.0).or_insert_with(|| Arc::new(make(s, clip, cell))))
}

fn make(s: &Session, clip: &Clip, cell: &Cell) -> Look {
    match &clip.content {
        ClipContent::Audio { source, .. } => {
            let Some(audio) = s.pool.get(*source) else { return Look::Missing };
            let sample = |tick| s.tempo.tick_to_samples(tick, s.sample_rate);
            let range = Range::new(sample(cell.start), sample(cell.start.saturating_add(cell.length)));
            let parts = crate::waveform::outline(clip, audio, range, PARTS);
            let top = parts.iter().map(|(lo, hi)| hi.max(-lo)).fold(0.0_f32, f32::max).max(1e-4);
            Look::Sound(parts.iter().map(|(lo, hi)| (hi.max(-lo) / top).clamp(0.0, 1.0)).collect())
        }
        ClipContent::Midi { sequence } => {
            let (from, long) = (cell.start as f32, cell.length.max(1) as f32);
            let inside =
                |n: &&soundcraft_midi::Note| n.start < cell.start.saturating_add(cell.length) && n.start.saturating_add(n.length) > cell.start;
            let notes: Vec<_> = sequence.notes.iter().filter(inside).take(NOTES).collect();
            let (lo, hi) = notes.iter().fold((127_u8, 0_u8), |(lo, hi), n| (lo.min(n.pitch), hi.max(n.pitch)));
            let span = f32::from(hi.saturating_sub(lo));
            let at = |tick: i64| ((tick as f32 - from) / long).clamp(0.0, 1.0);
            let height = |p: u8| if span > 0.0 { f32::from(p.saturating_sub(lo)) / span } else { 0.5 };
            Look::Notes(notes.iter().map(|n| [at(n.start), at(n.start.saturating_add(n.length)), height(n.pitch)]).collect())
        }
        ClipContent::Video { .. } => Look::Missing,
    }
}

/// A place on the ring round `c`, `at` of a turn from the top.
fn on_ring(c: Pos2, r: f32, at: f32) -> Pos2 {
    c + Vec2::angled(at * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2) * r
}

/// An arc from `a` to `b` of a turn.
pub(super) fn arc(p: &Painter, c: Pos2, r: f32, (a, b): (f32, f32), stroke: Stroke) {
    let steps = (((b - a).abs() * 64.0).ceil() as usize).clamp(1, 96);
    let points = (0..=steps).map(|i| on_ring(c, r, a + (b - a) * i as f32 / steps as f32)).collect();
    p.add(Shape::line(points, stroke));
}

/// The cell as a disc in the circle of radius `r`: one turn is its length, from the top.
pub(super) fn disc(p: &Painter, c: Pos2, r: f32, look: &Look, colours: &RegionColours, played: Option<f32>) {
    let (inner, outer) = (r * 0.46, r - 2.0);
    let back = if colours.body.intensity() > 0.5 { Color32::WHITE } else { Color32::BLACK };
    p.circle_filled(c, r, colours.body.lerp_to_gamma(back, 0.25));
    // What has played is bright, the rest is dimmer.
    let ink = |at: f32| if played.is_none_or(|to| at <= to) { colours.wave } else { colours.wave.gamma_multiply(0.5) };
    let room = outer - inner - 2.0;
    match look {
        Look::Sound(parts) => {
            let n = parts.len().max(1) as f32;
            let weight = (inner * std::f32::consts::TAU / n * 0.8).clamp(1.0, 2.5);
            for (i, loud) in parts.iter().enumerate() {
                let at = (i as f32 + 0.5) / n;
                let long = (room * loud).max(1.0);
                p.line_segment([on_ring(c, inner + 1.0, at), on_ring(c, inner + 1.0 + long, at)], Stroke::new(weight, ink(at)));
            }
        }
        Look::Notes(notes) => {
            for [a, b, height] in notes {
                let b = b.max(a + 0.008);
                arc(p, c, inner + 2.5 + (room - 3.0).max(0.0) * height, (*a, b), Stroke::new(2.0, ink(*a)));
            }
        }
        Look::Missing => {}
    }
    p.circle_stroke(c, r - 0.5, Stroke::new(1.0, colours.name));
    if let Some(at) = played {
        arc(p, c, r - 1.5, (0.0, at), Stroke::new(3.0, colours.name));
        p.line_segment([on_ring(c, inner, at), on_ring(c, r - 1.0, at)], Stroke::new(2.0, crate::theme::Tokens::current().studio.playhead));
    }
}

/// The cell along `r`: a waveform or its notes.
pub(super) fn strip(p: &Painter, r: Rect, look: &Look, colours: &RegionColours, played: Option<f32>) {
    let p = p.with_clip_rect(r.intersect(p.clip_rect()));
    let ink = |at: f32| if played.is_none_or(|to| at <= to) { colours.wave } else { colours.wave.gamma_multiply(0.5) };
    match look {
        Look::Sound(parts) => {
            let w = r.width() / parts.len().max(1) as f32;
            for (i, loud) in parts.iter().enumerate() {
                let at = (i as f32 + 0.5) / parts.len() as f32;
                let size = vec2((w - 0.4).max(0.6), (r.height() * loud).max(1.0));
                p.rect_filled(Rect::from_center_size(pos2(r.min.x + r.width() * at, r.center().y), size), 0.0, ink(at));
            }
        }
        Look::Notes(notes) => {
            for [a, b, height] in notes {
                let y = r.max.y - 3.0 - (r.height() - 6.0) * height;
                let (x0, x1) = (r.min.x + r.width() * a, r.min.x + r.width() * b);
                p.rect_filled(Rect::from_min_max(pos2(x0, y - 1.25), pos2(x1.max(x0 + 1.5), y + 1.25)), 1.0, ink(*a));
            }
        }
        Look::Missing => {}
    }
    if let Some(at) = played {
        p.vline(r.min.x + r.width() * at, r.y_range(), Stroke::new(1.5, crate::theme::Tokens::current().studio.playhead));
    }
}
