use eframe::egui;
use mixora_core::{Action, InputSource, Show, Stinger, TransitionKind};

use crate::app::{form_config, form_menu};

fn time(ui: &mut egui::Ui, label: &str, value: &mut u32, range: std::ops::RangeInclusive<u32>) {
    ui.horizontal(|ui| {
        ui.label(label);
        let field = egui::DragValue::new(value).range(range);
        ui.add(field.speed(10).suffix(" ms"));
    });
}

/// Chooses the clip and times of each slot.
pub fn menu(ui: &mut egui::Ui, show: &Show) -> Option<Action> {
    let used = show.stingers().iter().flatten().count();
    let label = format!("Stingers ({used})");
    let (_, menu) = form_menu(&label).ui(ui, |ui| {
        let clips: Vec<_> = show
            .inputs()
            .iter()
            .filter(|i| {
                matches!(
                    i.source,
                    InputSource::Video { .. } | InputSource::ImageSequence { .. }
                )
            })
            .collect();
        if clips.is_empty() {
            ui.label("Add a video with a see-through background first");
        }
        let mut action = None;
        for (slot, current) in (1..).zip(show.stingers()) {
            let name = current
                .and_then(|s| show.input(s.input))
                .map_or("Empty", |input| input.name.as_str());
            let button = egui::containers::menu::SubMenuButton::new(format!("{slot}   {name}"));
            button.config(form_config()).ui(ui, |ui| {
                let mut next = *current;
                ui.selectable_value(&mut next, None, "Empty");
                for clip in &clips {
                    let chosen = next.is_some_and(|s| s.input == clip.id);
                    if ui.selectable_label(chosen, &clip.name).clicked() {
                        next = Some(Stinger {
                            input: clip.id,
                            cut_ms: next.map_or(500, |s| s.cut_ms),
                            duration_ms: next.map_or(1000, |s| s.duration_ms),
                        });
                    }
                }
                if let Some(stinger) = &mut next {
                    ui.separator();
                    time(ui, "Lasts", &mut stinger.duration_ms, 1..=60_000);
                    stinger.cut_ms = stinger.cut_ms.min(stinger.duration_ms);
                    let end = stinger.duration_ms;
                    time(ui, "Changes the shot after", &mut stinger.cut_ms, 0..=end);
                }
                if next != *current {
                    let stinger = next;
                    action = Some(Action::SetStinger { slot, stinger });
                }
            });
        }
        action
    });
    menu.and_then(|menu| menu.inner)
}

/// The filled slots, as effects to choose from.
pub fn kinds(show: &Show) -> impl Iterator<Item = TransitionKind> {
    (1..)
        .zip(show.stingers())
        .filter(|(_, stinger)| stinger.is_some())
        .map(|(slot, _)| TransitionKind::Stinger(slot))
}
