//! The Bounce form's choice of what the Clip Grid plays along.

use crate::SoundApp;
use crate::localization::text;
use egui::Ui;
use serde_json::{Value, json};
use soundcraft_engine::grid::{cell_in, scenes};
use soundcraft_model::Session;

/// Nothing, or a scene from bar 1 on, for so many bars.
#[derive(Debug, Clone, Default)]
pub(crate) struct GridBounce {
    scene: Option<u64>,
    bars: i64,
}

/// The bars of the longest cell of a scene, `None` when it has no cells.
fn long(s: &Session, scene: u64) -> Option<i64> {
    let bar = s.tempo.meter_at_tick(0).ticks_per_bar().max(1);
    s.tracks.iter().filter_map(|t| cell_in(t, scene)).map(|(_, cell)| (cell.length + bar - 1).div_euclid(bar)).max()
}

impl GridBounce {
    pub(crate) fn show(&mut self, app: &SoundApp, ui: &mut Ui) {
        let s = app.engine.session();
        let name = |i: usize, name: &str| if name.is_empty() { crate::localized_format!("Scene {n}", n = i + 1) } else { name.to_owned() };
        let full: Vec<(u64, String, i64)> =
            scenes(s).iter().enumerate().filter_map(|(i, x)| Some((x.id, name(i, &x.name), long(s, x.id)?))).collect();
        if full.is_empty() {
            self.scene = None;
            return;
        }
        ui.horizontal(|ui| {
            let none = text("Not included");
            let label = ui.label(text("Clip Grid"));
            let shown = full.iter().find(|(id, ..)| Some(*id) == self.scene).map_or(none, |(_, name, _)| name.as_str());
            let list = egui::ComboBox::from_id_salt("bounce_grid").selected_text(shown).truncate().show_ui(ui, |ui| {
                ui.selectable_value(&mut self.scene, None, none);
                for (id, name, bars) in &full {
                    if ui.selectable_value(&mut self.scene, Some(*id), name).clicked() {
                        self.bars = *bars;
                    }
                }
            });
            list.response.labelled_by(label.id);
            if self.scene.is_some() {
                let label = ui.label(text("Bars from the start"));
                ui.add(egui::DragValue::new(&mut self.bars).range(1..=999)).labelled_by(label.id);
            }
        });
    }

    pub(crate) fn add_to(&self, s: &Session, params: &mut Value) {
        let Some(scene) = self.scene else { return };
        params["start"] = json!(0);
        params["end"] = json!(s.tempo.tick_to_samples(s.tempo.bar_start_tick(self.bars.max(1).saturating_add(1)), s.sample_rate));
        params["launches"] = json!([{"scene": scene, "quantize": "off"}]);
    }
}
