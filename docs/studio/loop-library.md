# Loop library

Audio and MIDI files in folders you choose, indexed by tempo, key and tags, previewed and inserted
at the session tempo. The `loops.*` commands work from the CLI, the control channel and MCP; the
Studio layout's Loop Browser (key `O`) is their panel.

## Loop Browser

The pane's code is `crates/ui-egui/src/studio/loop_browser.rs` and the folder beside it. It adds
these interface commands (the window only):

| Command | What it does |
|---|---|
| `studio.loops` | Reads or sets the search text, tags, kind, scale, compatible keys, favorites, folder, sort, key to play in and volume |
| `studio.loops_add_folder` | Adds a folder and scans it off the interface thread |
| `studio.loops_scan` | Scans again, or cancels the scan |
| `studio.loops_audition` | Listens to a loop, moves through the list, or stops |

A click or the arrow keys audition a loop, repeating unless it is a one-shot. Dragging a row shows
the region it would make from the start of the bar under the pointer; dropping it on a matching
track, or below the tracks for a new one, is one `loops.insert`. A double-click or Return inserts at
the playhead on a new track.

## Commands

| Command | Parameters |
|---|---|
| `loops.folders_add` | `{path}` |
| `loops.folders_remove` | `{path}` |
| `loops.folders_list` | `{}` |
| `loops.scan` | `{max_files?: 5000, full?: false}` |
| `loops.search` | `{text?, tags?, instrument?, key?, compatible?, scale?, tempo_min?, tempo_max?, kind?, favorites?, folder?, sort?, descending?, limit?: 100, offset?: 0}` |
| `loops.facets` | the filters of `loops.search` |
| `loops.favorite` | `{path, favorite?: true}` |
| `loops.preview` | `{path, sync?: true, transpose?: false}` |
| `loops.preview_stop` | `{}` |
| `loops.insert` | `{path, track?, new_track?, bar? \| at?, conform?: true, transpose?: false}` |

Only `loops.insert` changes the session, as one undo step.

## Results

`loops.folders_add`, `folders_remove`, `favorite` and `scan` report `saved`; when it is `false`, a
`note` says why and the change holds until the app closes.

```json
// loops.folders_list
{"folders": [{"path": "/loops", "items": 12, "available": true}]}

// loops.scan
{"added": 2, "updated": 0, "removed": 0, "unchanged": 1, "failed": 0, "remaining": 0,
 "items": 3, "cancelled": false, "truncated": false, "unavailable": [], "saved": true}

// loops.search
{"total": 1, "offset": 0, "limit": 100, "items": [{
  "path": "/loops/Bass/Dark Bass Am 124bpm.wav", "name": "Dark Bass Am 124bpm", "kind": "audio",
  "duration": 7.74, "sample_rate": 48000, "channels": 2,
  "tempo": 124.0, "tempo_source": "name", "beats": 16.0,
  "key": "A", "mode": "minor", "key_source": "name", "one_shot": false,
  "tags": {"instrument": ["bass"], "genre": [], "mood": ["dark"]}, "favorite": false}]}

// loops.facets
{"total": 1, "instrument": {"bass": 1}, "genre": {}, "mood": {"dark": 1},
 "key": {"A minor": 1}, "kind": {"audio": 1}}

// loops.favorite
{"path": "/loops/x.wav", "favorite": true, "saved": true}

// loops.preview
{"path": "/loops/x.wav", "sent": true, "tempo": 120.0, "semitones": 0}

// loops.insert (audio; MIDI has no `source`, `channels` or `stretch_ratio`)
{"track": 3, "clip": 9, "source": 8, "frames": 96000, "channels": 2,
 "at": 0, "tempo": 100.0, "semitones": 0, "stretch_ratio": 0.833}
```

`preview` and `insert` add `warning` when something asked for couldn't be done, such as an unknown
tempo or key. Without an audio output `preview` answers `"sent": false` with a `reason`. A
`tempo` in the `insert` reply is the file's; in the `preview` reply it is the one it plays at.

## Where values come from

`tempo_source` and `key_source` say which of these gave a value. Unknown is `null`.

1. `metadata`: a WAV `acid` chunk; AIFF `basc`, `INST` and `MARK` chunks; the CAF information
   strings `tempo` and `key signature` and its `inst` chunk; a MIDI file's first tempo and key
   signature. An instrument chunk's base note of 60 is ignored, as writers use it as a default.
2. `name`, then `folder`: `120bpm`, `bpm 92.5`, `Cmin`, `F#m`, `Bb major`, `Key G`. A bare letter
   is not a key. The nearest folder wins, up to and including the library folder.
3. `length` (audio tempo only): the one whole number of 4/4 bars that gives a whole tempo from 70
   to 180. Two readings, or none, is unknown. One-shots get no tempo from their length.

Tags come from the same names through the word table in `crates/engine/src/loops/analyze.rs`.

`compatible` adds the relative key and the keys a fifth up and down in either mode. A file with a
root but no mode matches by root.

## Tempo and key

Audio is stretched to the tempo at the insert position, keeping its pitch. When the file's beats
agree with its length, the clip ends on the session's beat, through any tempo change; otherwise the
ratio of the two tempos is used. It does not follow later tempo edits. One-shots and files of
unknown tempo keep their speed. MIDI is stored in beats, so it always follows the session.

`transpose` uses the session's key signature (C major while it has none). A minor file in a major key moves to the relative
minor, and a major file in a minor key to the relative major. MIDI drum channel notes don't move.

## Storage and limits

`loops.json` (folders, favorites) and `loops-index.json` (the index) are in the settings folder.
A rescan reads only files whose size or modification time changed. Hidden files and linked folders
are skipped.

| Limit | Value |
|---|---|
| Folders | 64 |
| Indexed files | 100,000 |
| Folder depth | 16 |
| Directory entries per scan | 500,000 |
| New and changed files per scan | 5,000 by default, at most 20,000 |
| Favorites | 10,000 |
| Search page | 100 by default, at most 1,000 |
| Compressed file opened for its header | 256 MiB (larger ones are listed by name) |
| MIDI file | 16 MiB |
| Stretched or transposed audio | 2^26 samples (about 11 minutes of 48 kHz stereo), 512 MiB file |
| Stretch ratio | 0.25 to 4 |
| MIDI preview | 120 s |

A scan reads headers and metadata only, and never runs on the audio thread. `loops.scan` runs on
the calling thread; scan in smaller steps with `max_files`, or run it on a worker:

```rust
let job = soundcraft_engine::loops::ScanJob::new(&mut engine, 20_000, false); // on the engine's thread
let cancel = engine.loop_scan_cancel();
let scanned = job.run(&cancel); // anywhere
let (report, saved) = job.apply(&mut engine, scanned); // on the engine's thread
```

The host clears the flag before the next scan.

## Automation folders

Under `--automation-read-root`, only files the caller may read can be added, listed, previewed or
inserted. The settings folder is not written, so an agent's folders, favorites and index last until
the app closes.
