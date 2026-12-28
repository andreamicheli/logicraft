# MIDI effects

A chain of up to eight effects on an instrument or MIDI track. Its notes go through them in order on their way to the
instrument, after the [region parameters](region-parameters.md) and the track's real-time properties. The track keeps the
chain in its [extension data](extensions.md) under `midifx.chain`.

| Type | Parameters |
|---|---|
| `arpeggiator` | `rate`, `gate` 1 to 100, `swing` 0 to 100, `order` (`up`, `down`, `up_down`, `random`, `as_played`), `octaves` 1 to 4, `latch`, `seed`, `from_chord_track` ([chord track](chord-track.md)) |
| `chord` | `mode` (`fixed`, `scale`), `intervals` in semitones, or `key`, `scale` and `steps` of the scale; up to eight notes, `from_chord_track` |
| `note_repeat` | `rate`, `gate`, `swing`, `ramp` (velocity change per repeat), `repeats` 0 to 64 (0: while held) |
| `transposer` | `semitones` -48 to 48, `key`, `scale`, `snap` (`nearest`, `down`, `up`) |
| `velocity` | `scale` percent, `offset`, `min`, `max` |
| `randomizer` | `velocity`, `pitch`, `chance`, `seed` |

`midifx.list_types` has every range, choice and default. Rates go from `1/1` to `1/64`, with `t` for triplets and `d` for
dotted.

## How they play

- Steps fall on the beat grid of the timeline. A key that comes up to a quarter of a step late plays at once and still
  counts for that step. With the transport stopped, the grid begins with the first key.
- Notes of clips are worked out ahead, off the audio thread, whenever a session is sent to playback. Playback and
  bounce read the same result, so a jump, a loop or another buffer size gives the same notes, random ones included.
- Live input goes through the same effects a block at a time, with its own state: held keys and a clip don't make one
  arpeggio together. Notes tried out in an editor skip the chain.
- Stop, a jump, bypass and edits of the chain or the notes end what sounds. Held keys start over with the new chain.
- A latched arpeggio goes on to the end of the track's last MIDI clip. Played live, it goes on until the transport starts
  or stops, or live input is turned off.

Limits:

- Notes only: controllers, pitch bend and aftertouch reach the instrument unchanged.
- An arpeggiator or note repeat follows up to 32 keys. A track plays up to 2 million note events after its effects.
- MIDI file export and the editors have the notes as written.
- An effect type from a newer version passes notes on, and `midifx.get` marks it `supported: false`.

The code is in `crates/mix/src/midifx/`.

## Commands

| Command | Parameters | Result |
|---|---|---|
| `midifx.list_types` | `{}` | `{types: [{type, label, about, params}], most}` |
| `midifx.get` | `{track?}` | `{track, effects: [{id, type, label, bypass, supported, params}]}` |
| `midifx.add` | `{track?, type, params?, bypass?, index?}` | the same and the new `id` |
| `midifx.remove` | `{track?, id}` | as `midifx.get` |
| `midifx.move` | `{track?, id, index}` | as `midifx.get` |
| `midifx.bypass` | `{track?, id, value?}` | as `midifx.get`; toggles without `value` |
| `midifx.set_params` | `{track?, id, params}` | as `midifx.get`; only what `params` names changes, `null` resets |

`track` is an id or a name; without it, the selected track. Each change is one undo step.

```sh
soundcraft-cli run --demo --cmd 'midifx.add={"track":"Keys","type":"arpeggiator","params":{"rate":"1/16t"}}'
```
