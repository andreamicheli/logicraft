//! Where ticks and pitches lie on the grid, which pitches have a row, and how notes are coloured.

use crate::theme::Tokens;
use egui::{Color32, Rect, pos2};
use soundcraft_midi::Note;

/// The rows of the grid from the top: every pitch, or in the drum view those with a sound or a note.
#[derive(Clone, Copy)]
pub(super) struct Rows {
    /// A pitch without a row has that of the next one down.
    of_pitch: [u8; 128],
    pitch_of: [u8; 128],
    pub(super) count: usize,
}

impl Rows {
    pub(super) fn all() -> Self {
        Self::of(0..=127)
    }

    /// `pitches`, or every pitch when there are none.
    pub(super) fn of(pitches: impl IntoIterator<Item = u8>) -> Self {
        let kept: std::collections::BTreeSet<u8> = pitches.into_iter().filter(|p| *p < 128).collect();
        if kept.is_empty() {
            return Self::all();
        }
        let mut rows = Self { of_pitch: [0; 128], pitch_of: [0; 128], count: kept.len() };
        for (slot, pitch) in rows.pitch_of.iter_mut().zip(kept.iter().rev()) {
            *slot = *pitch;
        }
        for (pitch, slot) in rows.of_pitch.iter_mut().enumerate() {
            let above = kept.iter().rev().take_while(|p| usize::from(**p) > pitch).count();
            *slot = above.min(kept.len() - 1) as u8;
        }
        rows
    }

    pub(super) fn row(&self, pitch: u8) -> usize {
        self.of_pitch.get(usize::from(pitch)).copied().unwrap_or(0).into()
    }

    pub(super) fn pitch(&self, row: usize) -> u8 {
        self.pitch_of.get(row.min(self.count - 1)).copied().unwrap_or(0)
    }
}

#[derive(Clone, Copy)]
pub(super) struct View {
    pub(super) grid: Rect,
    /// Points per tick and per pitch.
    pub(super) px: f32,
    pub(super) row: f32,
    /// Ticks from the session's start at the grid's left edge, and points above its top.
    pub(super) left: f32,
    pub(super) top: f32,
    /// The edited clip's first tick and its length.
    pub(super) base: i64,
    pub(super) len: i64,
    pub(super) rows: Rows,
}

impl View {
    /// `tick` counted from the session's start.
    pub(super) fn x(&self, tick: i64) -> f32 {
        self.grid.min.x + (tick as f32 - self.left) * self.px
    }

    pub(super) fn tick(&self, x: f32) -> i64 {
        (self.left + (x - self.grid.min.x) / self.px).floor() as i64
    }

    pub(super) fn y(&self, pitch: u8) -> f32 {
        self.grid.min.y + self.rows.row(pitch) as f32 * self.row - self.top
    }

    pub(super) fn pitch(&self, y: f32) -> u8 {
        self.rows.pitch(((y - self.grid.min.y + self.top) / self.row).max(0.0) as usize)
    }

    /// The pitches whose rows are in view, from the top.
    pub(super) fn pitches(&self) -> impl Iterator<Item = u8> + use<> {
        let rows = self.rows;
        let (from, to) = (rows.row(self.pitch(self.grid.min.y)), rows.row(self.pitch(self.grid.max.y)));
        (from..=to).map(move |r| rows.pitch(r))
    }

    /// The box of a note of the clip starting at `base`, at least 4 points wide.
    pub(super) fn note(&self, base: i64, start: i64, length: i64, pitch: u8) -> Rect {
        let x = self.x(base.saturating_add(start));
        let end = self.x(base.saturating_add(start).saturating_add(length)).max(x + 4.0);
        let y = self.y(pitch);
        Rect::from_min_max(pos2(x, y + 0.5), pos2(end, y + self.row - 0.5))
    }

    /// The topmost note under `p`, and which part of it `p` is on.
    pub(super) fn hit(&self, notes: &[Note], p: egui::Pos2) -> Option<(usize, Part)> {
        self.hit_from(self.base, notes, p)
    }

    /// [`Self::hit`] in the region starting at `base`.
    pub(super) fn hit_from(&self, base: i64, notes: &[Note], p: egui::Pos2) -> Option<(usize, Part)> {
        notes.iter().enumerate().rev().find_map(|(i, n)| {
            let r = self.note(base, n.start, n.length, n.pitch);
            let edge = (r.width() / 3.0).min(7.0);
            // A short note keeps most of its room to be moved by.
            let part = if p.x >= r.max.x - edge {
                Part::End
            } else if r.width() >= 14.0 && p.x < r.min.x + edge.min(5.0) {
                Part::Start
            } else {
                Part::Body
            };
            r.contains(p).then_some((i, part))
        })
    }
}

/// Where on a note the pointer is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Part {
    Start,
    Body,
    End,
}

fn mix(a: Color32, b: Color32, k: f32) -> Color32 {
    let ch = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * k).round() as u8;
    Color32::from_rgb(ch(a.r(), b.r()), ch(a.g(), b.g()), ch(a.b(), b.b()))
}

/// A note's colour by velocity: cool, then green, yellow and red.
pub(super) fn velocity_colour(velocity: u8) -> Color32 {
    let t = Tokens::current();
    let stops = [(0.0, t.accent), (48.0, t.meter_green), (90.0, t.meter_yellow), (127.0, t.meter_red)];
    let v = f32::from(velocity);
    for w in stops.windows(2) {
        let [(a, from), (b, to)] = [w[0], w[1]];
        if v <= b {
            return mix(from, to, ((v - a) / (b - a)).clamp(0.0, 1.0));
        }
    }
    t.meter_red
}

pub(super) fn is_black(pitch: i32) -> bool {
    matches!(pitch.rem_euclid(12), 1 | 3 | 6 | 8 | 10)
}
