//! The MP3 part of the Bounce dialog: an MP3 instead of the other formats, or one beside the file.
use crate::localization::text;
use serde_json::{Value, json};
use soundcraft_engine::io::{MP3_BITRATES, Mp3Options, Mp3Rate, WORST_MP3_QUALITY, is_mp3, mp3_beside};
use std::path::{Path, PathBuf};

/// The lowest constant bit rate the dialog offers; the command takes lower ones, too.
const LOWEST_KBPS: u32 = 128;

/// What the dialog says about MP3s. The settings stay from one use to the next.
#[derive(Default)]
pub struct Mp3Form {
    /// The format is MP3.
    pub only: bool,
    /// An MP3 goes beside the file in another format.
    pub beside: bool,
    pub options: Mp3Options,
    /// The session the title and the comment were typed for.
    session: String,
}

impl Mp3Form {
    /// Starts over for the session called `name`: no MP3, but the settings of last time.
    pub(super) fn open(&mut self, name: &str) {
        (self.only, self.beside) = (false, false);
        if self.session != name {
            self.options.tags.title.clear();
            self.options.tags.comment.clear();
            name.clone_into(&mut self.session);
        }
    }

    /// The file an MP3 goes to for the path in the form, if one is written.
    pub(super) fn file(&self, path: &str) -> Option<PathBuf> {
        let path = Path::new(path);
        let named = path.extension().and_then(std::ffi::OsStr::to_str).is_some_and(is_mp3);
        (self.only || self.beside).then(|| if self.only && named { path.to_path_buf() } else { mp3_beside(path) })
    }

    /// The choice to write an MP3, too, and the settings of the MP3 when there is one.
    pub(super) fn show(&mut self, ui: &mut egui::Ui) {
        if !self.only {
            crate::widgets::checkbox(ui, &mut self.beside, text("Also write an MP3"))
                .on_hover_text(text("Writes an MP3 with the same name beside the file, from the same render."));
        }
        if !self.only && !self.beside {
            return;
        }
        ui.horizontal(|ui| {
            egui::ComboBox::from_label(text("MP3 Bit Rate")).selected_text(rate_name(self.options.rate)).show_ui(ui, |ui| {
                let constant = MP3_BITRATES.into_iter().rev().filter(|k| *k >= LOWEST_KBPS).map(Mp3Rate::Constant);
                for rate in constant.chain((0..=WORST_MP3_QUALITY).map(Mp3Rate::Variable)) {
                    ui.selectable_value(&mut self.options.rate, rate, rate_name(rate));
                }
            });
            crate::widgets::checkbox(ui, &mut self.options.joint_stereo, text("Joint Stereo"))
                .on_hover_text(text("Stores what both channels share only once wherever that saves space."));
        });
        egui::CollapsingHeader::new(text("MP3 Tags")).id_salt("bounce_mp3_tags").show(ui, |ui| self.tags(ui));
    }

    fn tags(&mut self, ui: &mut egui::Ui) {
        let tags = &mut self.options.tags;
        egui::Grid::new("bounce_mp3_tag_fields").num_columns(2).show(ui, |ui| {
            for (name, field) in [
                (text("Title"), &mut tags.title),
                (text("Artist"), &mut tags.artist),
                (text("Album"), &mut tags.album),
                (text("Year"), &mut tags.year),
                (text("Genre"), &mut tags.genre),
                (text("Comment"), &mut tags.comment),
            ] {
                let label = ui.label(name);
                ui.add(egui::TextEdit::singleline(field).desired_width(300.0)).labelled_by(label.id);
                ui.end_row();
            }
        });
        ui.label(
            egui::RichText::new(text("Without a title, the session's name is used. The tempo is added by itself."))
                .small()
                .color(crate::theme::Tokens::current().text_dim),
        );
    }

    /// Adds the MP3's parameters to those of `file.bounce_mix`.
    pub(super) fn add_params(&self, params: &mut Value) {
        if self.only {
            params["format"] = json!(soundcraft_engine::io::MP3_EXTENSION);
        } else if self.beside {
            params["also_mp3"] = json!(true);
        } else {
            return;
        }
        match self.options.rate {
            Mp3Rate::Constant(kbps) => params["mp3_bitrate"] = json!(kbps),
            Mp3Rate::Variable(quality) => params["mp3_quality"] = json!(quality),
        }
        params["mp3_joint_stereo"] = json!(self.options.joint_stereo);
        let tags = &self.options.tags;
        params["tags"] = json!({"title": tags.title.trim(), "artist": tags.artist, "album": tags.album, "year": tags.year, "genre": tags.genre, "comment": tags.comment});
    }
}

fn rate_name(rate: Mp3Rate) -> String {
    match rate {
        Mp3Rate::Constant(kbps) => crate::localized_format!("{kbps} kbit/s", kbps = kbps),
        Mp3Rate::Variable(0) => text("Variable, quality 0 (best)").to_owned(),
        Mp3Rate::Variable(quality) => crate::localized_format!("Variable, quality {quality}", quality = quality),
    }
}
