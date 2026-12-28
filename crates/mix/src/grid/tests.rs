//! A cell sounds like the regions somebody would have put on the timeline by hand: most tests compare the two.

use super::*;
use crate::{MixEngine, RangeRender, render_range};
use craft_audio::AudioBuffer;
use soundcraft_midi::{CtrlEvent, CtrlKind, Note, Sequence};
use soundcraft_model::{ChannelFormat, Insert, Playlist, SourceAudio, SourceId, TrackId};
use soundcraft_time::Range;
use std::sync::Arc;

/// A bar of 4/4 at 120 in ticks, and in samples at 48 kHz.
const BAR: i64 = TICKS_PER_QUARTER * 4;
const BAR_LEN: Samples = 96_000;

fn cell_clip(mut clip: Clip, cell: Cell) -> Clip {
    clip.start = 0;
    clip.extensions.insert(CELL_KEY.into(), cell.to_value());
    clip
}

fn add_cell(s: &mut Session, t: TrackId, clip: Clip, cell: Cell) -> ClipId {
    let id = s.new_clip_id();
    let clip = Clip { id, ..cell_clip(clip, cell) };
    let track = s.track_mut(t).unwrap();
    if track.playlists.len() < 2 {
        track.playlists.push(Playlist::new("cells"));
    }
    track.playlists[1].clips.push(clip);
    id
}

fn add_region(s: &mut Session, t: TrackId, clip: &Clip, start: Samples, length: Samples) {
    let id = s.new_clip_id();
    let clip = Clip { id, start, length, extensions: Default::default(), ..clip.clone() };
    s.track_mut(t).unwrap().playlist_mut().unwrap().clips.push(clip);
}

/// A track, and a clip of a bar of audio in which every sample is another one.
fn audio(s: &mut Session) -> (TrackId, Clip) {
    let t = s.add_track(TrackKind::Audio, ChannelFormat::Stereo, None);
    let source = SourceId(s.alloc());
    let wave = |f: f32| (0..BAR_LEN).map(|i| 0.1 + 0.3 * (i as f32 * f).sin()).collect::<Vec<f32>>();
    s.pool.insert(source, Arc::new(SourceAudio::new(AudioBuffer { sample_rate: 48_000, channels: vec![wave(0.013), wave(0.017)] })));
    (t, Clip::audio(ClipId(0), "loop", source, 0, 0, BAR_LEN))
}

/// A synth track, and a clip of a bar with a note over its end, a muted one and a bend.
fn midi(s: &mut Session) -> (TrackId, Clip) {
    let t = s.add_track(TrackKind::Instrument, ChannelFormat::Stereo, None);
    s.track_mut(t).unwrap().instrument = Some(Insert::new("subtractive_synth"));
    let note = |pitch, start, length| Note { pitch, velocity: 100, release_velocity: 64, channel: 0, start, length };
    let notes =
        vec![note(48, 0, 700), note(55, 960, 300), note(60, 1920, 240), note(63, 3300, 540), soundcraft_midi::with_mute(note(72, 240, 400), true)];
    let mut sequence = Sequence { notes, ..Default::default() };
    sequence.ctrls.push(CtrlEvent { tick: 1000, channel: 0, kind: CtrlKind::PitchBend, value: 900 });
    sequence.ctrls.push(CtrlEvent { tick: 3000, channel: 0, kind: CtrlKind::PitchBend, value: 0 });
    (t, Clip::midi(ClipId(0), "notes", 0, BAR_LEN, sequence))
}

fn play(s: &Session, range: Range, asks: &[(Samples, GridAsk)]) -> (Vec<Vec<f32>>, Vec<GridEvent>) {
    let mut render = RangeRender::new(s, None, range, 512);
    let feed = render.play_grid(asks.iter().copied());
    let mut out = vec![Vec::new(); 2];
    while let Some((chunk, n)) = render.next_block(s) {
        out.iter_mut().zip(chunk).for_each(|(o, c)| o.extend_from_slice(&c[..n]));
    }
    (out, std::iter::from_fn(|| feed.event()).collect())
}

fn launch(track: TrackId, cell: ClipId) -> GridAsk {
    GridAsk::Launch { track, cell, quantize: Quantize::Global }
}

fn peak(out: &[Vec<f32>], range: Range) -> f32 {
    out.iter().flat_map(|c| &c[range.start as usize..range.end as usize]).fold(0.0, |a, x| a.max(x.abs()))
}

fn assert_same(got: &[Vec<f32>], want: &[Vec<f32>], range: Range, what: &str) {
    for (c, (g, w)) in got.iter().zip(want).enumerate() {
        for i in range.start as usize..range.end as usize {
            assert!((g[i] - w[i]).abs() < 1e-5, "{what}: channel {c} differs at {i}: {} and {}", g[i], w[i]);
        }
    }
}

#[test]
fn a_looping_cell_sounds_like_regions_put_there_by_hand() {
    for make in [audio, midi] {
        let mut s = Session::default();
        let (t, clip) = make(&mut s);
        // The arrangement plays up to where the cell takes over, and would go on.
        let mut by_hand = s.clone();
        add_region(&mut s, t, &clip, 0, BAR_LEN);
        add_region(&mut by_hand, t, &clip, 0, BAR_LEN);
        for bar in 1..4 {
            add_region(&mut by_hand, t, &clip, bar * BAR_LEN, BAR_LEN);
        }
        let cell = add_cell(&mut s, t, clip.clone(), Cell::new(1, BAR));
        let range = Range::new(0, 4 * BAR_LEN);
        let (got, events) = play(&s, range, &[(30_011, launch(t, cell))]);
        assert_eq!(events, [GridEvent { track: t, at: BAR_LEN, kind: GridEventKind::Start { cell, into: 0 } }], "on the bar line, once");
        assert_same(&got, &render_range(&by_hand, range, 512), range, "launched");
    }
}

#[test]
fn a_cell_plays_its_part_of_the_clip_and_keeps_to_tempo_changes() {
    let mut s = Session::default();
    s.tempo.set_tempo(2 * BAR + 960, 90.0).unwrap();
    let (t, clip) = midi(&mut s);
    let mut by_hand = s.clone();
    let part = Cell { start: 960, length: 1920, ..Cell::new(1, BAR) };
    let cell = add_cell(&mut s, t, clip.clone(), part);
    // What it plays: the notes from the second to the third beat.
    let mut two = clip.clone();
    if let soundcraft_model::ClipContent::Midi { sequence } = &mut two.content {
        sequence.notes.retain(|n| (960..2880).contains(&n.start));
        sequence.notes.iter_mut().for_each(|n| n.start -= 960);
        sequence.ctrls.retain(|c| (960..2880).contains(&c.tick));
        sequence.ctrls.iter_mut().for_each(|c| c.tick -= 960);
    }
    let sample = |tick| s.tempo.tick_to_samples(tick, s.sample_rate);
    for half in 0..8 {
        let start = sample(half * 1920);
        add_region(&mut by_hand, t, &two, start, sample((half + 1) * 1920) - start);
    }
    let range = Range::new(0, sample(4 * BAR));
    let (got, _) = play(&s, range, &[(0, launch(t, cell))]);
    assert_same(&got, &render_range(&by_hand, range, 512), range, "part");
}

#[test]
fn a_cell_goes_on_when_the_timeline_jumps_back() {
    for make in [audio, midi] {
        let mut s = Session::default();
        let (t, clip) = make(&mut s);
        let cell = add_cell(&mut s, t, clip.clone(), Cell::new(1, BAR));
        let end = 3 * BAR_LEN;
        let (straight, _) = play(&s, Range::new(0, end), &[(0, launch(t, cell))]);
        // The same with a cycle that is no whole number of bars.
        let cycle = BAR_LEN * 5 / 4;
        let mut mix = MixEngine::new(48_000.0, 512);
        let feed = Arc::new(GridFeed::default());
        mix.ensure_synced(&s);
        mix.set_grid(Arc::clone(&feed));
        feed.ask(launch(t, cell));
        let mut looped = vec![Vec::new(); 2];
        let mut pos = 0;
        while (looped[0].len() as i64) < end {
            let n = mix.grid_ahead(&s, pos, 512.min((cycle - pos) as usize), true);
            let mut out = vec![vec![0.0; 512]; 2];
            mix.render(&s, pos, n, &mut out);
            looped.iter_mut().zip(&out).for_each(|(o, c)| o.extend_from_slice(&c[..n]));
            pos = (pos + n as i64) % cycle;
        }
        assert_same(&looped, &straight, Range::new(0, end), "over the end of the cycle");
        let starts: Vec<_> = std::iter::from_fn(|| feed.event()).filter(|e| matches!(e.kind, GridEventKind::Start { .. })).collect();
        let into = GridEventKind::Start { cell, into: BAR / 4 };
        assert_eq!(starts[1], GridEvent { track: t, at: 0, kind: into }, "a performance is told where the timeline went");
    }
}

#[test]
fn a_track_plays_its_cells_or_its_regions() {
    for make in [audio, midi] {
        let mut s = Session::default();
        let (t, clip) = make(&mut s);
        let cell = add_cell(&mut s, t, clip.clone(), Cell::new(1, BAR));
        for bar in 0..8 {
            add_region(&mut s, t, &clip, bar * BAR_LEN, BAR_LEN);
        }
        let stop = GridAsk::Stop { track: t, quantize: Quantize::Bars(1) };
        let regions = GridAsk::Regions { track: t, quantize: Quantize::Bars(1) };
        let range = Range::new(0, 6 * BAR_LEN);
        let (got, _) = play(&s, range, &[(0, launch(t, cell)), (BAR_LEN + 5, stop), (3 * BAR_LEN + 5, regions)]);
        let bar = |n: i64| Range::new(n * BAR_LEN, (n + 1) * BAR_LEN);
        assert!(peak(&got, bar(1)) > 0.05);
        assert_eq!(peak(&got, bar(3)), 0.0, "stopped: neither the cell nor the regions");
        // The first samples fade in.
        let back = Range::new(4 * BAR_LEN + 400, 6 * BAR_LEN);
        if s.track(t).unwrap().kind == TrackKind::Audio {
            assert_same(&got, &render_range(&s, range, 512), back, "back to the regions");
        } else {
            assert!(peak(&got, back) > 0.05);
        }
    }
}

#[test]
fn a_cell_starts_where_it_is_told_to() {
    let mut s = Session::default();
    let (t, clip) = audio(&mut s);
    let first = add_cell(&mut s, t, clip.clone(), Cell::new(1, BAR));
    let along = add_cell(&mut s, t, clip.clone(), Cell { from: PlayFrom::PlayingPosition, ..Cell::new(2, BAR / 2) });
    let again = add_cell(&mut s, t, clip, Cell { from: PlayFrom::StopPosition, looped: false, ..Cell::new(3, BAR) });
    let beat = |cell| GridAsk::Launch { track: t, cell, quantize: Quantize::Note(TICKS_PER_QUARTER) };
    let stop = GridAsk::Stop { track: t, quantize: Quantize::Note(TICKS_PER_QUARTER) };
    let quarter = BAR_LEN / 4;
    let asks = [(0, beat(first)), (quarter * 2 + 1, beat(along)), (quarter * 4, beat(again)), (quarter * 5, stop), (quarter * 8, beat(again))];
    let (_, events) = play(&s, Range::new(0, 4 * BAR_LEN), &asks);
    let start = |cell, into| GridEventKind::Start { cell, into: into * TICKS_PER_QUARTER };
    let kinds: Vec<_> = events.iter().map(|e| (e.at / quarter, e.kind)).collect();
    // The last one plays the three beats that are left of it, once.
    let want =
        [(0, start(first, 0)), (3, start(along, 1)), (4, start(again, 0)), (5, GridEventKind::Stop), (8, start(again, 1)), (11, GridEventKind::Stop)];
    assert_eq!(kinds, want);
}

#[test]
fn notes_of_a_cell_go_through_the_midi_effects_and_end_with_it() {
    let mut s = Session::default();
    let (t, clip) = midi(&mut s);
    let chain = json!([{"id": 1, "type": "transposer", "params": {"semitones": 12}}]);
    s.track_mut(t).unwrap().extensions.insert(crate::MIDI_FX_KEY.into(), chain);
    assert_eq!(crate::read_midi_fx(&s.track(t).unwrap().extensions).len(), 1, "the chain is there");
    let cell = add_cell(&mut s, t, clip.clone(), Cell::new(1, BAR));
    let mut up = s.clone();
    add_region(&mut up, t, &clip, 0, BAR_LEN);
    let range = Range::new(0, 4 * BAR_LEN);
    // In the middle of a note.
    let stop = GridAsk::Stop { track: t, quantize: Quantize::Note(TICKS_PER_QUARTER / 4) };
    let (got, _) = play(&s, range, &[(0, launch(t, cell)), (BAR_LEN + 100, stop)]);
    assert_same(&got, &render_range(&up, range, 512), Range::new(0, BAR_LEN), "through the effects");
    assert_eq!(peak(&got, Range::new(3 * BAR_LEN, 4 * BAR_LEN)), 0.0, "no note hangs");
}

#[test]
fn a_cell_that_joins_in_plays_as_if_it_had_begun_before() {
    for make in [audio, midi] {
        let mut s = Session::default();
        let (t, clip) = make(&mut s);
        let cell = add_cell(&mut s, t, clip, Cell::new(1, BAR));
        let range = Range::new(0, 4 * BAR_LEN);
        let (all, _) = play(&s, range, &[(BAR_LEN, launch(t, cell))]);
        // A bar and a bit later, as a cell that was just recorded does.
        let at = 2 * BAR_LEN + 9_000;
        let (got, events) = play(&s, range, &[(at, GridAsk::Join { track: t, cell, began: BAR })]);
        let [GridEvent { at: began, kind: GridEventKind::Start { into, .. }, .. }] = events[..] else { panic!("one start: {events:?}") };
        assert!((at..at + 1_024).contains(&began) && into > 0, "at once: {events:?}");
        assert_same(&got, &all, Range::new(3 * BAR_LEN, 4 * BAR_LEN), "in its beat");
    }
}

#[test]
fn a_cell_plays_through_its_clip_effects() {
    let mut s = Session::default();
    let (t, clip) = audio(&mut s);
    let mut by_hand = s.clone();
    let settings = [("gain", -6.0), ("comp.threshold", -30.0), ("comp.lookahead", 5.0), ("eq.lf_gain", 6.0)];
    let affect = |s: &mut Session, id: ClipId| s.edit.values.extend(settings.map(|(k, v)| (format!("clip_fx.{}.{k}", id.0), v)));
    for bar in 0..3 {
        add_region(&mut by_hand, t, &clip, bar * BAR_LEN, BAR_LEN);
        let id = by_hand.track(t).unwrap().clips()[bar as usize].id;
        affect(&mut by_hand, id);
    }
    let cell = add_cell(&mut s, t, clip, Cell::new(1, BAR));
    affect(&mut s, cell);
    let range = Range::new(0, 3 * BAR_LEN);
    let (got, _) = play(&s, range, &[(0, launch(t, cell))]);
    let want = render_range(&by_hand, range, 512);
    for bar in 0..3 {
        // Without the short fade between two rounds.
        assert_same(&got, &want, Range::new(bar * BAR_LEN + 400, (bar + 1) * BAR_LEN), "through the effects");
    }
}

#[test]
fn the_midi_offset_of_a_track_moves_its_cells_like_its_regions() {
    for offset in [700, -700] {
        let mut s = Session::default();
        let (t, clip) = midi(&mut s);
        s.edit.values.insert(format!("midi.offset.{}", t.0), offset as f64);
        let mut by_hand = s.clone();
        for bar in 1..5 {
            add_region(&mut by_hand, t, &clip, bar * BAR_LEN, BAR_LEN);
        }
        let cell = add_cell(&mut s, t, clip, Cell::new(1, BAR));
        let range = Range::new(0, 4 * BAR_LEN);
        let (got, events) = play(&s, range, &[(30_011, launch(t, cell))]);
        assert_eq!(
            events,
            [GridEvent { track: t, at: BAR_LEN, kind: GridEventKind::Start { cell, into: 0 } }],
            "a performance is written on the bar"
        );
        assert_same(&got, &render_range(&by_hand, range, 512), range, "moved");
        // Begun at once, too late for notes that are ahead: the first one still sounds.
        let (got, events) = play(&s, range, &[(0, launch(t, cell))]);
        assert_eq!((events[0].at, events[0].kind), (0, GridEventKind::Start { cell, into: 0 }));
        assert!(peak(&got, Range::new(700, BAR_LEN / 4)) > 0.01, "the note on the first beat");
    }
}

#[test]
fn a_cell_stays_on_its_beat_when_the_tempo_changes_while_it_plays() {
    let mut s = Session::default();
    let (t, clip) = midi(&mut s);
    let cell = add_cell(&mut s, t, clip, Cell::new(1, BAR));
    let mut slow = s.clone();
    slow.tempo.set_tempo(0, 90.0).unwrap();
    let mut render = RangeRender::new(&s, None, Range::new(0, 8 * BAR_LEN), 512);
    let feed = render.play_grid([(0, launch(t, cell))]);
    let mut last = 0;
    for block in 0..600 {
        let now = if block < 250 { &s } else { &slow };
        let Some((_, n)) = render.next_block(now) else { break };
        last += n as i64;
        let state = feed.track(t).unwrap();
        assert_eq!(state.playing, Some(cell));
        // The start of this block, in the bar of the tempo it was played at.
        let tick = play::tick_at(now, last - n as i64);
        assert!((state.into - tick.rem_euclid(BAR)).rem_euclid(BAR) <= 1, "block {block}: {} and {tick}", state.into);
    }
}

#[test]
fn cells_go_on_to_what_follows_them() {
    let mut s = Session::default();
    let (t, clip) = audio(&mut s);
    let of = |scene, then, after| Cell { then, after, ..Cell::new(scene, BAR) };
    let a = add_cell(&mut s, t, clip.clone(), of(1, Then::Next, 2));
    // Over after one bar, and what follows still comes on time.
    let b = add_cell(&mut s, t, clip.clone(), Cell { looped: false, ..of(3, Then::Random, 2) });
    let c = add_cell(&mut s, t, clip.clone(), of(4, Then::Stop, 1));
    let range = Range::new(0, 12 * BAR_LEN);
    let starts = |asks: &[(Samples, GridAsk)]| -> Vec<(i64, Option<ClipId>)> {
        let (_, events) = play(&s, range, asks);
        events.iter().map(|e| (e.at / BAR_LEN, if let GridEventKind::Start { cell, .. } = e.kind { Some(cell) } else { None })).collect()
    };
    let played = starts(&[(0, launch(t, a))]);
    assert_eq!(played[..3], [(0, Some(a)), (2, Some(b)), (3, None)]);
    let (at, next) = played[3];
    assert!(at == 4 && (next == Some(a) || next == Some(c)), "another one: {played:?}");
    assert_eq!(played, starts(&[(0, launch(t, a))]), "the same every time");
    assert_eq!(starts(&[(0, launch(t, c))]), [(0, Some(c)), (1, None)]);
    // What was asked for goes first.
    assert_eq!(starts(&[(0, launch(t, c)), (100, launch(t, b))])[..2], [(0, Some(c)), (1, Some(b))]);
}

#[test]
fn a_cell_that_follows_the_chord_track_takes_the_chord_of_the_bar_it_plays_in() {
    let follow = |c: &mut Clip| {
        c.extensions.insert(crate::REGION_PARAMS_KEY.into(), serde_json::json!({"follow": 1}));
    };
    let mut s = Session::default();
    let (t, clip) = midi(&mut s);
    let chord = |id: i64, symbol: &str| serde_json::json!({"id": id, "at": (id - 1) * BAR, "len": BAR, "symbol": symbol});
    s.extensions.insert(soundcraft_model::chords::CHORDS_KEY.into(), serde_json::json!([chord(1, "C"), chord(2, "Db"), chord(3, "D")]));
    let mut by_hand = s.clone();
    for bar in 0..3 {
        add_region(&mut by_hand, t, &clip, bar * BAR_LEN, BAR_LEN);
    }
    by_hand.track_mut(t).unwrap().playlist_mut().unwrap().clips.iter_mut().for_each(follow);
    let mut looped = clip.clone();
    follow(&mut looped);
    let cell = add_cell(&mut s, t, looped, Cell::new(1, BAR));
    let range = Range::new(0, 3 * BAR_LEN);
    let (got, _) = play(&s, range, &[(0, launch(t, cell))]);
    assert_same(&got, &render_range(&by_hand, range, 512), range, "following");
}

#[test]
fn a_start_can_wait_for_the_end_of_the_round_that_plays() {
    let mut s = Session::default();
    let (t, clip) = audio(&mut s);
    let long = add_cell(&mut s, t, clip.clone(), Cell::new(1, 3 * BAR));
    let next = add_cell(&mut s, t, clip, Cell { quantize: Quantize::CellEnd, from: PlayFrom::PlayheadPosition, ..Cell::new(2, 2 * BAR) });
    let started = |asks: &[(Samples, GridAsk)]| -> Vec<_> {
        let (_, events) = play(&s, Range::new(0, 9 * BAR_LEN), asks);
        events.iter().filter(|e| e.kind == GridEventKind::Start { cell: next, into: BAR }).map(|e| e.at / BAR_LEN).collect()
    };
    // It takes over in the fourth bar, where it would be in its own second one had it played from the start of the song.
    assert_eq!(started(&[(0, launch(t, long)), (BAR_LEN + 9, launch(t, next))]), [3]);
    assert_eq!(started(&[(9, launch(t, next))]), [1], "a bar where nothing plays");
}

#[test]
fn queued_cells_start_together_with_the_transport_and_not_before() {
    let mut s = Session::default();
    let (a, clip) = audio(&mut s);
    let (b, notes) = midi(&mut s);
    let playing = add_cell(&mut s, a, clip.clone(), Cell::new(1, BAR));
    let queued = [
        (a, add_cell(&mut s, a, clip, Cell { quantize: Quantize::Bars(8), ..Cell::new(2, BAR) })),
        (b, add_cell(&mut s, b, notes, Cell::new(2, BAR))),
    ];
    let mut mix = MixEngine::new(48_000.0, 512);
    let feed = Arc::new(GridFeed::default());
    mix.ensure_synced(&s);
    mix.set_grid(Arc::clone(&feed));
    let mut run = |from: Samples, to: Samples, on: bool, anew: bool| {
        if anew {
            mix.reset();
        }
        let mut pos = from;
        while pos < to {
            let n = mix.grid_ahead(&s, pos, 512, on);
            let mut out = vec![vec![0.0; 512]; 2];
            mix.render(&s, pos, n, &mut out);
            pos += n as i64;
        }
        std::iter::from_fn(|| feed.event())
            .filter_map(|e| if let GridEventKind::Start { cell, .. } = e.kind { Some((e.at, cell)) } else { None })
            .collect::<Vec<_>>()
    };
    let queue = || queued.iter().for_each(|(track, cell)| assert!(feed.ask(GridAsk::Queue { track: *track, cell: Some(*cell) })));
    feed.ask(launch(a, playing));
    assert_eq!(run(0, 512, true, true), [(0, playing)]);
    queue();
    assert_eq!(run(512, 2 * BAR_LEN, true, false), [], "what plays goes on");
    assert_eq!(run(0, 512, false, true), []);
    assert_eq!((feed.track(a).unwrap().held, feed.track(b).unwrap().held), (Some(queued[0].1), Some(queued[1].1)));
    let mut started = run(4 * BAR_LEN + 7, 6 * BAR_LEN, true, true);
    started.sort();
    assert_eq!(started, queued.map(|(_, cell)| (5 * BAR_LEN, cell)), "on the grid's next line, not on their own");
    queue();
    queued.iter().for_each(|(track, _)| assert!(feed.ask(GridAsk::Queue { track: *track, cell: None })));
    assert_eq!(run(0, 512, false, true), []);
    assert_eq!(run(0, BAR_LEN, true, true), [], "taken back");
}
