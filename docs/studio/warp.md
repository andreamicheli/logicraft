# Warp

Audio regions whose time follows the song's bars. The switch is the track's; each region then keeps its place in the bars
when the tempo changes, takes markers that say where moments of the audio go, and can be quantized.

## Algorithms

| Id | For | Method |
|---|---|---|
| `slicing` | Drums | Cuts at the transients and moves the pieces. Nothing is stretched: gaps stay silent, overlaps are cut |
| `rhythmic` | Guitars, keyboards, drums with a tail | Waveform-similarity overlap-add between transients |
| `monophonic` | One voice or instrument | Pitch-synchronous overlap-add |
| `polyphonic` | Chords, mixes (the default) | Phase vocoder with identity phase locking; attacks are copied as they are |
| `speed` | Tape effects | Resampling: the pitch follows the speed |

The code is `crates/dsp/src/warp.rs` and its modules, which name the papers. An attack lands within 5 samples of where the
map puts it, and parts at their own speed are copied bit for bit; `crates/dsp/tests/it/warp.rs` measures both.

## How it works

- A region keeps the source file, the bars that ran along it when Warp came on, and its markers in its
  [extension data](extensions.md) (`warp.region`). The track has `warp.track`, the session the transients of each source
  (`warp.transients`).
- `warp::follow` (`crates/engine/src/warp/follow.rs`) runs after every edit, in the same undo step. Where the timing
  asked for differs from the recording's, it renders a file and the region plays that, as after any other process. Where it
  doesn't, the region plays the recording itself. So playback, bounce, export and drawing need to know nothing about Warp,
  and the audio thread has no part in it.
- The rendered file covers the whole recording up to ten minutes, and 30 seconds around the region above that. Trimming a
  region outward shows warped audio.
- Quantize is the region parameters `grid`, `swing` and `strength` ([region parameters](region-parameters.md)). It moves
  transients. Markers placed by hand and the region's ends hold. A transient that would stretch the audio next to it beyond
  four times, or below a quarter, stays.
- Warp off plays the recording and keeps the markers for when it comes on again.

## In the tracks

`W` or Command-F (`studio.warp_view`) shows Warp: a switch and the algorithm in each audio track's header, and lines on the waveforms of
tracks with Warp on.

| | |
|---|---|
| Thin line | A transient |
| Line with a foot | A transient that Quantize moved |
| Line with a head | A marker |
| Drag between two transients | Moves that moment; the transients on both sides get markers and stay |
| Drag a transient's upper half | Moves it; the audio stretches up to the next markers or the region's ends |
| Drag its lower half | Moves it; the transients next to it get markers and stay |
| Drag a marker | Moves it between the markers around it |
| Double-click | Adds a marker, or removes the one there |
| Option-click, Option-drag | Adds or removes a transient, corrects its place |
| Left, Right | From line to line, on a focused region |
| Shift-Left, Shift-Right | Moves the line picked by 5 ms |
| Enter, Delete | Makes a marker there; removes the marker or the transient |

Drags go to the grid when the tracks snap. Trimming, fades and moving a region stay at its edges and its name. The inspector
has Quantize, Swing and Strength, and a switch for the region alone.

## Stretching a region

Drag a region's start or end with **Option** held (`arrange.stretch`): everything in it is stretched up to the pointer, and
the tag shows how long it is now in percent. Audio goes through the track's Warp algorithm with its pitch kept (Speed moves
the pitch), and turns Warp on for a track that has it off, as Tune does. It can be made as short as a quarter and as long as
four times the recording, however many drags that takes. Notes, controllers and the performance kept by Quantize move in
the same proportion. Several selected regions are stretched as much as the one dragged. With automation shown in the lane,
Option at the end loops, as before. A pattern region's steps don't stretch: it becomes ordinary notes, and says so.

## Commands

`warp.track`, `warp.region`, `warp.get`, `warp.detect`, `warp.transient_add`, `warp.transient_move`,
`warp.transient_remove`, `warp.marker_move`, `warp.marker_remove`, `warp.reset`, `warp.slice`: `engine.commands` documents
their parameters. They run headless. Positions in the source are samples of the recording.

## Rendering beside the window

`crates/engine/src/deferred.rs` and `crates/ui-egui/src/rendering.rs`. With `Engine::defer_renders` on, an edit that needs
audio is set aside: the document stays as it is, and the work it needs goes to a thread. When the audio is there the same
command runs again on the document of that moment and finds it made, so there is one undo step and the result is what a
headless run gives. Edits made meanwhile that need no audio go in at once; those that do wait in line. A newer tick of the
same drag replaces the one that waits. Undo or Cancel drops an edit that waits. Requests over the control channel are
answered when their edit is made. The browser has no threads: there the window waits.

For a stereo recording of four minutes in a release build on four cores: 0.2 s (slicing), 0.5 s (rhythmic, polyphonic),
2.1 s (speed), 3.1 s (monophonic), 2.8 s (all notes tuned). The window itself is held up for about 50 ms, when the audio
joins the session. Finding the transients takes 0.15 s, once.

The operations of the Audio File tab and *Detect Transients Again* run beside the window in the same way. For a long
recording in a saved session that includes writing the changed file; a cancelled edit takes its file away again.

## Limits

- Each change renders the region again. The time goes with the length of the recording, not of the change. In the window
  that runs beside it, with a card for its progress and **Cancel** (`render.cancel`); headless, the command returns when it
  is done. See [Rendering beside the window](#rendering-beside-the-window).
- The regions of a take folder play as they were recorded: they don't follow the bars and take no markers or Tune, and the
  commands say so. **Flatten** the folder first. A warped region packed into a folder keeps the sound it had.
- Undo keeps the rendered audio of each step in memory.
- MIDI regions don't move when the tempo changes; warped audio regions do.
- Transients of one source are shared by every region that plays it. Those edited by hand don't come along to another
  session: they are detected again there.
- A region whose speed was already changed by the clip's own stretch can't be warped.
- The repeats of a looped region show no lines. Edit the region that loops.
- When another process replaces the region's audio, its markers go: they belonged to the audio before.
