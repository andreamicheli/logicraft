//! What a library file is: tempo, beats, key and tags, read from the file's own metadata chunks
//! first, then from its name and folders, then (tempo only) from a loop's length. What none of
//! these say stays unknown.

use serde::{Deserialize, Serialize};
use std::io::{Read, Seek, SeekFrom};

/// Where a value came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// The file's own metadata.
    Metadata,
    /// The file's name.
    Name,
    /// The name of a folder above the file.
    Folder,
    /// The length of a loop, read as a whole number of bars.
    Length,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Major,
    Minor,
}

/// A key: its root as a pitch class (C = 0), and its mode when known.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Key {
    pub root: u8,
    pub mode: Option<Mode>,
}

pub const NOTE_NAMES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];

impl Key {
    pub fn new(root: i32, mode: Option<Mode>) -> Key {
        Key { root: root.rem_euclid(12) as u8, mode }
    }

    pub fn root_name(self) -> &'static str {
        NOTE_NAMES.get(usize::from(self.root % 12)).copied().unwrap_or("C")
    }

    /// The key in text such as `C minor`, `F#m`, `Bb` or `Am`.
    pub fn parse(text: &str) -> Option<Key> {
        let tokens = tokens(text);
        key_in(&tokens).or_else(|| match tokens.as_slice() {
            // A query may name a bare root (`C`), which a file name may not.
            [one] => split_root(one).filter(|(_, _, rest)| rest.is_empty()).map(|(root, ..)| Key::new(root, None)),
            _ => None,
        })
    }

    /// Whether `other` mixes with this key: the same key, its relative, or a key a fifth up or down
    /// in either of those modes. A key of unknown mode matches only its own root.
    pub fn compatible(self, other: Key) -> bool {
        let (Some(a), Some(b)) = (self.mode, other.mode) else { return self.root == other.root };
        // Each key's place on the circle of fifths, counted by its major key.
        let fifths = |root: u8, mode: Mode| {
            let major = if mode == Mode::Minor { i32::from(root) + 3 } else { i32::from(root) };
            (major * 7).rem_euclid(12)
        };
        let step = (fifths(self.root, a) - fifths(other.root, b)).rem_euclid(12);
        step == 0 || step == 1 || step == 11
    }

    /// Whether a search for this key finds a file in `other`.
    pub fn matches(self, other: Key) -> bool {
        self.root == other.root && (self.mode.is_none() || other.mode.is_none() || self.mode == other.mode)
    }

    /// The semitones, -5..=6, that move material in this key into `session`'s key. A minor file in a
    /// major session goes to the relative minor, and a major file in a minor session to the
    /// relative major, so that the notes of the two agree.
    pub fn semitones_to(self, session: Key) -> i32 {
        let target = match (self.mode, session.mode) {
            (Some(Mode::Minor), Some(Mode::Major)) => i32::from(session.root) + 9,
            (Some(Mode::Major), Some(Mode::Minor)) => i32::from(session.root) + 3,
            _ => i32::from(session.root),
        };
        let up = (target - i32::from(self.root)).rem_euclid(12);
        if up > 6 { up - 12 } else { up }
    }
}

/// The words of a name, keeping `#`, `♯`, `♭` and a decimal point between digits.
pub fn tokens(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut word = String::new();
    for (i, &c) in chars.iter().enumerate() {
        let digit_at = |j: Option<usize>| j.and_then(|j| chars.get(j)).is_some_and(char::is_ascii_digit);
        let decimal = c == '.' && digit_at(i.checked_sub(1)) && digit_at(Some(i + 1));
        if c.is_alphanumeric() || matches!(c, '#' | '♯' | '♭') || decimal {
            word.push(c);
        } else if !word.is_empty() {
            out.push(std::mem::take(&mut word));
        }
    }
    if !word.is_empty() {
        out.push(word);
    }
    out
}

/// A token that starts with a note name: its pitch class, whether it has an accidental, and what
/// follows. Only an upper case letter, or one followed by more, counts.
fn split_root(token: &str) -> Option<(i32, bool, &str)> {
    let mut chars = token.chars();
    let letter = chars.next()?;
    let root = match letter.to_ascii_uppercase() {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return None,
    };
    let rest = chars.as_str();
    let mut after = rest.chars();
    match after.next() {
        Some('#' | '♯') => Some((root + 1, true, after.as_str())),
        Some('b' | '♭') => Some((root - 1, true, after.as_str())),
        _ => Some((root, false, rest)),
    }
}

fn mode_word(word: &str) -> Option<Mode> {
    match word.to_ascii_lowercase().as_str() {
        "min" | "minor" => Some(Mode::Minor),
        "maj" | "major" => Some(Mode::Major),
        _ => None,
    }
}

fn key_in(tokens: &[String]) -> Option<Key> {
    for (i, token) in tokens.iter().enumerate() {
        let Some((root, accidental, rest)) = split_root(token) else { continue };
        let upper = token.starts_with(char::is_uppercase);
        // `Cm`, `F#min`, `cmin`; a lone `m` needs the upper case root, as `am` or `bm` are words.
        if let Some(mode) = mode_word(rest).or((rest == "m" && upper).then_some(Mode::Minor)) {
            return Some(Key::new(root, Some(mode)));
        }
        if !rest.is_empty() || !upper {
            continue;
        }
        if let Some(mode) = tokens.get(i + 1).and_then(|w| mode_word(w)) {
            return Some(Key::new(root, Some(mode)));
        }
        let announced = i.checked_sub(1).and_then(|j| tokens.get(j)).is_some_and(|w| w.eq_ignore_ascii_case("key"));
        if accidental || announced {
            return Some(Key::new(root, None));
        }
    }
    None
}

const NAME_BPM: std::ops::RangeInclusive<f64> = 40.0..=300.0;

/// A tempo a name states with `bpm`: `120bpm`, `bpm 120`, `92.5_BPM`.
fn bpm_in(tokens: &[String]) -> Option<f64> {
    let number = |s: &str| s.parse::<f64>().ok().filter(|v| NAME_BPM.contains(v));
    let lower: Vec<String> = tokens.iter().map(|t| t.to_ascii_lowercase()).collect();
    for (i, t) in lower.iter().enumerate() {
        if let Some(v) = t.strip_suffix("bpm").and_then(number).or_else(|| t.strip_prefix("bpm").and_then(number)) {
            return Some(v);
        }
        if t == "bpm" {
            let beside = i.checked_sub(1).and_then(|j| lower.get(j)).and_then(|s| number(s));
            if let Some(v) = beside.or_else(|| lower.get(i + 1).and_then(|s| number(s))) {
                return Some(v);
            }
        }
    }
    None
}

/// What the file's metadata says.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Metadata {
    pub tempo: Option<f64>,
    pub beats: Option<f64>,
    pub key: Option<Key>,
    pub one_shot: bool,
    /// The frames of a sustain loop marked in the file.
    pub loop_frames: Option<u64>,
}

/// Most chunks looked at in one file, and most bytes read of one.
const MAX_CHUNKS: usize = 512;
const MAX_CHUNK_BYTES: u64 = 64 * 1024;

fn tempo_ok(v: f64) -> Option<f64> {
    (v.is_finite() && (20.0..=999.0).contains(&v)).then_some(v)
}

fn be16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(b.get(at..at + 2)?.try_into().ok()?))
}
fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}
fn le16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}
fn le32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn body(r: &mut impl Read, size: u64) -> Option<Vec<u8>> {
    let mut b = Vec::new();
    r.take(size.min(MAX_CHUNK_BYTES)).read_to_end(&mut b).ok()?;
    Some(b)
}

/// Reads the metadata chunks of a WAV, AIFF or CAF file. Any other file, or a damaged one, gives
/// what was read up to the damage.
pub fn read_metadata(r: &mut (impl Read + Seek)) -> Metadata {
    let mut m = Metadata::default();
    let mut head = [0u8; 12];
    if r.read_exact(&mut head[..8]).is_err() {
        return m;
    }
    if head.starts_with(b"caff") {
        read_caf(r, &mut m);
    } else if r.read_exact(&mut head[8..]).is_ok() {
        match (&head[..4], &head[8..]) {
            (b"RIFF" | b"RF64", b"WAVE") => read_riff(r, &mut m),
            (b"FORM", b"AIFF" | b"AIFC") => read_aiff(r, &mut m),
            _ => {}
        }
    }
    m
}

/// Each chunk of a RIFF or IFF file whose id `wanted` names.
fn chunks(r: &mut (impl Read + Seek), little: bool, wanted: &[&[u8; 4]], mut each: impl FnMut(&[u8], &[u8])) {
    for _ in 0..MAX_CHUNKS {
        let mut head = [0u8; 8];
        if r.read_exact(&mut head).is_err() {
            return;
        }
        let (id, size) = head.split_at(4);
        let Some(size) = (if little { le32(size, 0) } else { be32(size, 0) }) else { return };
        // RF64 keeps the size of a long chunk elsewhere.
        if size == u32::MAX {
            return;
        }
        let Ok(start) = r.stream_position() else { return };
        if wanted.iter().any(|w| w.as_slice() == id) {
            let Some(b) = body(r, u64::from(size)) else { return };
            each(id, &b);
        }
        let next = start.saturating_add(u64::from(size) + u64::from(size & 1));
        if r.seek(SeekFrom::Start(next)).is_err() {
            return;
        }
    }
}

fn read_riff(r: &mut (impl Read + Seek), m: &mut Metadata) {
    // The `acid` chunk: flags, root note, two unused fields, beats, meter, tempo.
    chunks(r, true, &[b"acid"], |_, b| {
        let (Some(flags), Some(root), Some(beats), Some(tempo)) = (le32(b, 0), le16(b, 4), le32(b, 12), le32(b, 20)) else { return };
        m.one_shot = flags & 0x01 != 0;
        if flags & 0x02 != 0 && root < 128 {
            m.key = Some(Key::new(i32::from(root), None));
        }
        if !m.one_shot {
            m.tempo = tempo_ok(f64::from(f32::from_bits(tempo)));
            m.beats = (beats > 0 && beats <= 100_000).then_some(f64::from(beats));
        }
    });
}

/// An instrument chunk's base note. 60 is what writers put when they have none to give.
fn base_note(note: u8, m: &mut Metadata) {
    if m.key.is_none() && note != 60 && note < 128 {
        m.key = Some(Key::new(i32::from(note), None));
    }
}

fn read_aiff(r: &mut (impl Read + Seek), m: &mut Metadata) {
    let mut markers = std::collections::HashMap::new();
    let mut sustain = None;
    chunks(r, false, &[b"INST", b"MARK", b"basc"], |id, b| match id {
        b"INST" => {
            if let Some(&note) = b.first() {
                base_note(note, m);
            }
            // The sustain loop: play mode, then the ids of its two markers.
            if let (Some(mode), Some(begin), Some(end)) = (be16(b, 8), be16(b, 10), be16(b, 12))
                && mode != 0
            {
                sustain = Some((begin, end));
            }
        }
        b"MARK" => {
            let mut at = 2;
            for _ in 0..be16(b, 0).unwrap_or(0) {
                let (Some(id), Some(pos), Some(&len)) = (be16(b, at), be32(b, at + 2), b.get(at + 6)) else { break };
                markers.insert(id, pos);
                // A pascal string, padded to an even length.
                at += 6 + (usize::from(len) + 2) / 2 * 2;
            }
        }
        _ => {
            // The loop description: version, beats, root note, scale, meter.
            let (Some(beats), Some(root), Some(scale)) = (be32(b, 4), be16(b, 8), be16(b, 10)) else { return };
            m.beats = (beats > 0 && beats <= 100_000).then_some(f64::from(beats));
            if root > 0 && root < 128 {
                let mode = match scale {
                    1 => Some(Mode::Minor),
                    2 => Some(Mode::Major),
                    _ => None,
                };
                m.key = Some(Key::new(i32::from(root), mode));
            }
        }
    });
    if let Some((begin, end)) = sustain
        && let (Some(a), Some(b)) = (markers.get(&begin), markers.get(&end))
        && b > a
    {
        m.loop_frames = Some(u64::from(b - a));
    }
}

fn read_caf(r: &mut (impl Read + Seek), m: &mut Metadata) {
    for _ in 0..MAX_CHUNKS {
        let mut head = [0u8; 12];
        if r.read_exact(&mut head).is_err() {
            return;
        }
        let (id, size) = head.split_at(4);
        let Ok(size) = <[u8; 8]>::try_from(size).map(i64::from_be_bytes) else { return };
        // A data chunk of unknown size (-1) runs to the end of the file.
        let Ok(size) = u64::try_from(size) else { return };
        let Ok(start) = r.stream_position() else { return };
        match id {
            b"info" => {
                let Some(b) = body(r, size) else { return };
                caf_info(&b, m);
            }
            b"inst" => {
                let Some(b) = body(r, size) else { return };
                let note = be32(&b, 0).map(f32::from_bits).unwrap_or(60.0);
                if (0.0..128.0).contains(&note) {
                    base_note(note.round() as u8, m);
                }
            }
            _ => {}
        }
        if r.seek(SeekFrom::Start(start.saturating_add(size))).is_err() {
            return;
        }
    }
}

/// The information strings: a count, then pairs of zero-ended key and value.
fn caf_info(b: &[u8], m: &mut Metadata) {
    let mut words = b.get(4..).unwrap_or_default().split(|&c| c == 0).map(String::from_utf8_lossy);
    for _ in 0..be32(b, 0).unwrap_or(0).min(256) {
        let (Some(k), Some(v)) = (words.next(), words.next()) else { return };
        match k.as_ref() {
            "tempo" => m.tempo = v.trim().parse().ok().and_then(tempo_ok),
            "key signature" => {
                // Written as `C`, `Am`, `F#`: a root alone is major.
                let key = Key::parse(&v).map(|key| Key { mode: key.mode.or(Some(Mode::Major)), ..key });
                m.key = key.or(m.key);
            }
            _ => {}
        }
    }
}

/// Words that name a tag, each given once per tag. A word also matches with an `s` added.
const INSTRUMENTS: &[(&str, &[&str])] = &[
    ("kick", &["kick", "kik", "bassdrum"]),
    ("snare", &["snare", "snr", "rimshot"]),
    ("hat", &["hat", "hihat", "hh"]),
    ("clap", &["clap", "snap"]),
    ("tom", &["tom"]),
    ("cymbal", &["cymbal", "crash", "ride"]),
    ("percussion", &["perc", "percussion", "shaker", "tambourine", "conga", "bongo", "cowbell", "clave"]),
    ("drums", &["drum", "drumloop", "beat", "break", "breakbeat", "kit", "groove", "topline"]),
    ("bass", &["bass", "sub", "808", "bassline"]),
    ("guitar", &["guitar", "gtr"]),
    ("keys", &["piano", "keys", "keyboard", "rhodes", "organ", "epiano", "clav"]),
    ("synth", &["synth", "lead", "pad", "arp", "pluck", "stab", "chord"]),
    ("strings", &["string", "violin", "viola", "cello", "orchestra"]),
    ("brass", &["brass", "trumpet", "trombone", "horn"]),
    ("woodwind", &["woodwind", "flute", "sax", "saxophone", "clarinet", "oboe"]),
    ("mallet", &["mallet", "marimba", "vibraphone", "bell", "glockenspiel", "kalimba"]),
    ("vocal", &["vocal", "vox", "voice", "choir", "chant", "acapella"]),
    ("fx", &["fx", "sfx", "riser", "impact", "sweep", "transition", "downlifter", "uplifter", "foley"]),
];
const GENRES: &[(&str, &[&str])] = &[
    ("house", &["house"]),
    ("techno", &["techno"]),
    ("trance", &["trance"]),
    ("drum and bass", &["dnb", "drumnbass", "drumandbass", "jungle"]),
    ("dubstep", &["dubstep"]),
    ("trap", &["trap"]),
    ("hip hop", &["hiphop", "boombap"]),
    ("lo-fi", &["lofi"]),
    ("ambient", &["ambient"]),
    ("rock", &["rock"]),
    ("metal", &["metal"]),
    ("pop", &["pop"]),
    ("jazz", &["jazz"]),
    ("blues", &["blues"]),
    ("funk", &["funk", "funky"]),
    ("soul", &["soul", "rnb"]),
    ("disco", &["disco"]),
    ("reggae", &["reggae", "dub", "dancehall"]),
    ("latin", &["latin", "salsa", "bossa", "reggaeton"]),
    ("country", &["country"]),
    ("cinematic", &["cinematic", "film", "score"]),
];
const MOODS: &[(&str, &[&str])] = &[
    ("dark", &["dark", "evil", "ominous"]),
    ("bright", &["bright"]),
    ("happy", &["happy", "joyful"]),
    ("sad", &["sad", "melancholy", "melancholic"]),
    ("chill", &["chill", "chilled", "relaxed", "calm"]),
    ("aggressive", &["aggressive", "hard", "angry", "distorted"]),
    ("dreamy", &["dreamy", "dream", "ethereal"]),
    ("epic", &["epic", "heroic"]),
    ("mellow", &["mellow", "soft", "smooth"]),
    ("uplifting", &["uplifting", "euphoric"]),
    ("tense", &["tense", "suspense"]),
    ("warm", &["warm"]),
];
/// Words written apart that the table knows joined.
const PAIRS: &[[&str; 2]] = &[["hip", "hop"], ["hi", "hat"], ["lo", "fi"], ["bass", "drum"], ["boom", "bap"], ["e", "piano"]];

/// The lower case words of a name for the tag table: also split where lower case turns to upper
/// (`DeepKick`) and between letters and digits (`kick01`).
fn tag_words(name: &str) -> Vec<String> {
    let mut spaced = String::with_capacity(name.len() * 2);
    let mut last: Option<char> = None;
    for c in name.chars() {
        let boundary = last.is_some_and(|l| {
            (l.is_lowercase() && c.is_uppercase()) || (l.is_alphabetic() && c.is_ascii_digit()) || (l.is_ascii_digit() && c.is_alphabetic())
        });
        if boundary {
            spaced.push(' ');
        }
        spaced.push(c);
        last = Some(c);
    }
    let mut words: Vec<String> = tokens(&spaced).iter().map(|w| w.to_lowercase()).collect();
    let joined: Vec<String> = words
        .windows(2)
        .filter_map(|w| match w {
            [a, b] => PAIRS.iter().any(|p| p[0] == a && p[1] == b).then(|| format!("{a}{b}")),
            _ => None,
        })
        .collect();
    words.extend(joined);
    words
}

fn tags(table: &[(&str, &[&str])], words: &[String]) -> Vec<String> {
    table
        .iter()
        .filter(|(_, keys)| words.iter().any(|w| keys.iter().any(|k| w == k || w.strip_suffix('s') == Some(k))))
        .map(|(tag, _)| (*tag).to_string())
        .collect()
}

/// What a file's names and metadata add up to.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Analysis {
    pub tempo: Option<(f64, Source)>,
    pub beats: Option<f64>,
    pub key: Option<(Key, Source)>,
    pub one_shot: bool,
    pub instrument: Vec<String>,
    pub genre: Vec<String>,
    pub mood: Vec<String>,
}

/// The tempo of a loop of `seconds`, when exactly one whole number of 4/4 bars gives it a whole
/// tempo from 70 to 180. Two readings, or none, is unknown.
pub fn tempo_from_length(seconds: f64) -> Option<f64> {
    if !(seconds.is_finite() && seconds >= 1.3) {
        return None;
    }
    let mut found = [1u32, 2, 4, 8, 16, 32].iter().filter_map(|bars| {
        let bpm = f64::from(bars * 4) * 60.0 / seconds;
        ((69.95..=180.05).contains(&bpm) && (bpm - bpm.round()).abs() < 0.05).then_some(bpm.round())
    });
    let first = found.next()?;
    found.next().is_none().then_some(first)
}

/// Puts the sources in order. `name` is the file's name without its ending, `folders` the folders
/// above it, nearest first. `length` is the seconds of audio; pass `None` for MIDI, whose tempo is
/// never guessed from its length.
pub fn analyze(name: &str, folders: &[String], meta: &Metadata, length: Option<f64>) -> Analysis {
    let names: Vec<(&str, Source)> = std::iter::once((name, Source::Name)).chain(folders.iter().map(|f| (f.as_str(), Source::Folder))).collect();
    let mut out = Analysis { one_shot: meta.one_shot, beats: meta.beats, ..Analysis::default() };
    let mut words = Vec::new();
    for (text, _) in &names {
        words.extend(tag_words(text));
    }
    out.instrument = tags(INSTRUMENTS, &words);
    out.genre = tags(GENRES, &words);
    out.mood = tags(MOODS, &words);
    let shot = words.iter().any(|w| matches!(w.as_str(), "oneshot" | "oneshots" | "hit" | "hits"))
        || names.iter().any(|(t, _)| tokens(&t.to_lowercase()).windows(2).any(|w| matches!(w, [a, b] if a == "one" && b.starts_with("shot"))));
    out.one_shot |= shot;

    out.key = meta.key.map(|k| (k, Source::Metadata));
    // A name may add the mode a metadata root note lacks.
    let named = names.iter().find_map(|(t, source)| key_in(&tokens(t)).map(|k| (k, *source)));
    out.key = match (out.key, named) {
        (Some((meta, source)), Some((named, _))) if meta.mode.is_none() && meta.root == named.root => Some((named, source)),
        (meta, named) => meta.or(named),
    };

    // Beats and length together give the tempo the metadata left out.
    let from_beats = meta.beats.zip(length).and_then(|(b, s)| tempo_ok(b * 60.0 / s));
    out.tempo = meta.tempo.or(from_beats).map(|t| (t, Source::Metadata));
    out.tempo = out.tempo.or_else(|| names.iter().find_map(|(t, source)| bpm_in(&tokens(t)).map(|v| (v, *source))));
    if out.tempo.is_none() && !out.one_shot {
        out.tempo = length.and_then(tempo_from_length).map(|t| (t, Source::Length));
    }
    if out.beats.is_none()
        && !out.one_shot
        && let (Some((tempo, _)), Some(seconds)) = (out.tempo, length)
    {
        let beats = seconds * tempo / 60.0;
        out.beats = (beats.round() >= 1.0 && (beats - beats.round()).abs() < 0.05).then_some(beats.round());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn chunk(id: &[u8; 4], body: &[u8], little: bool) -> Vec<u8> {
        let len = body.len() as u32;
        let mut c = id.to_vec();
        c.extend(if little { len.to_le_bytes() } else { len.to_be_bytes() });
        c.extend(body);
        if body.len() % 2 == 1 {
            c.push(0);
        }
        c
    }

    fn form(magic: &[u8; 4], kind: &[u8; 4], chunks: &[Vec<u8>]) -> Vec<u8> {
        let mut out = magic.to_vec();
        out.extend([0; 4]);
        out.extend(kind);
        chunks.iter().for_each(|c| out.extend(c));
        out
    }

    fn acid(flags: u32, root: u16, beats: u32, tempo: f32) -> Vec<u8> {
        let mut b = flags.to_le_bytes().to_vec();
        b.extend(root.to_le_bytes());
        b.extend([0; 6]);
        b.extend(beats.to_le_bytes());
        b.extend([4, 0, 4, 0]);
        b.extend(tempo.to_le_bytes());
        b
    }

    fn read(bytes: Vec<u8>) -> Metadata {
        read_metadata(&mut Cursor::new(bytes))
    }

    #[test]
    fn a_wav_acid_chunk_gives_tempo_beats_and_root() {
        let data = chunk(b"data", &[0; 3], true);
        let loop_ = read(form(b"RIFF", b"WAVE", &[data.clone(), chunk(b"acid", &acid(0x02, 62, 8, 96.0), true)]));
        assert_eq!((loop_.tempo, loop_.beats, loop_.key), (Some(96.0), Some(8.0), Some(Key::new(2, None))));
        let shot = read(form(b"RIFF", b"WAVE", &[chunk(b"acid", &acid(0x01, 62, 8, 96.0), true)]));
        assert_eq!((shot.tempo, shot.key, shot.one_shot), (None, None, true), "a one shot has no tempo, and no root unless flagged");
    }

    #[test]
    fn aiff_loop_chunks_give_key_beats_and_the_marked_loop() {
        let mut basc = [1u32.to_be_bytes(), 16u32.to_be_bytes()].concat();
        basc.extend([0, 57, 0, 1, 0, 4, 0, 4]);
        let mut inst = vec![60, 0, 0, 127, 1, 127, 0, 0, 0, 1, 0, 1, 0, 2];
        inst.extend([0; 6]);
        let mut mark = vec![0, 2, 0, 1];
        mark.extend(100u32.to_be_bytes());
        mark.extend([3, b'b', b'e', b'g', 0, 2]);
        mark.extend(48_100u32.to_be_bytes());
        mark.extend([0, 0]);
        let chunks = [chunk(b"basc", &basc, false), chunk(b"INST", &inst, false), chunk(b"MARK", &mark, false)];
        let m = read(form(b"FORM", b"AIFF", &chunks));
        assert_eq!((m.beats, m.key), (Some(16.0), Some(Key::new(9, Some(Mode::Minor)))));
        assert_eq!(m.loop_frames, Some(48_000));
    }

    #[test]
    fn caf_information_strings_give_tempo_and_key() {
        let mut info = 2u32.to_be_bytes().to_vec();
        info.extend(b"tempo\x00128\x00key signature\x00F#m\x00");
        let mut file = b"caff\0\x01\0\0info".to_vec();
        file.extend((info.len() as i64).to_be_bytes());
        file.extend(info);
        let m = read(file);
        assert_eq!((m.tempo, m.key), (Some(128.0), Some(Key::new(6, Some(Mode::Minor)))));
    }

    #[test]
    fn damaged_files_are_read_as_far_as_they_go() {
        for bytes in [vec![], b"RIFF".to_vec(), form(b"RIFF", b"WAVE", &[b"acid\xff\xff\xff\x7f".to_vec()]), b"caffxxxxinfo".to_vec()] {
            assert_eq!(read(bytes), Metadata::default());
        }
    }

    #[test]
    fn keys_in_names() {
        let key = |s: &str| key_in(&tokens(s)).map(|k| (k.root_name(), k.mode));
        for (name, root, mode) in [
            ("Bass_Cmin_01", "C", Some(Mode::Minor)),
            ("pad F#m 90", "F#", Some(Mode::Minor)),
            ("Keys A minor", "A", Some(Mode::Minor)),
            ("lead-Bbmaj", "A#", Some(Mode::Major)),
            ("arp C# warm", "C#", None),
            ("Key G", "G", None),
        ] {
            assert_eq!(key(name), Some((root, mode)), "{name}");
        }
        for name in ["Drum Loop A", "am i", "Bass 01", "Cmaj7 stab", "Dim lights", "FX B"] {
            assert_eq!(key(name), None, "{name}");
        }
    }

    #[test]
    fn a_tempo_by_length_must_be_the_only_reading() {
        assert_eq!(tempo_from_length(2.0), Some(120.0));
        assert_eq!(tempo_from_length(4.0), Some(120.0));
        assert_eq!(tempo_from_length(3.2), None, "75 or 150");
        assert_eq!(tempo_from_length(2.37), None, "no whole tempo");
        assert_eq!(tempo_from_length(0.5), None);
    }

    #[test]
    fn metadata_then_name_then_folder_then_length() {
        let folders = ["90bpm".to_string(), "Deep House".to_string()];
        let meta = Metadata { tempo: Some(100.0), ..Metadata::default() };
        let tempo = |name: &str, folders: &[String], meta: &Metadata| analyze(name, folders, meta, Some(2.0)).tempo;
        assert_eq!(tempo("x 95bpm", &folders, &meta), Some((100.0, Source::Metadata)));
        assert_eq!(tempo("x 95bpm", &folders, &Metadata::default()), Some((95.0, Source::Name)));
        assert_eq!(tempo("x", &folders, &Metadata::default()), Some((90.0, Source::Folder)));
        assert_eq!(tempo("x", &[], &Metadata::default()), Some((120.0, Source::Length)));
        assert_eq!(tempo("Snare one shot", &[], &Metadata::default()), None);
        let a = analyze("DarkKick01", &folders, &Metadata::default(), None);
        assert_eq!((a.instrument, a.genre, a.mood), (vec!["kick".to_string()], vec!["house".to_string()], vec!["dark".to_string()]));
        assert_eq!((a.key, analyze("x", &[], &Metadata::default(), None).tempo), (None, None), "unknown stays unknown");
    }

    #[test]
    fn compatible_keys_and_transposition() {
        let k = |s: &str| Key::parse(s).unwrap();
        for other in ["C major", "A minor", "G major", "F major", "E minor", "D minor"] {
            assert!(k("C major").compatible(k(other)), "{other}");
        }
        assert!(!k("C major").compatible(k("D major")));
        assert_eq!(k("A minor").semitones_to(k("C major")), 0);
        assert_eq!(k("C major").semitones_to(k("D major")), 2);
        assert_eq!(k("C minor").semitones_to(k("A minor")), -3);
    }
}
