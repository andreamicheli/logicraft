# New tracks, bounce in place and loop export

**New Tracks** (Option-Command-N, or **+** over the track headers) makes audio, software instrument,
sampler or drum-pattern tracks, any number up to 32, with input, output and a library patch
(`track.new_setup`). There is no external MIDI track: SoundCraft has no MIDI output yet.

A track header's menu also has: Track Icon, New Track with the Same Setup, Delete Unused Tracks,
Create Stack, Bounce in Place.

**Bounce in Place** (Control-B) renders the selected regions, or tracks, to audio: onto a new track
or (audio regions, source deleted) the same one; the source left, muted or deleted; with or without
the track's inserts; with a tail (`region.bounce_in_place`, `track.bounce_in_place`). Fader, pan and
sends stay live on the new track.

**Export as Loop** writes what the selected regions sound like together, over whole bars, as a WAV
named with the tempo and your tags, into a folder that joins the loop library
(`loops.export_selection`). The library reads tags from the words in the name, so only words it
knows (drums, bass, dark and so on) become tags.
