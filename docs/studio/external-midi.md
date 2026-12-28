# External MIDI

An External MIDI track sends its notes and controllers to a MIDI output instead of playing an instrument of the app:
a hardware synth, or another program listening on a port. It is an instrument track whose instrument is
`external_midi`, so everything an instrument track has (clips, MIDI effects, controller lanes, record and input
monitoring through to the port) works on it.

## Making one

New Tracks (Studio layout), kind **External MIDI**, or:

```
track.new_setup   {"kind": "external", "port": "Synth A", "channel": 3, "clock": true}
midi.external_set {"tracks": ["Keys"], "port": "Synth A", "channel": 3, "clock": false, "delay_ms": -4}
midi.external_get {"tracks": ["Keys"]}
midi.output_ports          (in the app: the names of the system's outputs)
midi.panic                 (All Notes Off on every channel of every port used)
```

The settings are in the inspector and in the instrument's window.

## What is sent

- **Notes and controllers**, on the track's channel. A muted or soloed-out track strikes no new note.
- **Clock** (when on): 24 pulses a quarter note while playing, Start at the beginning, Song Position and Continue
  elsewhere, Stop, and again after a jump.
- **Stop** lets go of every held key and the pedal. **All Notes Off** also sends All Sound Off.

## Timing

The audio thread stamps each message with the time its sample will be heard (block time, offset in the block and
the output's latency, plus the port delay) and puts it in a bounded queue without locking or allocating. A sender
thread sends it when due. The port delay, -200 to 200 ms, evens out a slow synth: a negative value can only take
up as much as the output's latency.

## Limits

- A bounce renders no External MIDI track, since its sound is outside the app: the reply and the status line name
  the tracks left out. Record the synth back onto an audio track to have it in the mix.
- The track's fader, pan, inserts and sends act on no audio.
- The web build and FreeBSD have no MIDI outputs; the track sends nothing and says so.
- Clips' notes go out only while the audio engine runs, which needs an audio output device.
