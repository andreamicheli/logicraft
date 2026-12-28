# Sections

A section is a stretch of the song: the cycle range, or else the selection (`start` and `end` for
a script). Edit › Section in the tracks area, and the Edit menu:

| Command | What it does |
|---|---|
| Cut Section (`section.cut`) | Copies the section and closes the gap. |
| Copy Section (`section.copy`) | Keeps the section for later inserts; the clipboard is left alone. |
| Insert Section at Playhead (`section.insert`) | Puts the copied section in and moves what follows. |
| Repeat Section... (`section.repeat`) | Asks how many copies and adds them after the section. |
| Insert Silent Section (`section.insert_silence`) | Puts empty time there. |

Each works on every track, or with "Selected Tracks" (`selected: true`, or `tracks`) on some.

With every track, regions, automation, markers, key signatures and tempo go along. Meter changes
go along when the insert point is on a bar line; otherwise they are left as they were and the
result says so (`meter_left_alone`). With selected tracks, nothing of the song's own data moves.

A copied section is kept until another session is opened. There is no chord track.
