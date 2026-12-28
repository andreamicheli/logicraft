# The Clip Grid

A grid of cells beside the tracks area, or in place of it, for building a song live. A row is a track, a column is a
*scene*. A cell holds an audio or a MIDI region (pattern regions too) and starts and stops in time with the others.
Code: the player `crates/mix/src/grid*`, the document and the commands `crates/engine/src/grid.rs`, `grid_take.rs` and
`cmd/grid.rs`, the window `crates/ui-egui/src/studio/clip_grid*`, the record pass `crates/ui-egui/src/app/cell_take.rs`.

## Using it

- **Show it**: the two buttons in the local bar, or Option-B for the grid and Option-N for the tracks area. One of the
  two always stays. The edge between them drags.
- **Start and stop**: click the middle of a cell, or press Return on it. A click on an empty cell stops its track. What waits for its beat blinks and has a ring. A
  scene's button in the bottom row starts its column; tracks without a cell there stop theirs. *Stop All* is at the left.
- **Queue for Play**: Option-click the middle of a cell, or press Option-Return for the selected ones. They get a still ring
  with four dots and start together with the next Play, at the global quantize value. The same again takes them back.
  *Start Queued Cells Now* in the context menu doesn't wait for Play.
- **Cells or regions**: a track plays one or the other. Starting a cell switches the track; the button beside the cells,
  or the arrow at the start of its dimmed lane, switches back. *All to Regions* does it for every track.
- **Fill a cell**: drag a loop from the Loop Browser or a region from the tracks area onto it (a region is copied); a loop
  or a region dropped below the last track makes one of its kind. Files from outside the app are dropped the same way, and
  so are those of the File Browser's *All Files*. Command-Shift-I asks for a file for the selected cell. Without dragging: the cell's context menu, and *Copy to the Clip Grid* in a
  region's. Double-click an empty cell of a MIDI or instrument track, or press Return on it, for a new region in its editor:
  a pattern where the track has pattern cells already, else MIDI, and the other one with Option.
- **Fill a scene**: choose several loops in the Loop Browser (Cmd-click, or Shift with the arrows) and drop them on a scene.
  Each goes to the next track of its kind that is empty there, or to a new one. The menus of a cell and of a scene do it, too.
- **Scenes**: the menu of a scene's button has *Duplicate Scene* and *Capture Playing Cells to a New Scene*, which copies what
  plays now, whichever scenes it came from. *New Scene from the Cycle Range*, *from the Selection* (what the Marquee tool
  chose, on its tracks) and *from Section* (of the arrangement track) copy that part of the song, one cell a track.
  *Quantize Start* gives a scene a value of its own, for all its cells.
- **Move cells**: drag, with Option to copy. Dragged onto a lane, a cell becomes a region at the start of that bar; below the last track it
  gets a new one. The
  context menu has Cut, Copy, Paste, Duplicate, *Move to Scene* and *Copy to the Tracks at the Playhead*.
- **Copy and paste**: Command-C, Command-X and Command-V are shared with the tracks area. A cell pastes there as a region
  that plays one round of it, and copied regions paste into cells, one scene after another.
- **Select several**: Command- or Shift-click, or Shift with the arrows. Return then starts and stops all of them, and
  Delete takes them away.
- **Edit**: double-click opens the piano roll, the Step Sequencer or the audio editor. Over the ruler there, two handles are the start and
  the end of the cell: drag them, or the band between them, or press Left and Right on one. They go in sixteenths, or freely with
  Control-Shift. *Turn Pattern into Notes* in a pattern cell's menu makes a MIDI cell of it. The inspector's *Cell* section has:

| Setting | Values |
|---|---|
| Loop | on or off |
| Fit Tempo | for audio: the cell keeps its length in bars when the tempo changes, rendered from the original file |
| Length, Start | in bars, beats and sixteenths; Start is where in the region the cell begins |
| Quantize | global, off, 1/16 to 8 bars, or at the end of the playing cell's round (without one, at the next bar). The global one (1 bar at first) is the *Start* menu over the grid |
| Play Mode | Start/Stop, While Held (a gate), Start Again (a retrigger). With Loop off a cell is a one-shot |
| Then, After Bars | what follows once the cell has played for so many bars: play on, stop, start again, or the next, the previous, the first or another cell of the track. Which other one is always the same for a place in the song, so a bounce repeats what was heard |
| Play From | the start, where it stopped last, where the playing cell of the track is, or where the playhead is, as if the cell had played from the start of the song |

- **By keyboard**: Tab reaches the grid once, the arrows go from cell to cell, Return starts and stops the
  selected cells (hold it for *While Held*), Delete empties them. Anywhere else Return goes to the start of the song.
- **Look**: discs, whose turn is the cell's length, or thumbnails; the button next to the *Start* menu. Rows too low for a
  disc show a thumbnail or only the name.

## Pads

The *Pads* menu over the grid lays a block of notes of a MIDI controller over the first tracks and scenes: 4 × 4 or 8 × 8 from
C1 (note 36), or 8 × 8 with rows 10 or 16 notes apart. *Assign MIDI Pad...* in the menu of a cell, a scene or a track's stop
button waits for one pad and gives it that place. A pad starts whatever cell is in its place, on any channel; on an empty
cell of a record-enabled track it records. The assignments are part of the session. A note that is a pad is not played or
recorded by any track, and it works with every MIDI input that is on in Playback Engine.

## Recording

- **Into a cell**: record-enable one or more tracks. Their empty cells get a red button. Each track that is empty in that
  scene records into its own cell: the cell begins at the next line of the
  quantize value (at once when stopped) and ends at the line after the second press. The context menu has set lengths. The
  finished cell plays on without a gap in time. The regions of the track stay as they are, and Undo takes the cell back.
- **One round of a scene**: *Copy Scene to the Tracks at the Playhead* in its context menu. *Insert Scene into the Tracks at the
  Playhead* makes room for it first: all that comes later moves on by its length.
- **A performance**: the red button over the grid. What the cells play until it is pressed again is written into the
  tracks area as regions, to the sample.
- **Into a file**: the *Clip Grid* row of the Bounce dialog plays a scene along with the tracks area.

## Commands

`grid.get` reads everything, with what plays. Document commands are undoable: `grid.set_quantize`, `grid.scene_add`,
`scene_remove`, `scene_rename`, `scene_move`, `scene_duplicate`, `grid.cell_new`, `cell_from_region`, `cell_from_file`,
`cell_set`, `cell_move`, `cell_clear`, `cell_to_tracks`, `cut`, `paste`, `scene_fill`, `scene_capture`, `scene_set`, `scene_from_range`, `scene_to_tracks`, `pad_set`,
`pads_fill`, `pad_clear`. `grid.copy` changes only the clipboard. Playing is transport state and is not undoable either:
`grid.launch`, `trigger`, `launch_scene`, `queue`, `queue_start`, `stop`, `stop_all`, `activate`, `pad`; `grid.record_cell` and `grid.record` record. These need the app's audio
engine and say so without it. The window's own: `studio.clip_grid`, `studio.tracks_area`, `studio.clip_grid_style`, `studio.cell_file_dialog`.

Two work anywhere, and always give the same result: `grid.render` plays a list of launches into a WAV file, `grid.perform`
writes it as regions. `file.bounce_mix` takes the same `launches` and mixes them with the tracks area. A cell can be given by
its name where only one has it. [A whole song made with commands](examples/electronic-track.txt) uses a scene, too.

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

- Cells take the tempo at the start of the song. Tempo changes later in the song move their lines, but don't stretch them.
- An audio cell that doesn't loop, or whose file has no tempo that could be found, keeps its speed (*Fit Tempo* is off).
- A pad's note reaches the grid with the next frame of the window. With a quantize value that makes no difference; with it off, a
  cell starts up to a frame late. Pads have no lights: nothing is sent back to the controller.
- After Stop, the cells that played wait for Play. A change of the sample rate or of the audio device stops them. The last
  stop is remembered for 16 cells a track.
- A frozen track plays its render, so its cells don't start: a scene passes it over and says so. A track whose cells play
  can't be frozen.
- With a Cycle whose length isn't a multiple of the cell's, cells keep their own beat across its end.
- Recording into cells needs Cycle and Destructive Record off. The pass is a normal one:
  stopped before the cell begins, it stays on the track as a region. Notes played ahead of the first beat are cut. Take
  recovery after a crash gives back a region, not a cell.
- A performance has one region for each round, without the 4 ms fades; a pattern region cut at its front no longer follows
  its pattern.
- Further automation lanes show only with the tracks area.
- The start and end of a pattern cell aren't in the Step Sequencer, whose length is the pattern's: they are in the inspector.
