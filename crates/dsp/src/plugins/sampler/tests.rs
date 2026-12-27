use super::*;
use crate::SampleBuffer;
use std::f32::consts::TAU;

const SR: f32 = 48_000.0;

fn sampler(sample: SampleBuffer) -> Sampler {
    let mut s = Sampler::new();
    s.prepare(SR, 512, 2);
    assert!(s.set_sample(Some(Arc::new(sample))));
    s
}

fn mono(sample_rate: f32, data: Vec<f32>) -> SampleBuffer {
    SampleBuffer { sample_rate, channels: vec![data] }
}

fn sine(freq: f32, sr: f32, len: usize) -> Vec<f32> {
    (0..len).map(|i| 0.5 * (TAU * freq * i as f32 / sr).sin()).collect()
}

/// Renders `len` frames in 512-frame blocks; returns both channels.
fn run(s: &mut Sampler, len: usize) -> [Vec<f32>; 2] {
    let mut out = [Vec::new(), Vec::new()];
    let mut buf = vec![vec![1.0f32; 512]; 2];
    let mut done = 0;
    while done < len {
        let n = 512.min(len - done);
        s.process(&mut buf, n);
        out[0].extend_from_slice(&buf[0][..n]);
        out[1].extend_from_slice(&buf[1][..n]);
        done += n;
    }
    out
}

fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0f32, |m, v| m.max(v.abs()))
}

/// Frequency from upward zero crossings.
fn freq(x: &[f32], sr: f32) -> f32 {
    let ups: Vec<usize> = x.windows(2).enumerate().filter(|(_, w)| w[0] < 0.0 && w[1] >= 0.0).map(|(i, _)| i).collect();
    let (Some(a), Some(b)) = (ups.first(), ups.last()) else { return 0.0 };
    (ups.len() - 1) as f32 * sr / (b - a) as f32
}

#[test]
fn silent_without_a_sample_and_replaces_the_buffer() {
    let mut s = Sampler::new();
    s.prepare(SR, 512, 2);
    s.note_on(0, 60, 127);
    let out = run(&mut s, 4800);
    assert_eq!(peak(&out[0]), 0.0);
    assert_eq!(peak(&out[1]), 0.0);
}

#[test]
fn root_note_plays_the_sample_verbatim() {
    let data = sine(440.0, SR, 9600);
    let mut s = sampler(mono(SR, data.clone()));
    s.set_param("velocity", 0.0);
    s.note_on(0, 60, 100);
    let out = run(&mut s, 9600);
    // Past the 0.1-ms-ish attack the output is the sample itself, on both sides.
    for i in 100..9600 {
        assert!((out[0][i] - data[i]).abs() < 1e-6, "frame {i}: {} vs {}", out[0][i], data[i]);
    }
    assert_eq!(out[0], out[1], "a mono sample feeds both channels");
}

#[test]
fn keys_transpose_from_the_root_note() {
    let mut s = sampler(mono(SR, sine(400.0, SR, 96_000)));
    s.note_on(0, 72, 127);
    let up = run(&mut s, 24_000);
    assert!((freq(&up[0][480..], SR) - 800.0).abs() < 2.0, "an octave up: {}", freq(&up[0][480..], SR));
    s.reset();
    s.note_on(0, 53, 127);
    let down = run(&mut s, 24_000);
    let want = 400.0 * 2f32.powf(-7.0 / 12.0);
    assert!((freq(&down[0][480..], SR) - want).abs() < 2.0);
    // Root note 48 makes key 60 play an octave up; transpose and fine tune add on top.
    s.reset();
    s.set_param("root_note", 48.0);
    s.set_param("transpose", -12.0);
    s.set_param("fine_tune", 100.0);
    s.note_on(0, 60, 127);
    let out = run(&mut s, 24_000);
    let want = 400.0 * 2f32.powf(1.0 / 12.0);
    assert!((freq(&out[0][480..], SR) - want).abs() < 2.0, "{}", freq(&out[0][480..], SR));
}

#[test]
fn key_tracking_off_plays_every_key_at_the_sample_pitch() {
    let mut s = sampler(mono(SR, sine(400.0, SR, 48_000)));
    s.set_param("key_track", 0.0);
    s.note_on(0, 90, 127);
    let out = run(&mut s, 24_000);
    assert!((freq(&out[0][480..], SR) - 400.0).abs() < 2.0);
}

#[test]
fn converts_the_sample_rate() {
    // A 300 Hz tone recorded at 22.05 kHz still plays at 300 Hz on a 48 kHz host.
    let mut s = sampler(mono(22_050.0, sine(300.0, 22_050.0, 22_050)));
    s.note_on(0, 60, 127);
    let out = run(&mut s, 60_000);
    assert!((freq(&out[0][480..], SR) - 300.0).abs() < 1.0, "{}", freq(&out[0][480..], SR));
    // And it lasts as long as the recording: one second.
    assert!(peak(&out[0][46_000..47_500]) > 0.1);
    assert_eq!(peak(&out[0][48_200..]), 0.0, "the sample ended");
    // A 96 kHz recording is read faster, not cut short.
    let mut s = sampler(mono(96_000.0, sine(1000.0, 96_000.0, 96_000)));
    s.note_on(0, 60, 127);
    let out = run(&mut s, 48_000);
    assert!((freq(&out[0][480..], SR) - 1000.0).abs() < 2.0);
}

#[test]
fn key_and_velocity_ranges_gate_notes() {
    let mut s = sampler(mono(SR, vec![0.5; 4800]));
    s.set_param("key_low", 48.0);
    s.set_param("key_high", 60.0);
    s.set_param("vel_low", 40.0);
    s.set_param("vel_high", 100.0);
    for (note, vel, sounds) in [(47, 80, false), (61, 80, false), (48, 80, true), (60, 80, true), (55, 39, false), (55, 101, false), (55, 40, true)] {
        s.reset();
        s.note_on(0, note, vel);
        let out = run(&mut s, 960);
        assert_eq!(peak(&out[0]) > 0.0, sounds, "note {note} velocity {vel}");
    }
    // Reversed ranges are read in order rather than muting everything.
    s.set_param("key_low", 60.0);
    s.set_param("key_high", 48.0);
    s.reset();
    s.note_on(0, 50, 80);
    assert!(peak(&run(&mut s, 960)[0]) > 0.0);
}

#[test]
fn velocity_sensitivity_scales_level() {
    let level = |sens: f32, vel: u8| {
        let mut s = sampler(mono(SR, vec![0.5; 4800]));
        s.set_param("velocity", sens);
        s.note_on(0, 60, vel);
        peak(&run(&mut s, 2400)[0][1000..])
    };
    assert!((level(100.0, 127) - 0.5).abs() < 1e-4);
    assert!((level(100.0, 64) - 0.5 * 64.0 / 127.0).abs() < 1e-4);
    assert!((level(0.0, 1) - 0.5).abs() < 1e-4, "no sensitivity: every velocity is full level");
    assert!(level(70.0, 30) < level(70.0, 127));
}

#[test]
fn adsr_shapes_the_note() {
    let mut s = sampler(mono(SR, vec![0.5; 96_000]));
    s.set_param("velocity", 0.0);
    s.set_param("attack", 100.0);
    s.set_param("decay", 100.0);
    s.set_param("sustain", 50.0);
    s.set_param("release", 100.0);
    s.note_on(0, 60, 127);
    let out = run(&mut s, 24_000);
    // Linear attack: halfway up at 50 ms, full level at 100 ms, then decay to the sustain level.
    assert!((out[0][2400] - 0.25).abs() < 0.01, "attack midpoint {}", out[0][2400]);
    assert!(peak(&out[0][4700..4900]) > 0.49);
    assert!((out[0][20_000] - 0.25).abs() < 0.005, "sustain {}", out[0][20_000]);
    s.note_off(0, 60);
    let out = run(&mut s, 24_000);
    assert!(out[0][100] > 0.2, "release starts from the sustain level");
    assert!(peak(&out[0][5000..]) < 1e-3, "released after 100 ms");
    assert_eq!(peak(&out[0][12_000..]), 0.0, "the voice ended");
}

#[test]
fn gate_mode_stops_on_note_off_and_one_shot_plays_through() {
    let mut s = sampler(mono(SR, vec![0.5; 24_000]));
    s.set_param("release", 1.0);
    s.note_on(0, 60, 127);
    s.note_off(1000, 60);
    let out = run(&mut s, 24_000);
    assert!(peak(&out[0][..900]) > 0.1);
    assert_eq!(peak(&out[0][2000..]), 0.0, "gate: released at the note-off");
    s.set_param("play_mode", 1.0);
    s.reset();
    s.note_on(0, 60, 127);
    s.note_off(1000, 60);
    let out = run(&mut s, 30_000);
    assert!(peak(&out[0][20_000..23_900]) > 0.1, "one shot: ignores the note-off");
    assert_eq!(peak(&out[0][24_100..]), 0.0, "and stops at the end of the sample");
    assert!(s.tail_samples() >= 24_000, "a one-shot's tail covers the sample");
    // Stopping the transport still silences one-shots.
    s.reset();
    s.note_on(0, 60, 127);
    run(&mut s, 512);
    s.all_notes_off();
    assert_eq!(peak(&run(&mut s, 4800)[0][2400..]), 0.0);
}

#[test]
fn retriggering_a_held_key_releases_the_old_voice() {
    let mut s = sampler(mono(SR, vec![0.25; 48_000]));
    s.set_param("velocity", 0.0);
    s.set_param("release", 1.0);
    s.note_on(0, 60, 127);
    s.note_on(256, 60, 127);
    let out = run(&mut s, 4800);
    assert!(peak(&out[0][2400..]) < 0.26, "voices did not stack: {}", peak(&out[0][2400..]));
    // One-shots overlap.
    s.set_param("play_mode", 1.0);
    s.reset();
    s.note_on(0, 60, 127);
    s.note_on(256, 60, 127);
    let out = run(&mut s, 4800);
    assert!((peak(&out[0][2400..]) - 0.5).abs() < 1e-3);
}

#[test]
fn forward_loop_sustains_past_the_end() {
    let data = sine(480.0, SR, 4800);
    let mut s = sampler(mono(SR, data.clone()));
    s.set_param("velocity", 0.0);
    s.set_param("loop_mode", 1.0);
    s.set_param("loop_start", 50.0);
    s.note_on(0, 60, 127);
    let out = run(&mut s, 48_000);
    assert!(peak(&out[0][40_000..]) > 0.4, "still sounding long after the 0.1 s sample");
    // After the first pass it repeats the loop region (2400 frames, whole cycles of 480 Hz).
    for i in 0..2400 {
        assert!((out[0][4800 + i] - data[2400 + i]).abs() < 1e-4, "frame {i}");
    }
    assert!((freq(&out[0][4800..], SR) - 480.0).abs() < 1.0);
    // Without the loop the note ends with the sample.
    s.set_param("loop_mode", 0.0);
    s.reset();
    s.note_on(0, 60, 127);
    assert_eq!(peak(&run(&mut s, 9600)[0][4900..]), 0.0);
}

#[test]
fn ping_pong_loop_reverses_direction() {
    // A rising ramp, looped ping-pong over the whole sample, rises then falls.
    let data: Vec<f32> = (0..1000).map(|i| i as f32 / 1000.0).collect();
    let mut s = sampler(mono(SR, data));
    s.set_param("velocity", 0.0);
    s.set_param("loop_mode", 2.0);
    s.note_on(0, 60, 127);
    let out = run(&mut s, 3000);
    assert!(out[0][900] > out[0][500], "rising");
    assert!(out[0][1500] < out[0][1100], "falling after the loop end");
    assert!(out[0][2500] > out[0][2100], "rising again after the loop start");
    assert!(out[0].iter().all(|x| x.is_finite() && *x <= 1.0));
}

/// Where a ping-pong voice is after `n` steps, by walking a triangle wave over the loop.
fn triangle(start: f64, forward: bool, step: f64, n: u32, ls: f64, le: f64) -> (f64, bool) {
    let width = le - ls;
    // Unfold the walk onto one line, then fold it back: phase 0..width rising, width..2 width falling.
    let signed = if forward { start - ls } else { (le - start) + width };
    let t = (signed + f64::from(n) * step).rem_euclid(2.0 * width);
    if t < width { (ls + t, true) } else { (le - (t - width), false) }
}

#[test]
fn a_ping_pong_step_wider_than_the_loop_keeps_the_phase() {
    let (ls, le) = (100.0, 110.0);
    // Steps below, equal to and above the loop's width, with fractions, both ways round.
    for step in [0.37, 3.0, 9.99, 10.0, 10.5, 23.7, 25.0, 31.3, 99.9] {
        for forward in [true, false] {
            let mut v = Voice::new();
            v.pos = if forward { 102.5 } else { 107.25 };
            v.forward = forward;
            v.step = step;
            let start = v.pos;
            for n in 1..=40u32 {
                advance(&mut v, 1000.0, Some((ls, le)), LoopMode::PingPong);
                let (want, want_forward) = triangle(start, forward, step, n, ls, le);
                assert!(v.pos >= ls - 1e-9 && v.pos <= le + 1e-9, "step {step} n {n}: {} left the loop", v.pos);
                // At an exact end the direction is where the position is heading next.
                let at_end = (want - ls).abs() < 1e-6 || (want - le).abs() < 1e-6;
                assert!((v.pos - want).abs() < 1e-6, "step {step} {forward} n {n}: at {} want {want}", v.pos);
                assert!(at_end || v.forward == want_forward, "step {step} {forward} n {n}: direction");
            }
        }
    }
}

#[test]
fn a_ping_pong_step_below_the_loop_width_moves_as_before() {
    let mut v = Voice::new();
    v.pos = 108.0;
    v.step = 5.0;
    advance(&mut v, 1000.0, Some((100.0, 110.0)), LoopMode::PingPong);
    assert_eq!((v.pos, v.forward), (107.0, false), "one reflection off the end");
    advance(&mut v, 1000.0, Some((100.0, 110.0)), LoopMode::PingPong);
    assert_eq!((v.pos, v.forward), (102.0, false));
    advance(&mut v, 1000.0, Some((100.0, 110.0)), LoopMode::PingPong);
    assert_eq!((v.pos, v.forward), (103.0, true), "and one off the start");
}

#[test]
fn a_loop_too_short_to_loop_plays_once() {
    let mut s = sampler(mono(SR, vec![0.5; 1000]));
    s.set_param("loop_mode", 1.0);
    s.set_param("loop_start", 40.0);
    s.set_param("loop_end", 40.0);
    s.note_on(0, 60, 127);
    assert_eq!(peak(&run(&mut s, 4800)[0][1100..]), 0.0);
}

#[test]
fn sample_start_skips_into_the_sample() {
    let data: Vec<f32> = (0..1000).map(|i| i as f32 / 1000.0).collect();
    let mut s = sampler(mono(SR, data));
    s.set_param("velocity", 0.0);
    s.set_param("attack", 0.1);
    s.set_param("start", 50.0);
    s.note_on(0, 60, 127);
    let out = run(&mut s, 2000);
    assert!((out[0][10] - 0.509).abs() < 0.002, "{}", out[0][10]);
    assert_eq!(peak(&out[0][520..]), 0.0, "half the sample left");
}

#[test]
fn stereo_samples_keep_their_sides() {
    let sample = SampleBuffer { sample_rate: SR, channels: vec![vec![0.5; 4800], vec![-0.25; 4800]] };
    let mut s = sampler(sample);
    s.set_param("velocity", 0.0);
    s.note_on(0, 60, 127);
    let out = run(&mut s, 2400);
    assert!((out[0][1000] - 0.5).abs() < 1e-6);
    assert!((out[1][1000] + 0.25).abs() < 1e-6);
}

#[test]
fn note_offsets_are_sample_accurate() {
    let mut s = sampler(mono(SR, vec![0.5; 4800]));
    s.note_on(300, 60, 127);
    let out = run(&mut s, 512);
    assert!(out[0][..300].iter().all(|&v| v == 0.0));
    assert!(out[0][301..].iter().any(|&v| v != 0.0));
}

#[test]
fn many_notes_steal_voices_and_stay_bounded() {
    let mut s = sampler(mono(SR, sine(220.0, SR, 48_000)));
    s.set_param("level", 12.0);
    for n in 0..100u8 {
        s.note_on(usize::from(n), n, 127);
    }
    let out = run(&mut s, 9600);
    assert!(out[0].iter().all(|v| v.is_finite()));
    assert!(s.voices.iter().filter(|v| v.active()).count() <= VOICES);
}

#[test]
fn a_new_sample_stops_the_old_voices() {
    let mut s = sampler(mono(SR, vec![0.5; 48_000]));
    s.note_on(0, 60, 127);
    run(&mut s, 512);
    assert!(s.set_sample(Some(Arc::new(mono(SR, vec![0.1; 10])))));
    assert_eq!(peak(&run(&mut s, 512)[0]), 0.0);
    assert!(s.set_sample(None));
    s.note_on(0, 60, 127);
    assert_eq!(peak(&run(&mut s, 512)[0]), 0.0);
}

#[test]
fn hostile_samples_and_params_never_panic() {
    let samples = [
        SampleBuffer { sample_rate: f32::NAN, channels: vec![vec![0.5; 100]] },
        SampleBuffer { sample_rate: 0.0, channels: vec![vec![0.5; 100]] },
        SampleBuffer { sample_rate: f32::INFINITY, channels: vec![vec![0.5; 100]] },
        SampleBuffer { sample_rate: 1.0e-30, channels: vec![vec![0.5; 100]] },
        SampleBuffer { sample_rate: SR, channels: vec![] },
        SampleBuffer { sample_rate: SR, channels: vec![vec![]] },
        SampleBuffer { sample_rate: SR, channels: vec![vec![0.5; 100], vec![0.5; 3]] },
        SampleBuffer { sample_rate: SR, channels: vec![vec![0.5; 1]] },
        SampleBuffer { sample_rate: SR, channels: vec![vec![f32::NAN; 100]; 9] },
    ];
    let params: Vec<(&str, f32)> = SAMPLER_PARAMS.iter().flat_map(|p| [(p.id, f32::NAN), (p.id, f32::INFINITY), (p.id, -1.0e30)]).collect();
    for sample in samples {
        let mut s = Sampler::new();
        s.prepare(f32::NAN, 0, 99);
        s.set_sample(Some(Arc::new(sample)));
        for (id, v) in &params {
            assert!(s.set_param(id, *v));
            for n in [0u8, 60, 127, 255] {
                s.note_on(0, n, 255);
                s.note_on(7, n, 1);
            }
            let mut io = vec![vec![0.0f32; 64]; 3];
            s.process(&mut io, 1000);
            assert!(io.iter().flatten().all(|v| v.is_finite()), "{id} = {v}");
            s.process(&mut [], 64);
            let _ = s.tail_samples();
        }
    }
    // Loops with every mode at the extremes of pitch.
    let mut s = sampler(mono(SR, sine(100.0, SR, 1000)));
    for mode in [0.0, 1.0, 2.0] {
        s.set_param("loop_mode", mode);
        for (t, root) in [(48.0, 0.0), (-48.0, 127.0)] {
            s.set_param("transpose", t);
            s.set_param("root_note", root);
            s.note_on(0, 127, 127);
            s.note_on(0, 0, 127);
            let out = run(&mut s, 4096);
            assert!(out[0].iter().all(|v| v.is_finite() && v.abs() < 4.0), "mode {mode} transpose {t}");
        }
    }
}

/// A sample with its zones and slices.
struct Programmed(SampleBuffer, SampleProgram);

impl SampleSource for Programmed {
    fn sample_rate(&self) -> f32 {
        self.0.sample_rate
    }
    fn num_channels(&self) -> usize {
        self.0.channels.len()
    }
    fn channel(&self, ch: usize) -> Option<&[f32]> {
        self.0.channel(ch)
    }
    fn program(&self) -> Option<&SampleProgram> {
        Some(&self.1)
    }
}

fn programmed(sample: SampleBuffer, program: SampleProgram) -> Sampler {
    let mut s = Sampler::new();
    s.prepare(SR, 512, 2);
    s.set_param("velocity", 0.0);
    s.set_param("release", 1.0);
    assert!(s.set_sample(Some(Arc::new(Programmed(sample, program)))));
    s
}

fn zone(level: f32, keys: (u8, u8), vels: (u8, u8)) -> ProgramZone {
    ProgramZone {
        sample: Arc::new(mono(SR, vec![level; 48_000])),
        root: keys.0,
        keys,
        vels,
        tune: 0.0,
        gain: 1.0,
        pan: 0.0,
        start: 0.0,
        end: 1.0,
        loop_mode: LoopMode::Off,
        loop_start: 0.0,
        loop_end: 1.0,
        crossfade_ms: 0.0,
        one_shot: false,
        reverse: false,
        choke: 0,
    }
}

#[test]
fn zones_are_picked_by_key_and_velocity_and_choke_their_group() {
    let mut low = zone(0.1, (36, 47), (1, 127));
    let soft = zone(0.2, (48, 60), (1, 63));
    let hard = zone(0.4, (48, 60), (64, 127));
    let mut open = zone(0.3, (70, 70), (1, 127));
    let mut closed = zone(0.05, (71, 71), (1, 127));
    (low.pan, open.choke, closed.choke, open.one_shot) = (-1.0, 3, 3, true);
    let zones = vec![low, soft, hard, open, closed];
    let mut s = programmed(mono(SR, vec![0.9; 100]), SampleProgram { zones, slices: Vec::new() });
    let level = |s: &mut Sampler, note, vel| {
        s.reset();
        s.note_on(0, note, vel);
        let out = run(s, 2400);
        (out[0][2000], out[1][2000])
    };
    assert_eq!(level(&mut s, 40, 100), (0.1, 0.0), "panned hard left");
    assert_eq!(level(&mut s, 50, 30).0, 0.2);
    assert_eq!(level(&mut s, 50, 100).0, 0.4);
    assert_eq!(level(&mut s, 90, 100).0, 0.0, "no zone there");
    s.reset();
    s.note_on(0, 70, 100);
    s.note_on(1000, 71, 100);
    let out = run(&mut s, 2400);
    assert!((out[0][500] - 0.3).abs() < 1e-4);
    assert!((out[0][2000] - 0.05).abs() < 1e-4, "the closed hat cut the open one: {}", out[0][2000]);
}

#[test]
fn slices_sit_on_consecutive_keys_and_gate_or_play_through() {
    // Four quarters at different levels.
    let data: Vec<f32> = (0..4).flat_map(|i| vec![0.1 * (i + 1) as f32; 4800]).collect();
    let mut s = programmed(mono(SR, data), SampleProgram { zones: Vec::new(), slices: vec![0.0, 0.25, 0.5, 0.75] });
    s.set_param("play_mode", 2.0);
    s.set_param("slice_root", 60.0);
    s.note_on(0, 62, 127);
    let out = run(&mut s, 9600);
    assert!((out[0][1000] - 0.3).abs() < 1e-4, "the third slice at its own pitch: {}", out[0][1000]);
    assert_eq!(peak(&out[0][4900..]), 0.0, "and no further");
    s.reset();
    s.note_on(0, 59, 127);
    s.note_on(0, 64, 127);
    assert_eq!(peak(&run(&mut s, 1000)[0]), 0.0, "no slice on those keys");
    for (gate, sounding) in [(1.0, false), (0.0, true)] {
        s.reset();
        s.set_param("slice_gate", gate);
        s.note_on(0, 60, 127);
        s.note_off(480, 60);
        assert_eq!(peak(&run(&mut s, 4000)[0][2000..]) > 0.05, sounding, "gate {gate}");
    }
}

#[test]
fn the_filter_bend_and_lfo_shape_the_sound() {
    let play = |edit: &[(&str, f32)], bend: u8| {
        let mut s = sampler(mono(SR, sine(4000.0, SR, 48_000)));
        for (id, v) in edit {
            assert!(s.set_param(id, *v), "{id}");
        }
        s.midi(0, [0xE0, if bend == 64 { 0 } else { 127 }, bend]);
        s.note_on(0, 60, 127);
        run(&mut s, 12_000)[0][4800..].to_vec()
    };
    let flat = play(&[], 64);
    assert!(peak(&play(&[("filter_type", 2.0), ("cutoff", 200.0)], 64)) < 0.01 * peak(&flat), "low-pass takes a 4 kHz tone away");
    assert!(peak(&play(&[("filter_type", 2.0), ("cutoff", 200.0), ("filter_env", 100.0), ("filter_sustain", 100.0)], 64)) > 0.8 * peak(&flat));
    assert!((freq(&play(&[("bend_range", 12.0)], 127), SR) - 8000.0).abs() < 30.0, "bent up an octave");
    let tremolo = play(&[("lfo1_amp", 100.0), ("lfo1_shape", 4.0), ("lfo1_rate", 10.0)], 64);
    assert!(peak(&tremolo[100..2000]) < 0.01 && peak(&tremolo[2500..4000]) > 0.3, "the square LFO gates it");
}

#[test]
fn mono_returns_to_the_held_key_and_legato_glides_without_restarting() {
    let mut s = sampler(mono(SR, sine(440.0, SR, 96_000)));
    s.set_param("voice_mode", 1.0);
    s.set_param("release", 1.0);
    s.note_on(0, 60, 127);
    s.note_on(4800, 72, 127);
    s.note_off(14_400, 72);
    let out = run(&mut s, 24_000);
    assert!((freq(&out[0][6000..14_000], SR) - 880.0).abs() < 3.0, "one voice, the new key");
    assert!((freq(&out[0][16_000..], SR) - 440.0).abs() < 3.0, "back to the key still held");
    s.reset();
    s.set_param("voice_mode", 2.0);
    s.set_param("glide", 200.0);
    s.note_on(0, 60, 127);
    s.note_on(4800, 72, 127);
    let out = run(&mut s, 28_800);
    let (early, late) = (freq(&out[0][5000..7000], SR), freq(&out[0][19_200..], SR));
    assert!(early > 450.0 && early < 700.0, "still on the way up: {early}");
    assert!((late - 880.0).abs() < 3.0, "arrived: {late}");
}

/// Playback and bounce use different block sizes; they have to sound the same.
#[test]
fn block_size_does_not_change_the_sound() {
    let render = |block: usize| {
        let mut s = sampler(mono(SR, sine(330.0, SR, 9600)));
        for (id, v) in [("filter_type", 1.0), ("cutoff", 900.0), ("filter_env", 40.0), ("loop_mode", 1.0), ("crossfade", 20.0), ("loop_start", 50.0)]
        {
            s.set_param(id, v);
        }
        for (id, v) in [("lfo1_pitch", 0.5), ("lfo2_cutoff", 50.0), ("lfo2_shape", 5.0), ("glide", 30.0), ("voice_mode", 2.0)] {
            s.set_param(id, v);
        }
        s.note_on(10, 60, 100);
        s.note_on(3000, 67, 100);
        let mut out = Vec::new();
        let mut buf = vec![vec![0.0f32; block]; 2];
        while out.len() < 24_000 {
            s.process(&mut buf, block);
            out.extend_from_slice(&buf[0]);
        }
        out.truncate(24_000);
        out
    };
    assert!(render(64) == render(1024));
}
