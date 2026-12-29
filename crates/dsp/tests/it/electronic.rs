//! The effects for electronic music: the auto filter and the delay's ping-pong and ducking.

use soundcraft_dsp::{Plugin, Transport, create};
use std::f32::consts::TAU;

const SR: f32 = 48_000.0;
const BLOCK: usize = 512;

fn prepared(id: &str, params: &[(&str, f32)]) -> Box<dyn Plugin> {
    let mut p = create(id).unwrap();
    for (param, value) in params {
        assert!(p.set_param(param, *value), "{param}");
    }
    p.prepare(SR, BLOCK, 2);
    p
}

/// Both channels through `p`, keyed when `key` is given, with the transport playing from `quarters` at 120.
fn run(p: &mut dyn Plugin, input: [&[f32]; 2], key: Option<&[f32]>, quarters: f64) -> Vec<Vec<f32>> {
    let mut out = vec![Vec::new(); 2];
    for (i, (left, right)) in input[0].chunks(BLOCK).zip(input[1].chunks(BLOCK)).enumerate() {
        let at = quarters + (i * BLOCK) as f64 * 2.0 / f64::from(SR);
        p.set_transport(&Transport { playing: true, tempo: 120.0, numerator: 4, denominator: 4, quarters: at, ..Transport::default() });
        let mut io = vec![left.to_vec(), right.to_vec()];
        match key {
            Some(key) => {
                let part = key[i * BLOCK..][..left.len()].to_vec();
                p.process_keyed(&mut io, &[part.clone(), part], left.len());
            }
            None => p.process(&mut io, left.len()),
        }
        out.iter_mut().zip(io).for_each(|(o, c)| o.extend(c));
    }
    out
}

fn sine(freq: f32, amp: f32, len: usize) -> Vec<f32> {
    (0..len).map(|i| amp * (TAU * freq * i as f32 / SR).sin()).collect()
}

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt()
}

#[test]
fn the_auto_filter_opens_with_its_key() {
    let tone = sine(4000.0, 0.2, 24_000);
    let loud = sine(100.0, 1.0, 24_000);
    let quiet = vec![0.0; 24_000];
    let through = |key: &[f32]| {
        let mut p = prepared("auto_filter", &[("cutoff", 200.0), ("env_amount", 100.0)]);
        rms(&run(p.as_mut(), [&tone, &tone], Some(key), 0.0)[0][12_000..])
    };
    let (shut, open) = (through(&quiet), through(&loud));
    assert!(open > 4.0 * shut, "{shut} {open}");
}

#[test]
fn the_auto_filters_synced_lfo_follows_the_song_position() {
    let tone = sine(2000.0, 0.2, 24_000);
    let from = |quarters| {
        // One cycle a bar, deep enough to open and close the filter around the tone.
        let mut p = prepared("auto_filter", &[("env_amount", 0.0), ("lfo_amount", 100.0), ("lfo_shape", 4.0)]);
        rms(&run(p.as_mut(), [&tone, &tone], None, quarters)[0][12_000..])
    };
    assert!(from(0.0) > 4.0 * from(2.0), "the square is up in the first half of the bar and down in the second");
    assert!((from(4.0) - from(0.0)).abs() < 0.01, "every bar is the same");
}

#[test]
fn a_ping_pong_delay_answers_from_the_other_side() {
    let mut click = vec![0.0; 48_000];
    click[0] = 1.0;
    let mut p = prepared("mod_delay", &[("time", 100.0), ("feedback", 60.0), ("mix", 100.0), ("pingpong", 1.0)]);
    let out = run(p.as_mut(), [&click, &click], None, 0.0);
    let echo = |c: usize, nth: usize| out[c][nth * 4800 - 50..nth * 4800 + 50].iter().fold(0.0f32, |a, x| a.max(x.abs()));
    assert!(echo(0, 1) > 0.3 && echo(1, 1) < 0.01, "first on the left");
    assert!(echo(1, 2) > 0.2 && echo(0, 2) < 0.01, "then on the right");
    assert!(echo(0, 3) > 0.1, "and back");
}

#[test]
fn a_ducking_delay_steps_back_while_the_input_plays() {
    // A tone for a second, then silence.
    let mut input = sine(440.0, 0.5, 96_000);
    input[48_000..].fill(0.0);
    let wet = |duck| {
        let mut p = prepared("mod_delay", &[("time", 250.0), ("feedback", 70.0), ("mix", 100.0), ("duck", duck)]);
        let out = run(p.as_mut(), [&input, &input], None, 0.0);
        (rms(&out[0][24_000..48_000]), rms(&out[0][72_000..84_000]))
    };
    let (plain, ducked) = (wet(0.0), wet(100.0));
    assert!(ducked.0 < 0.1 * plain.0, "quiet under the input: {ducked:?} {plain:?}");
    assert!(ducked.1 > 0.5 * plain.1, "back after it: {ducked:?} {plain:?}");
}
