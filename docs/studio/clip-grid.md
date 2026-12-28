# The Clip Grid

A grid of cells beside the tracks area, or in place of it, for building a song live. A row is a track, a column is a
*scene*. A cell holds an audio or a MIDI region (pattern regions too) and starts and stops in time with the others.
Code: the player `crates/mix/src/grid*`, the document and the commands `crates/engine/src/grid.rs`, `grid_take.rs` and
`cmd/grid.rs`, the window `crates/ui-egui/src/studio/clip_grid*`, the record pass `crates/ui-egui/src/app/cell_take.rs`.

## Using it

- **Show it**: the two buttons in the local bar, or Option-B for the grid and Option-N for the tracks area. One of the
  two always stays. The edge between them drags.
- **Start and stop**: click the middle of a cell, or press Enter on it. What waits for its beat blinks and has a ring. A
  scene's button in the bottom row starts its column; tracks without a cell there stop theirs. *Stop All* is at the left.
- **Cells or regions**: a track plays one or the other. Starting a cell switches the track; the button beside the cells,
  or the arrow at the start of its dimmed lane, switches back. *All to Regions* does it for every track.
- **Fill a cell**: drag a loop from the Loop Browser or a region from the tracks area onto it (a region is copied); a loop
  dropped below the last track makes one. Without dragging: the cell's context menu, and *Copy to the Clip Grid* in a
  region's. Double-click an empty cell of a MIDI or instrument track for an empty region.
- **Move cells**: drag, with Option to copy. Dragged onto a lane, a cell becomes a region at the start of that bar. The
  context menu has Cut, Copy, Paste, Duplicate, *Move to Scene* and *Copy to the Tracks at the Playhead*.
- **Edit**: double-click opens the piano roll, the Step Sequencer or the audio editor. The inspector's *Cell* section has:

| Setting | Values |
|---|---|
| Loop | on or off |
| Length, Start | in bars, beats and sixteenths; Start is where in the region the cell begins |
| Quantize | global, off, 1/16 to 8 bars. The global one (1 bar at first) is the *Start* menu over the grid |
| Play Mode | Start/Stop, While Held, Start Again |
| Play From | the start, where it stopped last, or where the playing cell of the track is |

- **By keyboard**: Tab reaches the grid once, the arrows go from cell to cell, Enter starts and stops (hold it for *While
  Held*), Delete empties the cell.
- **Look**: discs, whose turn is the cell's length, or thumbnails; the button next to the *Start* menu. Rows too low for a
  disc show a thumbnail or only the name.

## Recording

- **Into a cell**: record-enable one track. Its empty cells get a red button: the cell begins at the next line of the
  quantize value (at once when stopped) and ends at the line after the second press. The context menu has set lengths. The
  finished cell plays on without a gap in time. The regions of the track stay as they are, and Undo takes the cell back.
- **One round of a scene**: *Copy Scene to the Tracks at the Playhead* in its context menu.
- **A performance**: the red button over the grid. What the cells play until it is pressed again is written into the
  tracks area as regions, to the sample.

## Commands

`grid.get` reads everything, with what plays. Document commands are undoable: `grid.set_quantize`, `grid.scene_add`,
`scene_remove`, `scene_rename`, `scene_move`, `scene_duplicate`, `grid.cell_new`, `cell_from_region`, `cell_from_file`,
`cell_set`, `cell_move`, `cell_clear`, `cell_to_tracks`. Playing is transport state and is not: `grid.launch`, `trigger`,
`launch_scene`, `stop`, `stop_all`, `activate`; `grid.record_cell` and `grid.record` record. These need the app's audio
engine and say so without it. The window's own: `studio.clip_grid`, `studio.tracks_area`, `studio.clip_grid_style`.

Two work anywhere, and always give the same result: `grid.render` plays a list of launches into a WAV file, `grid.perform`
writes it as regions.

```sh
soundcraft-cli run --demo --cmd 'grid.cell_new={"track":"Keys","scene":1,"kind":"pattern"}' \
  --cmd 'grid.render={"path":"/tmp/grid.wav","start":0,"end":"9|1|000","launches":[{"scene":1}]}'
```

## How it is kept and played

- A cell is a clip on a playlist of its track that isn't the active one, with the extension `grid.cell`; scenes and the
  global quantize are the session extension `grid` (see [extensions](extensions.md)). So its audio is saved, collected and
  relinked as any other. A build without the grid shows a playlist called *Clip Grid* and keeps it.
- Launches reach the audio thread through a queue of atomics. A block never crosses a start, a stop or the end of a
  round, so all of them are exact to the sample. Audio starts and stops with a fade of 4 ms.

## Limits

- Cells play without Clip Effects, and the MIDI offset of a track doesn't move them.
- An audio cell is fitted to the tempo when it is made, by the same conform as a loop; it doesn't follow later changes of
  the tempo.
- A bounce holds the tracks area alone. For the grid use `grid.render`, or record a performance first.
- After Stop, the cells that played wait for Play. A change of the sample rate or of the audio device stops them. The last
  stop is remembered for 16 cells a track.
- With a Cycle whose length isn't a multiple of the cell's, cells keep their own beat across its end.
- Recording into a cell takes one record-enabled track, with Cycle and Destructive Record off. The pass is a normal one:
  stopped before the cell begins, it stays on the track as a region. Notes played ahead of the first beat are cut. Take
  recovery after a crash gives back a region, not a cell.
- A performance has one region for each round, without the 4 ms fades; a pattern region cut at its front no longer follows
  its pattern.
- Files dragged in from outside the app go to the tracks area only, and further automation lanes show only with it.
