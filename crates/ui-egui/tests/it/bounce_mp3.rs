//! The Bounce dialog writes an MP3, alone or beside the file in another format.
use egui::accesskit::Role;
use egui::{Key, vec2};
use egui_kittest::{Harness, kittest::NodeT as _, kittest::Queryable};
use soundcraft_ui_egui::{Services, SoundApp, dialogs::Dialog};
use std::path::{Path, PathBuf};

/// Bounce Mix open for `file`, with one second of the demo song selected.
fn dialog(file: &Path, pick: Option<PathBuf>) -> Harness<'static, SoundApp> {
    let mut app = SoundApp::new(
        soundcraft_engine::demo::demo_engine(),
        None,
        Services { pick_save: pick.map(|p| Box::new(move |_: &str, _: &Path| Some(p.clone())) as _), ..Default::default() },
    );
    app.run("edit.select", serde_json::json!({"start": 0, "end": 48_000})).unwrap();
    assert!(app.dialogs.open_for_command(&app.engine, "file.bounce_mix"));
    let Some(Dialog::Bounce { path, .. }) = &mut app.dialogs.open else { panic!("Bounce Mix is open") };
    *path = file.to_string_lossy().into_owned();
    let mut h = Harness::builder()
        .with_context_setup(soundcraft_ui_egui::framework::install_headless)
        .with_size(vec2(1400.0, 1000.0))
        .with_max_steps(1_000)
        .build_ui_state(
            |ui, app: &mut SoundApp| {
                app.logic(&ui.ctx().clone());
                app.ui(ui);
            },
            app,
        );
    h.run_steps(3);
    h
}

/// Presses the button `ok` and waits for the files.
fn bounce(h: &mut Harness<'_, SoundApp>, ok: &str) {
    h.get_by_role_and_label(Role::Button, ok).click();
    h.run_steps(3);
    for _ in 0..100_000 {
        if h.state().bounce.is_none() {
            break;
        }
        h.step();
    }
    assert!(h.state().bounce.is_none() && h.state().dialogs.open.is_none(), "{}", h.state().ui.status);
}

/// Opens the list `name` from the keyboard and picks `item`.
fn pick(h: &mut Harness<'_, SoundApp>, name: &str, item: &str) {
    h.get_by_role_and_label(Role::ComboBox, name).focus();
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(4);
    let focused = |h: &Harness<'_, SoundApp>| h.query_all_by_label(item).any(|n| n.accesskit_node().is_focused());
    for _ in 0..30 {
        if focused(h) {
            break;
        }
        h.key_press(Key::Tab);
        h.run_steps(2);
    }
    assert!(focused(h), "Tab reaches {item}");
    h.key_press(Key::Enter);
    h.run_steps(3);
}

fn frames(path: &Path) -> usize {
    craft_audio::decode(&std::fs::read(path).unwrap(), None).unwrap().1.frames()
}

#[test]
fn an_mp3_goes_beside_the_wav_and_both_are_named_before_they_are_replaced() {
    let tmp = tempfile::tempdir().unwrap();
    let (wav, mp3) = (tmp.path().join("Song.wav"), tmp.path().join("Song.mp3"));
    let mut h = dialog(&wav, None);
    assert!(h.query_by_role_and_label(Role::ComboBox, "MP3 Bit Rate").is_none());
    h.get_by_label("Also write an MP3").click();
    h.run_steps(3);
    pick(&mut h, "MP3 Bit Rate", "192 kbit/s");
    h.get_by_label("MP3 Tags").click();
    h.run_steps(30);
    h.get_by_role_and_label(Role::TextInput, "Artist").focus();
    h.run_steps(2);
    h.event(egui::Event::Text("The Pier".into()));
    h.run_steps(2);
    bounce(&mut h, "Bounce");
    assert_eq!(frames(&wav), frames(&mp3));
    let first = std::fs::read(&mp3).unwrap();
    assert!(first.windows(8).any(|w| w == b"The Pier"));

    // The settings are there the next time, but the MP3 has to be asked for again.
    let app = h.state_mut();
    assert!(app.dialogs.open_for_command(&app.engine, "file.bounce_mix"));
    let Some(Dialog::Bounce { path, .. }) = &mut app.dialogs.open else { panic!("Bounce Mix is open") };
    *path = wav.to_string_lossy().into_owned();
    h.run_steps(3);
    h.get_by_label("“Song.wav” already exists. Do you want to replace it?");
    h.get_by_label("Also write an MP3").click();
    h.run_steps(3);
    h.get_by_label("“Song.wav” and “Song.mp3” already exist. Do you want to replace them?");
    bounce(&mut h, "Replace");
    assert_eq!(std::fs::read(&mp3).unwrap().len(), first.len());
}

#[test]
fn mp3_is_a_format_without_a_bit_depth() {
    let tmp = tempfile::tempdir().unwrap();
    let mut h = dialog(&tmp.path().join("Song.wav"), None);
    pick(&mut h, "Format", "MP3");
    for (role, name) in [(Role::ComboBox, "Bit Depth"), (Role::CheckBox, "Dither (TPDF)")] {
        assert!(h.get_by_role_and_label(role, name).accesskit_node().is_disabled(), "{name}");
    }
    assert!(h.query_by_label("Also write an MP3").is_none());
    bounce(&mut h, "Bounce");
    let files: Vec<_> = std::fs::read_dir(tmp.path()).unwrap().map(|f| f.unwrap().file_name()).collect();
    assert_eq!(files, ["Song.mp3"]);
}

#[test]
fn browsing_to_an_mp3_picks_the_format() {
    let tmp = tempfile::tempdir().unwrap();
    let picked = tmp.path().join("Final.MP3");
    let mut h = dialog(&tmp.path().join("Song.wav"), Some(picked.clone()));
    h.get_by_label("Browse…").click();
    h.run_steps(3);
    bounce(&mut h, "Bounce");
    assert!(frames(&picked) > 0);
}
