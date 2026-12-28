//! Commands run one after another by a script or an agent: a later one can use what an earlier one answered, and all of
//! them can be made one undo step that is taken back when one fails.

use crate::{Engine, HistoryEntry, RecordedTake, StateGenerations};
use serde_json::{Map, Value, json};
use soundcraft_model::Session;
use std::collections::HashMap;
use std::sync::Arc;

/// Most calls in one batch.
pub const MAX_CALLS: usize = 1000;

/// The reply that has no name of its own.
const LAST: &str = "last";

/// Commands that can't be part of one undo step: they change what the undo history belongs to, or files, which Undo
/// doesn't bring back.
const APART: &[&str] = &["session.", "file.export", "file.bounce", "edit.undo", "edit.redo", "app.quit", "transport.record"];

/// What commands answered, for later ones to use: a text `$name`, `$name.key` or `$name.list.0` in the parameters stands
/// for that part of the reply kept as `name`, `$last` for the reply just before. `$$` begins a text with a plain dollar.
#[derive(Debug, Default)]
pub struct Replies {
    named: HashMap<String, Value>,
}

/// Whether `name` can stand after the dollar.
fn is_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

impl Replies {
    /// Splits `name = command ...`, how a line of a script keeps the reply.
    pub fn naming(line: &str) -> (Option<&str>, &str) {
        match line.split_once('=') {
            Some((name, rest)) if is_name(name.trim()) => (Some(name.trim()), rest.trim_start()),
            _ => (None, line),
        }
    }

    /// Refuses a name a reply can't be kept under.
    pub fn check_name(name: &str) -> Result<(), String> {
        match name {
            LAST => Err(format!("a reply can't be named `{LAST}`: that is always the one just before")),
            name if is_name(name) => Ok(()),
            _ => Err(format!("`{name}` can't name a reply: use letters, digits and _, not beginning with a digit")),
        }
    }

    /// Keeps `reply` as the last one and under `name`.
    pub fn keep(&mut self, name: Option<&str>, reply: &Value) {
        for name in name.into_iter().chain([LAST]) {
            self.named.insert(name.to_owned(), reply.clone());
        }
    }

    /// `params` with the references in them filled in.
    pub fn fill(&self, params: &Value) -> Result<Value, String> {
        Ok(match params {
            Value::String(text) => match text.strip_prefix('$') {
                Some(plain) if plain.starts_with('$') => json!(plain),
                Some(path) if is_name(path.split('.').next().unwrap_or("")) => self.find(path)?.clone(),
                _ => params.clone(),
            },
            Value::Array(all) => Value::Array(all.iter().map(|v| self.fill(v)).collect::<Result<_, _>>()?),
            Value::Object(all) => Value::Object(all.iter().map(|(k, v)| Ok((k.clone(), self.fill(v)?))).collect::<Result<Map<_, _>, String>>()?),
            _ => params.clone(),
        })
    }

    fn find(&self, path: &str) -> Result<&Value, String> {
        let mut keys = path.split('.');
        let name = keys.next().unwrap_or("");
        let mut at = self.named.get(name).ok_or_else(|| {
            let mut kept: Vec<&str> = self.named.keys().map(String::as_str).filter(|k| *k != LAST).collect();
            kept.sort_unstable();
            let kept = if kept.is_empty() { "no reply has a name yet".to_owned() } else { format!("there are {}", kept.join(", ")) };
            format!("`${path}`: no reply is named `{name}`; {kept} (write `$${path}` for a text that begins with a dollar)")
        })?;
        let mut so_far = format!("${name}");
        for key in keys {
            let next = match at {
                Value::Array(all) => key.parse::<i64>().ok().and_then(|i| {
                    let i = if i < 0 { i.checked_add(i64::try_from(all.len()).ok()?)? } else { i };
                    all.get(usize::try_from(i).ok()?)
                }),
                _ => at.get(key),
            };
            at = next.ok_or_else(|| {
                let has = match at {
                    Value::Object(all) => format!("it has {}", all.keys().cloned().collect::<Vec<_>>().join(", ")),
                    Value::Array(all) => format!("it is a list of {}, counted from 0", all.len()),
                    other => format!("it is {other}"),
                };
                format!("`${path}`: `{so_far}` has no `{key}`; {has}")
            })?;
            so_far = format!("{so_far}.{key}");
        }
        Ok(at)
    }
}

/// Where the commands of a batch run.
pub trait Host {
    fn engine(&mut self) -> &mut Engine;
    fn run(&mut self, command: &str, params: &Value) -> Result<Value, String>;
}

/// Runs `{calls: [{command, params?, as?: name for its reply}], one_undo_step?: true or its name, keep_going?}`. The
/// answer is `{results: [{command, ok, result}]}`; the error, where a call fails, is the same as JSON text with `error`
/// saying which call and why, and `taken_back`.
pub fn run(host: &mut impl Host, params: &Value) -> Result<Value, String> {
    let calls = params.get("calls").and_then(Value::as_array).ok_or("`calls` must be a list of {command, params}")?;
    if calls.len() > MAX_CALLS {
        return Err(format!("`calls` must contain at most {MAX_CALLS} commands; no commands were executed"));
    }
    let keep_going = params.get("keep_going").and_then(Value::as_bool).unwrap_or(false);
    let label = match params.get("one_undo_step") {
        None | Some(Value::Null | Value::Bool(false)) => None,
        Some(Value::Bool(true)) => Some("Several Edits"),
        Some(Value::String(name)) if !name.trim().is_empty() => Some(name.trim()),
        Some(_) => return Err("`one_undo_step` must be true, false or a name for the step".into()),
    };
    if label.is_some() && keep_going {
        return Err("`keep_going` and `one_undo_step` exclude each other: one step is made whole or not at all".into());
    }
    if label.is_some() {
        let ids = calls.iter().filter_map(|c| c.get("command")).filter_map(Value::as_str);
        if let Some(id) = ids.into_iter().find(|id| APART.iter().any(|a| id.starts_with(a))) {
            return Err(format!("`{id}` can't be part of one undo step: run it before or after; no commands were executed"));
        }
    }
    if host.engine().pending_render().is_some() {
        return Err("an earlier edit still waits for its audio to be rendered: try again in a moment; no commands were executed".into());
    }
    // The audio an edit needs is made at once, as the next call may be about it.
    let defers = std::mem::replace(&mut host.engine().defers, false);
    let step = label.map(|_| host.engine().begin_step());
    let mut replies = Replies::default();
    let mut results = Vec::new();
    let mut error = None;
    for (i, call) in calls.iter().enumerate() {
        let id = call.get("command").and_then(Value::as_str).unwrap_or("").trim();
        let ran = one(host, &replies, id, call);
        results.push(match &ran {
            Ok(v) => json!({"command": id, "ok": true, "result": v}),
            Err(e) => json!({"command": id, "ok": false, "error": e}),
        });
        match ran {
            Ok(v) => replies.keep(call.get("as").and_then(Value::as_str), &v),
            Err(e) => {
                error.get_or_insert_with(|| format!("call {} of {} (`{id}`): {e}", i + 1, calls.len()));
                if !keep_going {
                    break;
                }
            }
        }
    }
    host.engine().defers = defers;
    let taken_back = step.is_some() && error.is_some();
    match (step, label) {
        (Some(step), _) if taken_back => host.engine().take_back(step),
        (Some(step), Some(label)) => host.engine().end_step(step, label),
        _ => {}
    }
    match error {
        None => Ok(json!({"results": results})),
        Some(error) => Err(json!({"error": error, "taken_back": taken_back, "results": results}).to_string()),
    }
}

fn one(host: &mut impl Host, replies: &Replies, id: &str, call: &Value) -> Result<Value, String> {
    if id.is_empty() {
        return Err("`command` required".into());
    }
    match call.get("as") {
        None | Some(Value::Null) => {}
        Some(Value::String(name)) => Replies::check_name(name)?,
        Some(_) => return Err("`as` must be a name for the reply".into()),
    }
    let params = replies.fill(call.get("params").unwrap_or(&json!({})))?;
    host.run(id, &params)
}

/// The engine as it was before the first of several commands (see [`Engine::begin_step`]).
pub struct Step {
    doc: Arc<Session>,
    gens: Arc<StateGenerations>,
    takes: Arc<Vec<RecordedTake>>,
    undo: Vec<HistoryEntry>,
    redo: Vec<HistoryEntry>,
    clipboard: crate::Clipboard,
    requests: usize,
    journaled: u64,
    dirty: bool,
    limit: usize,
}

impl Engine {
    /// Begins one undo step of several commands, none of which may wait for its audio. End it with
    /// [`Engine::end_step`] or [`Engine::take_back`].
    pub fn begin_step(&mut self) -> Step {
        self.merge_key = None;
        self.merge_start = None;
        Step {
            doc: Arc::clone(&self.doc),
            gens: Arc::clone(&self.state_gens),
            takes: Arc::clone(&self.takes),
            undo: self.undo.clone(),
            redo: self.redo.clone(),
            clipboard: self.clipboard.clone(),
            requests: self.transport_requests.len(),
            journaled: self.journaled,
            dirty: self.dirty,
            // No step is dropped until it is known which stay.
            limit: std::mem::replace(&mut self.history_limit, usize::MAX),
        }
    }

    /// Makes the edits since `step` one, named `label`.
    pub fn end_step(&mut self, step: Step, label: &str) {
        self.history_limit = step.limit;
        let first = step.undo.len();
        while self.undo.len() > first + 1 {
            let Some(last) = self.undo.pop() else { break };
            if let Some(kept) = self.undo.last_mut() {
                kept.after.fold(&mut kept.before, &last.before, &last.after);
            }
        }
        if self.undo.len() > first
            && let Some(kept) = self.undo.last_mut()
        {
            kept.label = label.to_owned();
        }
        let excess = self.undo.len().saturating_sub(self.history_limit);
        self.undo.drain(..excess);
        self.merge_key = None;
        self.merge_start = None;
    }

    /// Puts everything back as it was at `step`.
    pub fn take_back(&mut self, step: Step) {
        self.history_limit = step.limit;
        self.pending.clear();
        let cur = std::mem::replace(&mut self.doc, step.doc);
        self.state_gens = step.gens;
        self.takes = step.takes;
        self.undo = step.undo;
        self.redo = step.redo;
        self.clipboard = step.clipboard;
        self.transport_requests.truncate(step.requests);
        // What was done isn't done again when the journal is replayed.
        let ours = usize::try_from(self.journaled.saturating_sub(step.journaled)).unwrap_or(usize::MAX);
        self.journal.truncate(self.journal.len().saturating_sub(ours));
        self.zoom_fit.forget_gone(&cur, &self.doc);
        self.keep_runtime_track_states(&cur);
        self.follow_auditions(&cur, false);
        self.retake_changed_inserts(&cur);
        self.merge_key = None;
        self.merge_start = None;
        self.dirty = step.dirty;
        self.revision = self.revision.wrapping_add(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    impl Host for Engine {
        fn engine(&mut self) -> &mut Engine {
            self
        }
        fn run(&mut self, command: &str, params: &Value) -> Result<Value, String> {
            self.execute(command, params).map_err(|e| e.to_string())
        }
    }

    #[test]
    fn a_reference_stands_for_its_part_of_a_reply_and_says_what_there_is() {
        let mut replies = Replies::default();
        replies.keep(Some("drums"), &json!({"tracks": [4, 5], "clip": {"id": 9}}));
        let filled = replies.fill(&json!({"a": "$drums.tracks", "b": ["$last.tracks.-1", {"c": "$drums.clip.id"}], "d": "$$drums", "e": "$5"}));
        assert_eq!(filled.unwrap(), json!({"a": [4, 5], "b": [5, {"c": 9}], "d": "$drums", "e": "$5"}));
        assert!(replies.fill(&json!("$bass.clip")).unwrap_err().contains("there are drums"));
        assert!(replies.fill(&json!("$drums.cell")).unwrap_err().contains("it has"));
        assert!(replies.fill(&json!("$drums.tracks.2")).is_err());
        assert_eq!(Replies::naming("a = track.new {\"name\": \"x=y\"}"), (Some("a"), "track.new {\"name\": \"x=y\"}"));
        assert_eq!(Replies::naming("track.new {\"name\": \"x=y\"}").0, None);
    }

    #[test]
    fn a_batch_is_one_undo_step_or_leaves_no_trace() {
        let mut e = Engine::default();
        e.execute("track.new", &json!({"name": "Before"})).unwrap();
        e.execute("track.new", &json!({"name": "Undone"})).unwrap();
        e.undo();
        let (was, history) = (e.session().clone(), e.undo_history());
        let calls = |last: Value| {
            json!({"one_undo_step": "Bass Line", "calls": [
                {"command": "track.new", "params": {"kind": "instrument", "name": "Bass"}, "as": "bass"},
                {"command": "midi.new_clip", "params": {"track": "$bass.tracks.0", "start": 0, "length": 96_000}, "as": "line"},
                {"command": "edit.select", "params": {"clips": ["$line.clip"]}},
                last,
            ]})
        };
        let failed = run(&mut e, &calls(json!({"command": "midi.note_add", "params": {"clip": "$line.clip", "ptich": 40}}))).unwrap_err();
        let failed: Value = serde_json::from_str(&failed).unwrap();
        assert!(failed["error"].as_str().is_some_and(|why| why.contains("call 4 of 4") && why.contains("pitch")), "{failed}");
        assert_eq!((failed["taken_back"].as_bool(), failed["results"].as_array().map(Vec::len)), (Some(true), Some(4)));
        assert_eq!(e.session(), &was);
        assert_eq!(e.undo_history(), history);
        assert!(e.redo(), "what could be redone still can");
        e.undo();

        run(&mut e, &calls(json!({"command": "mix.volume", "params": {"track": "Bass", "db": -6}}))).unwrap();
        assert_eq!(e.undo_label(), Some("Bass Line"));
        assert_eq!(e.undo_history().len(), history.len() + 1);
        let made = e.session().clone();
        e.undo();
        assert_eq!(e.session().tracks, was.tracks);
        e.redo();
        assert_eq!(e.session().tracks, made.tracks);

        let apart = json!({"one_undo_step": true, "calls": [{"command": "track.new"}, {"command": "session.new"}]});
        assert!(run(&mut e, &apart).unwrap_err().contains("no commands were executed"));
        assert_eq!(e.session().tracks.len(), made.tracks.len());
    }
}
