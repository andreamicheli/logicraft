//! Opening a session whose audio folder moved shows what is missing, and a folder search brings it back.

use egui_kittest::kittest::Queryable;
use soundcraft_ui_egui::{Services, SoundApp};

#[test]
fn a_session_opened_without_its_audio_offers_to_find_it() {
    let dir = tempfile::tempdir().unwrap();
    let song = dir.path().join("Song/Song.scraft");
    std::fs::create_dir_all(song.parent().unwrap()).unwrap();
    let mut made = soundcraft_engine::demo::demo_engine();
    soundcraft_engine::io::save_session(&mut made, &song.to_string_lossy()).unwrap();
    let moved = dir.path().join("Moved");
    std::fs::rename(dir.path().join("Song/Audio Files"), &moved).unwrap();

    let folder = moved.clone();
    let services = Services { pick_folder: Some(Box::new(move |_| Some(folder.clone()))), ..Default::default() };
    let mut app = SoundApp::new(soundcraft_engine::Engine::default(), None, services);
    soundcraft_ui_egui::dialogs::open_path(&mut app, &song);
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(soundcraft_ui_egui::framework::install_headless)
        .with_size(egui::vec2(1600.0, 1000.0))
        .build_ui_state(
            |ui, app: &mut SoundApp| {
                app.logic(&ui.ctx().clone());
                app.ui(ui);
            },
            app,
        );
    let mut until = |done: &dyn Fn(&SoundApp) -> bool, press: Option<&str>| {
        if let Some(label) = press {
            h.get_by_label(label).click();
        }
        // Read on threads of their own, which can take a while.
        for _ in 0..1000 {
            h.run_steps(2);
            if done(h.state()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(done(h.state()), "{}", h.state().ui.status);
        h.run_steps(2);
    };
    let missing = |app: &SoundApp| app.engine.session().sources.iter().filter(|s| !app.engine.session().pool.contains(s.id)).count();
    until(&|app| app.missing_audio.open && missing(app) > 0, None);
    until(&|app| missing(app) == 0 && !app.missing_audio.searching(), Some("Search a Folder…"));
    until(&|app| !app.missing_audio.open, Some("Close"));
}
