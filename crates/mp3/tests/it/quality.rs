use super::*;

const RATES: [u32; 3] = [128, 192, 320];

/// Encodes at each of [`RATES`] and checks that more bits leave less noise; gives the ratios.
fn ratios(input: &[Vec<f32>]) -> Vec<f64> {
    let snr: Vec<f64> = RATES.iter().map(|k| signal_to_noise(input, &round_trip(input, Rate::Constant(*k)))).collect();
    assert!(snr.is_sorted(), "more bits, less noise: {snr:?}");
    snr
}

#[test]
fn a_file_plays_from_the_first_to_the_last_sample_and_in_time() {
    let input = song(44_100 + 321);
    for rate in [Rate::Constant(128), Rate::Constant(320), Rate::Variable(2)] {
        let out = round_trip(&input, rate);
        assert_eq!(out.iter().map(Vec::len).collect::<Vec<_>>(), [input[0].len(); 2], "{rate:?}");
        // Off by a single sample, the difference would be far larger.
        let aligned = signal_to_noise(&input, &out);
        let shifted = signal_to_noise(&[input[0][1..].to_vec()], &[out[0].clone()]);
        assert!(aligned > shifted && aligned > 15.0, "{rate:?}: {aligned} dB, a sample off {shifted} dB");
        // The very first and last samples are there, too.
        for part in [0..1000, input[0].len() - 1000..input[0].len()] {
            let snr = signal_to_noise(&[input[0][part.clone()].to_vec()], &[out[0][part.clone()].to_vec()]);
            assert!(snr > 6.0, "{rate:?} {part:?}: {snr} dB");
        }
    }
}

#[test]
fn tones_keep_their_level_far_above_the_noise() {
    let input = vec![sine(1000.0, 44_100.0, 44_100, 0.5)];
    let snr = ratios(&input);
    assert!(snr[0] > 20.0, "{snr:?}");
    let out = round_trip(&input, Rate::Constant(320));
    assert!(db(energy(&out[0]) / energy(&input[0])).abs() < 0.1);
}

#[test]
fn music_and_noise_get_cleaner_with_more_bits() {
    let music = ratios(&song(66_150));
    assert!(music[0] > 15.0 && music[2] > 20.0, "music {music:?}");
    // Different noise in each channel is the hardest there is to code.
    let (mut l, mut r) = (white(1), white(2));
    let hiss = vec![(0..44_100).map(|_| l() * 0.25).collect(), (0..44_100).map(|_| r() * 0.25).collect()];
    let hiss = ratios(&hiss);
    assert!(hiss[2] > 6.0, "noise {hiss:?}");
}

#[test]
fn a_sweep_comes_through_up_to_the_cutoff_and_the_cutoff_rises_with_the_bit_rate() {
    // 100 Hz to 20 kHz, exponentially, so the time tells the frequency.
    let frames = 88_200;
    let span = 200f64.ln();
    let sweep: Vec<f32> = (0..frames)
        .map(|i| {
            let x = i as f64 / frames as f64;
            (100.0 * 2.0 / span * ((x * span).exp() - 1.0) * std::f64::consts::TAU).sin() as f32 * 0.5
        })
        .collect();
    let highest = |kbps: u32| {
        let out = round_trip(&[sweep.clone(), sweep.clone()], Rate::Constant(kbps));
        let mut top = 0.0;
        for (i, (a, b)) in sweep.chunks(882).zip(out[0].chunks(882)).enumerate() {
            let hz = 100.0 * (i as f64 * 882.0 / frames as f64 * span).exp();
            let level = db(energy(b) / energy(a));
            if level > -1.0 {
                top = hz;
            }
            assert!(hz > 14_000.0 || level.abs() < 1.0, "{kbps} kbit/s, {hz} Hz: {level} dB");
        }
        top
    };
    let (low, high) = (highest(128), highest(320));
    assert!(low > 14_000.0 && high > 18_500.0 && low < high, "{low} Hz at 128, {high} Hz at 320");
}

#[test]
fn a_hit_after_silence_is_not_heard_before_it_starts() {
    let at = 22_050;
    let mut hiss = white(5);
    let hit: Vec<f32> = (0..44_100).map(|i| if i < at { 0.0 } else { hiss() * 0.8 * (-((i - at) as f32) / 2000.0).exp() }).collect();
    for kbps in RATES {
        let out = round_trip(std::slice::from_ref(&hit), Rate::Constant(kbps));
        let mean = |r: std::ops::Range<usize>| energy(&out[0][r.clone()]) / r.len() as f64;
        let hit = mean(at..at + 400);
        // Hearing hides what comes a few milliseconds before a hit, but not what comes earlier.
        assert!(db(mean(at - 400..at) / hit) < -20.0, "{kbps} kbit/s");
        assert!(db(mean(at - 2000..at - 600) / hit) < -70.0, "{kbps} kbit/s");
    }
}

#[test]
fn silence_stays_silent() {
    let out = round_trip(&[vec![0.0; 20_000], vec![0.0; 20_000]], Rate::Constant(128));
    assert_eq!(out[0].len(), 20_000);
    assert!(out.iter().flatten().all(|v| v.abs() < 1e-5));
}

#[test]
fn joint_stereo_spends_less_noise_on_a_nearly_mono_song_and_keeps_the_sides_apart() {
    let input = song(66_150);
    let coded = |joint_stereo| {
        let config = Config { joint_stereo, ..Config::new(44_100, 2, Rate::Constant(128)) };
        signal_to_noise(&input, &decode(&encode(&input, config, &Tags::default())).channels)
    };
    assert!(coded(true) > coded(false));
    let left_only = vec![input[0].clone(), vec![0.0; input[0].len()]];
    let out = round_trip(&left_only, Rate::Constant(192));
    assert!(db(energy(&out[1]) / energy(&out[0])) < -50.0);
}

#[test]
fn a_better_variable_quality_takes_more_bits_and_leaves_less_noise() {
    let input = song(66_150);
    let got: Vec<(usize, f64)> = [9, 6, 4, 2, 0]
        .into_iter()
        .map(|q| {
            let mp3 = encode(&input, Config::new(44_100, 2, Rate::Variable(q)), &Tags::default());
            (mp3.len(), signal_to_noise(&input, &decode(&mp3).channels))
        })
        .collect();
    assert!(got.is_sorted_by(|a, b| a.0 < b.0 && a.1 < b.1), "{got:?}");
}
