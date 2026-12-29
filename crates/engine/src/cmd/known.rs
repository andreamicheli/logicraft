//! What parameters a command takes, read from its documentation, so that a slip in a name is an error and not silence.
//!
//! A documentation begins with its parameters in braces: `{track, clips?: [id], at? | start?, end?} — what it does`.
//! Names are separated by commas or, where one goes instead of the other, by `|`, `/` or `or`; what follows a colon or a
//! bracket tells of the value. A second form is another pair of braces after `or`.

use super::{bad, find_command, names};
use crate::Result;
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::sync::OnceLock;

/// One parameter, with those of the objects in its list where the documentation says `[{..}]`.
#[derive(Debug, Clone, PartialEq)]
struct Known {
    name: &'static str,
    items: Option<Vec<Known>>,
}

/// Any command that takes the first takes the second, but for [`LISTS_ONLY`]: one for a list of one, a range by its length.
const ALSO: [(&str, &str); 3] = [("tracks", "track"), ("clips", "clip"), ("end", "length")];

/// Commands that document one `track` and take `tracks` as well, by how their ids begin.
const TRACKS_TOO: &[&str] = &[
    "arrange.automation",
    "automation.",
    "controls.",
    "edit.copy_audio_as_midi",
    "file.import_clip_groups",
    "midi.new_clip",
    "mix.",
    "plugin.sidechain.",
    "sampler.",
    "track.duck_from",
    "track.mute_send",
    "track.playlist_duplicate",
    "track.playlist_new",
    "track.playlist_select",
    "track.save_preset",
];

/// Commands that read only the names they document.
const LISTS_ONLY: &[(&str, &str)] = &[
    ("arrange.automation_lane", "tracks"),
    ("mix.impulse_step", "tracks"),
    ("mix.sampler_clear", "tracks"),
    ("mix.sampler_load", "tracks"),
    ("edit.select", "clip"),
    ("edit.move_block", "clip"),
    ("edit.trim_block", "clip"),
    ("clip.clear", "clip"),
    ("clip.auto_rename", "clip"),
    ("take.pack", "clip"),
    ("file.import_session_data", "track"),
    ("sampler.add_zone", "length"),
    ("arrange.move", "length"),
    ("arrange.split", "length"),
    ("arrange.crossfade", "length"),
    ("arrange.automation", "length"),
    ("edit.select", "length"),
    ("edit.trim_clip", "length"),
    ("edit.trim_block", "length"),
    ("edit.tce_to_timeline", "length"),
    ("tune.move", "length"),
    ("markers.add", "length"),
    ("markers.edit", "length"),
    ("take.trim", "length"),
    ("file.process", "length"),
];

/// Refuses parameters that `cmd` doesn't have, by its registered documentation.
pub fn check(cmd: &str, params: &Value) -> Result<()> {
    static ALL: OnceLock<HashMap<&'static str, Option<Vec<Known>>>> = OnceLock::new();
    let Some(given) = params.as_object().filter(|p| !p.is_empty()) else { return Ok(()) };
    let Some(spec) = find_command(cmd) else { return Ok(()) };
    let all = ALL.get_or_init(|| super::command_specs().iter().map(|c| (c.id, documented(c.params))).collect());
    match all.get(spec.id) {
        Some(Some(known)) => refuse(cmd, given, known, ""),
        _ => Ok(()),
    }
}

/// [`check`] for a command that isn't the engine's, such as one of the window.
pub fn check_against(cmd: &str, doc: &'static str, params: &Value) -> Result<()> {
    let Some(given) = params.as_object().filter(|p| !p.is_empty()) else { return Ok(()) };
    documented(doc).map_or(Ok(()), |known| refuse(cmd, given, &known, ""))
}

fn refuse(cmd: &str, given: &Map<String, Value>, known: &[Known], place: &str) -> Result<()> {
    let takes = |name: &str| known.iter().any(|k| k.name == name);
    let also = |name: &str| {
        let whole = ALSO.iter().any(|(first, second)| *second == name && takes(first));
        let several = name == "tracks" && takes("track") && TRACKS_TOO.iter().any(|x| cmd.starts_with(x));
        place.is_empty() && (whole || several) && !LISTS_ONLY.contains(&(cmd, name))
    };
    for (name, value) in given {
        // One that is null is as if it weren't there.
        if value.is_null() {
            continue;
        }
        if !takes(name) && !also(name) {
            let all: Vec<&str> = known.iter().map(|k| k.name).collect();
            let hint = match (names::near(name, all.iter().copied()).as_slice(), all.as_slice()) {
                ([], []) => "; it takes none".to_owned(),
                ([], all) => format!("; it takes {}", all.join(", ")),
                (near, _) => format!("; did you mean {}?", near.join(", ")),
            };
            return Err(bad(cmd, format!("no parameter `{name}`{place}{hint}")));
        }
        if let Some(items) = known.iter().find(|k| k.name == name).and_then(|k| k.items.as_ref()) {
            for (i, item) in value.as_array().into_iter().flatten().enumerate() {
                if let Value::Object(item) = item {
                    refuse(cmd, item, items, &format!(" in `{name}`[{i}]"))?;
                }
            }
        }
    }
    Ok(())
}

/// The parameters in the braces `doc` begins with, `None` where it has none.
fn documented(doc: &'static str) -> Option<Vec<Known>> {
    let mut rest = doc.get(doc.find('{')?..)?;
    let mut all: Vec<Known> = Vec::new();
    while let Some(end) = closing(rest) {
        for known in rest.get(1..end).into_iter().flat_map(each).flatten() {
            if !all.iter().any(|k| k.name == known.name) {
                all.push(known);
            }
        }
        match rest.get(end + 1..).and_then(|after| after.trim_start().strip_prefix("or ")).map(str::trim_start) {
            Some(more) if more.starts_with('{') => rest = more,
            _ => break,
        }
    }
    Some(all)
}

/// Where the bracket that `s` begins with is closed.
fn closing(s: &str) -> Option<usize> {
    let mut depth = 0_usize;
    for (i, c) in s.char_indices() {
        match c {
            '{' | '[' | '(' => depth += 1,
            '}' | ']' | ')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

/// `s` at each of `marks` that isn't in brackets; at a `|` only after a space, as those between values have none.
fn parts(s: &'static str, marks: &[char]) -> Vec<&'static str> {
    let (mut out, mut from, mut depth, mut before) = (Vec::new(), 0, 0_usize, ' ');
    for (i, c) in s.char_indices() {
        match c {
            '{' | '[' | '(' | '<' => depth += 1,
            '}' | ']' | ')' => depth = depth.saturating_sub(1),
            // Not that of `->` or `>=`.
            '>' if before != '-' && before != ' ' => depth = depth.saturating_sub(1),
            c if marks.contains(&c) && depth == 0 && (c != '|' || before == ' ') => {
                out.extend(s.get(from..i));
                from = i + 1;
            }
            _ => {}
        }
        before = c;
    }
    out.extend(s.get(from..));
    out
}

/// The names in each part of `inside` a pair of brackets, none for a part that is prose.
fn each(inside: &'static str) -> Vec<Vec<Known>> {
    let mut all = Vec::new();
    for part in parts(inside, &[',', ';']) {
        let mut valued = false;
        for one in parts(part, &['|']) {
            // After a name with values, a bare word is one more value: `mode: slip | shuffle`.
            if !valued || one.contains(['?', ':']) {
                all.push(named(one));
            }
            valued |= one.contains(':');
        }
    }
    all
}

/// The names `part` begins with, if it does: prose has none.
fn named(part: &'static str) -> Vec<Known> {
    let mut found = Vec::new();
    let mut rest = part.trim();
    rest = rest.strip_prefix("or ").unwrap_or(rest);
    loop {
        let end = rest.find(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')).unwrap_or(rest.len());
        let (name, after) = rest.split_at_checked(end).unwrap_or((rest, ""));
        if name.is_empty() || name == "null" || name.starts_with(|c: char| c.is_ascii_digit()) {
            return Vec::new();
        }
        found.push(Known { name, items: None });
        let after = after.strip_prefix('?').unwrap_or(after).trim_start();
        let next = ["/", "or ", "and "].iter().find_map(|x| after.strip_prefix(x));
        match (next, after.chars().next()) {
            (Some(next), _) => rest = next.trim_start(),
            (None, None | Some('(' | '=' | '—')) => return found,
            (None, Some(':')) => {
                let items = after.get(1..).map(str::trim_start).and_then(items);
                found.iter_mut().for_each(|k| k.items.clone_from(&items));
                return found;
            }
            _ => return Vec::new(),
        }
    }
}

/// What the objects of a list have, where the value begins with `[{` and all of it is names.
fn items(value: &'static str) -> Option<Vec<Known>> {
    let inner = value.strip_prefix('[')?;
    let inner = inner.starts_with('{').then(|| closing(inner)).flatten().and_then(|end| inner.get(1..end))?;
    let all = each(inner);
    (!all.iter().any(Vec::is_empty)).then(|| all.into_iter().flatten().collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Engine;
    use serde_json::json;

    fn names(doc: &'static str) -> Vec<&'static str> {
        documented(doc).unwrap().into_iter().map(|k| k.name).collect()
    }

    #[test]
    fn names_are_read_from_the_documentation_and_prose_is_not() {
        assert_eq!(
            names("{tracks?, at? | start/end, mode?: a|b, by: samples (or {seconds}), and its length} → {made}"),
            ["tracks", "at", "start", "end", "mode", "by"]
        );
        assert_eq!(names("Repeats. {clip?/clips?, x: <a, b>} or {clip, side: in|out}"), ["clip", "clips", "x", "side"]);
        assert_eq!(names("{mode: slip | shuffle, set?: ticks | add?: ticks | id}"), ["mode", "set", "add"]);
        assert_eq!(names("{}"), [""; 0]);
    }

    #[test]
    fn a_wrong_name_is_refused_with_the_right_one() {
        let mut e = Engine::default();
        let mut refused = |id: &str, p: Value| e.execute(id, &p).unwrap_err().to_string();
        assert!(refused("track.new", json!({"kind": "audio", "nmae": "Bass"})).contains("did you mean name?"));
        assert!(refused("transport.stop", json!({"now": true})).contains("takes none"));
        let nested = refused("midi.new_clip", json!({"track": 1, "notes": [{"pitch": 60}, {"pitch": 62, "velocty": 3}]}));
        assert!(nested.contains("`notes`[1]") && nested.contains("velocity"), "{nested}");
        // One track where several go, and what is null.
        e.execute("track.new", &json!({"kind": "audio", "name": null})).unwrap();
        e.execute("track.pin", &json!({"track": 1, "whatever": null})).unwrap();
    }
}
