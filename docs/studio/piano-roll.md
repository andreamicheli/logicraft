# Piano roll and musical typing

The *Piano Roll* tab of the Studio layout's editors. It changes notes only through `midi.*` commands; `studio.roll` sets
what it shows (`{}` reads it), so agents can do the same.

## Tools

T opens the tool menu; the second tool is the one a press with Command uses.

| Tool | What a press does |
|---|---|
| Pointer | Select, move, copy (Option), change the start or the length at an edge |
| Pencil, Eraser, Scissors, Glue, Velocity | As named |
| Mute | Mutes the note pressed, or lets it sound again |
| Brush | A drag writes repeated notes of the grid's length |
| Time Range | Selects a stretch of time over all pitches: move, copy or delete it as a whole |

With any tool, Control-Command-drag on a note changes its velocity (Mac). The right-click menu has *Note Properties…* for
exact pitch, position, length and velocity; a double-click with the Pointer on a note deletes it.

Dragging over empty space with the Pointer selects the notes under the rectangle. Pressing a key of the piano at the left
selects every note of its pitch; Shift adds to the selection.

| Key, with the pointer over the roll | What it does |
|---|---|
| M | Mute the selected notes, or let them sound |
| Command-T | Split the selected notes at the playhead |
| Escape | Drop the time range |

*Functions › Note Legato* lengthens each note to the next one; *Cutting Overlaps* also shortens those that run over it.

## Muted notes

A muted note is hollow and struck through. Playback, the Clip Grid, bounces, the score and exported MIDI files leave it out.
The mark is the top bit of the note's release velocity, which MIDI keeps free, so older builds open the session, but **play
the note**.

## Several regions

With several regions selected, *View* chooses what the roll does with the others: edit them too, each in its own colour;
show them dimmed; or hide them. One command over several regions is one undo step (`midi.notes_each`).

## Drum view

*View › Drum View* (`studio.roll {"drum_view": true}`) shows one named row for each sound: the drum synth's, the sampler's
slices and its zones of a single key (`midi.note_names`). Notes on other keys keep a row with the note's name.

## Step input

The *Step Input* button writes what is played on a MIDI keyboard or the computer keyboard at the playhead, which moves on
by the step length when all keys are let go; keys held together make a chord. Right writes a rest, Left goes back, Backspace
takes the last step out again and Escape ends it. While the song plays nothing is written: Record is for that.

## Musical typing

Command-K opens a small piano that the computer keyboard plays (`studio.musical_typing {open?, octave?, velocity?,
sustain?}`).

| Keys, by their place on a US keyboard | What they do |
|---|---|
| A W S E D F T G Y H U J K O L P `;` `'` | The notes from C up |
| Z, X | An octave lower, higher |
| C, V | Softer, harder |
| B | Sustain while held |
| 1, 2 | Bend down, up |
| 3 to 8 | Modulation from none to full |

A key counts by **where it is**, not by what is printed on it. On an Italian keyboard the last two notes are `ò` and `à`,
and the window calls them that: it asks the system for the keyboard layout when it opens (macOS, and Linux with X11), knows
what the common layouts print, and goes by what a key was seen to type. A key it knows nothing about has its US name. Keys with Command, Control or Option go on to their commands, and
a text field keeps its letters.

What is typed enters like the notes of a MIDI device, by a port named *Computer Keyboard*: a track that is record-enabled
or monitors its input plays it, and Record writes it. When no track listens, the selected track's instrument sounds and
nothing is recorded; the window says so.

## Limits

- Typed notes start with the frame that sees the key, so they may be up to one screen refresh late.
- Most keyboards don't report every combination of many keys at once.
- In the browser, typed notes play but are not timed for recording.
