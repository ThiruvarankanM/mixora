use eframe::egui;
use mixora_core::{Action, Input, InputId, OverlayEffect, Show, Trigger};
use serde_json::json;

use crate::blocks::Builder;
use crate::schedule::Schedule;
use crate::scripts;
use crate::variables::{Conditions, Variables};

/// The Scenes window: saves shots and sets up titles that follow an input.
#[derive(Debug, Default)]
pub struct Panel {
    pub open: bool,
    scene: String,
    // Overlay channels a recall leaves alone, such as a station logo.
    keep: Vec<bool>,
    macro_name: String,
    follow: Follow,
    variables: Variables,
    conditions: Option<Conditions>,
    schedule: Schedule,
    builder: Option<Builder>,
}

/// Shows `title` on `channel` a while after `source` goes on air, until it leaves.
#[derive(Debug, Clone, PartialEq)]
struct Follow {
    source: Option<InputId>,
    title: Option<InputId>,
    channel: usize,
    delay_ms: u32,
}

impl Default for Follow {
    fn default() -> Self {
        Self {
            source: None,
            title: None,
            channel: 1,
            delay_ms: 2000,
        }
    }
}

impl Follow {
    /// One trigger to show the title and one to take it off.
    fn triggers(&self, show: &Show) -> Option<[Trigger; 2]> {
        let source = show.input(self.source?)?;
        let title = show.input(self.title?)?;
        let name = format!("{} on {}", title.name, source.name);
        let entered = json!({ "event": "program_changed", "to": source.id });
        let left = json!({ "event": "program_changed", "from": source.id });
        let overlay = |input| Action::SetOverlay {
            channel: self.channel,
            input,
        };
        Some([
            Trigger {
                name: format!("{name}: show"),
                when: entered.as_object()?.clone(),
                cancel_when: left.as_object()?.clone(),
                delay_ms: self.delay_ms,
                only_if: Vec::new(),
                actions: vec![overlay(Some(title.id)).into()],
            },
            Trigger {
                name: format!("{name}: hide"),
                when: left.as_object()?.clone(),
                cancel_when: serde_json::Map::new(),
                delay_ms: 0,
                only_if: Vec::new(),
                actions: vec![overlay(None).into()],
            },
        ])
    }
}

impl Panel {
    /// The live menu: recall a scene or run a trigger or script in one click.
    pub fn menu(
        &mut self,
        ui: &mut egui::Ui,
        show: &Show,
        open_scripts: &mut bool,
    ) -> Option<Action> {
        let title = if show.recording_macro().is_some() {
            "Scenes (recording macro)"
        } else {
            "Scenes"
        };
        ui.menu_button(title, |ui| {
            let mut action = None;
            for scene in show.scenes() {
                if ui.button(&scene.name).clicked() {
                    action = Some(Action::RecallScene {
                        name: scene.name.clone(),
                    });
                }
            }
            if !show.triggers().is_empty() {
                ui.separator();
                ui.menu_button("Run trigger", |ui| {
                    for trigger in show.triggers() {
                        if ui.button(&trigger.name).clicked() {
                            action = Some(Action::RunTrigger {
                                name: trigger.name.clone(),
                            });
                        }
                    }
                });
                if ui.button("Cancel waiting triggers").clicked() {
                    action = Some(Action::CancelTriggers);
                }
            }
            if !show.scripts().is_empty() {
                ui.separator();
                let picked = ui.menu_button("Run script", |ui| scripts::menu(ui, show));
                action = picked.inner.flatten().or(action);
            }
            if let Some(name) = show.recording_macro()
                && ui.button(format!("■ Stop recording {name}")).clicked()
            {
                action = Some(Action::StopMacro);
            }
            ui.separator();
            if ui.button("Set up…").clicked() {
                self.open = true;
            }
            if ui.button("Scripts…").clicked() {
                *open_scripts = true;
            }
            action
        })
        .inner
        .flatten()
    }

    pub fn window(&mut self, ctx: &egui::Context, show: &Show) -> Vec<Action> {
        let mut actions = Vec::new();
        let mut open = self.open;
        egui::Window::new("Scenes and triggers")
            .open(&mut open)
            .resizable(false)
            .show(ctx, |ui| {
                self.scenes(ui, show, &mut actions);
                ui.separator();
                self.triggers(ui, show, &mut actions);
                ui.separator();
                self.variables.ui(ui, show, &mut actions);
                ui.separator();
                actions.extend(self.schedule.ui(ui, show));
            });
        self.open = open;
        if let Some(mut builder) = self.builder.take() {
            let (done, stay) = builder.window(ctx, show);
            actions.extend(done.map(|trigger| Action::SetTrigger { trigger }));
            self.builder = stay.then_some(builder);
        }
        actions
    }

    fn scenes(&mut self, ui: &mut egui::Ui, show: &Show, actions: &mut Vec<Action>) {
        ui.strong("Scenes");
        ui.scope(|ui| {
            for scene in show.scenes() {
                let name = scene.name.clone();
                if row(ui, &name) {
                    actions.push(Action::RemoveScene { name });
                }
            }
        });
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.scene).hint_text("Scene name"));
            let named = !self.scene.trim().is_empty();
            if ui
                .add_enabled(named, egui::Button::new("Save this shot"))
                .on_hover_text("An existing scene with this name is replaced")
                .clicked()
            {
                actions.push(Action::SaveScene {
                    name: self.scene.clone(),
                    keep_overlays: (1..)
                        .zip(self.keep.iter().copied())
                        .filter_map(|(channel, keep)| keep.then_some(channel))
                        .collect(),
                });
            }
        });
        self.keep.resize(show.overlays().len(), false);
        ui.horizontal_wrapped(|ui| {
            ui.label("Leave overlays alone:");
            for (channel, keep) in (1..).zip(&mut self.keep) {
                ui.toggle_value(keep, format!("{channel}"));
            }
        });
    }

    fn trigger(
        &mut self,
        ui: &mut egui::Ui,
        show: &Show,
        trigger: &Trigger,
        actions: &mut Vec<Action>,
    ) {
        let name = &trigger.name;
        let mut open = self.conditions.take_if(|c| c.trigger == *name);
        ui.horizontal(|ui| {
            ui.label(name);
            if ui.small_button("Edit").clicked() {
                self.builder = Some(Builder::edit(trigger));
            }
            let title = match trigger.only_if.len() {
                0 => "Only if…".to_owned(),
                n => format!("Only if ({n})"),
            };
            if ui
                .selectable_label(open.is_some(), title)
                .on_hover_text("What must be so for it to run")
                .clicked()
            {
                open = match open {
                    Some(_) => None,
                    None => Some(Conditions::new(name.clone())),
                };
            }
            if ui.small_button("Remove").clicked() {
                actions.push(Action::RemoveTrigger { name: name.clone() });
            }
        });
        if let Some(mut conditions) = open {
            let changed = conditions.ui(ui, show, trigger);
            actions.extend(changed.map(|trigger| Action::SetTrigger { trigger }));
            self.conditions = Some(conditions);
        }
    }

    fn triggers(&mut self, ui: &mut egui::Ui, show: &Show, actions: &mut Vec<Action>) {
        ui.strong("Triggers");
        ui.scope(|ui| {
            for trigger in show.triggers() {
                self.trigger(ui, show, trigger, actions);
            }
        });
        ui.horizontal(|ui| {
            if let Some(name) = show.recording_macro() {
                if ui.button("■ Stop recording").clicked() {
                    actions.push(Action::StopMacro);
                }
                ui.label(name);
                return;
            }
            ui.add(egui::TextEdit::singleline(&mut self.macro_name).hint_text("Macro name"));
            let named = !self.macro_name.trim().is_empty();
            if ui
                .add_enabled(named, egui::Button::new("⏺ Record macro"))
                .on_hover_text("Records what you do until you stop, with the same timing")
                .clicked()
            {
                actions.push(Action::StartMacro {
                    name: self.macro_name.clone(),
                });
            }
        });
        if ui.button("New automation…").clicked() {
            self.builder = Some(Builder::new());
        }
        let follow = &mut self.follow;
        ui.horizontal(|ui| {
            ui.label("When");
            choose(ui, "shot", &mut follow.source, show.inputs());
            ui.label("goes on air, wait");
            ui.add(
                egui::DragValue::new(&mut follow.delay_ms)
                    .range(0..=600_000)
                    .speed(50)
                    .suffix(" ms"),
            );
        });
        ui.horizontal(|ui| {
            ui.label("then show");
            choose(ui, "title", &mut follow.title, show.inputs());
            ui.label("on overlay");
            ui.add(
                egui::DragValue::new(&mut follow.channel).range(1..=OverlayEffect::MAX_CHANNELS),
            );
            ui.label("until it leaves.");
            let triggers = follow.triggers(show);
            if ui
                .add_enabled(triggers.is_some(), egui::Button::new("Add"))
                .clicked()
            {
                actions.extend(
                    triggers
                        .into_iter()
                        .flatten()
                        .map(|trigger| Action::SetTrigger { trigger }),
                );
            }
        });
    }
}

/// A name with a Remove button; true when it is clicked.
fn row(ui: &mut egui::Ui, name: &str) -> bool {
    ui.horizontal(|ui| {
        ui.label(name);
        ui.small_button("Remove").clicked()
    })
    .inner
}

fn choose(ui: &mut egui::Ui, id: &str, selected: &mut Option<InputId>, inputs: &[Input]) {
    let name = inputs
        .iter()
        .find(|i| Some(i.id) == *selected)
        .map_or("Choose…", |i| i.name.as_str());
    egui::ComboBox::from_id_salt(id)
        .selected_text(name)
        .show_ui(ui, |ui| {
            for input in inputs {
                ui.selectable_value(selected, Some(input.id), &input.name);
            }
        });
}

#[cfg(test)]
mod tests {
    use mixora_core::{InputSource, Rgba};

    use super::*;

    #[test]
    fn a_title_follows_its_shot() {
        let mut show = Show::new(mixora_core::VideoFormat::default()).unwrap();
        for name in ["Host", "Name title", "Wide"] {
            show.apply(Action::AddInput {
                name: name.into(),
                source: InputSource::Color { color: Rgba::BLACK },
            })
            .unwrap();
        }
        let mut follow = Follow {
            source: Some(InputId(1)),
            channel: 3,
            delay_ms: 0,
            ..Default::default()
        };
        assert_eq!(follow.triggers(&show), None);
        follow.title = Some(InputId(2));
        for trigger in follow.triggers(&show).unwrap() {
            show.apply(Action::SetTrigger { trigger }).unwrap();
        }
        for (program, overlay) in [(1, Some(InputId(2))), (3, None), (1, Some(InputId(2)))] {
            let events = show
                .apply(Action::SetProgram {
                    input: InputId(program),
                })
                .unwrap();
            show.observe(&events);
            for trigger in show.take_due_actions() {
                for action in trigger.actions {
                    show.apply(action).unwrap();
                }
            }
            assert_eq!(show.overlays()[2], overlay);
        }
    }
}
