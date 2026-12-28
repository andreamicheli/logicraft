//! How the Studio layout draws a region: a rounded body with its name on a strip across the top. The waveform, the notes,
//! the fades and all hit-testing are the Edit window's (`edit_window::clips`, `edit_window::input`).

use crate::SoundApp;
use crate::theme::{RegionColours, Tokens};
use egui::{Align2, Color32, CornerRadius, Painter, Rect, Stroke, StrokeKind, pos2, vec2};
use soundcraft_model::Clip;

const RADIUS: f32 = 4.0;
const NAME_H: f32 = 15.0;

/// The height of the name's strip on a region `h` high: none when what is under it would get no room.
pub(super) fn name_height(h: f32) -> f32 {
    match h {
        36.0.. => NAME_H,
        22.0.. => 12.0,
        _ => 0.0,
    }
}

/// Where a track's automation line runs: under the names of its regions.
pub(crate) fn line_area(track: &soundcraft_model::Track, lane: Rect) -> Rect {
    if track.kind.has_playlist() { below_name(lane) } else { lane }
}

/// The part of the region `r` under its name.
pub(crate) fn below_name(r: Rect) -> Rect {
    r.with_min_y(r.min.y + name_height(r.height()))
}

/// The body and waveform of a region of this colour, in `clip_colors`' order.
pub(crate) fn colours(color: [u8; 3], selected: bool) -> (Color32, Color32, Color32) {
    let c = RegionColours::of(color, selected);
    (c.body, c.name, c.wave)
}

pub(crate) fn draw_body(painter: &Painter, r: Rect, body: Color32) {
    painter.rect(r, RADIUS, body, Stroke::new(1.0, Tokens::current().border), StrokeKind::Inside);
}

/// The ends of a selected time range on a lane: a thin line at each that is in view. The veil shows what is between.
pub(crate) fn draw_range_ends(painter: &Painter, lane: Rect, (from, to): (f32, f32)) {
    for x in [from + 0.5, to - 0.5].into_iter().filter(|x| lane.x_range().contains(*x)) {
        painter.vline(x, lane.y_range(), Stroke::new(1.0, Tokens::current().accent));
    }
}

/// The name strip, over the region's body, with the marks it carries at its right, and the outline of a selected region.
pub(crate) fn draw_name(app: &SoundApp, painter: &Painter, r: Rect, visible: Rect, clip: &Clip, selected: bool, marks: &str) {
    if !visible.is_positive() {
        return;
    }
    let t = Tokens::current();
    let s = super::gestures::shown(app);
    let outlined = selected && s.edit.selected_clips.contains(&clip.id);
    let color = clip.color.or_else(|| s.find_clip(clip.id).and_then(|(id, _)| s.track(id)).map(|x| x.color)).unwrap_or([128; 3]);
    let c = RegionColours::of(color, selected && !clip.muted);
    let strip = name_height(r.height());
    let p = painter.with_clip_rect(painter.clip_rect().intersect(visible));
    let bar = r.with_max_y(r.min.y + if strip > 0.0 { strip } else { r.height().min(14.0) });
    if strip > 0.0 {
        let fill = if clip.muted { t.button } else { c.name };
        let top = CornerRadius { nw: RADIUS as u8, ne: RADIUS as u8, sw: 0, se: 0 };
        p.rect_filled(bar.shrink2(vec2(1.0, 0.0)).with_min_y(bar.min.y + 1.0), top, fill);
    }
    let ink = if clip.muted || strip == 0.0 { t.text } else { c.ink };
    // A region scrolled in from the left keeps its name in view.
    let left = r.min.x.max(visible.min.x) + 6.0 + super::takes::name_indent(&s, clip);
    let mut right = r.max.x.min(visible.max.x) - 5.0;
    if clip.loop_id.is_some() && right - left > 30.0 {
        super::icons::draw(&p, Rect::from_center_size(pos2(right - 6.0, bar.center().y), vec2(13.0, 13.0)), super::icons::Icon::Loops, ink);
        right -= 16.0;
    }
    if !marks.is_empty() && right - left > 40.0 {
        right = p.text(pos2(right, bar.center().y), Align2::RIGHT_CENTER, marks, crate::theme::regular(9.0), ink).min.x - 4.0;
    }
    if right - left > 12.0 {
        let font = crate::theme::bold(10.5);
        let name = if clip.muted { crate::localized_format!("{name} (muted)", name = clip.name) } else { clip.name.clone() };
        let name = crate::name_fit::fit_to(&p, &name, &font, right - left);
        p.text(pos2(left, bar.center().y), Align2::LEFT_CENTER, name, font, ink);
    }
    if outlined {
        p.rect_stroke(r, RADIUS, Stroke::new(1.0, t.studio.region_edge_on), StrokeKind::Inside);
    }
}
