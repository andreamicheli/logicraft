use soundcraft_mix::{MixEngine, render_range, would_loop};
use soundcraft_model::{ChannelFormat, Clip, Insert, InsertKey, KeySource, Route, Session, SourceAudio, SourceId, TrackId, TrackKind};
use soundcraft_time::Range;
use std::sync::Arc;

const LEN: usize = 48_000;
/// Where the key track's burst starts and ends.
const BURST: std::ops::Range<usize> = 24_000..30_000;

fn track_of(s: &mut Session, source: u64, signal: Vec<f32>) -> TrackId {
    let id = s.add_track(TrackKind::Audio, ChannelFormat::Stereo, None);
    s.pool.insert(
        SourceId(source),
        Arc::new(SourceAudio::new(craft_audio::AudioBuffer { sample_rate: 48_000, channels: vec![signal.clone(), signal] })),
    );
    let clip = s.new_clip_id();
    s.track_mut(id).unwrap().playlist_mut().unwrap().clips.push(Clip::audio(clip, "clip", SourceId(source), 0, 0, LEN as i64));
    id
}

/// A steady pad and a kick that bursts once; the pad's compressor is keyed from the kick.
fn ducking() -> (Session, TrackId, TrackId) {
    let mut s = Session::default();
    let pad = track_of(&mut s, 1, vec![0.25; LEN]);
    let kick = track_of(&mut s, 2, (0..LEN).map(|i| if BURST.contains(&i) { 0.9 } else { 0.0 }).collect());
    let mut comp = Insert::new("compressor");
    for (p, v) in [("threshold", -30.0), ("ratio", 20.0), ("attack", 0.01), ("release", 5.0), ("knee", 0.0)] {
        comp.params.insert(p.into(), v);
    }
    comp.sidechain = Some(InsertKey { source: Some(KeySource::Track(kick)), ..Default::default() });
    s.track_mut(pad).unwrap().mixer.inserts[0] = Some(comp);
    // The kick itself is not heard, only listened to.
    s.track_mut(kick).unwrap().mixer.mute = true;
    (s, pad, kick)
}

fn render(s: &Session, block: usize) -> Vec<f32> {
    render_range(s, Range::new(0, LEN as i64), block).swap_remove(0)
}

fn duck_at(out: &[f32]) -> usize {
    (1_000..LEN).find(|&i| out[i].abs() < out[900].abs() * 0.5).expect("ducked")
}

#[test]
fn a_muted_key_source_ducks_the_pad_only_while_it_sounds_and_every_block_size_agrees() {
    let (s, _, _) = ducking();
    let out = render(&s, 1024);
    assert!(out[BURST.start + 3000].abs() < out[900].abs() * 0.2, "ducked");
    assert!(out[BURST.end + 6000].abs() > out[900].abs() * 0.9, "back");
    assert!((duck_at(&out) as i64 - BURST.start as i64).abs() < 32, "{}", duck_at(&out));
    for block in [64, 333] {
        let other = render(&s, block);
        assert!(out.iter().zip(&other).all(|(a, b)| (a - b).abs() < 1e-6), "block {block}");
    }
    // Post-fader, the muted source gives nothing.
    let (mut s, pad, _) = ducking();
    s.track_mut(pad).unwrap().mixer.inserts[0].as_mut().unwrap().sidechain.as_mut().unwrap().post_fader = true;
    assert!(render(&s, 512)[BURST.start + 3000].abs() > 0.1);
}

#[test]
fn latent_plugins_on_either_side_leave_the_duck_where_the_key_is() {
    // A lookahead compressor that does nothing but delay, before the key source or before the keyed insert.
    let mut lookahead = Insert::new("compressor");
    lookahead.params.insert("threshold".into(), 0.0);
    lookahead.params.insert("lookahead".into(), 10.0);
    for on_source in [true, false] {
        let (mut s, pad, kick) = ducking();
        if on_source {
            s.track_mut(kick).unwrap().mixer.inserts[0] = Some(lookahead.clone());
        } else {
            let keyed = s.track_mut(pad).unwrap().mixer.inserts[0].take();
            s.track_mut(pad).unwrap().mixer.inserts[0] = Some(lookahead.clone());
            s.track_mut(pad).unwrap().mixer.inserts[1] = keyed;
        }
        let out = render(&s, 512);
        let at = duck_at(&out);
        assert!((at as i64 - BURST.start as i64).abs() < 32, "on source {on_source}: {at}");
    }
}

#[test]
fn a_bus_keys_a_track_and_a_loop_is_silent() {
    let (mut s, pad, kick) = ducking();
    let bus = s.add_bus("Key", ChannelFormat::Stereo);
    s.track_mut(kick).unwrap().mixer.mute = false;
    s.track_mut(kick).unwrap().mixer.output = Route::Bus(bus);
    s.track_mut(pad).unwrap().mixer.inserts[0].as_mut().unwrap().sidechain.as_mut().unwrap().source = Some(KeySource::Bus(bus));
    let out = render(&s, 512);
    assert!(out[BURST.start + 3000].abs() < out[900].abs() * 0.2, "ducked from the bus");

    // Keying the kick from the pad would feed the pad's key back into itself.
    assert!(would_loop(&s, kick, &KeySource::Track(pad)));
    assert!(would_loop(&s, pad, &KeySource::Track(pad)));
    s.track_mut(pad).unwrap().mixer.output = Route::Bus(bus);
    assert!(would_loop(&s, pad, &KeySource::Bus(bus)));
}

#[test]
fn a_master_insert_hears_the_key_and_a_key_changed_while_playing_needs_nothing_made_on_the_audio_thread() {
    let (mut s, pad, kick) = ducking();
    let comp = s.track_mut(pad).unwrap().mixer.inserts[0].take();
    let master = s.add_track(TrackKind::Master, ChannelFormat::Stereo, None);
    s.track_mut(master).unwrap().mixer.inserts[0] = comp;
    let out = render(&s, 512);
    assert!(out[BURST.start + 3000].abs() < out[900].abs() * 0.2);

    let mut eng = MixEngine::new(48_000.0, 512);
    eng.set_external_instances(true);
    let mut maker = soundcraft_mix::PartsMaker::default();
    let mut block = vec![vec![0.0; 512]; 2];
    let mut plain = s.clone();
    plain.track_mut(master).unwrap().mixer.inserts[0].as_mut().unwrap().sidechain = None;
    let mut play = |eng: &mut MixEngine, s: &Session| {
        if let Some((parts, now)) = maker.parts(s, 48_000.0, 512, &[], &[]) {
            assert!(eng.offer(parts).is_none());
            maker = now;
        }
        eng.render(s, 0, 512, &mut block);
    };
    play(&mut eng, &plain);
    let before = eng.parts_made_here();
    s.track_mut(master).unwrap().mixer.inserts[0].as_mut().unwrap().sidechain.as_mut().unwrap().source = Some(KeySource::Track(kick));
    play(&mut eng, &s);
    assert_eq!(eng.parts_made_here(), before);
}
