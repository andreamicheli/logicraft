//! Audio files dropped onto the Sampler's window or onto an instrument track, and how its values
//! read. The window's contents are [`super::sampler_editor`].

use crate::SoundApp;
use crate::theme::Tokens;
use egui::{Color32, Rect, Stroke, StrokeKind, pos2};
use soundcraft_model::TrackId;

/// The built-in Sampler's plugin id.
pub const SAMPLER: &str = "sampler";

/// Whether a file name looks like audio the sampler can load.
pub fn is_audio_name(name: impl AsRef<std::path::Path>) -> bool {
    let ext = name.as_ref().extension().and_then(std::ffi::OsStr::to_str).map(str::to_ascii_lowercase);
    ext.is_some_and(|ext| craft_audio::DECODE_EXTENSIONS.contains(&ext.as_str()))
}

/// Sampler parameters that are MIDI notes.
const NOTE_PARAMS: [&str; 3] = ["root_note", "key_low", "key_high"];

/// Whether a built-in instrument's parameter only takes whole numbers (notes and velocities).
pub fn whole_number(plugin: &str, param: &str) -> bool {
    plugin == SAMPLER && (NOTE_PARAMS.contains(&param) || param == "vel_low" || param == "vel_high")
}

/// A built-in instrument's parameter as its window shows it: the sampler's notes by name.
pub fn format_param(plugin: &str, p: &soundcraft_dsp::ParamInfo, value: f32) -> String {
    if plugin == SAMPLER && NOTE_PARAMS.contains(&p.id) {
        let n = value.round().clamp(0.0, 127.0) as u8;
        return format!("{} ({n})", soundcraft_midi::note_name(n));
    }
    if whole_number(plugin, p.id) {
        return format!("{:.0}", value.round());
    }
    p.format(value)
}

/// How far to the front `layer` is drawn: of two drop targets under the pointer, the one in
/// front (the greater) takes the drop.
pub(crate) fn front(ctx: &egui::Context, layer: egui::LayerId) -> usize {
    ctx.memory(|m| m.layer_ids().position(|l| l == layer)).unwrap_or(0)
}

/// Remembers `r`, drawn in `layer`, as a place where a dropped audio file loads into track `t`'s
/// sampler, and outlines it while files are dragged over it.
pub fn drop_target(app: &mut SoundApp, ctx: &egui::Context, layer: egui::LayerId, r: Rect, t: TrackId) {
    app.sample_drop_targets.push((r, t));
    app.sample_drop_fronts.push(front(ctx, layer));
    let over = ctx.input(|i| !i.raw.hovered_files.is_empty() && i.pointer.latest_pos().is_some_and(|p| r.contains(p)));
    if over {
        ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique(("sample_drop", t.0)))).rect_stroke(
            r,
            2.0,
            Stroke::new(2.0, Tokens::current().accent),
            StrokeKind::Inside,
        );
    }
}

/// An audio file dropped on a sampler target whose bytes the shell has to read itself (in the
/// browser, files arrive by name and are read asynchronously). Hand the bytes to
/// [`SoundApp::load_sample_bytes`].
#[derive(Debug, Clone)]
pub struct SampleRead {
    pub track: TrackId,
    pub file: egui::DroppedFileHandle,
}

impl SampleRead {
    /// The dropped file's name.
    pub fn name(&self) -> String {
        self.file.path().file_name().and_then(|n| n.to_str()).unwrap_or("Sample").to_string()
    }
}

impl SoundApp {
    /// Dropped files this frame's UI pass did not load into a sampler, for the shell to open or
    /// import. The capture happened at the start of the UI pass, before the font gate; this only
    /// takes the queued result, so it is safe (and needed) on a logic-only tick after a paint.
    pub fn take_dropped_files(&mut self) -> Vec<egui::DroppedFileHandle> {
        std::mem::take(&mut self.host_drops)
    }

    /// The track a drop at `pos` loads into. Without a position (some platforms report none
    /// during a drag), a single open Sampler window takes it.
    /// With it, how far to the front its target is drawn (0 without a position): of several
    /// targets under the pointer the one in front is taken; of several in one layer, the last
    /// drawn.
    pub(crate) fn drop_track_in_front(&self, pos: Option<egui::Pos2>) -> Option<(TrackId, usize)> {
        if let Some(p) = pos {
            let under = self.sample_drop_targets.iter().zip(&self.sample_drop_fronts).filter(|((r, _), _)| r.contains(p));
            return under.max_by_key(|(_, front)| **front).map(|((_, t), front)| (*t, *front));
        }
        self.drop_track_unplaced().map(|t| (t, 0))
    }

    fn drop_track_unplaced(&self) -> Option<TrackId> {
        let s = self.engine.session();
        let mut open = self.ui.plugin_windows.iter().filter(|(t, slot)| {
            *slot == soundcraft_mix::INSTRUMENT_SLOT && s.track(*t).and_then(|x| x.instrument.as_ref()).is_some_and(|i| i.plugin == SAMPLER)
        });
        match (open.next(), open.next()) {
            (Some((t, _)), None) => Some(*t),
            _ => None,
        }
    }

    /// Dropped files waiting for the shell to read their bytes.
    pub fn take_sample_reads(&mut self) -> Vec<SampleRead> {
        std::mem::take(&mut self.sample_reads)
    }

    /// Loads a dropped file's bytes (or reports why they could not be read) into its track's
    /// sampler, as one undo step.
    pub fn load_sample_bytes(&mut self, read: &SampleRead, bytes: Result<Vec<u8>, String>) {
        let name = read.name();
        let r = bytes.and_then(|b| soundcraft_engine::io::load_sampler_bytes(&mut self.engine, read.track, &name, &b).map_err(|e| e.to_string()));
        self.sample_loaded(read.track, &name, r);
    }

    /// Report a sampler load and open its instrument window on success, or show the failure status.
    pub(crate) fn sample_loaded(&mut self, track: TrackId, what: &str, r: Result<serde_json::Value, String>) {
        match r {
            Ok(v) => {
                self.show_plugin_window((track, soundcraft_mix::INSTRUMENT_SLOT), false);
                let name = v.get("name").and_then(|n| n.as_str()).unwrap_or(what);
                self.ui.say(crate::localized_format!("{name} loaded into the sampler", name = name));
            }
            Err(e) => self.ui.say(format!("{}: {}", what, crate::localization::error_text(&e.to_string()))),
        }
    }
}

/// The first `frames` frames of `audio` drawn across `r`: one min/max column per point, a lane per
/// channel (two at most).
pub(crate) fn waveform(p: &egui::Painter, r: Rect, audio: &soundcraft_model::SourceAudio, frames: usize, ink: Color32) {
    let lanes = audio.peaks.len().clamp(1, 2);
    let lane_h = r.height() / lanes as f32;
    let cols = r.width().max(1.0) as usize;
    for (c, peaks) in audio.peaks.iter().take(lanes).enumerate() {
        let mid = r.min.y + lane_h * (c as f32 + 0.5);
        let half = lane_h * 0.45;
        let samples = audio.channel(c).unwrap_or_default();
        for i in 0..cols {
            let a = frames.saturating_mul(i) / cols;
            let b = (frames.saturating_mul(i + 1) / cols).max(a + 1);
            let (lo, hi) = peaks.minmax(samples, a, b);
            let x = r.min.x + i as f32 + 0.5;
            p.line_segment([pos2(x, mid - hi.clamp(-1.0, 1.0) * half), pos2(x, mid - lo.clamp(-1.0, 1.0) * half)], Stroke::new(1.0, ink));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_show_by_name() {
        let info = soundcraft_dsp::plugin_info(SAMPLER).unwrap();
        let root = info.param("root_note").unwrap();
        assert_eq!(format_param(SAMPLER, root, 60.0), format!("{} (60)", soundcraft_midi::note_name(60)));
        assert_eq!(format_param(SAMPLER, info.param("vel_high").unwrap(), 126.6), "127");
        assert_eq!(format_param(SAMPLER, info.param("attack").unwrap(), 1.0), "1.0 ms");
        assert!(whole_number(SAMPLER, "key_low") && !whole_number(SAMPLER, "attack") && !whole_number("subtractive_synth", "root_note"));
    }

    #[test]
    fn audio_names() {
        for n in ["a.wav", "B.FLAC", "x.mp3", "y.ogg", "z.aiff", "/tmp/k.Wav"] {
            assert!(is_audio_name(n), "{n}");
        }
        for n in ["song.scraft", "beat.mid", "noext", "", "pic.png"] {
            assert!(!is_audio_name(n), "{n}");
        }
    }
}
