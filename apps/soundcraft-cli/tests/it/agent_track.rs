//! `docs/studio/agent-track.txt`, the track made without a window, as an agent would run it.

use std::path::Path;
use std::process::Command;

use crate::common::soundcraft_cli_binary;

fn run(dir: &Path, args: &[&str]) {
    let out = Command::new(soundcraft_cli_binary())
        .args(args)
        .current_dir(dir)
        // The script adds a folder to the loop library: the test's own, not the user's.
        .env("HOME", dir)
        .env("XDG_CONFIG_HOME", dir)
        .env("XDG_DATA_HOME", dir)
        .env("APPDATA", dir)
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?}: {}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
}

/// Frames and the loudest sample.
fn heard(file: &Path) -> (usize, f32) {
    let audio = craft_audio::decode(&std::fs::read(file).unwrap(), Some("wav")).unwrap().1;
    let peak = audio.channels.iter().flatten().fold(0.0f32, |a, x| a.max(x.abs()));
    (audio.channels[0].len(), peak)
}

#[test]
fn the_documented_agent_track_is_heard_for_its_whole_length_and_after_reopening() {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/studio/agent-track.txt");
    let dir = std::env::temp_dir().join(format!("soundcraft-agent-track-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("loops")).unwrap();
    run(&dir, &["script", script.to_str().unwrap(), "--save", "night-drive.scraft"]);
    // 16 bars at 124 BPM and 48 kHz.
    let sixteen_bars = 16 * 48_000 * 240 / 124;
    let (frames, peak) = heard(&dir.join("mix.wav"));
    assert!(frames.abs_diff(sixteen_bars) < 48, "{frames}");
    assert!(peak > 0.1, "{peak}");
    std::fs::write(dir.join("nothing.txt"), "").unwrap();
    run(&dir, &["script", "nothing.txt", "--in", "night-drive.scraft", "--bounce", "reopened.wav"]);
    let (again, loud) = heard(&dir.join("reopened.wav"));
    assert_eq!(again, frames, "the reopened project is as long");
    assert!((loud - peak).abs() < 0.05, "and as loud: {loud} against {peak}");
    std::fs::remove_dir_all(dir).ok();
}
