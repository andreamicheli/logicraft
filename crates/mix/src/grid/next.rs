//! What follows a cell by itself: after so many bars the track goes on to another one, or stops.

use super::{Cell, GRID_KEY, cells};
use soundcraft_model::{ClipId, Session, Track};

/// How many bars a cell can play before what follows it.
pub const AFTER_BARS: std::ops::RangeInclusive<i64> = 1..=256;

/// What a track does when a cell has played for [`Cell::after`] bars. Cells are in the order of their scenes, and after
/// the last comes the first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Then {
    /// It plays on.
    #[default]
    Nothing,
    Next,
    Previous,
    First,
    /// Another one of the track.
    Random,
    Again,
    Stop,
}

impl Then {
    pub const ALL: [(&'static str, Then); 7] = [
        ("nothing", Then::Nothing),
        ("next", Then::Next),
        ("previous", Then::Previous),
        ("first", Then::First),
        ("random", Then::Random),
        ("again", Then::Again),
        ("stop", Then::Stop),
    ];

    pub fn from_id(id: &str) -> Option<Then> {
        Self::ALL.iter().find(|(name, _)| *name == id).map(|(_, x)| *x)
    }

    pub fn id(self) -> &'static str {
        Self::ALL.iter().find(|(_, x)| *x == self).map_or("", |(name, _)| name)
    }

    /// The cell of `t` that follows `cell`, whose clip is `id`; `None` for silence. `chance` picks a random one. Does not
    /// allocate.
    pub(super) fn after(self, s: &Session, t: &Track, (id, cell): (ClipId, Cell), chance: u64) -> Option<ClipId> {
        let here = place(s, cell.scene);
        let all = || cells(t).map(|(c, cell)| (place(s, cell.scene), c.id));
        let first = || all().min().map(|(_, id)| id);
        match self {
            Then::Stop => None,
            Then::Nothing | Then::Again => Some(id),
            Then::First => first(),
            Then::Next => all().filter(|(at, _)| *at > here).min().map(|(_, id)| id).or_else(first),
            Then::Previous => all().filter(|(at, _)| *at < here).max().or_else(|| all().max()).map(|(_, id)| id),
            Then::Random => {
                let others = || all().map(|(_, other)| other).filter(|other| *other != id);
                let n = others().count().max(1) as u64;
                others().nth(usize::try_from(mixed(chance) % n).unwrap_or(0)).or(Some(id))
            }
        }
    }
}

/// The place of a scene among the others. A session that never changed them has them in the order of their numbers.
fn place(s: &Session, scene: u64) -> usize {
    let list = s.extensions.get(GRID_KEY).and_then(|g| g.get("scenes")).and_then(serde_json::Value::as_array);
    let kept = list.and_then(|l| l.iter().position(|x| x.get("id").and_then(serde_json::Value::as_u64) == Some(scene)));
    kept.unwrap_or_else(|| usize::try_from(scene).unwrap_or(usize::MAX))
}

/// Spreads `x` over all the bits (the finalizer of SplitMix64), so the same performance always picks the same cells.
fn mixed(x: u64) -> u64 {
    let x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    let x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}
