//! The MP3 parameters that `file.bounce_mix` and `file.bounce_stems` share.
use super::bad;
use crate::io::{MP3_BITRATES, Mp3Options, Mp3Rate, Mp3Tags, WORST_MP3_QUALITY, is_mp3};
use crate::{Engine, Result};
use serde_json::Value;

/// The MP3 a bounce writes, from its parameters.
pub(super) struct Mp3Request {
    pub options: Mp3Options,
    /// Beside the file in another format, not instead of it.
    pub beside: bool,
}

/// What `p` says about an MP3 when the bounce writes `format`; `None` when it writes none. The
/// tempo tag is the session's at `start`, unless the tags have one.
pub(super) fn request(e: &Engine, id: &str, p: &Value, format: &str, start: soundcraft_time::Samples) -> Result<Option<Mp3Request>> {
    let given = |key: &str| p.get(key).filter(|v| !v.is_null());
    let flag = |key: &str, default: bool| match given(key) {
        None => Ok(default),
        Some(v) => v.as_bool().ok_or_else(|| bad(id, format!("`{key}` must be true or false"))),
    };
    let only = is_mp3(format);
    let beside = flag("also_mp3", false)?;
    if only && beside {
        return Err(bad(id, "`also_mp3` goes with another `format`: this one is MP3 already"));
    }
    if !only && !beside {
        return match ["mp3_bitrate", "mp3_quality", "mp3_joint_stereo", "tags"].into_iter().find(|key| given(key).is_some()) {
            Some(key) => Err(bad(id, format!("`{key}` needs `format: \"mp3\"` or `also_mp3: true`"))),
            None => Ok(None),
        };
    }
    let whole = |key: &str| {
        given(key)
            .map(|v| v.as_u64().and_then(|n| u32::try_from(n).ok()).ok_or_else(|| bad(id, format!("`{key}` must be a whole number"))))
            .transpose()
    };
    let defaults = Mp3Options::default();
    let rate = match (whole("mp3_bitrate")?, whole("mp3_quality")?) {
        (Some(_), Some(_)) => return Err(bad(id, "`mp3_bitrate` (constant) and `mp3_quality` (variable) can't be used together")),
        (Some(kbps), None) if MP3_BITRATES.contains(&kbps) => Mp3Rate::Constant(kbps),
        (Some(_), None) => {
            let all = MP3_BITRATES.map(|k| k.to_string()).join(", ");
            return Err(bad(id, format!("`mp3_bitrate` must be one of {all}")));
        }
        (None, Some(q)) => match u8::try_from(q).ok().filter(|q| *q <= WORST_MP3_QUALITY) {
            Some(q) => Mp3Rate::Variable(q),
            None => return Err(bad(id, format!("`mp3_quality` must be between 0 (the best) and {WORST_MP3_QUALITY}"))),
        },
        (None, None) => defaults.rate,
    };
    let joint_stereo = flag("mp3_joint_stereo", defaults.joint_stereo)?;
    let mut tags = tags(id, given("tags"))?;
    if tags.tempo <= 0.0 {
        let s = e.session();
        tags.tempo = s.tempo.tempo_at_tick(s.tempo.samples_to_ticks(start, s.sample_rate).max(0));
    }
    tags.encoder = concat!("SoundCraft ", env!("CARGO_PKG_VERSION")).into();
    Ok(Some(Mp3Request { options: Mp3Options { rate, joint_stereo, tags }, beside }))
}

fn tags(id: &str, given: Option<&Value>) -> Result<Mp3Tags> {
    let mut tags = Mp3Tags::default();
    let Some(given) = given else { return Ok(tags) };
    let given = given.as_object().ok_or_else(|| bad(id, "`tags` must be an object"))?;
    for (key, value) in given.iter().filter(|(_, v)| !v.is_null()) {
        let field = match key.as_str() {
            "title" => &mut tags.title,
            "artist" => &mut tags.artist,
            "album" => &mut tags.album,
            "genre" => &mut tags.genre,
            "comment" => &mut tags.comment,
            "year" => {
                let year = value.as_u64().map(|y| y.to_string()).or_else(|| value.as_str().map(|y| y.trim().to_owned()));
                let year = year.filter(|y| y.is_empty() || y.len() == 4 && y.bytes().all(|b| b.is_ascii_digit()));
                tags.year = year.ok_or_else(|| bad(id, "`tags.year` must have four digits"))?;
                continue;
            }
            "tempo" => {
                let tempo = value.as_f64().filter(|t| (1.0..=1000.0).contains(t));
                tags.tempo = tempo.ok_or_else(|| bad(id, "`tags.tempo` must be between 1 and 1000 BPM"))?;
                continue;
            }
            other => return Err(bad(id, format!("unknown tag `{other}` (title, artist, album, year, genre, comment, tempo)"))),
        };
        *field = value.as_str().ok_or_else(|| bad(id, format!("`tags.{key}` must be a string")))?.to_owned();
    }
    Ok(tags)
}

/// The delivery rate of a bounce that writes only an MP3: the one asked for, which an MP3 has to
/// be able to have, or the nearest to the session's.
pub(super) fn sample_rate(e: &Engine, id: &str, asked: Option<soundcraft_time::SampleRate>) -> Result<soundcraft_time::SampleRate> {
    let Some(asked) = asked else { return Ok(crate::io::mp3_sample_rate(e.session().sample_rate)) };
    if crate::io::mp3_sample_rate(asked) == asked {
        Ok(asked)
    } else {
        Err(bad(id, format!("an MP3 cannot have a sample rate of {} Hz: use 32000, 44100 or 48000", asked.hz())))
    }
}
