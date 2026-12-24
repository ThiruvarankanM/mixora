use std::path::PathBuf;

use eframe::egui;
use mixora_core::{Action, file_name};

/// The window for media files that are not where the show says.
#[derive(Debug, Default)]
pub struct Panel {
    hidden: bool,
}

impl Panel {
    /// Brings the window back after Later.
    pub fn button(&mut self, ui: &mut egui::Ui, missing: &[PathBuf]) {
        if self.hidden
            && !missing.is_empty()
            && ui
                .button(format!("Missing files: {}", missing.len()))
                .clicked()
        {
            self.hidden = false;
        }
    }

    pub fn window(&mut self, ctx: &egui::Context, missing: &[PathBuf]) -> Vec<Action> {
        let mut actions = Vec::new();
        if self.hidden || missing.is_empty() {
            return actions;
        }
        egui::Window::new("Missing media").show(ctx, |ui| {
            ui.label("These files are not where the show looks for them.");
            egui::ScrollArea::vertical()
                .max_height(300.0)
                .show(ui, |ui| {
                    for file in missing {
                        ui.horizontal(|ui| {
                            let name = file_name(file);
                            let locate = ui.button("Locate…");
                            if locate.on_hover_text(format!("Pick {name}")).clicked()
                                && let Some(to) = rfd::FileDialog::new().pick_file()
                            {
                                let files = [(file.clone(), to)].into();
                                actions.push(Action::RelinkFiles { files });
                                actions.push(Action::FindFiles { folder: None });
                            }
                            ui.label(name).on_hover_text(file.to_string_lossy());
                        });
                    }
                });
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("Look in a folder…").clicked()
                    && let Some(folder) = rfd::FileDialog::new().pick_folder()
                {
                    let folder = Some(folder);
                    actions.push(Action::FindFiles { folder });
                }
                if ui.button("Later").clicked() {
                    self.hidden = true;
                }
            });
        });
        actions
    }
}
