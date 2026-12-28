# Side chains

A side chain (key input) lets a plugin on one track listen to another signal: a compressor on the
bass that pumps with the kick, a gate on a pad that opens with the drums.

## Using it

- **Plugin window**: the *Side Chain* menu lists tracks, buses and hardware inputs. A choice that
  would feed back into itself is disabled. For a track, choose whether it is tapped before (default)
  or after its fader. Built-in plugins also have a high-pass and low-pass on the key, and *Listen to
  the key*.
- **Track menu**: *Duck From* puts a compressor with pumping settings on the track (threshold −32 dB,
  ratio 8:1, attack 1 ms, release 200 ms) and keys it from the chosen track or bus.
- **Commands**: `plugin.sidechain.get`, `plugin.sidechain.set`, `track.duck_from`.

## Which plugins have one

| Plugin | Side chain |
|---|---|
| Built-in compressor/limiter, expander/gate, channel strip (gate and compressor), ring modulator | yes |
| Built-in auto filter (its envelope follows the key) | yes |
| Built-in maximizer, de-esser | no: the maximizer's ceiling depends on detecting its own input |
| CLAP with a second audio input port | yes |
| VST3 with a second audio input bus | yes; without a key that bus hears the track itself |
| Audio Unit with a second input element (effects) | yes; without a key that element hears the track itself. Built and type-checked for macOS, not yet run there |

## Signal and timing

- The key is taken after the source's inserts and before its fader, or after the fader.
- Tracks are processed so that a source is ready before its listener, and the delay of the plugins on
  both paths is compensated. Playback and bounce use the same path.
- **Muted source**: as with sends here, a pre-fader tap still hears a muted track; a post-fader tap of
  a muted track is silent. An inactive source is silent.
- **Deleted source**: the plugin keys from its own input again. Undo restores the key. Duplicating a
  track keeps its keys. Track presets keep the filters and a hardware input, not tracks or buses.
- The key is saved with the session.

## Limits

- Master and VCA tracks can't be sources.
- Hardware inputs are silent in an offline bounce.
- In a stem export a bus key hears only the pre-fader sends into that bus; track keys are exact.
- With delay compensation off, key and signal are not aligned.
- A live monitored input does not wait for its key.
- If later routing creates a feedback loop, the key is silent and `plugin.sidechain.get` reports
  `loop: true`.
- One key per insert. Instruments have no side chain menu.
