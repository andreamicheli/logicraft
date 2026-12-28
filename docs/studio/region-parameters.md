# Region parameters and looped regions

## Region parameters

Settings of a MIDI region that change how its notes play and leave the notes as they are. Playback and
bounce read them through the same code (`crates/mix/src/region.rs`). The clip keeps those that differ
from their defaults in its [extension data](extensions.md) under `region.params`, so they are saved, undone, and
copied to both sides of a split.

| Parameter | Values | Default | Effect |
|---|---|---|---|
| `grid` | `off`, `1/1` to `1/64`, `t` for triplets, or 0 to 15360 ticks | `off` | Quantizes note starts, counted from the bar |
| `swing` | 0 to 100 | 0 | How late every second grid line is; at 100 a third of a grid step |
| `strength` | 0 to 100 | 100 | How far notes move towards the grid |
| `transpose` | -96 to 96 semitones | 0 | Keys stop at the ends of the MIDI range |
| `velocity` | -127 to 127 | 0 | Added to every velocity |
| `dynamics` | 0 to 400 percent | 100 | Moves velocities towards 64, or away from it above 100 |
| `gate` | 1 to 1000 percent | 100 | Length of the notes |
| `delay` | -9600 to 9600 ticks (960 in a quarter note) | 0 | Moves notes and controllers |
| `follow` | `off`, `chords`, `bass`, `scale` | `off` | Adapts pitches to the chord track, see [chord-track.md](chord-track.md) |

They apply in this order: quantize, dynamics, velocity, transpose, follow, gate, delay. The track's MIDI real-time
properties come next, then its [MIDI effects](midi-effects.md).

Audio regions on a track with [Warp](warp.md) on take `grid`, `swing` and `strength`, which move their transients. They have
none of the others, and without Warp none at all: `region.set_params` refuses. Pitch shift (`audiosuite.process`) makes new audio. Gain, fades and mute stay the
clip settings they are.

Limits:

- A note that quantizing would move out of the region stays where it is.
- A note delayed past the end of the region does not play. The region's edges cut notes as before.
- The editors and an exported MIDI file have the notes as written. Normalize first to export what is heard.

## Looped regions

A looped region repeats up to the next region on its track, or the end of the session's last region that is
not a repeat. `length` or `until` ends it earlier, or past the end of the session.

The repeats are clips. Drawing, streaming, crossfades, bounce, export and commit all work on clips, and a loop that
only playback knew about would be missing from each of them. The engine makes the repeats anew after every edit,
in the same undo step (`crates/engine/src/live_loop.rs`):

- An edit of the looped region reaches every repeat: notes, parameters, length, gain, Clip Effects.
- A region placed in the loop ends it there. When it goes away, the loop goes on.
- MIDI loops keep to the beat through tempo changes; audio loops repeat their length in samples.
- Editing, moving, splitting or deleting one repeat makes it and those after it ordinary regions. The loop ends before it.
- An edit of the whole loop at once leaves it a loop. Copying a track copies its loops.
- Splitting the looped region loops the right part; the left part plays once.
- A region repeats at most 1000 times.

The looped clip has the key `region.loop` (`{length?}`), a repeat `region.loop_of` (the clip's id).

## Commands

| Command | Parameters | Result |
|---|---|---|
| `region.params` | `{clip? / clips?}` | `{regions: [{clip, track, name, kind, params?, muted, gain_db, fade_in, fade_out, loop}]}` |
| `region.set_params` | `{clip? / clips?, <parameters>}` | the same; `null` resets one; one undo step |
| `region.normalize_params` | `{clip? / clips?}` | `{normalized, note_map}`: written into the notes, which sound the same |
| `region.loop` | `{clip? / clips?, on?, length? / until?}` | `{regions: [{clip, on, repeats, end, stopped_by}]}` |
| `region.loop_to_copies` | `{clip? / clips?}` | `{copies}`: the repeats become ordinary regions |

Without `clip` or `clips` they use the selected clips. `stopped_by` is `next_region`, `session_end`, `length` or
`most_repeats`.

```sh
soundcraft-cli run --demo --cmd 'region.set_params={"clip":25,"grid":"1/16","swing":40,"transpose":-12}'
```

## Reverse and fade curve

The Region inspector has a **Reverse** box for audio regions (`clip.reverse`). The region plays a reversed
copy of its source; the source is not changed and unticking goes back to it. Warped or stretched
regions are refused. Under each fade, **Curve** bends it from -100 to +100.
