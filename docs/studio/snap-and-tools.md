# Snap, quantize, and the Solo and Automation Select tools

## Snap

A new Studio session starts with Snap on **Smart** and Drag on **No Overlap**. A session that has
been worked in or opened from a file keeps its own settings, and the defaults are not an Undo step.

Smart follows the zoom: sixteenths while their lines are at least 12 points apart, else beats, else
bars. The Snap menu shows the value in force. Choosing a grid value ends Smart; `view.grid
{"value": "smart"}` turns it on again.

Moving, trimming, looping, splitting, playhead and cycle drags follow Snap. While dragging, Control
gives a finer grid (1/16, or 1/64 when the grid is already that fine) and Control-Shift is free.
Command also drags the playhead and cycle strip freely.

## Quantize

Q (`region.quantize`) sets the region quantize grid of the selected MIDI regions to the one last
used, 1/16 at first. The notes themselves stay as they are.

## Solo tool

Hold the pointer on a region to hear it alone from that point; let go and the transport stops and
returns to where it was (or carries on, if it was already playing). Sends and buses still carry the
region. The mixer's solo buttons and the Undo history are not touched. Without a pointer:
Solo Region in the region menu (`transport.solo_region`), ended by Stop.

## Automation Select tool

With automation shown, drag a box over points to pick them (Shift adds), click a point to pick it,
or double-click to pick the whole line. Drag a picked point to move them together in time and value;
they stay between the points that are not picked. Delete removes them, Up and Down nudge them by 1%
(Shift 10%), Escape lets them go, and Command-A picks all points of the selected track's line.

## Limits

- Points are picked on one line at a time, not across tracks or parameters.
- There is no keyboard way to move picked points in time.
- The piano roll follows Smart by its own zoom, taking the meter at the song's start for a bar.

## Pointer gestures in the tracks area

- **Fades:** with the Pointer, the 12-point square at an audio region's upper left or right corner (or
  at the end of an existing fade) draws or resizes the fade. Below the square, the upper right edge
  still loops. Lanes under 36 points high and very narrow regions have no squares; use the Fade tool.
- **Option-drag** on empty lane zooms to the box and **Option-click** goes back. On a region,
  Option-drag still copies. Control-Option zooms anywhere.
- **Shift-click** on empty lane puts the playhead there. In the ruler, Shift moves the nearer end of
  the cycle range (without a range it moves the playhead).
- **Empty lane menu:** Create MIDI Region, Create Pattern Region (MIDI and instrument tracks), Add
  Audio File... (audio tracks), Paste, Select All in Track.
- **Track height:** drag the lower edge of a track header. Control-Z (the Control key, not Command;
  also View menu › Zoom Focused Track) makes the selected tracks tall, and again puts them back.
- **Waveform zoom:** the ∿ button in the tracks menu bar opens a slider.
