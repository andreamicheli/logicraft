# Extension data

`Session`, `Track` and `Clip` each have an `extensions` map (key to any JSON value) for data the
document model has no field for. The document carries it and does not read it. It lives in the
vendored [`crates/scraft-format`](../../crates/scraft-format/README.md).

- Saved in the session file; an empty map is not written. Builds without this field drop it when
  they save.
- Undo, redo and the unsaved-changes mark cover it. Splitting or trimming a clip, copy and paste,
  duplicating clips and tracks keep it. Clips made by rendering or merging audio or MIDI start
  empty. Heal refuses to join clips whose maps differ (`extensions_mismatch`).
- Limits, enforced on load and save: keys up to 256 characters, values nested up to 64 deep,
  1 048 576 JSON values in the whole session.
- Keys are named by the feature that owns them, for example `chord_track.chords`.

## Commands

| Command | Parameters | Result |
|---|---|---|
| `extension.get` | `{scope, id?, key?}` | `{value}`, or `{extensions}` without `key` |
| `extension.set` | `{scope, id?, key, value}` | `{changed}`; `value: null` removes; one undo step |

`scope` is `session`, `track` or `clip`; the last two need `id`.

```sh
soundcraft-cli run --demo --cmd 'extension.set={"scope":"session","key":"demo.note","value":"hi"}'
```

Engine modules use `soundcraft_engine::cmd::extension::{Scope, get, set}`, which read and write a
`Session` as any serde type.
