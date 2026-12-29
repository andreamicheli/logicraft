//! ID3v2.3 tags, the version every player reads.

/// What to write about a song. Empty fields are left out.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tags {
    pub title: String,
    pub artist: String,
    pub album: String,
    /// The year, as four digits.
    pub year: String,
    pub genre: String,
    pub comment: String,
    /// Beats per minute; the tag holds whole ones. 0 or less leaves it out.
    pub tempo: f64,
    /// The program that encoded the file.
    pub encoder: String,
}

/// The most characters of a field that are written.
const MAX_CHARS: usize = 4000;

/// `text` with the byte that says its encoding: Latin-1 where that is enough, else UTF-16.
fn encoded(text: &str) -> (u8, Vec<u8>) {
    if text.chars().all(|c| u32::from(c) < 256) {
        (0, text.chars().map(|c| c as u8).collect())
    } else {
        // Big-endian, so that the byte order mark cannot look like the start of an MP3 frame.
        (1, [0xFE, 0xFF].into_iter().chain(text.encode_utf16().flat_map(u16::to_be_bytes)).collect())
    }
}

fn clean(text: &str) -> String {
    let text: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).take(MAX_CHARS).collect();
    text.trim().to_owned()
}

fn frame(out: &mut Vec<u8>, id: &[u8; 4], body: &[u8]) {
    out.extend(id);
    out.extend(u32::try_from(body.len()).unwrap_or(0).to_be_bytes());
    out.extend([0, 0]);
    out.extend(body);
}

impl Tags {
    /// The tag, to go before the first MP3 frame; nothing when every field is empty.
    pub fn to_id3(&self) -> Vec<u8> {
        let year: String = self.year.trim().to_owned();
        let year = if year.len() == 4 && year.bytes().all(|b| b.is_ascii_digit()) { year } else { String::new() };
        let tempo = if self.tempo.is_finite() && self.tempo >= 0.5 && self.tempo < 100_000.0 { format!("{:.0}", self.tempo) } else { String::new() };
        let mut frames = Vec::new();
        for (id, text) in [
            (b"TIT2", self.title.as_str()),
            (b"TPE1", &self.artist),
            (b"TALB", &self.album),
            (b"TYER", &year),
            (b"TCON", &self.genre),
            (b"TBPM", &tempo),
            (b"TSSE", &self.encoder),
        ] {
            let text = clean(text);
            if !text.is_empty() {
                let (encoding, bytes) = encoded(&text);
                frame(&mut frames, id, &[&[encoding], bytes.as_slice()].concat());
            }
        }
        let comment = clean(&self.comment);
        if !comment.is_empty() {
            // The language, an empty description with its end, then the text.
            let (encoding, bytes) = encoded(&comment);
            let empty: &[u8] = if encoding == 0 { &[0] } else { &[0xFE, 0xFF, 0, 0] };
            frame(&mut frames, b"COMM", &[&[encoding], b"eng".as_slice(), empty, &bytes].concat());
        }
        if frames.is_empty() {
            return frames;
        }
        let n = frames.len() as u32;
        let mut out = b"ID3\x03\0\0".to_vec();
        // The size has seven bits in each byte.
        out.extend([n >> 21, n >> 14, n >> 7, n].map(|v| (v & 0x7F) as u8));
        out.extend(frames);
        out
    }
}
