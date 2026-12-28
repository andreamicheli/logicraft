# The Studio without a window

Everything a session holds can be made with commands, through `soundcraft-cli` or its [MCP server](../mcp.md).
[`examples/electronic-track.txt`](examples/electronic-track.txt) builds a 32-bar track from nothing: a drum pattern, a sampler
that plays slices of its own bounce, a synth with a chord MIDI effect, a bass, a break with a Warp edit, filter and volume
automation, sends to a reverb, a scene of the Clip Grid, and the bounced song. In an empty folder:

```sh
soundcraft-cli script electronic-track.txt --save track.scraft
```

An MCP client sends the same commands in one `batch`, with paths in its write root.

## Good to know

- Tracks, regions (`clip`, `clips`) and cells (`cell`, `cells`) go by id or by name. A name that several regions have is
  refused, with their ids. The repeats of a looped region count as that region.
- Positions are samples, or text: `"17|1|000"` is bar 17. Notes in a MIDI region count in ticks from its start, 960 to a quarter.
- `soundcraft-cli commands TEXT` finds a command, `describe ID` has its parameters, `mix.plugin_params` those of a plugin.
- A step of a pattern is silent until it is `on`.

## What is missing

- Takes can't be made without recording, as no command puts one region over another: `take.pack` and the `comp.*` commands
  work on sessions that have overlaps or takes already.
- A parameter that a command doesn't know is ignored without a word, so a slip in its name goes unnoticed.
- A script can't use the reply of an earlier line. Names stand in for ids; transients and note indices have to be known.
- Playing cells live, `grid.launch` and the like, needs the window. `grid.render`, `grid.perform` and the `launches` of
  `file.bounce_mix` don't.
- `mix.plugin_params` needs the plugin on a track: there is no listing of a plugin's parameters by its id alone.
