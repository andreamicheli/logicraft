# Studio layout: key commands

The keys of the main window while the Studio layout is up. They live in `crates/ui-egui/src/studio/keys.rs`; each one
names a command without parameters, so *Setup › Keyboard Shortcuts* (Option-K) lists them under *Studio* and can give
any of them another key, and `ui.shortcut {command, shortcut}` does the same for agents. The order on a key press:

1. keys the person gave to a command,
2. the table below,
3. the defaults of the classic layout, where the table leaves the key free.

With the pointer over the piano roll the arrow keys are the notes'. In a text field every key is text.

Keys are written as on a Mac. Off a Mac, Command is Ctrl and the Control keys do not exist.

The piano roll has [keys of its own](piano-roll.md#tools), and so has the [step sequencer](patterns.md#keys-of-the-cursors-row).
While musical typing or step input is on, the letters play notes instead.

## Italian keyboard

Letters go by the letter typed. The comma, the period and their Shift chords are in the same place as on a US keyboard;
Shift types `;` and `:` there, which is recognised. Nothing in the table needs a bracket, a slash, a backslash or a
backtick, because those take a modifier (or are missing) on an Italian Mac keyboard. What the classic layout has on
brackets is reached like this:

| Classic key | On the Italian keyboard, in this layout |
|---|---|
| Command-`[` and Command-`]` (zoom) | Command-Left and Command-Right |
| Command-Option-`[` and `]` (waveform height) | no key by default: View > Taller Waveforms, Lower Waveforms |
| Option-`[` (play the selection) | Shift-Space |

## Transport

| Key | What it does | Command |
|---|---|---|
| Space | Play or stop | `transport.toggle` |
| Shift-Space | Play the selection | `transport.play_selection` |
| R | Record | `transport.record` |
| Shift-R | Keep what was just played | `event.retrospective_record` |
| Return | To the start; on a cell of the [Clip Grid](clip-grid.md), the selected cells | `transport.rtz`, `grid.trigger` |
| `,` / `.` | Back / forward one bar | `studio.bar_back`, `studio.bar_forward` |
| Shift-`,` / Shift-`.` | Back / forward eight bars | `studio.bars_back`, `studio.bars_forward` |
| C | Cycle on or off | `studio.cycle` |
| Command-U | Cycle round the selection | `studio.cycle_selection` |
| Shift-Command-`,` / `.` | Move the cycle by its length | `studio.cycle_back`, `studio.cycle_forward` |
| Command-K | [Musical typing](piano-roll.md#musical-typing): the computer keyboard plays | `studio.musical_typing` |
| K / Shift-K | Metronome / count-in | `options.click`, `options.countoff` |

## Panes and view

| Key | What it does | Command |
|---|---|---|
| Y, I, B | Library, Inspector, Quick Controls | `studio.library`, `studio.inspector`, `studio.quick_controls` |
| X, E, P | Mixer, Editors, Piano Roll | `studio.mixer`, `studio.editors`, `studio.piano_roll` |
| O, F, D | Loop Browser, File Browser, List Editors | `studio.loop_browser`, `studio.file_browser`, `studio.list_editors` |
| G, A, W | Global Tracks, automation, Warp | `studio.global_tracks`, `studio.automation_view`, `studio.warp_view` |
| Option-', Option-, / . | New marker at the playhead; previous and next marker | `studio.new_marker`, `markers.previous`, `markers.next` |
| Option-B, Option-N | [Clip Grid](clip-grid.md), tracks area | `studio.clip_grid`, `studio.tracks_area` |
| Command-Left / Right | Zoom out / in along the time | `view.zoom_out`, `view.zoom_in` |
| Command-Up / Down | Tracks lower / taller | `studio.tracks_lower`, `studio.tracks_taller` |
| Z | Fit the selection, or everything; again: back | `studio.zoom_fit` |
| Control-Z | The selected tracks tall; again: as they were | `studio.zoom_focused_track` |
| Command-G | Snap on or off | `studio.snap` |
| Q | Quantize the selected MIDI regions with the grid last used | `region.quantize` |
| T | Tool menu at the pointer; its letters choose, T again is the Pointer | `studio.tool_menu` |
| Option-C, Option-K, Command-`,` | Colors, Keyboard Shortcuts, Preferences | `window.color_palette`, `window.shortcuts`, `setup.preferences` |

In the tool menu: T Pointer, P Pencil, E Eraser, X Text, I Scissors, G Glue, M Mute, Z Zoom, A Fade, W Automation
Curve, R Marquee, N Gain.

## Selecting

| Key | What it does | Command |
|---|---|---|
| Left / Right | The region before / after on the track | `studio.previous_region`, `studio.next_region` |
| Shift-Left / Right | The same, added to the selection | `studio.add_previous_region`, `studio.add_next_region` |
| Up / Down | The track above / below, with its regions | `studio.track_above`, `studio.track_below` |
| Command-A, Option-Shift-D | Everything, nothing | `edit.select_all`, `edit.select_none` |
| Shift-I | What is not selected | `studio.select_invert` |
| Shift-F, Option-Shift-F | What follows: everywhere, on the same track | `studio.select_following`, `studio.select_following_on_track` |
| Shift-L, Shift-M, Shift-O | Regions in the cycle, muted, overlapped | `studio.select_in_cycle`, `studio.select_muted`, `studio.select_overlapped` |
| Shift-U, Shift-C | Regions without notes, of the same color | `studio.select_empty`, `studio.select_same_colour` |

## Regions

| Key | What it does | Command |
|---|---|---|
| Command-Z, Shift-Command-Z | Undo, redo | `edit.undo`, `edit.redo` |
| Option-Left / Right | Move by a grid step | `studio.nudge_left`, `studio.nudge_right` |
| Option-Shift-Left / Right | Shorter / longer by a grid step | `studio.shorten`, `studio.lengthen` |
| Option-Up / Down | Notes a semitone up / down; with Shift an octave | `studio.transpose_up` and the like |
| L | Loop up to the next region, or stop looping | `studio.loop_regions` |
| Command-L | Loop a number of times | `clip.loop` |
| Command-R | Repeat once | `studio.repeat` |
| Command-Option-R | Repeat Multiple: copies or aliases; auto, bar or beat spacing | `studio.repeat_dialog` |
| Command-Option-Left / Right | Start / end of the selected regions to the playhead | `region.set_edge` |
| Command-T, Command-J | Split at the playhead, join | `studio.split`, `arrange.join` |
| Control-B | Bounce in place: the selected regions or tracks to audio | `studio.bounce_in_place` |
| Control-M, Shift-N | Mute, rename | `edit.mute_clips`, `clip.rename` |
| Delete | Delete | `edit.clear` |

## Tracks

| Key | What it does | Command |
|---|---|---|
| M, S, Control-R, Control-I | Mute, solo, record enable, input monitoring | `mix.mute`, `mix.solo`, `mix.record_arm`, `mix.input_monitor` |
| Option-Command-N | New tracks, with a dialog: audio, software instrument, sampler or drum pattern, with input, output and a library patch | `studio.new_tracks_dialog` |
| Option-Command-A / S / X | New audio / software instrument / MIDI track | `studio.new_audio_track`, `studio.new_instrument_track`, `studio.new_midi_track` |
| Command-D, Option-Shift-Command-D | A track set up like this one, empty / with its content | `studio.duplicate_track`, `studio.duplicate_track_content` |
| Shift-Return | Rename the track | `studio.rename_track` |
| Option-Command-T | Find a track | `track.scroll_to` |
| Command-Delete, Shift-Command-Delete | Delete the track, every track without regions | `track.delete`, `studio.delete_unused_tracks` |

## Commands without a key

*Keyboard Shortcuts* also lists these, to be given one: the single tools (`studio.tool_pencil` and the like), nudging by
a beat or a bar (`studio.nudge_beat_left` and the like), `studio.toolbar`, `studio.notes` and `studio.step_sequencer`.
