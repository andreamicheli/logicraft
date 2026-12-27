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
| Warp: switch, lines on the waveforms, inspector rows ([warp.md](warp.md)) | `studio/warp.rs`, `studio/warp/points.rs` |
| Audio Track and Audio File tabs: waveform, Warp, Tune's notes ([tune.md](tune.md)), file operations | `studio/audio_editor.rs`, `studio/audio_editor/*.rs` |
| Inspector: region, track, two channel strips | `studio/inspector.rs` |
| Library | `studio/library.rs` |
| Quick Controls, Mixer, Editors | `studio/bottom.rs` |
| List Editors, Notes, Loop Browser, File Browser | `studio/right.rs` |
| Keys | `studio/keys.rs` |
| Shared controls, icons | `studio/controls.rs`, `studio/icons.rs` |
| Colours | `Tokens::STUDIO_DARK`, `Tokens::STUDIO_LIGHT`, `StudioColours`, `RegionColours` in `theme.rs` |

Lanes, waveforms, hit-testing, scrolling and drags are the Edit window's: `edit_window::timeline` draws both layouts, and
asks `studio::on(app)` where they differ. The mixer (`mix_window::content`, `single_strip`) and the MIDI editor are hosted
as they are.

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
