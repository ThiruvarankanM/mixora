use std::collections::BTreeMap;

use eframe::egui;
use mixora_core::{Action, ActiveTransition, InputId, InputSource, Mix, Show, TransitionKind};

use crate::app::{KINDS, drop_down, kind_name};

/// The open mix windows, each with its own effect, time and T-bar.
#[derive(Debug, Default)]
pub struct Panel {
    open: BTreeMap<InputId, Controls>,
}

#[derive(Debug)]
struct Controls {
    kind: TransitionKind,
    duration_ms: u32,
    /// Where the operator holds the T-bar.
    tbar: Option<f32>,
}

impl Default for Controls {
    fn default() -> Self {
        Self {
            kind: TransitionKind::Fade,
            duration_ms: 1000,
            tbar: None,
        }
    }
}

impl Panel {
    pub fn button(&mut self, ui: &mut egui::Ui, mix: InputId) {
        let hint = "Switch what this mix shows";
        if ui.small_button("Switch").on_hover_text(hint).clicked()
            && self.open.remove(&mix).is_none()
        {
            self.open.insert(mix, Controls::default());
        }
    }

    pub fn windows(&mut self, ctx: &egui::Context, show: &Show) -> Vec<Action> {
        let mut actions = Vec::new();
        self.open.retain(|&id, controls| {
            let Some(input) = show.input(id) else {
                return false;
            };
            let Some(mix) = input.source.mix() else {
                return false;
            };
            let mut open = true;
            egui::Window::new(format!("Mix: {}", input.name))
                .id(egui::Id::unique(("mix", id.0)))
                .open(&mut open)
                .resizable(false)
                .show(ctx, |ui| controls.ui(ui, show, id, mix, &mut actions));
            open
        });
        actions
    }
}

impl Controls {
    fn ui(
        &mut self,
        ui: &mut egui::Ui,
        show: &Show,
        id: InputId,
        mix: &Mix,
        actions: &mut Vec<Action>,
    ) {
        ui.add_enabled_ui(mix.transition.is_none(), |ui| {
            egui::Grid::new("sides").show(ui, |ui| {
                ui.label("Preview");
                if let Some(input) = picker(ui, show, id, "Mix preview", mix.preview) {
                    actions.push(Action::SetMixPreview { mix: id, input });
                }
                ui.end_row();
                ui.label("Program");
                if let Some(input) = picker(ui, show, id, "Mix program", mix.program) {
                    actions.push(Action::SetMixProgram { mix: id, input });
                }
                ui.end_row();
            });
        });
        let ready = mix.preview.is_some();
        ui.horizontal(|ui| {
            ui.add_enabled_ui(ready && mix.transition.is_none(), |ui| {
                if ui.button("Cut mix").clicked() {
                    actions.push(Action::CutMix { mix: id });
                }
                if ui.button("Auto mix").clicked() {
                    actions.push(Action::MixTransition {
                        mix: id,
                        kind: self.kind,
                        duration_ms: self.duration_ms,
                    });
                }
            });
            drop_down(ui, "mix-effect", &kind_name(self.kind), |ui| {
                for (kind, name) in KINDS {
                    ui.selectable_value(&mut self.kind, kind, name);
                }
            })
            .on_hover_text("Mix effect");
            ui.add(
                egui::DragValue::new(&mut self.duration_ms)
                    .range(0..=10_000)
                    .speed(10)
                    .suffix(" ms"),
            )
            .on_hover_text("Mix effect time");
        });
        ui.horizontal(|ui| {
            let name = ui.label("Mix T-bar").id;
            let running = mix.transition.as_ref();
            let mut position = self
                .tbar
                .unwrap_or_else(|| running.map_or(0.0, ActiveTransition::progress));
            ui.spacing_mut().slider_width = 260.0;
            let slider = egui::Slider::new(&mut position, 0.0..=1.0).show_value(false);
            let bar = ui.add_enabled(ready, slider).labelled_by(name);
            if bar.changed() {
                actions.push(Action::SetMixPosition {
                    mix: id,
                    kind: self.kind,
                    position,
                });
            }
            self.tbar = (bar.dragged() && position < 1.0).then_some(position);
        });
    }
}

/// Offers every picture that does not hold this mix itself.
fn picker(
    ui: &mut egui::Ui,
    show: &Show,
    mix: InputId,
    name: &str,
    current: Option<InputId>,
) -> Option<InputId> {
    let mut picked = current;
    let shown = current.and_then(|id| show.input(id));
    let text = shown.map_or("Nothing", |input| input.name.as_str());
    drop_down(ui, name, text, |ui| {
        for input in show.inputs() {
            let sound = matches!(
                input.source,
                InputSource::Audio { .. } | InputSource::AudioDevice { .. }
            );
            if !sound && !show.has_inside(input.id, mix) {
                ui.selectable_value(&mut picked, Some(input.id), &input.name);
            }
        }
    })
    .on_hover_text(name);
    picked.filter(|_| picked != current)
}
