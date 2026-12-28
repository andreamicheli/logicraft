//! Encodes synthetic sound and measures what an independent decoder makes of it.

mod files;
mod hostile;
mod quality;

use soundcraft_mp3::{Config, FileWriter, Rate, Tags};
use std::io::Cursor;

/// The MP3 file of `channels`, written in uneven blocks as a renderer might.
fn encode(channels: &[Vec<f32>], config: Config, tags: &Tags) -> Vec<u8> {
    let frames = channels.iter().map(Vec::len).max().unwrap_or(0);
    let mut file = FileWriter::new(Cursor::new(Vec::new()), config, tags).unwrap();
    let mut at = 0;
    for n in [1, 4096, 577, 1152, 100_000].into_iter().cycle() {
        if at == frames {
            break;
        }
        let end = (at + n).min(frames);
        let block: Vec<&[f32]> = channels.iter().map(|c| &c[at.min(c.len())..end.min(c.len())]).collect();
        file.write(&block, end - at).unwrap();
        at = end;
    }
    file.finish().unwrap().into_inner()
}

fn decode(mp3: &[u8]) -> craft_audio::AudioBuffer {
    craft_audio::decode(mp3, None).unwrap().1
}

/// `channels` after a trip through an MP3 at 44.1 kHz.
fn round_trip(channels: &[Vec<f32>], rate: Rate) -> Vec<Vec<f32>> {
    let out = decode(&encode(channels, Config::new(44_100, channels.len(), rate), &Tags::default()));
    assert_eq!(out.sample_rate, 44_100);
    out.channels
}

fn energy(x: &[f32]) -> f64 {
    x.iter().map(|v| f64::from(*v).powi(2)).sum()
}

fn db(ratio: f64) -> f64 {
    10.0 * ratio.max(1e-30).log10()
}

/// The difference between `a` and `b`.
fn noise(a: &[f32], b: &[f32]) -> Vec<f32> {
    a.iter().zip(b).map(|(a, b)| a - b).collect()
}

/// How far the noise that coding added is under the signal, dB.
fn signal_to_noise(input: &[Vec<f32>], output: &[Vec<f32>]) -> f64 {
    let signal: f64 = input.iter().map(|c| energy(c)).sum();
    let noise: f64 = input.iter().zip(output).map(|(a, b)| energy(&noise(a, b))).sum();
    db(signal / noise.max(1e-30))
}

/// White noise in ±1 from a fixed seed.
fn white(seed: u64) -> impl FnMut() -> f32 {
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 40) as f32 / (1 << 23) as f32 - 1.0
    }
}

fn sine(hz: f64, rate: f64, frames: usize, level: f64) -> Vec<f32> {
    (0..frames).map(|i| ((i as f64 * hz / rate * std::f64::consts::TAU).sin() * level) as f32).collect()
}

/// A stereo song of sorts: chords with overtones, a bass, and noise bursts on the beat.
fn song(frames: usize) -> Vec<Vec<f32>> {
    let mut hiss = white(3);
    let mut left = Vec::with_capacity(frames);
    let mut right = Vec::with_capacity(frames);
    for i in 0..frames {
        let t = i as f64 / 44_100.0;
        let tone = |hz: f64| (1..9).map(|k| (t * hz * f64::from(k) * std::f64::consts::TAU).sin() / f64::from(k * k)).sum::<f64>();
        let hit = f64::from(hiss()) * (-(t % 0.5) * 40.0).exp() * 0.3;
        let bass = tone(55.0) * 0.15;
        left.push(((tone(261.6) + tone(392.0)) * 0.08 + bass + hit) as f32);
        right.push(((tone(329.6) + tone(392.0)) * 0.08 + bass + hit) as f32);
    }
    vec![left, right]
}
