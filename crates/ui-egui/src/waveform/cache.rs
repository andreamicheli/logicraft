//! Waveforms kept from one frame to the next. A frame in which the view stands still (a moving pointer, the playhead, a
//! meter) paints the shapes of the one before.

use egui::{Context, Painter, Pos2, Rect, Shape};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Arc, Mutex, PoisonError, Weak};

/// Everything a drawing depends on, summed up.
#[derive(Default)]
pub(super) struct Key(DefaultHasher);

impl Key {
    pub(super) fn of(mut self, v: impl Hash) -> Key {
        v.hash(&mut self.0);
        self
    }

    pub(super) fn num(self, v: f64) -> Key {
        self.of(v.to_bits())
    }

    pub(super) fn rect(self, r: Rect) -> Key {
        [r.min.x, r.min.y, r.max.x, r.max.y].into_iter().fold(self, |key, v| key.of(v.to_bits()))
    }

    pub(super) fn pos(self, p: Pos2) -> Key {
        self.of((p.x.to_bits(), p.y.to_bits()))
    }

    pub(super) fn fade(self, f: soundcraft_model::Fade) -> Key {
        // Only its gain is asked for, so that says all of its shape.
        [0.0, 0.2, 0.5, 0.8, 1.0].into_iter().fold(self.of(f.len), |key, at| key.of(f.gain(at).to_bits()))
    }
}

/// Holds the address of what was drawn, so that nothing else can have it while the drawing is kept.
pub(super) type Source = Weak<dyn std::any::Any + Send + Sync>;

struct Kept {
    shapes: Vec<Shape>,
    seen: u64,
    _source: Vec<Source>,
}

#[derive(Clone, Default)]
struct Cache(Arc<Mutex<HashMap<u64, Kept>>>);

impl Cache {
    fn of(ctx: &Context) -> Cache {
        ctx.data_mut(|d| d.get_temp_mut_or_default::<Cache>(egui::Id::NULL).clone())
    }
}

/// Paint what `draw` gives, or gave when `key` was the same in the last frame.
pub(super) fn paint(painter: &Painter, key: Key, sources: Vec<Source>, draw: impl FnOnce() -> Vec<Shape>) {
    let (cache, seen, key) = (Cache::of(painter.ctx()), painter.ctx().cumulative_pass_nr(), key.0.finish());
    if let Some(kept) = cache.0.lock().unwrap_or_else(PoisonError::into_inner).get_mut(&key) {
        kept.seen = seen;
        // The meshes are shared, not copied.
        painter.extend(kept.shapes.iter().cloned());
        return;
    }
    let shapes = draw();
    painter.extend(shapes.iter().cloned());
    cache.0.lock().unwrap_or_else(PoisonError::into_inner).insert(key, Kept { shapes, seen, _source: sources });
}

/// Lets go of what the last frames did not paint.
pub(super) fn sweep(ctx: &Context) {
    let now = ctx.cumulative_pass_nr();
    Cache::of(ctx).0.lock().unwrap_or_else(PoisonError::into_inner).retain(|_, kept| kept.seen + 2 >= now);
}
