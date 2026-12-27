# Pattern regions

A pattern region is a MIDI clip that keeps a step pattern in its extensions (`studio.pattern`, see
[extensions.md](extensions.md)). Its notes and controller events are generated into the clip, so playback, bounce,
export and builds without patterns see ordinary MIDI.

- The pattern repeats to fill the region. Trimming, splitting or lengthening keeps each part playing what it played
  (`offset` is where in the pattern's own time the region starts).
- Every edit changes the pattern and its notes in one undo step.
- Editing the notes by any other means (MIDI editor, quantize, `midi.*`) **detaches** the pattern: the notes are kept
  as edited, a message says so, and the pattern is no longer generated until `pattern.set {"attached": true}` writes it
  over them, or `pattern.from_midi` replaces it with what the notes hold.
- Generation is deterministic: chance and random order come from stored seeds.
- Controller rows write controller, pitch bend or channel pressure events into the clip. Track automation lanes
  (volume, pan, plug-in parameters) are not pattern targets.
- A region pasted as a part of a longer one, out of reach of the original, may come out detached.

## Commands

All are undoable except `pattern.save`, work headless, and address rows by `id` and steps from 0.

| Command | Parameters |
|---|---|
| `pattern.create` | `{track, at?, bars?, template?: drums\|melodic\|empty}` → `{clip, start, end}` |
| `pattern.get` | `{clip}` → the pattern, its rows, `offset`, `detached`, `ticks` |
| `pattern.set` | `{clip, length?, rate?, swing?, root?, scale?, mode?, attached?}` |
| `pattern.set_steps` | `{clip, steps: [{row, step, on?, velocity?, gate?, note?, octave?, repeat?, chance?, tie?, skip?, start_offset?}]}` |
| `pattern.set_step_value` | `{clip, row, step, param, value}` |
| `pattern.row_add` | `{clip, pitch? \| controller? \| from_clip?, name?, color?, channel?, index?}` |
| `pattern.row_remove` / `row_move` | `{clip, row}` / `{clip, row, to}` |
| `pattern.row_set` | `{clip, row, name?, color?, mute?, solo?, length?, rate?, mode?, seed?, octave?, transpose?, channel?, pitch?, controller?}` |
| `pattern.randomize_row` | `{clip, row, param?, density?, seed?}` |
| `pattern.clear_row` / `rotate_row` | `{clip, row}` / `{clip, row, by?}` |
| `pattern.save` / `load` / `list` | `{clip, name}` / `{clip, name}` / `{}` |
| `pattern.from_midi` / `to_midi` | `{clip, rate?}` / `{clip}` |

`engine.commands` lists each with its ranges.

```sh
soundcraft-cli run --demo \
  --cmd 'pattern.create={"track":"Keys","template":"drums","at":0,"bars":4}' \
  --bounce out.wav
```

### Steps

| Field | Range (default) | Meaning |
|---|---|---|
| `velocity` | 0..127 (100) | The value of a controller row; 64 is the middle of pitch bend |
| `gate` | 5..400 (90) | Length, percent of the step or of one repeat |
| `note` | -24..24 (0) | Degrees of the pattern's scale above the row's pitch |
| `octave` | -4..4 (0) | |
| `repeat` | 1..8 (1) | Hits within the step |
| `chance` | 0..100 (100) | Percent of repetitions the step plays in |
| `tie` | bool | Joins the note before: the same pitch is held, another is played legato |
| `skip` | bool | The step takes no time |
| `start_offset` | -50..50 (0) | Start moved, percent of the step |

A row may have its own `length` (1..256), `rate`, `mode` (`forward`, `backward`, `ping_pong`, `random`), `octave` and
`transpose`. Templates are JSON files in the `patterns` folder of the per-user settings.
