# MP3 export

A bounce and the stems can be MP3 files, or come with one beside each file in another format. Both
files are made from the same render.

## In the window

*Bounce Mix* has MP3 among its formats. With another format, *Also write an MP3* puts an MP3 with
the same name beside the file. The settings start at 320 kbit/s, joint stereo, and stay from one
bounce to the next:

- **MP3 Bit Rate:** constant, 128 to 320 kbit/s, or variable, quality 0 (best) to 9.
- **Joint Stereo:** stores what both channels share only once wherever that saves space.
- **MP3 Tags:** title, artist, album, year, genre and comment. Without a title, the session's name
  is used. The tempo at the start of the bounce is added by itself.

Stems have no dialog; they are written with the command.

## Commands and command line

`file.bounce_mix` and `file.bounce_stems` take these parameters. Those after `also_mp3` are refused
when no MP3 is written.

| Parameter | Meaning |
|---|---|
| `format: "mp3"` | Writes MP3s. For a mix, a `path` that ends in `.mp3` does the same |
| `also_mp3: true` | Writes an MP3 beside the file in another format |
| `mp3_bitrate` | Constant bit rate, kbit/s: 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256 or 320 (default) |
| `mp3_quality` | A variable bit rate instead: 0 (best) to 9 |
| `mp3_joint_stereo` | `false` always codes left and right apart |
| `tags` | `{title, artist, album, year, genre, comment, tempo}`, all optional. A stem's title is its track's name |

```sh
soundcraft-cli run --in song.scraft --bounce song.mp3 --mp3-bitrate 192
soundcraft-cli run --in song.scraft --cmd 'file.bounce_mix={"path":"song.wav","also_mp3":true,"tags":{"artist":"Me"}}'
soundcraft-cli convert song.wav song.mp3 --mp3-quality 2
```

## What the file holds

- **Sample rate:** 32, 44.1 or 48 kHz. Audio at another rate is converted, to 44.1 kHz if that is a
  simple ratio and otherwise to 48 kHz. Asking for another rate for an MP3 alone is an error.
- **Channels:** mono or stereo. A surround mix is folded down to stereo.
- **Level:** cut off at full scale, as in a file with an integer bit depth. The peak and loudness
  that a bounce reports are those of the audio before it is encoded. Decoded, peaks can be a little
  higher, so leave some room, for example with `target_lufs` and its true-peak ceiling.
- **Length:** the file says how many samples the encoder added at both ends. Players that read this
  start and stop exactly where the mix does.

The encoder runs on a thread of its own, and a file gets its name only once it is complete.
Cancelling leaves nothing behind. In the browser, everything runs on one thread.

Clips exported as files cannot be MP3s yet. The encoder, its sources and its measured quality are
described in [`crates/mp3/README.md`](../crates/mp3/README.md).
