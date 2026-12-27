//! How far a long piece of offline work is, and stopping it from another thread.
//!
//! The one who starts the work runs it inside [`watched`]. The loops of the work call [`on`] now and then, on whichever
//! of its threads they run; outside [`watched`] that does nothing. Work that was stopped returns early with a result
//! that means nothing, so [`Watch::stopped`] has to be asked before using it.

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

#[derive(Debug, Default)]
pub struct Watch {
    wanted: AtomicU64,
    done: AtomicU64,
    stop: AtomicBool,
}

impl Watch {
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    pub fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    /// The part of the work known of that is done, 0 to 1.
    pub fn progress(&self) -> f32 {
        let wanted = self.wanted.load(Ordering::Relaxed).max(1);
        (self.done.load(Ordering::Relaxed) as f32 / wanted as f32).min(1.0)
    }
}

thread_local! {
    static HERE: RefCell<Option<Arc<Watch>>> = const { RefCell::new(None) };
}

struct Restore(Option<Arc<Watch>>);

impl Drop for Restore {
    fn drop(&mut self) {
        let before = self.0.take();
        HERE.with(|h| h.replace(before));
    }
}

/// Runs `work` with its progress and its end in the hands of `watch`.
pub fn watched<R>(watch: &Arc<Watch>, work: impl FnOnce() -> R) -> R {
    within(Some(Arc::clone(watch)), work)
}

/// The watch of this thread's work, for the threads that share it.
pub(crate) fn here() -> Option<Arc<Watch>> {
    HERE.with(|h| h.borrow().clone())
}

pub(crate) fn within<R>(watch: Option<Arc<Watch>>, work: impl FnOnce() -> R) -> R {
    let _restore = Restore(HERE.with(|h| h.replace(watch)));
    work()
}

/// `n` more samples are to be worked through.
pub fn expect(n: usize) {
    HERE.with(|h| h.borrow().as_ref().map(|w| w.wanted.fetch_add(n as u64, Ordering::Relaxed)));
}

/// `n` more are done. False: stop now.
pub fn on(n: usize) -> bool {
    HERE.with(|h| {
        h.borrow().as_ref().is_none_or(|w| {
            w.done.fetch_add(n as u64, Ordering::Relaxed);
            !w.stopped()
        })
    })
}

/// Whether this thread's work was stopped.
pub fn stopped() -> bool {
    HERE.with(|h| h.borrow().as_ref().is_some_and(|w| w.stopped()))
}
