//! Searching and counting the library.

use super::analyze::{Key, Mode};
use super::{Item, ItemKind, Library};
use std::cmp::Ordering;
use std::collections::BTreeMap;

pub const DEFAULT_LIMIT: usize = 100;
pub const MAX_LIMIT: usize = 1000;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Sort {
    #[default]
    Name,
    Tempo,
    Key,
    Duration,
    Path,
    Beats,
    Kind,
    Favorite,
}

impl Sort {
    pub fn parse(id: &str) -> Option<Sort> {
        Some(match id {
            "name" => Sort::Name,
            "tempo" => Sort::Tempo,
            "key" => Sort::Key,
            "duration" => Sort::Duration,
            "path" => Sort::Path,
            "beats" => Sort::Beats,
            "kind" => Sort::Kind,
            "favorite" => Sort::Favorite,
            _ => return None,
        })
    }
}

/// What a file must be to be found. An empty query finds every file.
#[derive(Debug, Clone, Default)]
pub struct Query {
    /// Lower case words that must each be in the name, the folders below the library folder, or
    /// a tag.
    pub words: Vec<String>,
    /// Tags of any sort that must all be there.
    pub tags: Vec<String>,
    pub instrument: Option<String>,
    pub key: Option<Key>,
    /// Also find keys that mix with `key`.
    pub compatible: bool,
    pub scale: Option<Mode>,
    pub tempo_min: Option<f64>,
    pub tempo_max: Option<f64>,
    pub kind: Option<ItemKind>,
    pub favorites: bool,
    /// Only files of this library folder.
    pub folder: Option<String>,
}

impl Query {
    fn finds(&self, item: &Item, favorite: bool) -> bool {
        let tag = |t: &str| item.instrument.iter().chain(&item.genre).chain(&item.mood).any(|x| x == t);
        if item.broken
            || (self.favorites && !favorite)
            || self.kind.is_some_and(|k| k != item.kind)
            || self.folder.as_ref().is_some_and(|f| *f != item.folder)
            || !self.tags.iter().all(|t| tag(t))
            || self.instrument.as_ref().is_some_and(|i| !item.instrument.contains(i))
            || self.scale.is_some_and(|s| item.key.and_then(|k| k.mode) != Some(s))
        {
            return false;
        }
        if let Some(key) = self.key {
            let ok = item.key.is_some_and(|k| if self.compatible { key.compatible(k) } else { key.matches(k) });
            if !ok {
                return false;
            }
        }
        if (self.tempo_min.is_some() || self.tempo_max.is_some())
            && !item.tempo.is_some_and(|t| self.tempo_min.is_none_or(|m| t >= m - 0.005) && self.tempo_max.is_none_or(|m| t <= m + 0.005))
        {
            return false;
        }
        if self.words.is_empty() {
            return true;
        }
        let below = item.path.get(item.folder.len()..).unwrap_or(&item.path).to_lowercase();
        self.words.iter().all(|w| below.contains(w) || item.instrument.iter().chain(&item.genre).chain(&item.mood).any(|t| t.contains(w)))
    }
}

/// Unknown values sort last either way round.
fn by<T>(a: Option<T>, b: Option<T>, descending: bool, cmp: impl Fn(&T, &T) -> Ordering) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) if descending => cmp(&b, &a),
        (Some(a), Some(b)) => cmp(&a, &b),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

/// The files `query` finds, in `sort` order. `visible` says which the caller may see.
pub fn find<'a>(lib: &'a Library, query: &Query, sort: Sort, descending: bool, visible: impl Fn(&Item) -> bool) -> Vec<&'a Item> {
    let mut found: Vec<&Item> = lib.items.values().filter(|i| query.finds(i, lib.is_favorite(&i.path)) && visible(i)).collect();
    found.sort_by(|a, b| {
        let order = match sort {
            // Compared letter by letter: lower-casing whole names would allocate on every comparison.
            Sort::Name => by(Some(&a.name), Some(&b.name), descending, |a, b| {
                a.chars().flat_map(char::to_lowercase).cmp(b.chars().flat_map(char::to_lowercase))
            }),
            Sort::Tempo => by(a.tempo, b.tempo, descending, f64::total_cmp),
            Sort::Duration => by(a.duration, b.duration, descending, f64::total_cmp),
            Sort::Key => by(a.key.map(|k| (k.root, k.mode.map(|m| m as u8))), b.key.map(|k| (k.root, k.mode.map(|m| m as u8))), descending, Ord::cmp),
            Sort::Path => by(Some(&a.path), Some(&b.path), descending, Ord::cmp),
            Sort::Beats => by(a.beats, b.beats, descending, f64::total_cmp),
            Sort::Kind => by(Some(a.kind == ItemKind::Midi), Some(b.kind == ItemKind::Midi), descending, Ord::cmp),
            // Ascending puts the favorites first.
            Sort::Favorite => by(Some(!lib.is_favorite(&a.path)), Some(!lib.is_favorite(&b.path)), descending, Ord::cmp),
        };
        order.then_with(|| a.path.cmp(&b.path))
    });
    found
}

/// How many of `items` carry each tag, key and kind.
pub fn facets(items: &[&Item]) -> serde_json::Value {
    let mut counts: [BTreeMap<String, usize>; 5] = Default::default();
    let [instrument, genre, mood, key, kind] = &mut counts;
    for item in items {
        for (map, values) in [(&mut *instrument, &item.instrument), (&mut *genre, &item.genre), (&mut *mood, &item.mood)] {
            for v in values {
                *map.entry(v.clone()).or_default() += 1;
            }
        }
        if let Some(k) = item.key {
            let mode = match k.mode {
                Some(Mode::Major) => " major",
                Some(Mode::Minor) => " minor",
                None => "",
            };
            *key.entry(format!("{}{mode}", k.root_name())).or_default() += 1;
        }
        let id = match item.kind {
            ItemKind::Audio => "audio",
            ItemKind::Midi => "midi",
        };
        *kind.entry(id.to_string()).or_default() += 1;
    }
    serde_json::json!({"total": items.len(), "instrument": instrument, "genre": genre, "mood": mood, "key": key, "kind": kind})
}
