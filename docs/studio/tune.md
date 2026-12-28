# Tune

Changes the notes of one voice or instrument: pitch, time, glide, vibrato, level and formants. It is on the Audio Track
tab of the Editors, and the same commands work headless.

## What is where

| File | Role |
|---|---|
| `crates/dsp/src/pitch_track.rs` | The pitch over time: YIN's difference function and the cheapest path through its candidates |
| `crates/dsp/src/tune.rs` | `notes` cuts the pitch into notes; `Shape` turns changed notes into curves for `warp::shape` (pitch-synchronous overlap-add) |
| `crates/engine/src/tune.rs` | The notes of a region (`Tuned`), found once for each recording and kept in memory |
| `crates/engine/src/cmd/tune.rs` | `tune.get`, `set`, `perfect`, `quantize`, `move`, `split`, `merge`, `revert`, `to_midi` |
| `crates/engine/src/cmd/source_file.rs` | `file.process` and `file.zero_crossing`, for the Audio File tab |
| `crates/ui-egui/src/studio/audio_editor.rs` and its folder | The editor: waveform, notes, file, inspector |

## How it works

- Only notes that differ from what was found are saved, in the region's Warp data (`warp.region`, `notes`). A note is
  named by the source sample it begins at.
- After each command `warp::follow` renders the region again in the same undo step. With changed notes it is always made
  a period at a time, whatever algorithm the track has. Playback and bounce read the same rendered file.
- `tune.move` places Warp markers at the edges of the note and of what is next to it; the pitch is not touched.
- The first change turns Warp on for the track, with the monophonic algorithm. With Warp off the notes stay saved but
  aren't heard.
- Drift is the slow part of the pitch curve inside a note (a local straight-line fit over 0.36 s); vibrato is the rest.
- A change to the file (`file.process`) makes a new file, and every region that played the old one plays the new one. The
  old one stays in the session.

## Limits

- One note at a time. Chords and drums give no notes, or wrong ones.
- Pitches from 55 to 1400 Hz, up to two octaves of shift, recordings of up to ten minutes.
- A region whose clip was stretched the older way (`clip.stretch`) can't be tuned.
- Drags show the new bar and curve; the sound follows on release, once it is rendered.
- Reversing a file is refused while a region of it has Warp markers or tuned notes.

## Measured in tests

`crates/dsp/tests/it/tune.rs` and `crates/engine/tests/it/tune.rs` sing known pitches: a retuned note lands within 4
cents, vibrato and glide can be taken out, the vowel keeps its place, a note that was not changed is the recording, and
nothing clicks where notes meet.
