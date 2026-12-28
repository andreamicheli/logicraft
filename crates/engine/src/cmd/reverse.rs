//! Reverse on an audio region: the region plays a reversed copy of its source, and remembers the
//! source it came from, which is never touched. Turning it off goes back to it. Trims, splits and
//! loops work on a reversed region as on any other.

use serde_json::{Value, json};
use soundcraft_model::{Clip, ClipContent, ClipId, SourceId, TrackId};
use soundcraft_time::Samples;

use super::{bad, clip_ids_param, has_tracks};
use crate::{CommandSpec, Engine, Result, cmd};

const ID: &str = "clip.reverse";
/// On a reversed region: the source it was reversed from.
pub const KEY: &str = "region.reversed_from";

pub fn specs() -> Vec<CommandSpec> {
    vec![cmd!(
        "clip.reverse",
        "Reverse Region",
        ["Clip"],
        None,
        "{clip?/clips?: else the selected, on?: else the other way round} — audio regions play backwards; the source is left alone",
        has_tracks,
        run
    )]
}

pub fn reversed(c: &Clip) -> bool {
    c.extensions.contains_key(KEY)
}

fn run(e: &mut Engine, p: &Value) -> Result<Value> {
    let named: Vec<(TrackId, Clip)> = clip_ids_param(e, p)
        .into_iter()
        .filter_map(|id| e.session().find_clip(id).map(|(t, c)| (t, c.clone())))
        .filter(|(_, c)| c.is_audio())
        .collect();
    let on = p.get("on").and_then(Value::as_bool).unwrap_or_else(|| !named.iter().all(|(_, c)| reversed(c)));
    let going: Vec<(TrackId, Clip)> = named.into_iter().filter(|(_, c)| reversed(c) != on).collect();
    if going.is_empty() && p.get("on").is_none() {
        return Err(bad(ID, "select audio regions to reverse"));
    }
    // Refuse before changing any.
    for (track, c) in &going {
        if c.edit_locked {
            return Err(bad(ID, format!("“{}” is locked", c.name)));
        }
        let warps = e.session().track(*track).is_some_and(|t| crate::warp::Warped::of(e.session(), t, c).is_some());
        if warps || (c.stretch - 1.0).abs() > f64::EPSILON {
            return Err(bad(ID, format!("“{}” is warped or stretched: turn that off first", c.name)));
        }
    }
    let mut done: Vec<ClipId> = Vec::new();
    for (_, c) in going {
        let ClipContent::Audio { source, offset } = c.content else { continue };
        let from = c.extensions.get(KEY).and_then(Value::as_u64).map(SourceId);
        let to = match from {
            Some(original) => original,
            None => backwards(e, source)?,
        };
        let frames = |id: SourceId| e.session().sources.iter().find(|s| s.id == id).map(|s| i64::try_from(s.frames).unwrap_or(i64::MAX));
        let (Some(total), Some(_)) = (frames(to), frames(source)) else { return Err(bad(ID, "the source of the region is gone")) };
        // The same stretch of audio, counted from the other end.
        let mirrored: Samples = total.saturating_sub(offset.saturating_add(c.length)).max(0);
        let Some(clip) = e.session_mut().find_clip_mut(c.id) else { continue };
        clip.content = ClipContent::Audio { source: to, offset: mirrored };
        match from {
            Some(_) => {
                clip.extensions.remove(KEY);
            }
            None => {
                clip.extensions.insert(KEY.into(), json!(source.0));
            }
        }
        done.push(c.id);
    }
    Ok(json!({"reversed": on, "clips": done.iter().map(|c| c.0).collect::<Vec<_>>()}))
}

/// `source` backwards: the one made before, or a new one.
fn backwards(e: &mut Engine, source: SourceId) -> Result<SourceId> {
    let made = e.session().tracks.iter().flat_map(|t| &t.playlists).flat_map(|p| &p.clips).find_map(|c| match c.content {
        ClipContent::Audio { source: copy, .. } if c.extensions.get(KEY).and_then(Value::as_u64) == Some(source.0) => Some(copy),
        _ => None,
    });
    if let Some(copy) = made {
        return Ok(copy);
    }
    let s = e.session();
    let name = s.sources.iter().find(|x| x.id == source).map(|x| x.name.clone()).ok_or_else(|| bad(ID, "the source is gone"))?;
    let audio = s.pool.get(source).ok_or_else(|| bad(ID, format!("the audio of “{name}” is missing")))?;
    if soundcraft_mix::source_frames(&audio) > crate::io::render_limit(usize::from(audio.buffer.num_channels().max(1))) {
        return Err(bad(ID, format!("“{name}” is too long to reverse")));
    }
    let audio = soundcraft_mix::whole(&audio).map_err(|why| bad(ID, why))?;
    let mut buf = audio.buffer.clone();
    soundcraft_dsp::offline::reverse(&mut buf.channels);
    let folder = crate::io::RenderFolder::for_session(e);
    Ok(crate::io::add_rendered(e.session_mut(), folder.as_ref(), &format!("{name}-reversed"), buf))
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use soundcraft_model::ClipContent;

    #[test]
    fn reversing_plays_the_same_audio_backwards_and_back_again() {
        let mut e = crate::demo::demo_engine();
        let kick = e.session().track_by_name("Kick").unwrap().id;
        let id = e.session().track(kick).unwrap().clips()[0].id;
        let heard = |e: &crate::Engine| {
            let c = e.session().find_clip(id).unwrap().1.clone();
            (c.content.clone(), soundcraft_mix::render_clips(e.session(), kick, c.range()))
        };
        let (content, _) = heard(&e);
        let start = e.session().find_clip(id).unwrap().1.start;
        e.execute("arrange.resize", &json!({"clip": id.0, "edge": "start", "to": start + 1000})).unwrap();
        let (content_trimmed, trimmed) = heard(&e);
        e.execute("clip.reverse", &json!({"clip": id.0})).unwrap();
        let (_, back) = heard(&e);
        let mut expected = trimmed.clone();
        soundcraft_dsp::offline::reverse(&mut expected);
        // Away from the edges, where fades sit.
        let n = expected[0].len();
        assert_eq!(back[0][2000..n - 2000], expected[0][2000..n - 2000]);
        e.execute("clip.reverse", &json!({"clip": id.0})).unwrap();
        assert_eq!(heard(&e).0, content_trimmed);
        let ClipContent::Audio { source, .. } = content else { panic!("audio") };
        assert!(e.session().pool.get(source).is_some(), "the source is left alone");
    }
}
