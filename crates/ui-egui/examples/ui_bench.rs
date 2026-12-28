//! How long the window takes to draw a big session: `cargo xtask bench window`.
//!
//! `[--tracks 60] [--regions 2000] [--plugins 40] [--notes 50000] [--frames 120] [--size 1728x1117] [--only name]`
//!
//! It runs the real window without opening one, at two pixels a point, and does what a hand does: scrolls, zooms, drags,
//! plays. For each it prints the time of a frame on the CPU: the app's own work, and egui's making triangles of it. The
//! graphics card's part is not in it, but the number of triangles is. *Wakes* is how often a second the window asks to
//! be drawn on its own when left alone. Close other programs first. Times are for comparing two builds on one computer.

use egui::{Event, Modifiers, MouseWheelSource, MouseWheelUnit, PointerButton, Pos2, TouchPhase, Vec2, pos2, vec2};
use serde_json::{Value, json};
use soundcraft_midi::Note;
use soundcraft_model::{ChannelFormat, Clip, FileFormat, Insert, Session, TrackKind};
use soundcraft_ui_egui::studio::LayoutStyle;
use soundcraft_ui_egui::{Services, SoundApp};
use std::time::{Duration, Instant};

const RATE: i64 = 48_000;

struct Options {
    tracks: usize,
    regions: usize,
    plugins: usize,
    notes: usize,
    frames: usize,
    size: Vec2,
    only: Option<String>,
}

fn options() -> Result<Options, String> {
    let mut o = Options { tracks: 60, regions: 2000, plugins: 40, notes: 50_000, frames: 120, size: vec2(1728.0, 1117.0), only: None };
    let mut args = std::env::args().skip(1);
    while let Some(key) = args.next() {
        let value = args.next().ok_or_else(|| format!("{key} needs a value"))?;
        let count = || value.parse::<usize>().ok().filter(|n| *n > 0).ok_or_else(|| format!("{key} needs a number above 0"));
        match key.as_str() {
            "--tracks" => o.tracks = count()?,
            "--regions" => o.regions = count()?,
            "--plugins" => o.plugins = count()?,
            "--notes" => o.notes = count()?,
            "--frames" => o.frames = count()?,
            "--size" => {
                let size = value.split_once('x').and_then(|(w, h)| Some(vec2(w.parse().ok()?, h.parse().ok()?)));
                o.size = size.ok_or("--size needs a width and a height, as 1728x1117")?;
            }
            "--only" => o.only = Some(value),
            _ => return Err(format!("unknown option {key}")),
        }
    }
    Ok(o)
}

/// Two thirds audio tracks, one third instruments; the regions and notes are spread over them.
fn session(o: &Options) -> Session {
    let mut s = Session::default();
    let each = o.regions.div_ceil(o.tracks);
    let midi = (o.tracks / 3).max(1);
    let notes = o.notes.div_ceil(midi * each);
    let length = RATE * 4;
    let noise = |seed: u32| {
        let mut x = seed | 1;
        let frames = (length * 8) as usize;
        let one = |i: usize| {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (x as f32 / u32::MAX as f32 - 0.5) * (1.0 - (i % 24_000) as f32 / 24_000.0)
        };
        craft_audio::AudioBuffer { sample_rate: RATE as u32, channels: vec![(0..frames).map(one).collect()] }
    };
    for t in 0..o.tracks {
        let instrument = t % 3 == 2;
        let kind = if instrument { TrackKind::Instrument } else { TrackKind::Audio };
        let format = if instrument { ChannelFormat::Stereo } else { ChannelFormat::Mono };
        let id = s.add_track(kind, format, Some(&format!("Track {}", t + 1)));
        let source =
            (!instrument).then(|| soundcraft_engine::io::add_source(&mut s, &format!("take {t}"), noise(t as u32 * 77 + 5), None, FileFormat::Wav));
        let clips: Vec<Clip> = (0..each)
            .map(|c| {
                let (cid, start) = (s.new_clip_id(), c as i64 * (length + RATE / 4));
                match source {
                    Some(source) => Clip::audio(cid, format!("Take {t}.{c}"), source, start, (c as i64 % 8) * length, length),
                    None => {
                        let note = |i: usize| Note {
                            start: (i as i64 * 7680 / notes as i64).max(0),
                            length: 200,
                            pitch: 36 + ((i * 7 + c) % 48) as u8,
                            velocity: 40 + (i % 80) as u8,
                            release_velocity: 64,
                            channel: 0,
                        };
                        let sequence = soundcraft_midi::Sequence { notes: (0..notes).map(note).collect(), ..Default::default() };
                        Clip::midi(cid, format!("Part {t}.{c}"), start, length, sequence)
                    }
                }
            })
            .collect();
        let Some(track) = s.track_mut(id) else { continue };
        track.color = soundcraft_model::TRACK_COLORS[t % soundcraft_model::TRACK_COLORS.len()];
        if instrument {
            track.instrument = Some(Insert::new("subtractive_synth"));
        }
        if let Some(p) = track.playlist_mut() {
            p.clips = clips;
        }
    }
    let kinds = ["eq_7band", "compressor", "saturator", "eq_7band"];
    for i in 0..o.plugins {
        let t = i % o.tracks;
        if let Some(track) = s.tracks.get_mut(t) {
            track.mixer.inserts[i / o.tracks] = Some(Insert::new(kinds[i % kinds.len()]));
        }
    }
    s
}

struct Window {
    ctx: egui::Context,
    app: SoundApp,
    time: f64,
    size: Vec2,
}

/// What one frame took.
struct Frame {
    app: Duration,
    paint: Duration,
    triangles: usize,
    /// When it asks to be drawn again.
    next: Duration,
}

impl Window {
    fn new(s: Session, size: Vec2) -> Window {
        let mut app = SoundApp::new(soundcraft_engine::Engine::new(s), None, Services::default());
        app.ui.layout = LayoutStyle::Studio;
        app.set_player(Some(soundcraft_playback::Player::new(app.engine.session_arc())));
        let ctx = egui::Context::default();
        soundcraft_ui_egui::framework::install_headless(&ctx);
        Window { ctx, app, time: 0.0, size }
    }

    fn frame(&mut self, events: Vec<Event>) -> Frame {
        self.time += 1.0 / 60.0;
        let mut raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, self.size)),
            time: Some(self.time),
            max_texture_side: Some(8192),
            events,
            ..Default::default()
        };
        if let Some(v) = raw.viewports.get_mut(&egui::ViewportId::ROOT) {
            v.native_pixels_per_point = Some(2.0);
        }
        let began = Instant::now();
        self.app.raw_input_hook(&self.ctx, &mut raw);
        self.app.before_input(&self.ctx, &raw);
        let app = &mut self.app;
        let out = self.ctx.run_ui(raw, |ui| {
            let ctx = ui.ctx().clone();
            app.logic(&ctx);
            app.ui(ui);
        });
        let drawn = Instant::now();
        let shapes = self.ctx.tessellate(out.shapes, out.pixels_per_point);
        let paint = drawn.elapsed();
        let count = |p: &egui::ClippedPrimitive| match &p.primitive {
            egui::epaint::Primitive::Mesh(m) => m.indices.len() / 3,
            egui::epaint::Primitive::Callback(_) => 0,
        };
        Frame {
            app: drawn - began,
            paint,
            triangles: shapes.iter().map(count).sum(),
            next: out.viewport_output.get(&egui::ViewportId::ROOT).map_or(Duration::MAX, |v| v.repaint_delay),
        }
    }

    fn run(&mut self, id: &str, params: Value) {
        if let Err(e) = self.app.run(id, params) {
            eprintln!("{id}: {e}");
        }
    }

    fn settle(&mut self) {
        for _ in 0..30 {
            self.frame(Vec::new());
            // The waveforms are read on another thread.
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn area(&self) -> egui::Rect {
        let [x0, y0, x1, y1] = self.app.edit_layout.timeline;
        egui::Rect::from_min_max(pos2(x0, y0), pos2(x1, y1))
    }
}

fn wheel(delta: Vec2) -> Event {
    Event::MouseWheel { unit: MouseWheelUnit::Point, delta, phase: TouchPhase::Move, source: MouseWheelSource::Trackpad, modifiers: Modifiers::NONE }
}

fn report(name: &str, mut frames: Vec<Frame>) {
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    let mean = |f: fn(&Frame) -> f64| frames.iter().map(f).sum::<f64>() / frames.len().max(1) as f64;
    let (app, paint) = (mean(|f| f.app.as_secs_f64() * 1000.0), mean(|f| f.paint.as_secs_f64() * 1000.0));
    let triangles = frames.iter().map(|f| f.triangles).sum::<usize>() / frames.len().max(1);
    frames.sort_by_key(|f| f.app + f.paint);
    let at = |q: usize| frames.get((frames.len() * q / 100).min(frames.len().saturating_sub(1))).map_or(0.0, |f| ms(f.app + f.paint));
    println!("{name:<22} {:>7.2} {:>7.2} {:>7.2} {:>7.2} {:>7.2} {:>9}", at(50), at(95), at(100), app, paint, triangles);
}

/// Draws whenever the window asks to, for `secs` seconds. Returns how often that was and the CPU time it took.
fn left_alone(w: &mut Window, secs: f64) -> (usize, Duration) {
    let (began, mut busy, mut wakes) = (Instant::now(), Duration::ZERO, 0);
    while began.elapsed().as_secs_f64() < secs {
        let f = w.frame(Vec::new());
        busy += f.app + f.paint;
        wakes += 1;
        // The display is redrawn 60 times a second at most.
        let wait = f.next.max(Duration::from_secs_f64(1.0 / 60.0)).saturating_sub(f.app + f.paint);
        std::thread::sleep(wait.min(Duration::from_secs_f64((secs - began.elapsed().as_secs_f64()).max(0.0))));
    }
    (wakes, busy)
}

fn main() -> std::process::ExitCode {
    let o = match options() {
        Ok(o) => o,
        Err(e) => {
            eprintln!("{e}");
            return std::process::ExitCode::FAILURE;
        }
    };
    println!("{} tracks, {} regions, {} plugins, {} notes, {} x {} points", o.tracks, o.regions, o.plugins, o.notes, o.size.x, o.size.y);
    let mut w = Window::new(session(&o), o.size);
    w.settle();
    w.run("view.zoom_set", json!({"samples_per_px": 8000.0}));
    w.settle();
    println!("\nFrames, in ms          median     95%     max     app   paint triangles");
    let wanted = |name: &str| o.only.as_ref().is_none_or(|x| name.contains(x.as_str()));
    let n = o.frames;
    let mid = w.area().center();
    let each = |w: &mut Window, name: &str, f: &mut dyn FnMut(usize) -> Vec<Event>| {
        if wanted(name) {
            w.frame(vec![Event::PointerMoved(mid)]);
            let frames = (0..n).map(|i| w.frame(f(i))).collect();
            report(name, frames);
            w.settle();
        }
    };
    let back = |i: usize| if i < n / 2 { -1.0 } else { 1.0 };
    each(&mut w, "still", &mut |_| Vec::new());
    each(&mut w, "pointer moving", &mut |i| vec![Event::PointerMoved(mid + vec2(i as f32, 0.0))]);
    each(&mut w, "scroll along", &mut |i| vec![wheel(vec2(30.0 * back(i), 0.0))]);
    each(&mut w, "scroll down", &mut |i| vec![wheel(vec2(0.0, 20.0 * back(i)))]);
    each(&mut w, "zoom", &mut |i| vec![Event::Zoom(if i < n / 2 { 1.03 } else { 1.0 / 1.03 })]);
    let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    if let Some(row) = w.app.edit_layout.rows.first().map(|(_, r)| *r) {
        let grab = pos2(mid.x, row[1] + 6.0);
        w.frame(vec![Event::PointerMoved(grab)]);
        w.frame(vec![button(grab, true)]);
        each(&mut w, "drag a region", &mut |i| vec![Event::PointerMoved(grab + vec2(i as f32, 0.0))]);
        w.frame(vec![Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
        w.frame(vec![button(grab, false)]);
        w.run("edit.select", json!({"clips": []}));
    }
    // Every region in sight, and more of them.
    w.run("view.zoom_set", json!({"samples_per_px": 60_000.0}));
    w.settle();
    each(&mut w, "all regions: still", &mut |_| Vec::new());
    each(&mut w, "all regions: down", &mut |i| vec![wheel(vec2(0.0, 20.0 * back(i)))]);
    w.run("view.zoom_set", json!({"samples_per_px": 8000.0}));
    w.run("studio.editor", json!({"view": "piano_roll"}));
    let part = w.app.engine.session().tracks.iter().find(|t| t.kind == TrackKind::Instrument).and_then(|t| t.clips().first()).map(|c| c.id.0);
    w.run("edit.select", json!({"clips": [part]}));
    w.settle();
    each(&mut w, "piano roll open", &mut |i| vec![Event::PointerMoved(mid + vec2(i as f32, 0.0))]);
    w.run("studio.toggle_pane", json!({"pane": "editors", "value": false}));
    w.run("studio.toggle_pane", json!({"pane": "mixer", "value": true}));
    w.settle();
    each(&mut w, "mixer open", &mut |i| vec![Event::PointerMoved(mid + vec2(i as f32, 0.0))]);
    w.run("studio.toggle_pane", json!({"pane": "mixer", "value": false}));
    w.settle();

    println!("\nLeft alone             wakes/s  CPU of one core");
    for (name, playing) in [("idle", false), ("playing", true)] {
        if !wanted(name) {
            continue;
        }
        if playing {
            w.run("transport.play", json!({}));
        }
        // What the last edit started is over.
        left_alone(&mut w, 3.0);
        let (wakes, busy) = left_alone(&mut w, 4.0);
        println!("{name:<22} {:>7.1} {:>6.1} %", wakes as f64 / 4.0, busy.as_secs_f64() / 4.0 * 100.0);
        if playing {
            w.run("transport.stop", json!({}));
        }
    }
    if wanted("audio") {
        audio(w.app.engine.session());
    }
    if wanted("files") {
        files(&mut w);
    }
    std::process::ExitCode::SUCCESS
}

/// How long the session takes to save and open, and how long the window stands still meanwhile.
fn files(w: &mut Window) {
    let dir = std::env::temp_dir().join(format!("soundcraft-ui-bench-{}", std::process::id()));
    let path = dir.join("Big.scraft");
    println!("\nFiles, in ms            whole  longest frame");
    time(w, "first save", |w| w.run("session.save", json!({"path": path})));
    time(w, "save again", |w| w.run("session.save", json!({})));
    time(w, "open", |w| soundcraft_ui_egui::dialogs::open_path(&mut w.app, &path));
    if let Err(e) = std::fs::remove_dir_all(&dir) {
        eprintln!("{}: {e}", dir.display());
    }
}

fn time(w: &mut Window, name: &str, act: impl FnOnce(&mut Window)) {
    let began = Instant::now();
    act(w);
    let (mut whole, mut longest) = (began.elapsed(), began.elapsed());
    for _ in 0..5 {
        // Until nothing goes on any more.
        loop {
            let f = w.frame(Vec::new());
            longest = longest.max(f.app + f.paint);
            if !w.app.opening.busy() {
                break;
            }
            whole = began.elapsed();
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    println!("{name:<22} {:>6.0} {:>9.0}", whole.as_secs_f64() * 1000.0, longest.as_secs_f64() * 1000.0);
}

/// How much of the time a buffer has the mix takes, on one thread as the audio callback runs it.
fn audio(s: &Session) {
    const BUFFER: usize = 256;
    let mut mix = soundcraft_mix::MixEngine::new(s.sample_rate.as_f64() as f32, BUFFER);
    mix.ensure_synced(s);
    let mut out = vec![vec![0.0; BUFFER]; mix.main_channels()];
    let mut times: Vec<Duration> = (0..1500)
        .map(|i| {
            let began = Instant::now();
            mix.render(s, i * BUFFER as i64, BUFFER, &mut out);
            began.elapsed()
        })
        .skip(200)
        .collect();
    times.sort();
    let share = |d: Duration| d.as_secs_f64() / (BUFFER as f64 / RATE as f64) * 100.0;
    println!(
        "\nAudio callback, {BUFFER} samples: {:.0} % of its time, {:.0} % at worst",
        share(times[times.len() / 2]),
        share(times[times.len() - 1])
    );
}
