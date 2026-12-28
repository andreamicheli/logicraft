//! Chord symbols, the chord track kept in the session's extension data, and how notes follow it.
//! Parsing and lookup allocate nothing: playback reads the track on the audio thread.

use crate::Extensions;

/// Where the session keeps the chord track: an array of [`ChordEvent`] objects in time order.
pub const CHORDS_KEY: &str = "chord_track.chords";

/// Semitones of the natural notes C D E F G A B.
const NATURAL: [u8; 7] = [0, 2, 4, 5, 7, 9, 11];
const LETTERS: [char; 7] = ['C', 'D', 'E', 'F', 'G', 'A', 'B'];

/// A chord on the track. Times are in ticks, so it keeps its bar when the tempo changes.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ChordEvent {
    pub id: u64,
    pub at: i64,
    pub len: i64,
    pub symbol: String,
}

/// A spelled note: its letter (C = 0 to B = 6) and pitch class (C = 0).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spelled {
    pub letter: u8,
    pub pc: u8,
}

impl Spelled {
    /// The note `steps` letters and `semitones` above this one.
    pub fn up(self, steps: u8, semitones: u8) -> Spelled {
        Spelled { letter: (self.letter + steps) % 7, pc: (self.pc + semitones) % 12 }
    }

    /// Reads a note name at the start of `text`, with what follows it.
    pub fn read(text: &str) -> Option<(Spelled, &str)> {
        let mut chars = text.chars();
        let first = chars.next()?.to_ascii_uppercase();
        let letter = LETTERS.iter().position(|c| *c == first)?;
        let natural = NATURAL.get(letter).copied()?;
        let rest = chars.as_str();
        let (shift, rest) = match () {
            () if rest.starts_with('#') => (1, &rest[1..]),
            () if rest.starts_with('♯') => (1, &rest['♯'.len_utf8()..]),
            () if rest.starts_with('b') => (11, &rest[1..]),
            () if rest.starts_with('♭') => (11, &rest['♭'.len_utf8()..]),
            () => (0, rest),
        };
        Some((Spelled { letter: letter as u8, pc: (natural + shift) % 12 }, rest))
    }

    pub fn name(self) -> String {
        let letter = LETTERS.get(usize::from(self.letter)).copied().unwrap_or('C');
        let natural = NATURAL.get(usize::from(self.letter)).copied().unwrap_or(0);
        let mark = match (self.pc + 12 - natural) % 12 {
            1 => "#",
            2 => "##",
            11 => "b",
            10 => "bb",
            _ => "",
        };
        format!("{letter}{mark}")
    }
}

/// A chord: its root, the intervals above the root (bit n: n semitones) and the bass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chord {
    pub root: Spelled,
    pub intervals: u16,
    pub bass: Spelled,
}

const fn bit(semitones: u8) -> u16 {
    1 << semitones
}

impl Chord {
    /// Reads a symbol such as `C`, `F#m7/E`, `Bbmaj9`, `Gsus4`, `Am7b5` or `D7#9`.
    pub fn parse(symbol: &str) -> Option<Chord> {
        let (root, mut rest) = Spelled::read(symbol.trim())?;
        let mut bass = root;
        if let Some((head, tail)) = rest.rsplit_once('/')
            && let Some((note, after)) = Spelled::read(tail)
            && after.is_empty()
        {
            (bass, rest) = (note, head);
        }
        let (mut third, mut fifth, mut seventh) = (Some(4u8), Some(7u8), None::<u8>);
        let mut extra = 0u16;
        // Minor first, so that the `m` of `maj` is not taken for it.
        if !rest.starts_with("maj") {
            for minor in ["min", "mi", "m", "-"] {
                if let Some(after) = rest.strip_prefix(minor) {
                    (third, rest) = (Some(3), after);
                    break;
                }
            }
        }
        let mut major_seventh = false;
        while !rest.is_empty() {
            let mut take = |word: &str| rest.strip_prefix(word).map(|after| rest = after).is_some();
            if take("(") || take(")") || take(" ") || take(",") {
                continue;
            } else if take("maj") || take("M") || take("Δ") {
                major_seventh = true;
                if rest.is_empty() && symbol.contains('Δ') {
                    seventh = Some(11);
                }
            } else if take("dim") || take("o") || take("°") {
                (third, fifth) = (Some(3), Some(6));
                if take("7") {
                    seventh = Some(9);
                }
            } else if take("ø") {
                let _ = take("7");
                (third, fifth, seventh) = (Some(3), Some(6), Some(10));
            } else if take("aug") || take("+") {
                fifth = Some(8);
            } else if take("sus2") {
                (third, extra) = (None, extra | bit(2));
            } else if take("sus4") || take("sus") {
                (third, extra) = (None, extra | bit(5));
            } else if take("6/9") || take("69") {
                extra |= bit(9) | bit(2);
            } else if take("add9") || take("add2") {
                extra |= bit(2);
            } else if take("add11") || take("add4") {
                extra |= bit(5);
            } else if take("add13") || take("add6") {
                extra |= bit(9);
            } else if take("b5") {
                fifth = Some(6);
            } else if take("#5") {
                fifth = Some(8);
            } else if take("b9") {
                extra = (extra & !bit(2)) | bit(1);
            } else if take("#9") {
                extra = (extra & !bit(2)) | bit(3);
            } else if take("#11") {
                extra = (extra & !bit(5)) | bit(6);
            } else if take("b13") {
                extra |= bit(8);
            } else {
                let flat_or_major = if major_seventh { 11 } else { 10 };
                if take("13") {
                    (seventh, extra) = (Some(flat_or_major), extra | bit(2) | bit(9));
                } else if take("11") {
                    (seventh, extra) = (Some(flat_or_major), extra | bit(2) | bit(5));
                } else if take("9") {
                    (seventh, extra) = (Some(flat_or_major), extra | bit(2));
                } else if take("7") {
                    seventh = Some(flat_or_major);
                } else if take("6") {
                    extra |= bit(9);
                } else if take("5") {
                    third = None;
                } else {
                    return None;
                }
            }
        }
        let tones = [Some(0), third, fifth, seventh].into_iter().flatten().fold(extra, |m, i| m | bit(i));
        Some(Chord { root, intervals: tones, bass })
    }

    /// The pitch classes of the chord (bit 0: C), the bass not included.
    pub fn pitches(&self) -> u16 {
        rotate(self.intervals, self.root.pc)
    }

    /// The notes to sound it with, from the bass in the octave under middle C upwards.
    pub fn voicing(&self) -> impl Iterator<Item = u8> {
        let bass = 36 + self.bass.pc;
        let root = 48 + self.root.pc;
        let intervals = self.intervals;
        // Ninths and above go an octave up.
        let upper = (0u8..12).filter(move |i| intervals & bit(*i) != 0).map(move |i| root + i + if matches!(i, 1 | 2) { 12 } else { 0 });
        std::iter::once(bass).chain(upper)
    }

    /// The letter a chord tone `interval` semitones above the root is spelled with.
    fn letter_of(&self, interval: u8) -> u8 {
        let steps = [0, 1, 1, 2, 2, 3, 4, 4, 4, 5, 6, 6].get(usize::from(interval)).copied().unwrap_or(0);
        (self.root.letter + steps) % 7
    }
}

fn rotate(intervals: u16, by: u8) -> u16 {
    let by = u32::from(by % 12);
    ((intervals << by) | (intervals >> (12 - by))) & 0x0FFF
}

/// A key signature as the chord track uses it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tonality {
    pub tonic: Spelled,
    pub minor: bool,
}

impl Default for Tonality {
    fn default() -> Self {
        Tonality { tonic: Spelled { letter: 0, pc: 0 }, minor: false }
    }
}

impl Tonality {
    /// Reads a key signature such as `Cmaj`, `F#m` or `Bb minor`.
    pub fn parse(text: &str) -> Option<Tonality> {
        let (tonic, rest) = Spelled::read(text.trim())?;
        let rest = rest.trim_start();
        let minor = rest.starts_with('m') && !rest.starts_with("maj");
        Some(Tonality { tonic, minor })
    }

    /// The seven notes of the scale, from the tonic.
    pub fn scale(self) -> impl Iterator<Item = Spelled> {
        let steps: [u8; 7] = if self.minor { [0, 2, 3, 5, 7, 8, 10] } else { [0, 2, 4, 5, 7, 9, 11] };
        steps.into_iter().enumerate().map(move |(i, semitones)| self.tonic.up(i as u8, semitones))
    }

    /// The scale that goes with `chord` in this key: the key's notes, with those the chord alters replaced by its own.
    pub fn scale_over(self, chord: &Chord) -> u16 {
        let tones = chord.pitches();
        let mut out = self.scale().fold(0, |m, n| m | bit(n.pc));
        for interval in 0u8..12 {
            let pc = (chord.root.pc + interval) % 12;
            if chord.intervals & bit(interval) == 0 || out & bit(pc) != 0 {
                continue;
            }
            let letter = chord.letter_of(interval);
            if let Some(replaced) = self.scale().find(|n| n.letter == letter)
                && tones & bit(replaced.pc) == 0
            {
                out &= !bit(replaced.pc);
            }
        }
        out | tones
    }
}

/// How a region's notes follow the chord track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Follow {
    Off,
    /// Each note moves to the nearest chord tone.
    Chords,
    /// The part moves with the bass, then to the nearest chord tone: written over the key's tonic.
    Bass,
    /// Each note moves to the nearest note of the chord's scale.
    Scale,
}

impl Follow {
    pub const NAMES: [&'static str; 4] = ["off", "chords", "bass", "scale"];

    pub fn from_index(n: i64) -> Follow {
        match n {
            1 => Follow::Chords,
            2 => Follow::Bass,
            3 => Follow::Scale,
            _ => Follow::Off,
        }
    }

    /// The key that `pitch` plays as over `chord` in `key`.
    pub fn apply(self, pitch: u8, chord: &Chord, key: Tonality) -> u8 {
        match self {
            Follow::Off => pitch,
            Follow::Chords => nearest(i32::from(pitch), chord.pitches()),
            Follow::Bass => {
                let up = i32::from((chord.bass.pc + 12 - key.tonic.pc) % 12);
                let shift = if up > 6 { up - 12 } else { up };
                nearest(i32::from(pitch) + shift, chord.pitches() | bit(chord.bass.pc))
            }
            Follow::Scale => nearest(i32::from(pitch), key.scale_over(chord)),
        }
    }
}

/// The nearest MIDI key to `pitch` whose pitch class is in `set`; the lower one of two equally near.
fn nearest(pitch: i32, set: u16) -> u8 {
    for distance in 0..12 {
        for candidate in [pitch - distance, pitch + distance] {
            if (0..=127).contains(&candidate) && set & bit((candidate % 12) as u8) != 0 {
                return candidate as u8;
            }
        }
    }
    pitch.clamp(0, 127) as u8
}

/// The chords of the track, in the order stored. Entries that can't be read are passed over.
pub fn events(extensions: &Extensions) -> impl Iterator<Item = (u64, i64, i64, &str)> {
    let list = extensions.get(CHORDS_KEY).and_then(|v| v.as_array()).map_or(&[][..], Vec::as_slice);
    list.iter().filter_map(|e| Some((e.get("id")?.as_u64()?, e.get("at")?.as_i64()?, e.get("len")?.as_i64()?, e.get("symbol")?.as_str()?)))
}

/// The chord sounding at `tick`.
pub fn chord_at(extensions: &Extensions, tick: i64) -> Option<Chord> {
    let (.., symbol) = events(extensions).find(|(_, at, len, _)| tick >= *at && tick < at.saturating_add(*len))?;
    Chord::parse(symbol)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pcs(symbol: &str) -> Vec<u8> {
        let c = Chord::parse(symbol).unwrap();
        (0..12).filter(|p| c.pitches() & bit(*p) != 0).collect()
    }

    #[test]
    fn symbols_give_their_tones() {
        assert_eq!(pcs("F#m7/E"), [1, 4, 6, 9]);
        assert_eq!(Chord::parse("F#m7/E").unwrap().bass.pc, 4);
        assert_eq!(pcs("Bbmaj7"), [2, 5, 9, 10]);
        assert_eq!(pcs("Am7b5"), [0, 3, 7, 9]);
        assert_eq!(pcs("Gsus4"), [0, 2, 7]);
        assert_eq!(pcs("C6/9"), [0, 2, 4, 7, 9]);
        assert!(Chord::parse("H").is_none() && Chord::parse("Cxyz").is_none());
    }

    #[test]
    fn following_keeps_notes_in_the_chord_and_its_scale() {
        let key = Tonality::default();
        let e7 = Chord::parse("E7").unwrap();
        let scale = key.scale_over(&e7);
        assert!(scale & bit(8) != 0 && scale & bit(7) == 0, "G sharp replaces G: {scale:b}");
        let f = Chord::parse("F").unwrap();
        // A written C and G over the tonic follow the root to F and C.
        assert_eq!(Follow::Bass.apply(36, &f, key), 41);
        assert_eq!(Follow::Bass.apply(43, &f, key), 48);
        assert_eq!(Follow::Chords.apply(62, &f, key), 60);
    }
}
