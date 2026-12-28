# Sampler

The built-in `sampler` instrument. Its editor is the instrument's plugin window.

## Where the state is

| What | Where |
|---|---|
| Knobs and switches | the instrument insert's `params` |
| The main sample | the insert's `sample`, a source in the session's audio pool |
| Zones and slices | the track's extension data under `sampler.program` (`crates/model/src/sampler.rs`) |

Zone audio is in the pool too, so a saved session holds everything it plays. The mix engine
prepares samples, zones and slices off the audio thread and hands them over whole
(`crates/mix/src/sampler.rs`), the same way for playback and bounce.

## Playing

- **Classic** plays while the key is held, with an optional forward or ping-pong loop.
- **One Shot** plays to the end.
- **Slice** maps slices to consecutive keys from the first key, gated or not.
- **Map** (zones) takes over from the main sample: each zone has its keys, velocities, root,
  tuning, gain, pan, start, end, loop, reverse, one-shot and choke group.

## Following the tempo

**Follow Tempo** stretches the main sample, for Classic, One Shot and Slice, from its own tempo to
the session's, at the same pitch, with Warp's algorithms (`crates/engine/src/warp/samplers.rs`).
Slices, loops, start and end are fractions of the sample, so they stay at the same sound. The
stretched audio is a file of the session, made anew in the undo step of each edit that needs it;
the audio thread only plays it. Without `bpm` the sample's tempo is a guess from its length.

## Commands

`sampler.create_track`, `load`, `get`, `set`, `add_zone`, `set_zone`, `remove_zone`, `slice`,
`slices_to_region`, `follow_tempo` and `auto_map`. Each change is one undo step. Their parameters are listed by
`engine.commands`.

```sh
soundcraft-cli run --demo --cmd 'sampler.create_track={"path":"break.wav","name":"break","mode":"slice"}' \
  --cmd 'sampler.slice={"track":"break","by":"transients"}'
```

Track presets hold the zones and slices. Loading one finds each zone's audio among the
session's sources by content; a zone whose audio is not there is left out and the result says so.

## Dropping audio on empty space

A single file or loop dropped below the last track makes its track at once. While audio is
dragged, a zone along the bottom of the empty area makes a sampler track instead. Several files
dropped above the zone ask: one track each, or one sampler track with a key per file.

## Not supported

- Zones do not follow the tempo, and a sample that follows it takes one tempo: the one at the
  start of the session. Later tempo changes do not reach it.
- Several files cannot be dropped on the map at once; use **Map a Folder…** or `sampler.auto_map`.
