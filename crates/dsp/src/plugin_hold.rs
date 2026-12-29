//! Hosted plugins this run doesn't load, because an earlier one ended while it was loading them: a session that uses one
//! opens without it, instead of ending the program again.
//!
//! The plugin hosts ask [`refuses`] before they load a plugin. Its insert, with the settings saved in the session, stays
//! as it is. Nothing is kept between runs: the next launch tries the plugin again, and holds it back again if it fails.

use crate::plugin_activity::{Action, Note};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// A plugin held back.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Held {
    pub plugin: String,
    /// `VST3`, `CLAP` or `Audio Unit`.
    pub format: String,
    /// The ids it was asked for by, as a session names it.
    pub ids: Vec<String>,
}

static ANY: AtomicBool = AtomicBool::new(false);
static HELD: Mutex<Vec<Held>> = Mutex::new(Vec::new());

fn held() -> MutexGuard<'static, Vec<Held>> {
    HELD.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Holds back the plugin of `note` if opening a session asks it to do that again: a window is only opened by a person.
pub fn after_crash(note: &Note) {
    if matches!(note.action, Action::Load | Action::SetUp | Action::RestoreState) {
        hold(&note.plugin, &note.format);
    }
}

/// Holds back a plugin by its name. One that runs already is left running.
pub fn hold(plugin: &str, format: &str) {
    let mut held = held();
    if !held.iter().any(|h| h.plugin == plugin && h.format == format) {
        held.push(Held { plugin: plugin.to_owned(), format: format.to_owned(), ids: Vec::new() });
    }
    ANY.store(true, Ordering::Release);
}

/// Lets a plugin be loaded again. `None` when it wasn't held back.
pub fn release(plugin: &str, format: &str) -> Option<Held> {
    let mut held = held();
    let at = held.iter().position(|h| h.plugin == plugin && h.format == format)?;
    let was = held.remove(at);
    ANY.store(!held.is_empty(), Ordering::Release);
    Some(was)
}

/// For the plugin hosts, just before they load the plugin `id` called `plugin`: whether they must not.
pub fn refuses(format: &str, plugin: &str, id: &str) -> bool {
    if !ANY.load(Ordering::Acquire) {
        return false;
    }
    // Named as a note names it.
    let plugin = crate::plugin_activity::one_line(plugin);
    let mut held = held();
    let Some(h) = held.iter_mut().find(|h| h.plugin == plugin && h.format == format) else { return false };
    if !h.ids.iter().any(|known| known == id) {
        h.ids.push(id.to_owned());
    }
    true
}

/// The plugins held back now.
pub fn list() -> Vec<Held> {
    if ANY.load(Ordering::Acquire) { held().clone() } else { Vec::new() }
}

/// The name of the plugin `id` if it was asked for and is held back.
pub fn name_of(id: &str) -> Option<String> {
    if !ANY.load(Ordering::Acquire) {
        return None;
    }
    held().iter().find(|h| h.ids.iter().any(|known| known == id)).map(|h| h.plugin.clone())
}
