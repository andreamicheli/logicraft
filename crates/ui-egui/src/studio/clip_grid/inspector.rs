//! The inspector's section for the cells that are selected: how they play.

use super::menu::{from_label, mode_label};
use super::{quantize_text, run};
use crate::SoundApp;
use crate::localization::text;
use crate::studio::inspector::{field, section};
use crate::studio::region_inspector::{common, edit};
use crate::studio::value::{self, Spec};
use egui::{Id, Ui};
use serde_json::json;
use soundcraft_engine::grid::cell;
use soundcraft_engine::warp::algorithm_of;
use soundcraft_mix::{Cell, PlayFrom, PlayMode, Quantize, Then, global_quantize};
use soundcraft_model::Session;
use soundcraft_time::TICKS_PER_QUARTER;

/// A sixteenth, what a step of length and start is.
const STEP: f64 = (TICKS_PER_QUARTER / 4) as f64;

/// Ticks as bars, beats and sixteenths of the session's first meter: "1.0.0" is a bar.
pub(super) fn long(bar: i64, ticks: f64) -> String {
    let ticks = ticks.round() as i64;
    let beat = TICKS_PER_QUARTER;
    let rest = ticks.rem_euclid(bar.max(1));
    format!("{}.{}.{}", ticks.div_euclid(bar.max(1)), rest / beat, (rest % beat) / (beat / 4))
}

fn then_label(x: Then) -> &'static str {
    match x {
        Then::Nothing => "Play On",
        Then::Next => "Next Cell",
        Then::Previous => "Previous Cell",
        Then::First => "First Cell",
        Then::Random => "Another Cell",
        Then::Again => "Start Again",
        Then::Stop => "Stop",
    }
}

pub(in crate::studio) fn show(app: &mut SoundApp, ui: &mut Ui, s: &Session) {
    let found: Vec<_> = s.edit.selected_clips.iter().filter_map(|id| cell(s, *id)).map(|(_, clip, of)| (clip, of)).collect();
    let title = match found.as_slice() {
        [] => return,
        [(clip, _)] => crate::localized_format!("Cell: {name}", name = clip.name),
        many => crate::localized_format!("Cell: {n} selected", n = many.len()),
    };
    let ids: Vec<u64> = found.iter().map(|(c, _)| c.id.0).collect();
    let all = || found.iter().map(|(_, of)| *of);
    let bar = s.tempo.meter_at_tick(0).ticks_per_bar();
    section(ui, &title, true, |ui| {
        field(ui, text("Loop"), |ui| {
            if let Some(on) = value::tri_check(ui, Id::unique("cell_loop"), text("Loop cell"), "", common(all().map(|c| c.looped))) {
                run(app, "grid.cell_set", json!({"cells": ids, "loop": on}));
            }
        });
        if found.iter().all(|(c, _)| c.is_audio()) {
            field(ui, text("Fit Tempo"), |ui| {
                let now = common(found.iter().map(|(c, _)| s.find_clip(c.id).and_then(|(t, _)| algorithm_of(s.track(t)?, c)).is_some()));
                if let Some(on) = value::tri_check(ui, Id::unique("cell_follow"), text("Fit Tempo"), "", now) {
                    run(app, "grid.cell_set", json!({"cells": ids, "follow_tempo": on}));
                }
            });
        }
        let show_long = |v: f64| long(bar, v);
        type Of = fn(&Cell) -> i64;
        let numbers: [(&str, &str, &'static str, f64, f64, Of); 2] = [
            ("Length", "Length of the cell", "length", STEP, bar as f64, |c| c.length),
            ("Start", "Start in the cell", "start", 0.0, 0.0, |c| c.start),
        ];
        for (name, spoken, key, min, default, of) in numbers {
            let now = common(all().map(|c| of(&c))).map(|v| v as f64);
            let spec = Spec { min, max: (bar * 64) as f64, default, per_point: STEP / 4.0, step: STEP, show: &show_long };
            field(ui, text(name), |ui| {
                let w = ui.available_width();
                if let Some(change) = value::drag_value(ui, Id::unique(("cell", key)), text(spoken), now, w, &spec) {
                    edit(app, &format!("studio_cell_{key}"), &change, |v| vec![("grid.cell_set", json!({"cells": ids, key: v as i64}))]);
                }
            });
        }
        let global = global_quantize(s);
        let starts: Vec<(&str, String)> = std::iter::once(("global", quantize_text(Quantize::Global, global)))
            .chain(Quantize::ALL.map(|(id, q)| (id, quantize_text(q, global))))
            .collect();
        let modes: Vec<(&str, String)> = PlayMode::ALL.map(|(id, m)| (id, text(mode_label(m)).to_owned())).to_vec();
        let froms: Vec<(&str, String)> = PlayFrom::ALL.map(|(id, f)| (id, text(from_label(f)).to_owned())).to_vec();
        let thens: Vec<(&str, String)> = Then::ALL.map(|(id, x)| (id, text(then_label(x)).to_owned())).to_vec();
        for (name, spoken, key, now, items) in [
            ("Quantize", "Quantize start", "quantize", common(all().map(|c| c.quantize.id())), starts),
            ("Play Mode", "Play mode", "mode", common(all().map(|c| c.mode.id())), modes),
            ("Play From", "Play from", "from", common(all().map(|c| c.from.id())), froms),
            ("Then", "Then play", "then", common(all().map(|c| c.then.id())), thens),
        ] {
            field(ui, text(name), |ui| {
                let w = ui.available_width();
                if let Some(picked) = value::choose(ui, Id::unique(("cell", key)), text(spoken), now, &items, w) {
                    run(app, "grid.cell_set", json!({"cells": ids, key: picked}));
                }
            });
        }
        if all().any(|c| c.then != Then::Nothing) {
            let show_bars = |v: f64| format!("{v:.0}");
            let spec = Spec { min: 1.0, max: 256.0, default: 4.0, per_point: 0.1, step: 1.0, show: &show_bars };
            field(ui, text("After Bars"), |ui| {
                let w = ui.available_width();
                let now = common(all().map(|c| c.after)).map(|v| v as f64);
                if let Some(change) = value::drag_value(ui, Id::unique("cell_after"), text("After Bars"), now, w, &spec) {
                    edit(app, "studio_cell_after", &change, |v| vec![("grid.cell_set", json!({"cells": ids, "after": v as i64}))]);
                }
            });
        }
    });
}
