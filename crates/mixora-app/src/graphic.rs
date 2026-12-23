use eframe::egui;
use mixora_core::{Action, Graphic, InputId, InputSource};

use crate::app::pick;
use crate::sources::address_menu;

const PAGES: &[&str] = &["html", "htm"];

/// Asks for the page of a new graphic. The inner value is `None` if no file was chosen.
#[allow(clippy::option_option)]
pub fn new(ui: &mut egui::Ui, url: &mut String) -> Option<Option<(String, InputSource)>> {
    let source = |page| InputSource::Graphic {
        graphic: Graphic {
            page,
            ..Graphic::default()
        },
    };
    if ui.button("HTML graphic…").clicked() {
        let file = pick("HTML page", PAGES);
        return Some(file.map(|(name, path)| (name, source(path.to_string_lossy().into_owned()))));
    }
    let page = address_menu(ui, "HTML graphic from the web", "https://…", url)?;
    Some(Some(("Graphic".to_owned(), source(page))))
}

pub fn controls(ui: &mut egui::Ui, graphic: &mut Graphic) {
    ui.label("Page");
    ui.horizontal(|ui| {
        ui.text_edit_singleline(&mut graphic.page);
        if ui.button("File…").clicked()
            && let Some((_, path)) = pick("HTML page", PAGES)
        {
            graphic.page = path.to_string_lossy().into_owned();
        }
    });
    ui.label("Fields");
    let mut removed = None;
    egui::Grid::new("graphic-fields").show(ui, |ui| {
        for (name, value) in &mut graphic.data {
            ui.label(name);
            ui.add(egui::TextEdit::singleline(value).min_size(egui::vec2(200.0, 0.0)));
            if ui.small_button("Remove").clicked() {
                removed = Some(name.clone());
            }
            ui.end_row();
        }
    });
    if let Some(name) = removed {
        graphic.data.remove(&name);
    }
    ui.horizontal(|ui| {
        let id = ui.scope_id().with("new-field");
        let mut name: String = ui.data(|data| data.get_temp(id)).unwrap_or_default();
        ui.add(egui::TextEdit::singleline(&mut name).hint_text("Name of a field"));
        let is_new = !name.trim().is_empty() && !graphic.data.contains_key(name.trim());
        if ui
            .add_enabled(is_new, egui::Button::new("+ Field"))
            .clicked()
        {
            graphic.data.insert(name.trim().to_owned(), String::new());
            name.clear();
        }
        ui.data_mut(|data| data.insert_temp(id, name));
    });
    ui.add(
        egui::DragValue::new(&mut graphic.leave_ms)
            .range(0..=Graphic::MAX_LEAVE_MS)
            .prefix("Takes ")
            .suffix(" ms to go off"),
    );
}

pub fn edit(input: InputId, original: &InputSource, draft: &InputSource) -> Option<Action> {
    match draft {
        InputSource::Graphic { graphic } if draft != original => Some(Action::SetGraphic {
            input,
            graphic: graphic.clone(),
        }),
        _ => None,
    }
}
