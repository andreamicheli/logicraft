# Chord track

The chords of a song, on the timeline with the other global tracks (press G, or the global tracks
button above the track headers).

## Editing

- **Add**: double-click the lane, click it with the Pencil, or choose *Add Chord* from its menu. The
  picker takes a typed name such as `F#m7/E` and offers the triads and sevenths of the key.
- **Move, resize, copy**: drag a chord, drag its right end, or Alt-drag it to copy. They snap to beats.
- **Keyboard**: a focused chord moves a beat with Left and Right, Enter renames it, Delete removes it.
  Enter on the focused lane adds a chord at the playhead.
- **Hearing one**: hold a chord down; it sounds on the selected instrument track, or the first one.
- **From notes**: *Chords From Selected Regions* reads one chord per bar from MIDI regions.
- **Progressions**: *Insert Progression* writes a built-in progression in the current key.

Commands: `chords.get`, `add`, `set`, `delete`, `duplicate`, `suggest`, `progressions`,
`insert_progression`, `from_midi`, `audition`.

Names understood: major, `m`, `dim`, `aug`, `sus2`, `sus4`, `5`, `6`, `6/9`, `7`, `maj7`, `m7b5`,
`ø`, `dim7`, `9`, `11`, `13`, `add9`, `add11`, `add13`, `b5`, `#5`, `b9`, `#9`, `#11`, `b13`, and a
bass after `/`. The chords are saved with the session, never overlap, and count in ticks, so they keep
their bars through tempo changes.

## Piano roll

*View > Chord Tones* (`studio.roll` with `chord_tones`) tints the rows of each chord's tones over the
time it sounds, the root's stronger, with the chord's name at the top.

## Follow Chords

A MIDI region can follow the track (region inspector, or `region.set_params` with `follow`). The notes
as written do not change; playback and bounce adapt them as they play.

| Setting | A note becomes |
|---|---|
| `chords` | the nearest chord tone |
| `bass` | first moved by the distance from the key's tonic to the chord's bass, then the nearest chord tone |
| `scale` | the nearest note of the key, with the notes the chord alters taken from the chord |

`region.normalize_params` writes what plays into the notes (with the region's other parameters).

## MIDI effects

The Arpeggiator and Chord Trigger have a *From chord track* switch (`from_chord_track`):

- **Chord Trigger**: a key plays the chord sounding when it is struck, upwards from that chord's root at or below the
  key, and holds it until the key is let go.
- **Arpeggiator**: each step takes the chord sounding then, above the lowest held key. Hold one note and the pattern
  moves with the song.

Where there is no chord they work as without the switch.

## Next chord, bass and pad

- **Next chord** (`chords.next`, lane menu *Add Next Chord*): the chords that usually follow the last one in the key,
  likeliest first. These are fixed rules of common practice, not analysis of the song.
- **Write Bass and Pad** (`chords.write_parts`): writes the whole chord track as two ordinary MIDI regions, on the
  tracks *Chord Bass* (factory patch *Round Sub*) and *Chord Pad* (*Chord Pad*), made when missing. The bass plays the
  bass note on the beats with the fifth on the third (`bass_style`: `beats`, `sustain` or `offbeat`); the pad keeps its
  voices close from chord to chord. The notes are a copy: after changing chords, write them again, which replaces what
  lies there (including your edits in that span).

## Song structure

Chords move with the song as tempo, keys and markers do: *Insert Time*, *Cut Time*, the section commands (cut, insert,
repeat, insert silence, with every track) and *Move Song Start*. A chord across the point where time goes in is split
around it. Commands on some tracks only leave the chords where they are.

## Limits

- A note takes the chord sounding when it starts, and keeps that pitch to its end.
- Where there is no chord, notes play as written. Poly aftertouch is not moved.
- Two notes may land on the same key.
- Audio regions can't follow. Pattern regions and Clip Grid cells follow as the MIDI regions they are; a cell takes
  the chord of the place on the timeline where it plays.
- Inserting or removing time does not move the chords.
- Reading chords from notes recognises triads, sevenths, sus4 and half-diminished, one per bar (or half
  bar with `per: "half"`).
- The lane is in the Studio layout; in the Classic layout use the commands.
- While the transport is stopped, live playing into an effect takes the chord at the playhead.
