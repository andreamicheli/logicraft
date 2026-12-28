//! Regions and cells by name. Every command takes their ids; a caller that wrote the session itself, such as a script,
//! can name them instead, as it can its tracks.

use super::bad;
use crate::{Engine, Result};
use serde_json::Value;
use soundcraft_model::ClipId;
use std::borrow::Cow;

/// `params` with the ids of the regions and cells it names. A name that isn't one region's is refused: commands fall back
/// on what is selected where they are given no id.
pub(crate) fn resolved<'a>(e: &Engine, cmd: &str, params: &'a Value) -> Result<Cow<'a, Value>> {
    let named = |key: &str| match params.get(key) {
        Some(Value::String(_)) => !key.ends_with('s'),
        Some(Value::Array(all)) => all.iter().any(Value::is_string),
        _ => false,
    };
    let keys: Vec<&str> = ["clip", "clips", "cell", "cells"].into_iter().filter(|k| named(k)).collect();
    let listed = [("launches", "cell"), ("takes", "clip")].map(|(list, key)| {
        (list, key, params.get(list).and_then(Value::as_array).is_some_and(|l| l.iter().any(|x| x.get(key).is_some_and(Value::is_string))))
    });
    if keys.is_empty() && !listed.iter().any(|(_, _, named)| *named) {
        return Ok(Cow::Borrowed(params));
    }
    let mut out = params.clone();
    for (list, key, _) in listed.iter().filter(|(_, _, named)| *named) {
        for v in out.get_mut(*list).and_then(Value::as_array_mut).into_iter().flatten().filter_map(|x| x.get_mut(*key)) {
            find(e, cmd, v, *key == "cell")?;
        }
    }
    for key in keys {
        let cells = key.starts_with("cell");
        match out.get_mut(key) {
            Some(Value::Array(all)) => {
                for v in all {
                    find(e, cmd, v, cells)?;
                }
            }
            Some(v) => find(e, cmd, v, cells)?,
            None => {}
        }
    }
    Ok(Cow::Owned(out))
}

fn find(e: &Engine, cmd: &str, v: &mut Value, cells: bool) -> Result<()> {
    let Some(name) = v.as_str() else { return Ok(()) };
    let s = e.session();
    let of_cells = || -> Vec<ClipId> { s.tracks.iter().flat_map(soundcraft_mix::cells).filter(|(c, _)| c.name == name).map(|(c, _)| c.id).collect() };
    let mut found = if cells {
        of_cells()
    } else {
        // The repeats of a looped region have its name, and it stands for them.
        let own = s.tracks.iter().flat_map(|t| t.clips()).filter(|c| c.name == name && crate::live_loop::repeats(c).is_none());
        own.map(|c| c.id).collect()
    };
    if found.is_empty() {
        found = of_cells();
    }
    let what = if cells { "cell" } else { "region" };
    *v = match found.as_slice() {
        [one] => Value::from(one.0),
        [] => return Err(bad(cmd, format!("no {what} named `{name}`"))),
        some => {
            let ids: Vec<String> = some.iter().take(8).map(|c| c.0.to_string()).collect();
            return Err(bad(cmd, format!("{} {what}s are named `{name}`: give the id of one ({})", some.len(), ids.join(", "))));
        }
    };
    Ok(())
}

/// Up to three of `all` that `word` may have been meant for: those that hold it, then those a slip or two away.
pub(super) fn near<'a>(word: &str, all: impl Iterator<Item = &'a str>) -> Vec<&'a str> {
    let word = word.to_lowercase();
    let parts = |x: &str| x.split(['.', '_']).map(str::to_owned).collect::<std::collections::BTreeSet<_>>();
    let own = parts(&word);
    let mut found: Vec<(usize, &str)> = all
        .filter_map(|x| {
            let held = word.len() > 2 && (x.contains(&word) || word.contains(x) || parts(x) == own);
            let far = if held { 0 } else { distance(&word, x) };
            (far <= word.len() / 4).then_some((far, x))
        })
        .collect();
    found.sort();
    found.into_iter().take(3).map(|(_, x)| x).collect()
}

/// How many letters are to be put in, taken out, changed or swapped with the next one.
fn distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let first: Vec<usize> = (0..=b.len()).collect();
    let mut rows = vec![first];
    let at = |rows: &[Vec<usize>], i: usize, j: usize| rows.get(i).and_then(|r| r.get(j)).copied().unwrap_or(usize::MAX / 2);
    for (i, x) in a.iter().enumerate() {
        let mut next = vec![i + 1];
        for (j, y) in b.iter().enumerate() {
            let left = next.last().copied().unwrap_or(0);
            let mut least = (at(&rows, i, j) + usize::from(x != y)).min(at(&rows, i, j + 1) + 1).min(left + 1);
            if i > 0 && j > 0 && a.get(i - 1) == Some(y) && b.get(j - 1) == Some(x) {
                least = least.min(at(&rows, i - 1, j - 1) + 1);
            }
            next.push(least);
        }
        rows.push(next);
    }
    at(&rows, a.len(), b.len())
}

fn meant(found: &[&str]) -> String {
    if found.is_empty() { String::new() } else { format!("; did you mean {}?", found.join(", ")) }
}

/// What to say after the id of a command that isn't there.
pub(crate) fn hint(id: &str) -> String {
    meant(&near(id, super::command_specs().iter().map(|c| c.id)))
}

pub(crate) fn unknown_plugin(id: &str) -> String {
    format!("unknown plugin `{id}` (plugins.list){}", meant(&near(id, soundcraft_dsp::plugins().iter().map(|p| p.id))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_region_is_found_by_its_name_and_never_by_what_is_selected() {
        let mut e = Engine::default();
        e.execute("track.new", &json!({"name": "Keys", "kind": "instrument"})).unwrap();
        for (name, start) in [("Verse", 0), ("Hook", 48_000), ("Hook", 96_000)] {
            e.execute("midi.new_clip", &json!({"track": "Keys", "name": name, "start": start, "length": 48_000, "notes": [{"pitch": 60}]})).unwrap();
        }
        let notes = |e: &mut Engine, clip: Value| e.execute("midi.notes", &json!({"clip": clip})).map(|v| v["notes"].as_array().unwrap().len());
        assert_eq!(notes(&mut e, json!("Verse")).unwrap(), 1);
        let last = e.session().tracks[0].clips()[2].id;
        e.execute("edit.select", &json!({"clips": [last]})).unwrap();
        // With a region selected, a wrong name must not go to that one.
        for name in ["Chorus", "Hook"] {
            let err = e.execute("clip.rename", &json!({"clip": name, "name": "X"})).unwrap_err().to_string();
            assert!(err.contains(name), "{err}");
        }
        assert!(e.session().tracks[0].clips().iter().all(|c| c.name != "X"));
    }

    #[test]
    fn a_slip_in_a_name_gets_the_right_one() {
        assert!(hint("mix.volum").contains("mix.volume"));
        assert!(hint("midi.add_note").contains("midi.note_add"));
        assert!(unknown_plugin("reverb").contains("room_reverb"));
        assert_eq!(hint("nothing.like_it"), "");
    }
}
