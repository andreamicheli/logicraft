# Big sessions, missing files and plugins that crash

## Measuring

`cargo xtask bench window` runs the real window, without opening one, on a session of 60 tracks, 2000 regions, 40 plugins
and 50 000 notes, at 1728 x 1117 points and two pixels a point. It prints the CPU time of a frame while nothing happens,
while scrolling, zooming, dragging and with the editors open, how often the window asks to be drawn when it is left alone
and while it plays, the share of the audio callback's time that the mix takes, and how long saving and opening take.
`--tracks`, `--regions`, `--plugins`, `--notes`, `--frames`, `--size` and `--only NAME` change it. The graphics card's part
isn't measured, only how many triangles it gets. The times are for comparing two builds on one computer; no test asserts
them.

What a frame would otherwise make again is kept: the shapes of waveforms (`waveform/cache.rs`), the notes of a region as
one mesh, region names cut to their width (`name_fit.rs`) and the menus. Only what is in sight is drawn.

## Work that is not on the window's thread

Commands that render audio or write long files (Reverse, processing, Consolidate, Freeze, Commit and others: the list is in
`crates/engine/src/whole.rs`) run on a copy of the engine on a thread of its own. The window goes on, a card shows how far
it is, and Cancel or Undo drops the edit with the files it made. Short ones, and all of them in the CLI, answer at once.

Opening reads on a thread of its own too, and so does the autosave, also during playback. **Save does not:** the first save
of a session whose audio was never written (imports made before it) writes that audio while the window waits, some seconds
for each gigabyte. Later saves write only what is new. Making separate elastic properties of a region still renders on the
window's thread as well.

## Missing audio

A session whose audio files are gone opens, and the **Missing Audio** window (SoundCraft menu, `window.missing_audio`) lists
them. *Locate…* names one file, *Search a Folder…* looks for all of them below a folder. `media.relink {path, source?}` does
the same without the window; its reply says which are back (`brought_online`), which found file did not fit and why
(`failed`), and which are `still_missing`. A file has to have the length, rate and channels the session expects. Of several
files with the same name the one whose folders are named alike is taken; when that doesn't decide it, none is.

## Plugins that crash or hang

Plugins are scanned in a process of their own. A plugin that ends the program, or hangs until it is forced to quit, is named
the next time it starts, and is **kept off** for that run: the session opens, the slot says so, and the plugin's settings stay
in the session. *Use It Again* in the notice, or `plugins.hold_back {plugin, format, value: false}`, loads it. This lasts
until SoundCraft quits: the next start tries the plugin again.

## Trackpad

| Gesture | Tracks, piano roll, audio editor |
|---|---|
| Two fingers | Scroll both ways, with the system's momentum; over the tracks a swipe keeps to one direction |
| Pinch, or Command and two fingers | Zoom the time around the pointer |
| Option and two fingers along | Zoom the time around the pointer |
| Option and two fingers up or down | Zoom the rows: track height, key height |
| Option and pinch | Zoom the rows |

A swipe that began with Option goes on zooming until it ends, also when the key is let go. The mixer scrolls sideways with
two fingers. Ruler, headers and lanes are placed after the gesture is taken, in the same frame. Code: `studio/wheel.rs`.
