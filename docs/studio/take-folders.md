# Take folders and comping

Recording over a region, or recording in cycle, stacks the passes into a **take folder**. The
track plays the **comp**: the stretches picked from the takes, joined with crossfades.

## Recording

In the Studio layout, audio and MIDI recorded over existing material go into a take folder. What
was already there becomes the first take and the newest take plays. **Take Recording** (in the
folder menu and the region menu) or `take.preferences` changes that:

- Audio: take folder, or a new playlist (what the other layout does).
- MIDI: replace, take folder, merge into one region, or new track.
- Comp crossfade length, 0 to 500 ms (10 ms to start with). MIDI joins do not fade.

A headless engine keeps the playlist behaviour unless `take.preferences` says otherwise.

## In the tracks area

The folder's first region carries a triangle, which opens the take lanes under the track, and a
menu showing the number of takes. A double-click on the folder, or Control-F or Option-F on the selected folders (or
those of the selected tracks), opens and closes the take lanes.

| Do this on a take lane | Result |
| --- | --- |
| Drag across | That stretch plays this take |
| Drag the edge of a lit stretch | The join or end of the comp moves |
| Click, or Return on the focused lane | The whole take plays |
| Shift+click or Shift+Return | This take plays over the time selection |
| Right-click, or the take's name at the left | Use, mute, delete, rename, colour |

Lit, outlined stretches are the ones that play. With **Edit Takes** on (folder menu), dragging a
take moves its material and dragging its ends trims it, leaving the comp's joins where they are.

The folder menu also saves the comp under a name and chooses, renames, duplicates and deletes saved
comps; **Flatten** leaves the comp as ordinary regions; **Flatten and Merge** renders it into one;
**Unpack Takes to New Tracks** puts each take on its own track. **Send Comp to New Track**, and **Send Take to New
Track** in a take's menu, copy one of them to a track of its own and leave the folder as it is (`take.to_track`). **Pack Into Take Folder** in the
region menu turns overlapping selected regions of one track into takes.

Moving, copying, deleting and splitting treat the folder as one region. A split makes two folders
that are comped separately.

## How it works

The comp is made of ordinary regions on the track, so playback, bounce and export need nothing
special and sound the same. The takes and saved comps are kept in the session's extension data and
follow undo. A folder shared by copies or by the halves of a split gets its own data the first time
one of them is changed.

## Commands

All are undoable and work headless. `clip` is any region of the folder; positions are on the
timeline, in samples.

`take.get`, `comp.set`, `comp.use`, `comp.move_edge`, `comp.save`, `comp.select`, `comp.rename`,
`comp.duplicate`, `comp.delete`, `take.rename`, `take.color`, `take.mute`, `take.delete`,
`take.move`, `take.trim`, `take.flatten`, `take.flatten_merge`, `take.unpack`, `take.pack`,
`take.preferences`, `take.open` (shows the lanes; not an undo step).

```
soundcraft-cli run --demo --cmd 'take.preferences={"audio":"folder"}' --cmd 'take.get={}'
```

## Not supported

- A folder comped from several regions cannot loop live. Dragging its loop corner repeats it as
  independent copies.
- Warp and Tune leave the regions of a folder alone; flatten it to use them.
- Video regions, and locked regions, cannot be packed into a folder.
- Take lanes and comping are drawn in the Studio layout only. The other layout shows the comp as
  regions.
- A folder holds at most 64 takes and 64 saved comps.
- Turning Edit Takes on is not a command; `take.move` and `take.trim` do the edits headless.
