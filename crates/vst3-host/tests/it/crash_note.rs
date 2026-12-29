//! A plugin that takes its process down is named by the next one, with what it was doing.

use crate::common::fixture_dir;
use soundcraft_dsp::plugin_activity::{self, Action, Note};
use std::path::Path;

const DIR: &str = "SOUNDCRAFT_TEST_CRASH_NOTE_DIR";

/// The process that crashes: this test binary again, running only this test with `DIR` set.
#[test]
fn uses_the_plugin_when_started_as_the_process_that_crashes() {
    let Some(dir) = std::env::var_os(DIR) else { return };
    let gain = soundcraft_vst3_host::scan_paths(&[fixture_dir().to_path_buf()]).into_iter().find(|d| d.name == "Fixture Gain").unwrap().id;
    plugin_activity::start(Path::new(&dir)).unwrap();
    let mut p = soundcraft_vst3_host::instantiate(&gain).unwrap();
    let state = p.save_state().unwrap();
    assert!(p.load_state(&state));
    p.prepare(96_000.0, 256, 1);
    plugin_activity::finish();
}

#[test]
fn a_plugin_that_ends_the_process_is_named_by_the_next_one() {
    let run = |crash: &str| {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("crash-note-{crash}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "crash_note::uses_the_plugin_when_started_as_the_process_that_crashes"])
            .env(DIR, &dir)
            .env("VST3_FIXTURE_CRASH_IN", crash)
            .spawn()
            .unwrap();
        let status = child.wait().unwrap();
        // The process that crashes can't remove the fixture it installed.
        let _ = std::fs::remove_dir_all(Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("vst3-fixture-install-{}", child.id())));
        let notes = plugin_activity::take_previous(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        (status.success(), notes)
    };
    let note = |action| vec![Note { plugin: "Fixture Gain".into(), format: "VST3".into(), action }];
    assert_eq!(run("arrangement"), (false, note(Action::Load)), "asked for a layout while it is loaded");
    assert_eq!(run("state"), (false, note(Action::RestoreState)));
    assert_eq!(run("second_activate"), (false, note(Action::SetUp)), "set up for the session, not only when it is made");
    assert_eq!(run("never"), (true, Vec::new()), "a normal run leaves nothing to report");
}

const HOLD: &str = "SOUNDCRAFT_TEST_HOLD_BACK";

/// In a process of its own, as what is kept off is kept off for all of it: this test binary again with `HOLD` set.
#[test]
fn a_plugin_kept_off_is_not_loaded_until_it_is_let_back() {
    use soundcraft_dsp::plugin_hold;
    if std::env::var_os(HOLD).is_none() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "crash_note::a_plugin_kept_off_is_not_loaded_until_it_is_let_back"])
            .env(HOLD, "1")
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }
    let gain = soundcraft_vst3_host::scan_paths(&[fixture_dir().to_path_buf()]).into_iter().find(|d| d.name == "Fixture Gain").unwrap().id;
    plugin_hold::after_crash(&Note { plugin: "Fixture Gain".into(), format: "VST3".into(), action: Action::RestoreState });
    assert!(soundcraft_vst3_host::instantiate(&gain).is_err() && soundcraft_vst3_host::plugin_info(&gain).is_none());
    assert_eq!(plugin_hold::name_of(&gain).as_deref(), Some("Fixture Gain"), "a slot can say what it is");
    assert_eq!(plugin_hold::release("Fixture Gain", "VST3").map(|h| h.ids), Some(vec![gain.clone()]));
    assert!(soundcraft_vst3_host::instantiate(&gain).is_ok(), "being kept off isn't remembered as a failure");
}
