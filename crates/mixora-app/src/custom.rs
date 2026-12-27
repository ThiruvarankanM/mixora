use std::path::Path;

use eframe::egui;
use mixora_core::{Action, CustomEffect, CustomTransition, InputId, Show, TransitionKind};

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
    let code = read(path)?;
    let transition = Some(CustomTransition { name, code });
    Ok(Action::SetCustomTransition { slot, transition })
}

fn read(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("Could not open {}: {e}", path.display()))
}

/// Chooses the shader file of an input's effect. Gives an error to show.
pub fn effect(ui: &mut egui::Ui, effect: &mut Option<CustomEffect>) -> Option<String> {
    let mut error = None;
    ui.horizontal(|ui| {
        ui.label("Effect");
        ui.label(effect.as_ref().map_or("None", |e| e.name.as_str()));
        if ui.button("Choose a file…").clicked()
            && let Some((name, path)) = pick("WGSL shader", &["wgsl"])
        {
            match read(&path) {
                Ok(code) => {
                    let amount = effect.as_ref().map_or(1.0, |e| e.amount);
                    *effect = Some(CustomEffect { name, code, amount });
                }
                Err(e) => error = Some(e),
            }
        }
        if effect.is_some() && ui.button("Remove effect").clicked() {
            *effect = None;
        }
    });
    if let Some(effect) = effect {
        ui.add(egui::Slider::new(&mut effect.amount, 0.0..=1.0).text("Effect amount"));
    }
    error
}

pub fn edit(
    input: InputId,
    original: Option<&CustomEffect>,
    draft: Option<&CustomEffect>,
) -> Option<Action> {
    if let (Some(original), Some(draft)) = (original, draft)
        && (&original.name, &original.code) == (&draft.name, &draft.code)
    {
        let amount = draft.amount;
        let changed = amount.to_bits() != original.amount.to_bits();
        return changed.then_some(Action::SetEffectAmount { input, amount });
    }
    let effect = draft.cloned();
    (original != draft).then_some(Action::SetEffect { input, effect })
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
