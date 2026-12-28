//! Commands done as a whole on another thread.
//!
//! Some commands render, or write files, for as long as their audio is long: reversing, processing, consolidating,
//! freezing. A host that must go on drawing ([`Engine::defer_renders`]) has such a command run on a copy of the engine,
//! on a thread of its own, and takes over the document it made. A command that is done at once is run at once.

use crate::io::Strays;
use crate::warp::{Made, Task};
use crate::{Engine, EngineError, Result, StateGenerations, file_access};
use serde_json::Value;
use soundcraft_model::{ClipContent, Session, TrackId};
use soundcraft_time::Samples;
use std::sync::Arc;

/// How the time a command takes goes with the audio it works on.
#[derive(Clone, Copy, PartialEq)]
enum Cost {
    /// The regions, read or written once.
    Copy,
    /// The regions, stretched or run through a process.
    Process,
    /// All of the sources the regions play.
    Sources,
    /// The regions of the tracks, copied.
    Tracks,
    /// The regions of the tracks, through their plugins.
    Mix,
    /// The selected time on the tracks.
    Range,
}

const COMMANDS: &[(&str, Cost)] = &[
    ("audiosuite.process", Cost::Process),
    ("clip.reverse", Cost::Sources),
    ("clip.gain_render", Cost::Copy),
    ("clip.effects_render", Cost::Process),
    ("clip.remove_pitch_shift", Cost::Process),
    ("edit.tce_to_timeline", Cost::Process),
    ("edit.consolidate", Cost::Range),
    ("take.flatten_merge", Cost::Copy),
    ("options.prepare_dpe_tracks", Cost::Tracks),
    ("track.split_into_mono", Cost::Tracks),
    ("track.merge_to_stereo", Cost::Tracks),
    ("track.freeze", Cost::Mix),
    ("track.commit", Cost::Mix),
];

/// How much audio a command may work on at once: copied in no time a person sees, and written to no file.
const AT_ONCE: Samples = crate::io::STREAM_MIN_SAMPLES as Samples;
/// How many times longer than copying a process, or a plugin, takes.
const PROCESSING: Samples = 8;

/// A command to be done on a copy of the engine.
#[derive(Clone)]
pub(crate) struct Whole {
    id: String,
    params: Value,
    doc: Arc<Session>,
    gens: (Arc<StateGenerations>, u64),
    path: Option<String>,
    /// The documents that Undo and Redo bring back, whose files are not to be taken.
    kept: Vec<Arc<Session>>,
    /// Where it may read and write files.
    reach: Option<Arc<file_access::AutomationRoots>>,
}

impl PartialEq for Whole {
    fn eq(&self, other: &Whole) -> bool {
        self.id == other.id
            && self.params == other.params
            && (Arc::ptr_eq(&self.doc, &other.doc) || crate::same_document(&self.doc, &other.doc))
            && (Arc::ptr_eq(&self.gens.0, &other.gens.0) || self.gens.0 == other.gens.0)
            && self.path == other.path
    }
}

/// What came of a [`Whole`].
pub(crate) struct Done {
    doc: Arc<Session>,
    gens: (Arc<StateGenerations>, u64),
    messages: Vec<String>,
    value: std::result::Result<Value, EngineError>,
    /// What was selected when it began.
    aimed: Aim,
    /// (last: the document has them open)
    files: Strays,
}

/// What a command works on when its parameters don't say.
#[derive(Clone, PartialEq)]
struct Aim {
    selection: soundcraft_time::Range,
    timeline: soundcraft_time::Range,
    clips: Vec<soundcraft_model::ClipId>,
    tracks: Vec<TrackId>,
}

impl Aim {
    fn of(s: &Session) -> Aim {
        let e = &s.edit;
        Aim { selection: e.selection, timeline: e.timeline_selection, clips: e.selected_clips.clone(), tracks: e.selected_tracks.clone() }
    }

    fn put(self, s: &mut Session) {
        s.edit.selection = self.selection;
        s.edit.timeline_selection = self.timeline;
        s.edit.selected_clips = self.clips;
        s.edit.selected_tracks = self.tracks;
    }
}

impl Whole {
    pub(crate) fn run(&self) -> Done {
        let mut e = Engine::new(Session::default());
        // Not given to `new`, which sets a document right as one that was just opened.
        e.doc = Arc::clone(&self.doc);
        e.saved = Arc::clone(&self.doc);
        (e.state_gens, e.next_state_gen) = (Arc::clone(&self.gens.0), self.gens.1);
        e.path.clone_from(&self.path);
        e.also_kept.clone_from(&self.kept);
        let (mut value, files) = Strays::of(|| match &self.reach {
            Some(roots) => file_access::confine(Some(roots), || e.execute(&self.id, &self.params)),
            None => file_access::unconfined(|| e.execute(&self.id, &self.params)),
        });
        if soundcraft_dsp::watch::stopped() {
            value = Err(EngineError::Io("it was stopped".into()));
        }
        Done { aimed: Aim::of(&self.doc), doc: e.doc, gens: (e.state_gens, e.next_state_gen), messages: e.messages, value, files }
    }
}

impl Engine {
    /// The answer of command `id` when it is one to be done elsewhere: nothing yet, or, once it is done, what came of
    /// it, with the document it made. `None`: it is to run here and now.
    pub(crate) fn whole(&mut self, id: &str, params: &Value, again: Option<&crate::deferred::Pending>) -> Option<Result<Value>> {
        let cost = COMMANDS.iter().find(|c| c.0 == id)?.1;
        if !self.defers || self.depth != 1 || self.merge_tick.is_some() {
            return None;
        }
        if again.is_none() && self.work(id, params, cost) < AT_ONCE {
            return None;
        }
        let mut doc = Arc::clone(&self.doc);
        // Edits went on since: it still works on what was selected when it was asked for.
        let first = again.into_iter().flat_map(|p| &p.tasks).find_map(|t| if let Task::Whole(w) = t { Some(Aim::of(&w.doc)) } else { None });
        if let Some(aim) = first.filter(|aim| *aim != Aim::of(&doc)) {
            aim.put(Arc::make_mut(&mut doc));
        }
        let task = Task::Whole(Box::new(Whole {
            id: id.into(),
            params: params.clone(),
            doc,
            gens: (Arc::clone(&self.state_gens), self.next_state_gen),
            path: self.path.clone(),
            kept: self.kept_doc_arcs().map(Arc::clone).collect(),
            reach: file_access::current(),
        }));
        Some(match self.slow(task) {
            Ok(None) => Ok(Value::Null),
            Ok(Some(Made::Whole(done))) => self.take_over(*done),
            Ok(Some(_)) => Err(EngineError::Internal(id.into(), "another command's result".into())),
            Err(why) => Err(EngineError::Io(why)),
        })
    }

    /// Puts the document a command made elsewhere in the place of this one, which only the view and the selection
    /// can tell from the one it was made of.
    fn take_over(&mut self, done: Done) -> Result<Value> {
        let value = done.value?;
        done.files.adopt();
        let now = std::mem::replace(&mut self.doc, done.doc);
        self.keep_edit_mode(&now);
        self.keep_view(&now);
        // Another selection made in the meantime stays.
        if Aim::of(&now) != done.aimed {
            let mut aim = Aim::of(&now);
            aim.clips.retain(|c| self.doc.find_clip(*c).is_some());
            aim.tracks.retain(|t| self.doc.track(*t).is_some());
            aim.put(Arc::make_mut(&mut self.doc));
        }
        self.state_gens = done.gens.0;
        self.next_state_gen = self.next_state_gen.max(done.gens.1);
        self.revision = self.revision.wrapping_add(1);
        done.messages.into_iter().for_each(|m| self.message(m));
        Ok(value)
    }

    /// About how many samples the command works through, counting what takes longer as more.
    fn work(&self, id: &str, params: &Value, cost: Cost) -> Samples {
        let s = self.session();
        let clips = || crate::cmd::clip_ids_param(self, params).into_iter().filter_map(|c| s.find_clip(c)).filter(|(_, c)| c.is_audio());
        let width = |t: TrackId| s.track(t).map_or(1, soundcraft_model::Track::channels).max(1) as Samples;
        let tracks = || crate::cmd::tracks_param(self, id, params).unwrap_or_default();
        let on_tracks = || {
            tracks()
                .into_iter()
                .filter_map(|t| s.track(t))
                .map(|t| t.clips().iter().map(|c| c.length).sum::<Samples>().saturating_mul(width(t.id)))
                .sum()
        };
        let samples: Samples = match cost {
            Cost::Copy | Cost::Process if clips().next().is_some() => clips().map(|(t, c)| c.length.saturating_mul(width(t))).sum(),
            Cost::Sources => clips()
                .filter_map(|(_, c)| if let ClipContent::Audio { source, .. } = &c.content { s.source(*source) } else { None })
                .map(|x| x.frames as Samples * x.channels.max(1) as Samples)
                .sum(),
            Cost::Tracks | Cost::Mix => on_tracks(),
            Cost::Copy | Cost::Process | Cost::Range => {
                let r = crate::cmd::range_param(self, id, params).unwrap_or(s.edit.selection);
                tracks().into_iter().map(|t| r.len().saturating_mul(width(t))).sum()
            }
        };
        samples.saturating_mul(if matches!(cost, Cost::Process | Cost::Mix) { PROCESSING } else { 1 })
    }
}

#[cfg(test)]
mod tests {
    use crate::Engine;
    use serde_json::json;
    use soundcraft_model::{ChannelFormat, Clip, FileFormat, Session, TrackKind};
    use std::sync::Arc;

    /// A cancelled command leaves no file behind; one that is made keeps the file it plays.
    #[test]
    fn the_files_of_a_command_that_is_dropped_go_with_it() {
        let dir = std::env::temp_dir().join(format!("soundcraft-whole-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let n = 48_000 * 60 * 5;
        let mut s = Session::default();
        let t = s.add_track(TrackKind::Audio, ChannelFormat::Mono, Some("Take"));
        let audio = craft_audio::AudioBuffer { sample_rate: 48_000, channels: vec![vec![0.25; n]] };
        let src = crate::io::add_source(&mut s, "take", audio, None, FileFormat::Wav);
        let id = s.new_clip_id();
        s.track_mut(t).unwrap().playlist_mut().unwrap().clips.push(Clip::audio(id, "Take", src, 0, 0, n as i64));
        let mut e = Engine::new(s);
        e.path = Some(dir.join("song.scraft").to_string_lossy().into_owned());
        e.defer_renders(true);
        let written = || {
            std::fs::read_dir(dir.join("Audio Files")).map_or(0, |d| d.flatten().filter(|f| f.path().extension().is_some_and(|x| x == "wav")).count())
        };
        for (keep, files) in [(false, 0), (true, 1)] {
            e.execute("clip.reverse", &json!({"clip": id.0})).unwrap();
            let p = e.pending_render().unwrap();
            let (serial, work) = (p.serial(), p.work());
            let done = std::thread::spawn(move || work.run(&Arc::default())).join().unwrap().unwrap();
            assert_eq!(written(), 1, "a long file is written by the thread that did the work");
            if keep {
                e.finish_render(serial, done);
            } else {
                assert!(e.cancel_renders());
                drop(done);
            }
            assert_eq!(written(), files);
        }
        assert!(super::super::cmd::reverse::reversed(e.session().find_clip(id).unwrap().1));
        drop(e);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
