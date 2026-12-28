//! Render the real UI offscreen (no window, no focus stealing) and save PNGs.
//!
//! `cargo run -p soundcraft-ui-egui --example ui_shot -- out.png [script.jsonl] [--blank] [--size WxH] [--system-theme light|dark|none] [--layout studio|classic] [--player]`
//!
//! Script lines are control requests (`{"method": "...", "params": {...}}`), `{"shot": "path.png"}`
//! or `{"steps": n}`. `{"pointer": [x, y], "down": true, "alt": true}` moves the pointer there and presses (`down`
//! true) or lets go (false) with the keys named held (`alt`, `shift`, `ctrl`, `command`), so a held drag can be shot. `{"system_theme": "light"}` (also `"dark"` or `"none"`) changes the
//! simulated OS appearance for subsequent frames. The demo session is loaded unless `--blank`.
//! A request with `"wait": false` goes on before its audio is rendered.
//! With `--player` the session plays through the default device, or a silent clock without one, and `{"sleep": ms}` lets it.
//! The Studio layout is drawn, as the desktop app starts, unless `--layout classic`.

use soundcraft_ui_egui::studio::LayoutStyle;
use soundcraft_ui_egui::{ControlRequest, Services, SoundApp};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;

static READY: AtomicBool = AtomicBool::new(false);

fn system_theme(value: &str) -> Option<Option<egui::Theme>> {
    match value {
        "light" => Some(Some(egui::Theme::Light)),
        "dark" => Some(Some(egui::Theme::Dark)),
        "none" => Some(None),
        _ => None,
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let out = args.first().cloned().unwrap_or_else(|| "soundcraft.png".into());
    let script = args.get(1).filter(|a| !a.starts_with("--")).cloned();
    let blank = args.iter().any(|a| a == "--blank");
    let appearance = if let Some(i) = args.iter().position(|a| a == "--system-theme") {
        let Some(appearance) = args.get(i + 1).and_then(|value| system_theme(value)) else {
            eprintln!("--system-theme requires light, dark or none");
            return;
        };
        appearance
    } else {
        None
    };
    let (w, h) = args
        .iter()
        .position(|a| a == "--size")
        .and_then(|i| args.get(i + 1))
        .and_then(|s| s.split_once('x'))
        .and_then(|(a, b)| Some((a.parse::<f32>().ok()?, b.parse::<f32>().ok()?)))
        .unwrap_or((1600.0, 1000.0));
    let engine = if blank { soundcraft_engine::Engine::default() } else { soundcraft_engine::demo::demo_engine() };
    let (tx, rx) = mpsc::channel::<ControlRequest>();
    let layout = match args.iter().position(|a| a == "--layout").map(|i| args.get(i + 1).and_then(|l| LayoutStyle::parse(l))) {
        Some(Some(layout)) => layout,
        Some(None) => {
            eprintln!("--layout requires studio or classic");
            return;
        }
        None => LayoutStyle::Studio,
    };
    let mut app = SoundApp::new(engine, None, Services::default()).with_control(rx);
    app.ui.layout = layout;
    if args.iter().any(|a| a == "--player") {
        app.set_player(Some(soundcraft_playback::Player::new(app.engine.session_arc())));
    }
    let mut harness = egui_kittest::Harness::builder()
        .with_context_setup(soundcraft_ui_egui::framework::install_headless)
        .with_size(egui::vec2(w, h))
        .with_pixels_per_point(2.0)
        .with_max_steps(1_000_000)
        .wgpu()
        .build_ui_state(
            |ui, app: &mut SoundApp| {
                if !READY.load(Ordering::Relaxed) {
                    return;
                }
                let ctx = ui.ctx().clone();
                app.logic(&ctx);
                app.ui(ui);
            },
            app,
        );
    harness.input_mut().max_texture_side = Some(8192);
    harness.input_mut().system_theme = appearance;
    READY.store(true, Ordering::Relaxed);
    let step = |h: &mut egui_kittest::Harness<SoundApp>| {
        let mut raw = std::mem::take(h.input_mut());
        let ctx = h.ctx.clone();
        h.state_mut().raw_input_hook(&ctx, &mut raw);
        // The runtime takes the app's theme here; without it the shared widgets draw in their light defaults.
        h.state_mut().before_input(&ctx, &raw);
        *h.input_mut() = raw;
        h.step();
    };
    for _ in 0..6 {
        step(&mut harness);
    }
    let shoot = |h: &mut egui_kittest::Harness<SoundApp>, path: &str| match h.render() {
        Ok(img) => match img.save(path) {
            Ok(()) => println!("wrote {path}"),
            Err(e) => eprintln!("{path}: {e}"),
        },
        Err(e) => eprintln!("render failed: {e}"),
    };
    if let Some(script) = script {
        let text = std::fs::read_to_string(&script).unwrap_or_default();
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
                eprintln!("bad line: {line}");
                continue;
            };
            if let Some(value) = v.get("system_theme") {
                let Some(appearance) = value.as_str().and_then(system_theme) else {
                    eprintln!("system_theme requires light, dark or none: {line}");
                    continue;
                };
                harness.input_mut().system_theme = appearance;
                step(&mut harness);
                continue;
            }
            if let Some(p) = v.get("shot").and_then(|x| x.as_str()) {
                for _ in 0..3 {
                    step(&mut harness);
                }
                shoot(&mut harness, p);
                continue;
            }
            if let Some(at) = v.get("pointer").and_then(|p| Some(egui::pos2(p.get(0)?.as_f64()? as f32, p.get(1)?.as_f64()? as f32))) {
                let held = |key: &str| v.get(key).and_then(serde_json::Value::as_bool).unwrap_or(false);
                let modifiers =
                    egui::Modifiers { alt: held("alt"), shift: held("shift"), ctrl: held("ctrl"), command: held("command"), ..Default::default() };
                harness.event(egui::Event::ModifiersChanged(modifiers));
                harness.event(egui::Event::PointerMoved(at));
                step(&mut harness);
                if let Some(pressed) = v.get("down").and_then(serde_json::Value::as_bool) {
                    let button = if held("secondary") { egui::PointerButton::Secondary } else { egui::PointerButton::Primary };
                    harness.event(egui::Event::PointerButton { pos: at, button, pressed, modifiers });
                }
                step(&mut harness);
                continue;
            }
            if let Some(key) = v.get("press").and_then(|k| k.as_str()).and_then(egui::Key::from_name) {
                harness.key_press(key);
                step(&mut harness);
                continue;
            }
            if let Some(ms) = v.get("sleep").and_then(serde_json::Value::as_u64) {
                // In steps, as the app follows the player in each frame.
                for _ in 0..ms.div_ceil(20) {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                    step(&mut harness);
                }
                continue;
            }
            if let Some(n) = v.get("steps").and_then(|x| x.as_u64()) {
                for _ in 0..n {
                    step(&mut harness);
                }
                continue;
            }
            let method = v.get("method").and_then(|m| m.as_str()).unwrap_or("").to_string();
            let params = v.get("params").cloned().unwrap_or(serde_json::json!({}));
            let (req, reply) = ControlRequest::new(method, params);
            let _ = tx.send(req);
            // `"wait": false` goes on while the edit's audio is still being rendered.
            let wait = v.get("wait").and_then(serde_json::Value::as_bool).unwrap_or(true);
            // An edit whose audio is rendered beside the window answers when that is done.
            for i in 0.. {
                let renders = wait && harness.state().engine.pending_render().is_some();
                if i >= 40 && !renders {
                    break;
                }
                if renders {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                step(&mut harness);
                if let Ok(r) = reply.try_recv() {
                    let s = r.to_string();
                    println!("{}", if s.len() > 300 { &s[..300] } else { &s });
                    break;
                }
            }
            for _ in 0..12 {
                step(&mut harness);
            }
        }
    }
    for _ in 0..4 {
        step(&mut harness);
    }
    shoot(&mut harness, &out);
}
