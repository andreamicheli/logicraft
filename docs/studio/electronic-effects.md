# Effects for electronic music

## Auto Filter (`auto_filter`)

A resonant low, band or high-pass with drive in front. Two things move its cutoff, in octaves around *Cutoff*:

- **Envelope**: the level of the signal, or of a side chain key (*Side Chain* menu or `plugin.sidechain.set`), up to
  six octaves either way (*Env Amount*), with its own attack and release.
- **LFO**: sine, triangle, saws or square, up to four octaves, free in Hz or one cycle per 1/16 to 4 bars. A synced
  LFO takes its place from the song position while the transport runs, so a bounce matches playback. Bars are counted
  as four quarters.

## Mod Delay: ping-pong and duck

- *Ping-Pong* sends the input to the left and bounces the repeats between left and right (stereo tracks).
- *Duck* lowers the repeats while the input plays; they come back in the gaps. At 100% they are silent once the input
  reaches -18 dBFS.

## Bit Crusher (`lofi`)

Bit depth and sample-rate reduction, as before.

## Library

*Filter Pump*, *Slow Sweep*, *Touch Wah* and *Ducked Ping-Pong* are factory patches under *Electronic*.

## Limits

- The delay time is in milliseconds; it has no tempo sync.
- The filter has one slope (12 dB per octave).
