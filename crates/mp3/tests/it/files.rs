use super::*;
use soundcraft_mp3::{BITRATES, Error, SAMPLE_RATES, nearest_sample_rate};

#[test]
fn every_bit_rate_sample_rate_and_channel_count_decodes() {
    let song = song(12_000);
    for sample_rate in SAMPLE_RATES {
        for channels in [1, 2] {
            for kbps in BITRATES {
                let mp3 = encode(&song[..channels], Config::new(sample_rate, channels, Rate::Constant(kbps)), &Tags::default());
                let out = decode(&mp3);
                let what = format!("{sample_rate} Hz, {channels} channels, {kbps} kbit/s");
                assert_eq!((out.sample_rate, out.channels.len(), out.frames()), (sample_rate, channels, 12_000), "{what}");
                let kept = energy(&out.channels[0]) / energy(&song[0]);
                assert!(db(kept).abs() < 6.0, "{what}: {} dB", db(kept));
            }
        }
    }
}

#[test]
fn a_constant_bit_rate_fills_the_size_it_promises() {
    let song = song(88_200);
    let sizes: Vec<usize> = [128, 256].iter().map(|k| encode(&song, Config::new(44_100, 2, Rate::Constant(*k)), &Tags::default()).len()).collect();
    for (size, kbps) in sizes.iter().zip([128.0, 256.0]) {
        // The info frame and the frames that hold the encoder's delay come on top of the two seconds.
        let seconds = *size as f64 * 8.0 / kbps / 1000.0;
        assert!((2.0..2.1).contains(&seconds), "{seconds} s at {kbps} kbit/s");
    }
}

/// The text of the ID3v2.3 frame `id`.
fn id3(mp3: &[u8], id: &str) -> Option<String> {
    let at = mp3.windows(4).position(|w| w == id.as_bytes())?;
    let len = u32::from_be_bytes(mp3[at + 4..at + 8].try_into().unwrap()) as usize;
    let body = &mp3[at + 10..at + 10 + len];
    let text = if id == "COMM" { &body[if body[0] == 1 { 8 } else { 5 }..] } else { &body[1..] };
    Some(if body[0] == 1 {
        assert_eq!(text[..2], [0xFE, 0xFF]);
        String::from_utf16(&text[2..].chunks(2).map(|b| u16::from_be_bytes([b[0], b[1]])).collect::<Vec<_>>()).unwrap()
    } else {
        text.iter().map(|b| char::from(*b)).collect()
    })
}

#[test]
fn tags_say_what_they_were_given_and_leave_out_what_is_empty() {
    let tags = Tags {
        title: "Größe".into(),
        artist: "小鳥\n".into(),
        year: "2024".into(),
        comment: "naïve – take 2".into(),
        tempo: 119.6,
        encoder: "SoundCraft".into(),
        ..Tags::default()
    };
    let mp3 = encode(&song(5000), Config::new(44_100, 2, Rate::Constant(128)), &tags);
    let field = |id| id3(&mp3, id);
    assert_eq!(field("TIT2").as_deref(), Some("Größe"));
    assert_eq!(field("TPE1").as_deref(), Some("小鳥"));
    assert_eq!(field("TYER").as_deref(), Some("2024"));
    assert_eq!(field("COMM").as_deref(), Some("naïve – take 2"));
    assert_eq!(field("TBPM").as_deref(), Some("120"));
    assert_eq!(field("TSSE").as_deref(), Some("SoundCraft"));
    assert_eq!((field("TALB"), field("TCON")), (None, None));
    assert_eq!(decode(&mp3).frames(), 5000);
    let odd = Tags { year: "last year".into(), tempo: f64::NAN, title: " \0".into(), ..Tags::default() };
    assert!(odd.to_id3().is_empty());
}

#[test]
fn settings_an_mp3_cannot_have_are_refused() {
    let new = |config| soundcraft_mp3::Encoder::new(config).err();
    assert_eq!(new(Config::new(96_000, 2, Rate::Constant(128))), Some(Error::SampleRate(96_000)));
    assert_eq!(new(Config::new(44_100, 2, Rate::Constant(129))), Some(Error::Bitrate(129)));
    assert_eq!(new(Config::new(44_100, 2, Rate::Variable(10))), Some(Error::Quality(10)));
    for channels in [0, 3] {
        assert_eq!(new(Config::new(44_100, channels, Rate::Constant(128))), Some(Error::Channels(channels)));
    }
}

#[test]
fn other_sample_rates_go_to_the_family_they_belong_to() {
    for (from, to) in [(44_100, 44_100), (32_000, 32_000), (88_200, 44_100), (22_050, 44_100), (96_000, 48_000), (8000, 48_000), (0, 48_000)] {
        assert_eq!(nearest_sample_rate(from), to, "{from}");
    }
}
