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
- Controller rows write controller, pitch bend or channel pressure events into the clip. Automation rows write the
  track's automation: see [below](#automation-rows).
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
| `pattern.row_add` | `{clip, pitch? \| controller? \| automation? \| from_clip?, low?, high?, name?, color?, channel?, index?}` |
| `pattern.row_remove` / `row_move` | `{clip, row}` / `{clip, row, to}` |
| `pattern.row_set` | `{clip, row, name?, color?, mute?, solo?, length?, rate?, mode?, seed?, octave?, transpose?, channel?, pitch?, controller?, automation?, low?, high?}` |
| `pattern.fill_row` | `{clip, row, every?, from?}` → `{lit}` |
| `pattern.record_step` | `{clip, pitch, velocity?, step? \| at?, gate?}` → `{row, step}` |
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

## Automation rows

*Add Row › Automation Row* takes the track's volume, pan or mute, or a parameter of its instrument or an insert. Sends can
be named in the command. The steps are values between the row's *Value at 0* and *Value at 127* (`low`, `high`); 64 is the
middle, and frequencies are spread by ratio.

- Lit steps write breakpoints into that lane, **inside the region only**. A value holds until the next lit step; a step
  with *Tie* is glided to. Around the region the lane keeps its curve. A row without lit steps writes nothing.
- The breakpoints are ordinary automation: playback, bounce and older builds need to know nothing of the pattern.
- Everything happens in the undo step of the edit. Moving, copying, splitting or muting the region takes the values along;
  deleting it takes them away.
- **What was in the lane inside the region is replaced**, and comes back only with Undo. Points drawn there by hand stay
  until the next edit of a pattern that writes this lane on the track.
- *Turn Pattern into Notes*, and a pattern detached by editing its notes, leave the automation as it is.
- One row for each lane in a pattern. A row for a control the track hasn't got (after the region moved to another track,
  or its plug-in was removed) is struck through and writes nothing. Moving a plug-in to another slot takes its rows along.
- With the track's automation mode off the lane is written but not played; the row says so.
- A pattern in a cell of the [Clip Grid](clip-grid.md) plays its notes and controllers there, not its
  automation rows: they are struck through and say so, and `pattern.row_add` and `pattern.get` answer with a `warning`.

## Recording steps

The red button records what is played on a MIDI keyboard or the computer keyboard
([musical typing](piano-roll.md#musical-typing)). While the song plays, a note lights the step nearest to the playhead, with
its velocity and length, and one Undo takes back the whole pass. While it is stopped, notes light the step at the cursor,
which moves on when all keys are let go. A pitch without a row gets one.

## Keys of the cursor's row

| Key | What it does |
|---|---|
| 1 to 9 | Light every step, every second, ... every ninth, from the cursor's step |
| 0 | Clear the row |
| Shift-Left, Shift-Right | Rotate the row |
| Arrows, Home, End | Move the cursor |
| Enter | The step on or off |
| Plus, Minus | Change the value shown |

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
