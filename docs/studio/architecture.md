# The Studio layout

One window: the tracks in the middle, panes that open round them. `ui.layout {"layout": "studio"|"classic"}` (View >
Interface Layout) switches between it and the Edit and Mix windows. Code: `crates/ui-egui/src/studio.rs` and
`crates/ui-egui/src/studio/`.

## Which file owns what

| Part | File |
|---|---|
| Where the panes go, the edges between them, the title bar and empty state they share | `studio.rs` |
| `LayoutStyle`, `StudioState` (visibility, sizes, tools), `Pane`, `Edge` | `studio/state.rs` |
| `ui.layout` and the `studio.*` commands | `studio/commands.rs`, `studio/cycle.rs` |
| Control bar, display, toolbar row | `studio/control_bar.rs` |
| Tracks: local menus, cycle strip, ruler, playhead | `studio/arrange.rs` |
| Track headers | `studio/track_header.rs` |
| How a region is drawn | `studio/regions.rs` |
| Inspector: the sections above and the two channel strips below | `studio/inspector.rs` |
| Region section, track section, track icons | `studio/region_inspector.rs`, `studio/track_inspector.rs`, `studio/track_icons.rs` |
| Draggable numbers, tri-state boxes and menus of the inspector | `studio/value.rs` |
| The channel strip, shared by the inspector and the mixer pane | `studio/strip.rs` |
| MIDI effect slots and editor windows | `studio/midifx_ui.rs` |
| Library | `studio/library.rs` |
| Hosts the bottom pane, Editors | `studio/bottom.rs` |
| Quick Controls, Mixer | `studio/quick_controls.rs`, `studio/mixer.rs` |
| List Editors, Notes, Loop Browser, File Browser | `studio/right.rs` |
| Keys | `studio/keys.rs` |
| Shared controls, icons | `studio/controls.rs`, `studio/icons.rs` |
| Colours | `Tokens::STUDIO_DARK`, `Tokens::STUDIO_LIGHT`, `StudioColours`, `RegionColours` in `theme.rs` |

Lanes, waveforms, hit-testing, scrolling and drags are the Edit window's: `edit_window::timeline` draws both layouts, and
asks `studio::on(app)` where they differ. The MIDI editor is hosted as it is. The Studio strips (`studio/strip.rs`)
are their own, built from the Classic mixer's slots, faders and menus; the Classic mixer is unchanged.

## Commands the panes add

- `track.icon {tracks?, icon|null}` — the icon a track shows.
- `controls.get|set_value|map|unmap|reset` — the Quick Controls knobs of a track. A knob drives up to eight plugin
  parameters, each over its own range and direction. A track with no assignments of its own gets a default map built from
  its plugins (`crates/engine/src/cmd/controls.rs`).
- `studio.midifx_window {track, id, open}` and `studio.mixer_filter {all?, kind?, value?}` — view state of this layout.

- `track.freeze {tracks?, value?}` — renders an audio or instrument track through trim, instrument and inserts
  (`crates/engine/src/cmd/freeze.rs`, `io::freeze_track`). The render is an audio source of the session, recorded in the
  track's extensions; the mixer plays it and makes no plugins for the track. Commands that would change the sound are
  refused until it is unfrozen. Volume, pan, mute and sends stay live. The render rings on for at most 10 seconds.
- `patch.list|get|load|save|rename|delete` — patches (`crates/engine/src/cmd/patch.rs`): a track's kind, instrument, MIDI
  effects, inserts, sends, Quick Controls and icon. Factory patches are in `patch_factory.rs`; the user's are JSON files
  in `patches/` of the settings folder. Loading keeps the regions and is one undo step; save, rename and delete change
  files and are not undone. A send to a bus the session lacks makes the bus and an aux that returns it.

## Automation

In Touch, Latch or Write, playing records moves of volume, pan, mute, send level, pan and mute, and the parameters of
inserts and instruments (from a plugin window or Quick Controls), one undo step per pass
(`crates/ui-egui/src/app/auto_record.rs`). MIDI effect settings have no automation lane.

## How it behaves

- The playhead is `engine.transport.position`; what is selected doesn't move it. Classic plays from the selection.
- The cycle is the timeline selection, unlinked from the edit selection, with Loop Playback on (`studio/cycle.rs`).
- The editors and `show_midi_editor` follow each other, and a request for the Mix window opens the mixer
  (`studio::follow`, before each frame).
- `UiState::default()` is Classic, so tests and tools ask for Studio by name. The desktop app starts from
  `UiState::for_app()`, which is Studio, and so do settings that name no layout. `ui_shot` draws Studio unless
  `--layout classic`.

## To add

- **A pane's content**: fill its `show(app, ui)`; `ui.max_rect()` is the pane. Start with `pane_title`, which returns the
  rectangle left. Say what is missing with `not_available`.
- **A pane**: a variant in `Bottom` or `Right` (or a flag in `StudioState`), its row in `Pane::ALL`, `id` and `label`, an
  icon in `control_bar::LEFT` or `RIGHT`, and an arm in the host's `match`. `studio.toggle_pane` then takes its id.
- **A command**: session changes belong in the engine's registry (`crates/engine/src/cmd`). One that only concerns this
  layout gets a row in `menus::UI_COMMANDS`, an arm in `commands::run` and its parameters in `commands::params_doc`.
- **A key**: a row in `keys::KEYS`: chord, command, parameters as JSON. The person's own shortcuts come first, and a text
  field keeps its typing.
- **A colour**: a field in `StudioColours`, in both palettes; read it from `Tokens::current().studio`.
