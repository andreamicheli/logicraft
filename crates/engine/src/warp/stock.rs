//! The slow parts of keeping warped regions in step: finding transients and rendering. They are done where they come
//! up, or, for a host that must not wait ([`crate::Engine::defer_renders`]), listed to be done on another thread.

use super::render::{Job, detect};
use crate::cmd::Change;
use crate::io::{RenderPlace, Rendered};
use craft_audio::AudioBuffer;
use soundcraft_dsp::watch;
use soundcraft_model::SourceAudio;
use soundcraft_time::SampleRate;
use std::sync::Arc;

/// One piece of slow work. It holds all it needs, so any thread can do it.
#[derive(Clone)]
pub(crate) enum Task {
    Transients {
        audio: Arc<SourceAudio>,
        rate: SampleRate,
        sensitivity: f32,
    },
    Render(Job),
    /// `file.process`, and writing the file when it is long.
    Change {
        audio: Arc<SourceAudio>,
        rate: SampleRate,
        change: Change,
        place: Option<RenderPlace>,
    },
    /// A whole command.
    Whole(Box<crate::whole::Whole>),
}

impl PartialEq for Task {
    fn eq(&self, other: &Task) -> bool {
        match (self, other) {
            (Task::Transients { audio: a, rate: r, sensitivity: s }, Task::Transients { audio: b, rate: q, sensitivity: t }) => {
                Arc::ptr_eq(a, b) && r == q && s == t
            }
            (Task::Render(a), Task::Render(b)) => a == b,
            (Task::Change { audio: a, rate: r, change: c, place: p }, Task::Change { audio: b, rate: q, change: d, place: o }) => {
                Arc::ptr_eq(a, b) && r == q && c == d && p == o
            }
            (Task::Whole(a), Task::Whole(b)) => a == b,
            _ => false,
        }
    }
}

pub(crate) enum Made {
    Transients(Vec<usize>),
    Audio(AudioBuffer),
    Stored(Rendered),
    Whole(Box<crate::whole::Done>),
}

impl Task {
    /// `Err` when it can't be done, or was stopped ([`soundcraft_dsp::watch`]).
    pub(crate) fn run(&self) -> Result<Made, String> {
        let made = match self {
            Task::Transients { audio, rate, sensitivity } => detect(audio, *rate, *sensitivity).map(Made::Transients)?,
            Task::Render(job) => Made::Audio(job.run()?),
            Task::Change { audio, rate, change, place } => Made::Stored(Rendered::store(place.as_ref(), change.make(audio, *rate)?)),
            Task::Whole(whole) => Made::Whole(Box::new(whole.run())),
        };
        if watch::stopped() { Err("it was stopped".into()) } else { Ok(made) }
    }
}

/// Why a region isn't brought up to date.
pub(super) enum Missing {
    /// Its audio is on the list.
    Listed,
    Failed(String),
}

/// What was made, and what is still to be made.
#[derive(Default)]
pub(crate) struct Stock {
    /// Slow work is listed in `wanted`, not done.
    pub(crate) defer: bool,
    pub(crate) made: Vec<(Task, Result<Made, String>)>,
    pub(crate) wanted: Vec<Task>,
}

impl Stock {
    pub(super) fn get(&mut self, task: Task) -> Result<Made, Missing> {
        if let Some(i) = self.made.iter().position(|(t, _)| *t == task) {
            return self.made.swap_remove(i).1.map_err(Missing::Failed);
        }
        if !self.defer {
            return task.run().map_err(Missing::Failed);
        }
        self.wanted.push(task);
        Err(Missing::Listed)
    }
}
