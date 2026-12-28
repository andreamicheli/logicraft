//! Edits whose audio is rendered on another thread.
//!
//! A command that leaves warped regions to render normally renders them before it returns, which is what headless runs
//! want. A host that must go on drawing asks for [`Engine::defer_renders`]. Such an edit is then set aside, the
//! document as it was, until the host has done the [`Work`] on a thread of its own and hands it in with
//! [`Engine::finish_render`]. Only then the edit is made, all of it in one undo step. Until then it can be cancelled,
//! and nothing happened. A command whose own work is slow asks for it with [`Engine::slow`] and waits the same way. Edits that need nothing rendered go on meanwhile; those that do wait in line.

use crate::warp::{Made, Stock, Task};
use crate::{Engine, Result, StateGenerations};
use serde_json::Value;
use soundcraft_dsp::watch::{Watch, watched};
use soundcraft_model::Session;
use std::sync::Arc;

/// After this many goes an edit that keeps asking for other audio is made at once, on the caller's thread.
const MOST_GOES: u32 = 8;

/// An edit set aside.
pub struct Pending {
    ticket: u64,
    serial: u64,
    label: String,
    pub(crate) id: String,
    pub(crate) params: Value,
    /// The gesture it is a tick of.
    pub(crate) key: Option<String>,
    /// That gesture is over.
    pub(crate) ended: bool,
    /// The undo step the gesture has already.
    joins: Option<u64>,
    /// The document it was made on, and what it made of it but for the audio.
    before: Arc<Session>,
    ran: Arc<Session>,
    gens: (Arc<StateGenerations>, Arc<StateGenerations>),
    undo_name: Option<&'static str>,
    value: Value,
    pub(crate) tasks: Vec<Task>,
    pub(crate) goes: u32,
    /// Its command asked for the audio before it changed anything, so it has to run once that is there.
    unmade: bool,
}

/// What `execute` knows of an edit when it sets it aside.
pub(crate) struct Aside {
    pub(crate) id: String,
    pub(crate) params: Value,
    pub(crate) label: &'static str,
    pub(crate) before: Arc<Session>,
    pub(crate) gens: Arc<StateGenerations>,
    pub(crate) value: Value,
    pub(crate) tasks: Vec<Task>,
}

/// The audio an edit waits for. Any thread can make it.
pub struct Work(Vec<Task>);

/// What came of [`Work`].
pub struct Finished(Vec<(Task, std::result::Result<Made, String>)>);

impl Work {
    /// Does it; `None` when `watch` stopped it.
    pub fn run(self, watch: &Arc<Watch>) -> Option<Finished> {
        let made = watched(watch, || {
            self.0
                .into_iter()
                .map_while(|t| {
                    let made = t.run();
                    (!watch.stopped()).then_some((t, made))
                })
                .collect()
        });
        (!watch.stopped()).then_some(Finished(made))
    }
}

impl Pending {
    /// Tells the edits that wait apart, for as long as they do.
    pub fn ticket(&self) -> u64 {
        self.ticket
    }

    /// Another number for every edit set aside, and again when more of its audio is wanted.
    pub fn serial(&self) -> u64 {
        self.serial
    }

    /// The name of the command, in English.
    pub fn label(&self) -> &str {
        &self.label
    }

    pub fn work(&self) -> Work {
        Work(self.tasks.clone())
    }
}

impl Engine {
    /// Whether edits wait for their audio to be rendered by the host ([`Self::pending_render`]).
    pub fn defer_renders(&mut self, on: bool) {
        self.defers = on;
    }

    /// The edit that waits for its audio; the first of them.
    pub fn pending_render(&self) -> Option<&Pending> {
        self.pending.front()
    }

    /// The tickets of all that wait, in order.
    pub fn renders_waiting(&self) -> impl DoubleEndedIterator<Item = u64> + '_ {
        self.pending.iter().map(|p| p.ticket)
    }

    /// The document as the waiting edit leaves it, with its regions still playing what they did. `None` when the
    /// document changed since, or its tempo is what changes: then regions are not yet where they will be.
    pub fn promised(&self) -> Option<&Arc<Session>> {
        let p = self.pending.front()?;
        (!p.unmade && Arc::ptr_eq(&p.before, &self.doc) && p.ran.tempo.tempos() == p.before.tempo.tempos()).then_some(&p.ran)
    }

    /// Drops every waiting edit. False when there is none.
    pub fn cancel_renders(&mut self) -> bool {
        let any = !self.pending.is_empty();
        self.pending.clear();
        any
    }

    /// Makes the edit `serial`, now that `finished` holds its audio, unless it is not the first in line any more. How it
    /// came out is in [`Self::made_renders`]; it may want more audio and go on waiting.
    pub fn finish_render(&mut self, serial: u64, finished: Finished) {
        let Some(p) = self.pending.pop_front_if(|p| p.serial == serial) else { return };
        self.stock = finished.0;
        let mut waits = self.make(p);
        self.stock.clear();
        // The next was set aside on another document: it is made anew, and may wait again.
        while !waits && let Some(p) = self.pending.pop_front() {
            waits = self.make(p);
        }
    }

    /// The edits that were made since this was last asked: their tickets, their commands and what those answered.
    pub fn made_renders(&mut self) -> Vec<(u64, String, Result<Value>)> {
        std::mem::take(&mut self.made)
    }

    /// Makes an edit that waited. True when it waits again.
    fn make(&mut self, p: Pending) -> bool {
        let (id, params, key, ended, ticket) = (p.id.clone(), p.params.clone(), p.key.clone(), p.ended, p.ticket);
        if key.is_some() && p.joins.is_some() && p.joins == self.undo_step() {
            // The gesture goes on in the step it has.
            self.merge_key.clone_from(&key);
        }
        self.again = Some(p);
        let made = match &key {
            Some(key) => self.execute_merged(&id, &params, key),
            None => self.execute(&id, &params),
        };
        // Still there when the command was refused before it ran.
        self.again = None;
        if std::mem::take(&mut self.set_aside) {
            if let Some(p) = self.pending.front_mut() {
                p.ended = ended;
            }
            return true;
        }
        if ended {
            (self.merge_key, self.merge_start) = (None, None);
        }
        self.made.push((ticket, id, made));
        false
    }

    /// Puts what the waiting edit made in place of running its command, when it was made on this document.
    pub(crate) fn redo_aside(&mut self, p: &Pending) -> Option<Value> {
        if p.unmade || !Arc::ptr_eq(&p.gens.0, &self.state_gens) || self.edited_since(&p.before) {
            return None;
        }
        let now = std::mem::replace(&mut self.doc, Arc::clone(&p.ran));
        if p.ran.edit == p.before.edit {
            if now.edit != p.ran.edit {
                Arc::make_mut(&mut self.doc).edit = now.edit.clone();
            }
        } else {
            self.keep_edit_mode(&now);
            self.keep_view(&now);
        }
        self.state_gens = Arc::clone(&p.gens.1);
        self.undo_name = p.undo_name;
        self.revision = self.revision.wrapping_add(1);
        Some(p.value.clone())
    }

    /// Slow work a command needs before it changes anything. `None` when a host does it and the command is to return at
    /// once, whatever it answers: it runs again when the work is done.
    pub(crate) fn slow(&mut self, task: Task) -> std::result::Result<Option<Made>, String> {
        if let Some(i) = self.stock.iter().position(|(t, _)| *t == task) {
            return self.stock.swap_remove(i).1.map(Some);
        }
        if self.defers && self.depth == 1 && self.goes < MOST_GOES {
            self.asked.push(task);
            return Ok(None);
        }
        task.run().map(Some)
    }

    /// Sets an edit aside until its audio is there, with the document as it was.
    pub(crate) fn put_aside(&mut self, a: Aside, again: Option<Pending>, dirty: bool, unmade: bool) {
        self.serials += 1;
        let ran = std::mem::replace(&mut self.doc, Arc::clone(&a.before));
        let gens_ran = std::mem::replace(&mut self.state_gens, Arc::clone(&a.gens));
        self.dirty = dirty;
        self.revision = self.revision.wrapping_add(1);
        let (key, undo_name) = (self.merge_tick.clone(), self.undo_name.take());
        let p = Pending {
            ticket: again.as_ref().map_or(self.serials, |p| p.ticket),
            serial: self.serials,
            label: undo_name.unwrap_or(a.label).to_owned(),
            id: a.id,
            params: a.params,
            joins: self.merge_continuing.then(|| self.undo_step()).flatten().or(again.as_ref().and_then(|p| p.joins)),
            key,
            ended: false,
            before: a.before,
            ran,
            gens: (a.gens, gens_ran),
            undo_name,
            value: a.value,
            tasks: a.tasks,
            goes: again.as_ref().map_or(0, |p| p.goes + 1),
            unmade,
        };
        if again.is_some() {
            self.pending.push_front(p);
            self.set_aside = true;
            return;
        }
        self.pending.push_back(p);
    }

    /// Brings the warped regions of the document up to date after the edit that made it from `before`. Gives the work
    /// still to be done when the edit is to wait for it.
    pub(crate) fn follow_warp(&mut self, before: &Session, outermost: bool, goes: u32) -> Vec<Task> {
        let mut stock = Stock { defer: self.defers && outermost && goes < MOST_GOES, made: std::mem::take(&mut self.stock), wanted: Vec::new() };
        let mut doc = Arc::clone(&self.doc);
        let mut problems = crate::warp::follow(before, &mut doc, &mut stock);
        problems.extend(crate::warp::follow_samplers(before, &mut doc, &mut stock));
        if stock.wanted.is_empty() {
            self.doc = doc;
            problems.into_iter().for_each(|why| self.message(why));
        }
        stock.wanted
    }

    pub(crate) fn goes(p: Option<&Pending>) -> u32 {
        p.map_or(0, |p| p.goes)
    }
}
