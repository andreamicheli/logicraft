//! The row that makes the sample follow the session's tempo.

use super::Cx;
use crate::SoundApp;
use crate::localization::text;
use egui::Ui;
use serde_json::json;
use soundcraft_dsp::warp::Algorithm;

const COMMAND: &str = "sampler.follow_tempo";

pub(super) fn show(app: &mut SoundApp, ui: &mut Ui, cx: &Cx) {
    let follow = cx.program.follow.as_ref();
    let track = cx.track.0;
    ui.horizontal(|ui| {
        let mut on = follow.is_some();
        let hint = text("Stretches the sample and its slices to the tempo at the start of the session. The pitch stays.");
        let check = ui.add_enabled_ui(cx.ins.sample.is_some(), |ui| ui.checkbox(&mut on, text("Follow Tempo")).on_hover_text(hint)).inner;
        if check.changed() {
            let _ = app.run(COMMAND, json!({"track": track, "on": on}));
        }
        let Some(follow) = follow else { return };
        let label = ui.label(text("Sample tempo"));
        // Each new tempo renders the sample again, so a drag sets it at its end.
        let held = egui::Id::unique(("sampler_tempo", track));
        let mut bpm = ui.data(|d| d.get_temp::<f64>(held)).unwrap_or(follow.bpm);
        let field = ui.add(egui::DragValue::new(&mut bpm).range(20.0..=999.0).speed(0.1).max_decimals(3).suffix(" bpm")).labelled_by(label.id);
        if field.dragged() || field.has_focus() {
            ui.data_mut(|d| d.insert_temp(held, bpm));
        } else {
            ui.data_mut(|d| d.remove::<f64>(held));
            if bpm != follow.bpm {
                let _ = app.run(COMMAND, json!({"track": track, "bpm": bpm}));
            }
        }
        let label = ui.label(text("Algorithm"));
        let current = Algorithm::from_id(&follow.algorithm).unwrap_or_default();
        let mut picked = current;
        egui::ComboBox::from_id_salt(("sampler_algorithm", track))
            .selected_text(text(current.label()))
            .show_ui(ui, |ui| {
                for a in Algorithm::ALL {
                    ui.selectable_value(&mut picked, a, text(a.label()));
                }
            })
            .response
            .labelled_by(label.id);
        if picked != current {
            let _ = app.run(COMMAND, json!({"track": track, "algorithm": picked.id()}));
        }
    });
}
