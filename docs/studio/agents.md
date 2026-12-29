# The Studio without a window

Everything a session holds can be made with commands, through `soundcraft-cli` or its [MCP server](../mcp.md).
[`examples/electronic-track.txt`](examples/electronic-track.txt) builds a 34-bar track from nothing: a drum pattern, a sampler
that plays slices of its own bounce, a synth with a chord MIDI effect, a bass that ends in a take folder, a break with a Warp
edit, filter and volume automation, sends to a reverb, a scene of the Clip Grid, the bounced song, and how it measures. In an
empty folder:

```sh
soundcraft-cli script electronic-track.txt --save track.scraft
```

An MCP client sends the same commands in one `batch`, with paths in its write root.

## Good to know

- Tracks, regions (`clip`, `clips`) and cells (`cell`, `cells`) go by id or by name. A name that several regions have is
  refused, with their ids. The repeats of a looped region count as that region. A take goes by its number or name.
- Positions are samples, or text: `"17|1|000"` is bar 17. Notes in a MIDI region count in ticks from its start, 960 to a quarter.
- `soundcraft-cli commands TEXT` finds a command, `describe ID` has its parameters. A parameter that a command doesn't have is
  refused with the nearest it does, and nothing is changed.
- A step of a pattern is silent until it is `on`.

## Recipes

Each is a script for `soundcraft-cli script`; over MCP the same lines are the calls of a `batch`, the name before `=` being
the call's `as`. [cli.md](../cli.md#replies-in-scripts) has the rules of `$name`.

**Read a session before touching it.** `session.describe` tells it as music: tempo, key, chords, sections, and each track with
its role (a guess, and `role_from` says from what), instrument, effects, range of notes and levels. `next_offset` goes back in
as `offset` until it is null. `session.inspect`, a method of the control channel and a tool of the MCP server, has the raw rest.

```
session.describe {"limit": 20}
```

**Build on what a command made.** No id has to be known beforehand:

```
keys = track.new {"name": "Keys", "kind": "instrument", "instrument": "subtractive_synth"}
part = midi.new_clip {"track": "$keys.tracks.0", "start": "1|1|000", "end": "5|1|000", "notes": [{"pitch": 57, "length_ticks": 3840}]}
arrange.loop {"clip": "$part.clip", "until": "17|1|000"}
```

**Try something that can be taken back.** A `batch` with `"one_undo_step": "New chorus"` is one step of Undo. When a call in
it fails, nothing of it stays, and the error says which call it was and why.

**Set a sound without guessing.** These list names, ranges, units, choices and defaults, with nothing on a track yet:

```
mix.plugin_params {"plugin": "eq_7band"}
midifx.list_types {}
controls.get {"plugin": "subtractive_synth"}
patch.params {"name": "Arp Runner"}
```

**Comp from versions made one after another.** Any regions and files can be takes:

```
a = midi.new_clip {"track": "Keys", "name": "Plain", "start": "17|1|000", "end": "19|1|000", "notes": [{"pitch": 57, "length_ticks": 3840}]}
b = midi.new_clip {"track": "Keys", "name": "Busy", "start": "21|1|000", "end": "23|1|000", "notes": [{"pitch": 57}, {"pitch": 60, "start_ticks": 960}, {"pitch": 64, "start_ticks": 5760}]}
both = take.add {"takes": [{"clip": "$a.clip", "name": "Plain"}, {"clip": "$b.clip", "name": "Busy"}]}
comp.set {"clip": "$both.clip", "take": "Plain", "from": "17|1|000", "to": "18|1|000"}
```

**Listen with numbers.** `audio.analyze` measures the mix, or a bounce given as `path`: loudness as a whole and by section,
peaks and clipping, how the energy lies over the spectrum, stereo. `findings` says in words what is likely wrong. With `tracks`
it also measures each of them alone, which tells what fills a band or buries the rest.

```
audio.analyze {"start": "17|1|000", "end": "19|1|000", "tracks": ["Keys"]}
```

A change is worth keeping when a second analysis shows what was meant: a bass brought down is a lower `share_db` in `sub` and
`bass`, not only a moved fader. The numbers don't tell whether the music is good.

**Play the Clip Grid live.** In the open window, once the person has let agents in
(*Preferences › AI Agents › Let AI agents use this window*, off until they do), `grid.launch`, `grid.trigger`,
`grid.launch_scene` and `grid.stop_all` start and stop cells as clicks do, on the bar or whatever `quantize` says, and
`grid.get` tells what plays and what waits. Launching is no edit, so Undo passes over it. Without a window `grid.render` and
`grid.perform` play a list of `launches` instead.

## What is missing

- `audio.analyze` measures at most an hour, with each track in `tracks` counted, and leaves the Clip Grid out: measure what
  `grid.render` wrote. It knows nothing of notes, chords or words in audio.
- An outside plugin (CLAP, VST3, Audio Unit) has to be installed and found by the scan for its parameters to be listed.
- A role in `session.describe` is a guess from names, icons, instruments and notes, and its key is the key signature: where none
  is set it says so, and `pitch_classes` has the notes that are used.
- A batch that is one undo step can't open, save, export or bounce: those are calls of their own.
