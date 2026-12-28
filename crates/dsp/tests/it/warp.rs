//! Warp and pitch shaping, measured on signals whose pitch and timing are known.

use soundcraft_dsp::pitch_track::{midi, track};
use soundcraft_dsp::warp::{Algorithm, Pin, Shaping, WarpMap, attacks, render, shape};
use std::f64::consts::TAU;

pub(crate) const SR: f32 = 48_000.0;

fn pin(src: f64, out: f64) -> Pin {
    Pin { src, out }
}

fn stretched(len: usize, ratio: f64) -> (WarpMap, usize) {
    let out = (len as f64 * ratio).round();
    (WarpMap::new([pin(0.0, 0.0), pin(len as f64, out)]), out as usize)
}

/// Harmonics of `f` with a formant near 700 Hz and one near 1200 Hz, as in an open vowel.
pub(crate) fn vowel(f: impl Fn(f64) -> f64, secs: f64) -> Vec<f32> {
    let mut phase = 0.0f64;
    (0..(secs * f64::from(SR)) as usize)
        .map(|i| {
            let hz = f(i as f64 / f64::from(SR));
            phase += hz / f64::from(SR);
            let level = |h: f64| {
                let near = |c: f64, w: f64| (-((h - c) / w).powi(2)).exp();
                near(700.0, 130.0) + 0.6 * near(1200.0, 150.0) + 0.02
            };
            (1..=(6000.0 / hz) as usize).map(|k| level(hz * k as f64) * (TAU * phase * k as f64).sin()).sum::<f64>() as f32 * 0.2
        })
        .collect()
}

fn chord(secs: f64) -> Vec<f32> {
    (0..(secs * f64::from(SR)) as usize)
        .map(|i| {
            let t = i as f64 / f64::from(SR);
            [220.0, 277.18, 329.63].iter().map(|f| (TAU * f * t).sin()).sum::<f64>() as f32 * 0.2
        })
        .collect()
}

/// The strength of `hz` in the middle of `x`.
pub(crate) fn strength(x: &[f32], hz: f64) -> f64 {
    let n = x.len();
    let (mut re, mut im) = (0.0, 0.0);
    for (i, v) in x.iter().enumerate() {
        let w = 0.5 - 0.5 * (TAU * i as f64 / n as f64).cos();
        let a = TAU * hz * i as f64 / f64::from(SR);
        re += f64::from(*v) * w * a.cos();
        im += f64::from(*v) * w * a.sin();
    }
    re.hypot(im) * 4.0 / n as f64
}

/// How far, in cents, the partial near `hz` is from it.
pub(crate) fn cents_off(x: &[f32], hz: f64) -> f64 {
    let at = |c: f64| strength(x, hz * 2f64.powf(c / 1200.0));
    let coarse = (-12..=12).map(|c| f64::from(c) * 4.0).max_by(|a, b| at(*a).total_cmp(&at(*b))).unwrap();
    (-20..=20).map(|c| coarse + f64::from(c) * 0.2).max_by(|a, b| at(*a).total_cmp(&at(*b))).unwrap()
}

/// The largest bend from one sample to the next, which a click stands out in.
pub(crate) fn roughness(x: &[f32]) -> f32 {
    x.windows(3).map(|w| (w[0] - 2.0 * w[1] + w[2]).abs()).fold(0.0, f32::max)
}

pub(crate) fn hits(at: &[usize], len: usize) -> Vec<f32> {
    let mut x = vec![0.0f32; len];
    let mut seed = 9u32;
    for a in at {
        for i in 0..6000 {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let noise = seed as f32 / u32::MAX as f32 * 2.0 - 1.0;
            if let Some(v) = x.get_mut(a + i) {
                *v += 0.6 * noise * (-(i as f32) / 900.0).exp();
            }
        }
    }
    x
}

#[test]
fn stretching_a_chord_keeps_its_pitch_and_adds_no_clicks() {
    let x = chord(2.0);
    for (algorithm, ratio) in [(Algorithm::Polyphonic, 1.37), (Algorithm::Polyphonic, 0.7), (Algorithm::Rhythmic, 1.2)] {
        let (map, len) = stretched(x.len(), ratio);
        let y = render(std::slice::from_ref(&x), &map, &[], algorithm, SR, len).remove(0);
        assert_eq!(y.len(), len);
        let middle = &y[len / 4..len * 3 / 4];
        for f in [220.0, 277.18, 329.63] {
            let off = cents_off(middle, f);
            println!("{algorithm:?} x{ratio}: {f} Hz is {off:.1} cents off, level {:.3}", strength(middle, f));
            assert!(off.abs() < 3.0, "{algorithm:?} x{ratio}: {f} Hz is {off} cents off");
        }
        let (was, now) = (roughness(&x), roughness(middle));
        println!("  roughness {was} -> {now}");
        assert!(now < was * 1.6, "{algorithm:?} x{ratio}: a bend of {now} where the source has {was}");
    }
}

#[test]
fn stretching_a_voice_keeps_its_pitch_and_adds_no_clicks() {
    let x = vowel(|_| 147.0, 2.0);
    for ratio in [0.8, 1.5] {
        let (map, len) = stretched(x.len(), ratio);
        let y = render(std::slice::from_ref(&x), &map, &[], Algorithm::Monophonic, SR, len).remove(0);
        let middle = &y[len / 4..len * 3 / 4];
        let off = cents_off(middle, 147.0 * 5.0);
        println!("x{ratio}: {off} cents, roughness {} -> {}", roughness(&x), roughness(middle));
        assert!(off.abs() < 3.0, "x{ratio}: {off} cents off");
        assert!(roughness(middle) < roughness(&x) * 1.4, "x{ratio}");
    }
}

#[test]
fn speed_takes_the_pitch_along() {
    let (map, len) = stretched(96_000, 1.25);
    let y = render(&[chord(2.0)], &map, &[], Algorithm::Speed, SR, len).remove(0);
    let off = cents_off(&y[len / 4..len * 3 / 4], 220.0 / 1.25);
    assert!(off.abs() < 1.0, "{off} cents");
}

#[test]
fn attacks_land_where_the_pins_say() {
    let at = [4_800, 24_000, 48_000, 72_000];
    let x = hits(&at, 96_000);
    let to = [4_800.0, 26_400.0, 45_600.0, 76_800.0];
    let map = WarpMap::new([pin(0.0, 0.0)].into_iter().chain(at.iter().zip(to).map(|(s, o)| pin(*s as f64, o))).chain([pin(96_000.0, 96_000.0)]));
    for algorithm in Algorithm::ALL {
        let y = render(std::slice::from_ref(&x), &map, &at, algorithm, SR, 96_000);
        for t in to {
            // Before each hit is silence: the first sample that rises from it is where the hit is.
            let from = t as usize - 1_500;
            let found = from + y[0][from..].iter().position(|v| v.abs() > 0.03).unwrap();
            assert!((found as f64 - t).abs() <= 5.0, "{algorithm:?}: a hit meant for {t} is at {found}");
        }
        assert!(y[0][..4_600] == x[..4_600], "{algorithm:?}: what no pin moves is as it was");
    }
}

#[test]
fn hostile_maps_and_audio_are_survived() {
    let bad = [f32::NAN, f32::INFINITY, 1.0e30, -1.0, 0.0];
    let x: Vec<f32> = bad.iter().cycle().take(9_000).copied().collect();
    let maps = [
        WarpMap::default(),
        WarpMap::new([pin(f64::NAN, 0.0), pin(5.0, 5.0), pin(6.0, 1.0)]),
        WarpMap::new([pin(-1.0e12, 0.0), pin(1.0e12, 100.0)]),
        WarpMap::new([pin(0.0, 0.0), pin(1.0, 20.0), pin(9_000.0, 9_100.0)]),
    ];
    for map in &maps {
        for algorithm in Algorithm::ALL {
            for sr in [f32::NAN, 1.0, 8_000.0] {
                let y = render(&[x.clone(), Vec::new()], map, &[0, 1, 5, 4_000, 1 << 60], algorithm, sr, 9_100);
                assert_eq!((y.len(), y[0].len()), (2, 9_100));
            }
        }
    }
}

#[test]
fn the_tracker_follows_a_gliding_voice() {
    let glide = |t: f64| 110.0 * 2f64.powf(t);
    let t = track(&vowel(glide, 2.0), SR);
    let mut worst = 0.0f64;
    for i in 20..380 {
        let at = (i * t.hop) as f64;
        let hz = t.at(at).unwrap_or_else(|| panic!("no pitch at {at}"));
        worst = worst.max((1200.0 * (hz / glide(at / f64::from(SR))).log2()).abs());
    }
    println!("worst {worst} cents");
    assert!(worst < 8.0, "{worst} cents");
    assert!(track(&hits(&[1000], 24_000), SR).hz.iter().filter(|h| **h > 0.0).count() < 12, "noise has no pitch");
}

#[test]
fn a_shifted_voice_has_the_new_pitch_and_the_old_vowel() {
    let x = vowel(|_| 147.0, 2.0);
    let t = track(&x, SR);
    let (map, len) = stretched(x.len(), 1.0);
    for semitones in [-4.0, 3.0, 7.0] {
        let ratio = 2f64.powf(semitones / 12.0);
        let y = shape(std::slice::from_ref(&x), &Shaping { track: &t, map: &map, pitch: &|_| ratio, formant: &|_| 1.0, gain: &|_| 1.0 }, SR, len)
            .remove(0);
        let middle = &y[len / 4..len * 3 / 4];
        let now = track(middle, SR);
        let hz = now.at(24_000.0).unwrap();
        let off = 100.0 * (midi(hz) - midi(147.0 * ratio));
        // The strongest partial is still the one nearest to the first formant.
        let loudest = (1..12).map(|k| 147.0 * ratio * f64::from(k)).max_by(|a, b| strength(middle, *a).total_cmp(&strength(middle, *b))).unwrap();
        println!("{semitones}: {off:.2} cents off, loudest {loudest:.0} Hz, roughness {} -> {}", roughness(&x), roughness(middle));
        assert!(off.abs() < 4.0, "{semitones} semitones: {off} cents off");
        assert!((loudest - 700.0).abs() < 110.0, "{semitones} semitones: the vowel moved to {loudest} Hz");
        assert!(roughness(middle) < roughness(&x) * 2.0, "{semitones} semitones");
    }
}

#[test]
fn a_low_note_has_one_attack_and_quick_hits_have_all_of_theirs() {
    // A bass line of 55 and 41 Hz, with harmonics and a slow decay, legato at one second.
    let mut bass: Vec<f32> = (0..2 * 48_000)
        .map(|i| {
            let (t, second) = (i as f64 / f64::from(SR), i >= 48_000);
            let hz = if second { 41.2 } else { 55.0 };
            let since = if second { t - 1.0 } else { t };
            let wave: f64 = (1..=6).map(|k| (TAU * hz * f64::from(k) * since).sin() / f64::from(k)).sum();
            (wave * (0.6 + 0.4 * (-since * 6.0).exp()) * (since * 400.0).min(1.0) * 0.3) as f32
        })
        .collect();
    bass.splice(0..0, vec![0.0; 9_600]);
    let found = attacks(&[bass], SR, 0.5);
    assert!(found.len() == 2 && found[0].abs_diff(9_600) < 240 && found[1].abs_diff(57_600) < 480, "{found:?}");
    let at: Vec<usize> = (0..12).map(|i| 4_800 + i * 3_000).collect();
    let found = attacks(&[hits(&at, 48_000)], SR, 0.5);
    assert!(found.len() == at.len() && found.iter().zip(&at).all(|(f, a)| f.abs_diff(*a) < 48), "{found:?}");
}
