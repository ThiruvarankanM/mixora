use std::path::Path;

use eframe::egui;
use mixora_core::{Action, CustomTransition, Show, TransitionKind};

use crate::app::{form_config, form_menu, pick};

/// Chooses the shader file of each slot.
pub fn menu(ui: &mut egui::Ui, show: &Show) -> Option<Result<Action, String>> {
    let used = show.custom_transitions().iter().flatten().count();
    let label = format!("Custom transitions ({used})");
    let (_, menu) = form_menu(ui, &label, |ui| {
        let mut action = None;
        for (slot, current) in (1..).zip(show.custom_transitions()) {
            let name = current.as_ref().map_or("Empty", |t| t.name.as_str());
            let button = egui::containers::menu::SubMenuButton::new(format!("{slot}   {name}"));
            button.config(form_config()).ui(ui, |ui| {
                if ui.button("Choose a file…").clicked()
                    && let Some((name, path)) = pick("WGSL shader", &["wgsl"])
                {
                    action = Some(load(slot, name, &path));
                }
                let empty = egui::Button::new("Empty this slot");
                if ui.add_enabled(current.is_some(), empty).clicked() {
                    let transition = None;
                    action = Some(Ok(Action::SetCustomTransition { slot, transition }));
                }
            });
        }
        action
    });
    menu.and_then(|menu| menu.inner)
}

fn load(slot: usize, name: String, path: &Path) -> Result<Action, String> {
    let code = std::fs::read_to_string(path)
        .map_err(|e| format!("Could not open {}: {e}", path.display()))?;
    let transition = Some(CustomTransition { name, code });
    Ok(Action::SetCustomTransition { slot, transition })
}

/// The filled slots, as effects to choose from.
pub fn kinds(show: &Show) -> impl Iterator<Item = TransitionKind> {
    (1..)
        .zip(show.custom_transitions())
        .filter(|(_, custom)| custom.is_some())
        .map(|(slot, _)| TransitionKind::Custom(slot))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_is_not_text_is_refused() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        assert!(load(1, "Mine".into(), &path).is_ok());
        let error = load(1, "Mine".into(), &path.join("missing")).unwrap_err();
        assert!(error.starts_with("Could not open"), "{error}");
    }
}
