# soundcraft-mp3

An MP3 encoder: MPEG-1 Audio Layer III in safe Rust, MIT OR Apache-2.0.

- 32, 44.1 and 48 kHz, mono and stereo. The engine converts other sample rates first.
- Constant bit rates from 32 to 320 kbit/s with a bit reservoir, or a constant quality from 0 (the
  best) to 9 with a variable bit rate.
- Long and short blocks, chosen by looking for attacks one granule ahead; joint (mid/side) stereo
  per frame; a psychoacoustic model; optimal Huffman regions.
- An info frame with the encoder's delay and padding, so players that know it start and end on the
  exact sample, and a table for seeking.
- ID3v2.3 tags: title, artist, album, year, genre, comment, tempo.

Not written: MPEG-2 and 2.5 rates (24 kHz and lower), intensity stereo, free format, CRCs, shared
scalefactors and mixed blocks. A file that needs none of them loses nothing but a little space.

## Why this crate

The `craft-audio` this repository uses has an MP3 encoder behind its `mp3-encode` feature. It has
long blocks and constant bit rates only, writes no delay or tags, and spreads noise ahead of every
drum hit. Extending it there would be the usual way (rule 9 of `AGENTS.md`); this crate exists
because the repository it was made for cannot change `craft-libs`. It has no other SoundCraft
crate as a dependency, so it can move there.

Existing crates were looked at in December 2026, going by their metadata, README and comments, not
their encoding source:

| Crate | Why not |
|---|---|
| `shine-rs`, `granule-mp3`, `sori-mp3-enc` | copyleft, or a port of a copyleft encoder |
| `mp3lame-encoder`, `mp3lame-sys`, `lame`, `lamers`, `oxiaudio-encode-mp3-lame` | bindings to, or a stand-in for, an LGPL library |
| `rump3` | MIT, but its comments say that parts follow an LGPL encoder |
| `rusty_mp3` | Apache-2.0, but derived from a rewrite of an LGPL suite |
| `audio2mp3-core` | permissive, but far too much noise when measured |
| `chelys-mp3` | permissive and written from the standard, but a month old and by its own words not for daily use |
| `oxideav-mp3` | permissive, but minimal |

## Sources

Written from the published description of the format, without reading the source of any copyleft
encoder:

- ISO/IEC 11172-3:1993, the MPEG-1 audio standard: the bit stream (§2.4), the analysis filterbank
  and transforms, and the ideas of psychoacoustic model 2 (Annexes C and D).
- The critical-band rate and threshold-in-quiet formulas of Zwicker and Terhardt, and the spreading
  function of Schroeder, Atal and Hall, from their papers.
- The public "MP3 Info Tag revision 1" description, for the info frame.
- The ID3v2.3.0 informal standard.

`src/huffman_tables.rs` and the filter window, band tables and scalefactor lengths in
`src/tables.rs` are constants of the standard, copied from `craft-audio` (MIT OR Apache-2.0; see
`ATTRIBUTION.md`).

The rate control is our own. It has one number, the distance of the noise from what the model says
is hidden. It finds the coarsest step that keeps it for each band, then the cheapest gains that
give those steps, and searches for the number that fills the frame. A constant quality is that same
number, held.

## The name in the info frame

The info frame starts its encoder field with `LAME`, followed by `-scft`. The four letters are the
name of the tag format: players trust the delay and padding only after they find them there. No
code of that encoder is used. The ID3 tag names the program that really wrote the file.

## Quality

Signal-to-noise ratio, dB, in 8 s signals at 44.1 kHz, joint stereo, decoded by an independent
decoder and compared sample by sample:

| Signal | 128 kbit/s | 192 kbit/s | 320 kbit/s |
|---|---|---|---|
| 1 kHz sine | 44 | 55 | 76 |
| synthetic song | 18.9 | 21.5 | 25.3 |
| drum hits | 12.5 | 15.7 | 17.4 |
| pink noise | 11.4 | 14.1 | 18.9 |
| level ahead of a drum hit, dBFS | −52 | −58 | −61 |

An MP3 hides noise rather than avoiding it, so these numbers say more when compared with another
encoder than alone. They have not been checked by listening tests. The tests in `tests/it` measure
the same things, in short, against `craft-audio`'s decoder.
