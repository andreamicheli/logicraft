//! Tune, measured on a sung line whose notes, glides and vibrato are known.

use crate::warp::{SR, hits, roughness, vowel};
use soundcraft_dsp::pitch_track::{midi, track};
use soundcraft_dsp::tune::{Note, Shape, notes};
use soundcraft_dsp::warp::{Pin, WarpMap};

fn hz(note: f64) -> f64 {
    440.0 * 2f64.powf((note - 69.0) / 12.0)
}

/// Four notes of half a second: 30 cents flat, with vibrato, gliding up by a semitone, and 20 cents sharp.
fn line() -> Vec<f32> {
    vowel(
        |t| {
            let u = t.fract().rem_euclid(0.5) / 0.5;
            hz(match (t / 0.5) as usize {
                0 => 56.7,
                1 => 60.0 + 0.6 * (std::f64::consts::TAU * 5.5 * t).sin(),
                2 => 63.5 + u,
                _ => 58.2,
            })
        },
        2.0,
    )
}

fn flat(len: usize) -> WarpMap {
    WarpMap::new([Pin { src: 0.0, out: 0.0 }, Pin { src: len as f64, out: len as f64 }])
}

/// The pitch in the middle of each half second, and how far it wanders there.
fn sung(x: &[f32], half: usize) -> (f64, f64) {
    let t = track(x, SR);
    let v: Vec<f64> = (25..75).filter_map(|i| t.at((half * 24_000 + i * 240) as f64)).map(midi).collect();
    let mean = v.iter().sum::<f64>() / v.len() as f64;
    (mean, v.iter().map(|p| (p - mean).abs()).fold(0.0, f64::max))
}

#[test]
fn a_sung_line_is_cut_into_its_notes() {
    let found = notes(&track(&line(), SR), &[]);
    let want = [56.7, 60.0, 64.0, 58.2];
    assert_eq!(found.len(), 4, "{found:?}");
    for (i, (n, w)) in found.iter().zip(want).enumerate() {
        assert!((n.sung - w).abs() < 0.06, "{n:?} is not {w}");
        assert!((n.from - i as f64 * 24_000.0).abs() < 1_200.0, "{n:?} starts late or early");
    }
    // The same note twice, with an attack between.
    let again = vowel(|_| hz(57.0), 1.0);
    assert_eq!(notes(&track(&again, SR), &[24_000]).len(), 2);
    assert!(notes(&track(&hits(&[1000, 20_000], 48_000), SR), &[]).is_empty(), "drums have no notes");
}

#[test]
fn notes_change_on_their_own() {
    let x = line();
    let t = track(&x, SR);
    let mut n = notes(&t, &[]);
    n[0].pitch = 57.0;
    n[1].vibrato = 0.0;
    (n[2].drift_in, n[2].drift_out) = (0.0, 0.0);
    let y = Shape::new(&t, &n).render(std::slice::from_ref(&x), &t, &flat(x.len()), SR, x.len()).remove(0);
    let got: Vec<(f64, f64)> = (0..4).map(|i| sung(&y, i)).collect();
    println!("{got:?} roughness {} -> {}", roughness(&x), roughness(&y));
    assert!((got[0].0 - 57.0).abs() < 0.04, "in tune: {got:?}");
    assert!(sung(&x, 1).1 > 0.5 && got[1].1 < 0.12 && (got[1].0 - 60.0).abs() < 0.05, "no vibrato left: {got:?}");
    assert!(sung(&x, 2).1 > 0.2 && got[2].1 < 0.05, "no glide left: {got:?}");
    assert!(roughness(&y) < 1.5 * roughness(&x), "no clicks");
    // The last note was left alone: once the periods are back in step it is the recording.
    let worst = (80_000..95_000).map(|i| (x[i] - y[i]).abs()).fold(0.0, f32::max);
    println!("last note differs by {worst}");
    assert!(worst < 1e-4, "{worst}");
}

#[test]
fn gain_and_formants_leave_the_pitch() {
    let x = vowel(|_| hz(50.0), 1.0);
    let t = track(&x, SR);
    let note = Note { gain_db: -6.0, formant: 4.0, ..Note::new(0.0, 48_000.0, 50.0) };
    let made = |note: Note| Shape::new(&t, &[note]).render(std::slice::from_ref(&x), &t, &flat(x.len()), SR, x.len()).remove(0);
    let y = made(note);
    let level = |x: &[f32]| (x[12_000..36_000].iter().map(|v| v * v).sum::<f32>() / 24_000.0).sqrt();
    let db = 20.0 * (level(&y) / level(&made(Note { gain_db: 0.0, ..note }))).log10();
    assert!((sung(&y, 0).0 - 50.0).abs() < 0.03 && (db + 6.0).abs() < 0.1, "{db} dB");
    let loudest = |x: &[f32]| {
        let at = |k: &i32| crate::warp::strength(&x[12_000..36_000], hz(50.0) * f64::from(*k));
        (1..15).max_by(|a, b| at(a).total_cmp(&at(b))).unwrap()
    };
    assert!(loudest(&y) > loudest(&x), "the vowel moved up: {} -> {}", loudest(&x), loudest(&y));
}
