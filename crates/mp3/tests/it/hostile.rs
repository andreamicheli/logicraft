use super::*;

const SETTINGS: [Rate; 4] = [Rate::Constant(32), Rate::Constant(320), Rate::Variable(0), Rate::Variable(9)];

/// Whatever the input, the file decodes to as many samples and none of them is wild.
#[test]
fn any_input_makes_a_file_that_plays() {
    let mut hiss = white(9);
    let mut noise = |level: f32| (0..6000).map(|_| hiss() * level).collect::<Vec<f32>>();
    let mut holes = noise(0.5);
    for (i, v) in holes.iter_mut().enumerate() {
        match i % 700 {
            3 => *v = f32::NAN,
            90 => *v = f32::INFINITY,
            91 => *v = f32::NEG_INFINITY,
            92 => *v = f32::MAX,
            _ => {}
        }
    }
    let sweep = [
        ("empty", vec![]),
        ("one sample", vec![1.0]),
        ("all NaN", vec![f32::NAN; 3000]),
        ("holes", holes),
        ("largest", vec![f32::MAX; 3000]),
        ("denormal", vec![f32::MIN_POSITIVE / 8.0; 3000]),
        ("clipping", noise(8.0)),
        ("full scale square", (0..6000).map(|i| if i / 25 % 2 == 0 { 1.0 } else { -1.0 }).collect()),
        ("offset", vec![1.0; 6000]),
        ("clicks", (0..6000).map(|i| if i % 577 == 0 { 1.0 } else { 0.0 }).collect()),
        ("quiet noise", noise(1e-5)),
    ];
    for (name, input) in sweep {
        for rate in SETTINGS {
            for channels in [1, 2] {
                // The second channel is shorter: it goes on with silence.
                let planar: Vec<Vec<f32>> = [input.clone(), input[..input.len() / 2].to_vec()].into_iter().take(channels).collect();
                let mp3 = encode(&planar, Config::new(48_000, channels, rate), &Tags::default());
                let what = format!("{name}, {rate:?}, {channels} channels");
                if input.is_empty() {
                    // Only the info frame and the frames of the encoder's delay: there is nothing to play.
                    assert!(craft_audio::decode(&mp3, None).is_err() || decode(&mp3).frames() == 0, "{what}");
                    continue;
                }
                let out = decode(&mp3);
                assert_eq!(out.frames(), input.len(), "{what}");
                assert!(out.channels.iter().flatten().all(|v| v.is_finite() && v.abs() < 32.0), "{what}");
            }
        }
    }
}

#[test]
fn an_encoder_that_is_done_adds_nothing() {
    let mut encoder = soundcraft_mp3::Encoder::new(Config::new(44_100, 1, Rate::Constant(128))).unwrap();
    assert!(encoder.encode(&[&[0.0], &[0.0]], 1).is_err());
    assert!(!encoder.finish().is_empty());
    assert!(encoder.finish().is_empty());
    assert!(encoder.encode(&[&[0.5; 5000]], 5000).unwrap().is_empty());
}

#[test]
fn a_disk_that_fails_ends_the_file() {
    /// Takes `0` more bytes.
    struct Full(usize);
    impl std::io::Write for Full {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0 = self.0.checked_sub(bytes.len()).ok_or_else(|| std::io::Error::other("full"))?;
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    impl std::io::Seek for Full {
        fn seek(&mut self, _: std::io::SeekFrom) -> std::io::Result<u64> {
            Ok(0)
        }
    }
    let mut file = FileWriter::new(Full(3000), Config::new(44_100, 1, Rate::Constant(320)), &Tags::default()).unwrap();
    let second = [vec![0.1; 44_100]];
    assert!(file.write(&second, 44_100).is_err());
    assert!(file.write(&second, 1).is_err());
    assert!(file.finish().is_err());
}
