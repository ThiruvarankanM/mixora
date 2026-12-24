use eframe::egui;
use mixora_core::{Action, RundownItem, Show, TransitionKind};

/// The Rundown window: the order of the show.
#[derive(Debug, Default)]
pub struct Panel {
    open: bool,
    /// The rundown the draft was made from.
    seen: Vec<RundownItem>,
    draft: Vec<RundownItem>,
}

fn clock(seconds: u64) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// Reads "1:30" and "90" alike.
fn seconds(text: &str) -> Option<f64> {
    match text.split_once(':') {
        Some((minutes, seconds)) => {
            Some(minutes.trim().parse::<f64>().ok()? * 60.0 + seconds.trim().parse::<f64>().ok()?)
        }
        None => text.trim().parse().ok(),
    }
}

/// Such as "2 of 5 · Talk · 0:34 of 5:00".
fn now(show: &Show) -> Option<String> {
    let (rundown, elapsed) = (show.rundown(), show.rundown_elapsed()?.as_secs());
    let number = rundown.item()?;
    let item = &rundown.items()[number - 1];
    let place = format!("{number} of {} · {}", rundown.items().len(), item.name);
    let planned = u64::from(item.duration_ms / 1000);
    Some(match elapsed.checked_sub(planned) {
        _ if planned == 0 => format!("{place} · {}", clock(elapsed)),
        Some(over) if over > 0 => format!("{place} · {} over", clock(over)),
        _ => format!("{place} · {} of {}", clock(elapsed), clock(planned)),
    })
}

/// What an item can do when it starts. A macro does everything else.
fn tasks(show: &Show) -> Vec<(String, Vec<Action>)> {
    let mut tasks = vec![("Nothing".to_owned(), Vec::new())];
    for input in show.inputs() {
        let id = input.id;
        let cut = vec![Action::SetProgram { input: id }];
        tasks.push((format!("Cut to {}", input.name), cut));
        let fade = Action::Transition {
            kind: TransitionKind::Fade,
            duration_ms: 1000,
        };
        let fade = vec![Action::SetPreview { input: id }, fade];
        tasks.push((format!("Fade to {}", input.name), fade));
    }
    for scene in show.scenes() {
        let name = scene.name.clone();
        let label = format!("Scene {name}");
        tasks.push((label, vec![Action::RecallScene { name }]));
    }
    for trigger in show.triggers().iter().filter(|t| t.when.is_empty()) {
        let name = trigger.name.clone();
        let label = format!("Run {name}");
        tasks.push((label, vec![Action::RunTrigger { name }]));
    }
    let destinations = Vec::new();
    let live = vec![Action::StartStreaming { destinations }];
    tasks.push(("Go live".to_owned(), live));
    tasks.push(("Stop stream".to_owned(), vec![Action::StopStreaming]));
    tasks
}

fn is_ready(item: &RundownItem) -> bool {
    !item.name.trim().is_empty() && (!item.auto_next || item.duration_ms > 0)
}

fn steps(ui: &mut egui::Ui, show: &Show) -> Option<Action> {
    let Some(now) = now(show) else {
        let ready = !show.rundown().items().is_empty();
        let start = ui.add_enabled(ready, egui::Button::new("Start"));
        return start.clicked().then_some(Action::NextRundownItem);
    };
    ui.label(now);
    let last = show.rundown().item() == Some(show.rundown().items().len());
    if !last && ui.button("Next item").clicked() {
        return Some(Action::NextRundownItem);
    }
    let stop = ui.button("End rundown");
    stop.clicked().then_some(Action::StopRundown)
}

impl Panel {
    pub fn menu(&mut self, ui: &mut egui::Ui, show: &Show) -> Option<Action> {
        let rundown = show.rundown();
        let label = match rundown.item() {
            Some(item) => format!("Rundown {item}/{}", rundown.items().len()),
            None => "Rundown".to_owned(),
        };
        let menu = crate::app::form_menu(ui, &label, |ui| {
            let mut action = steps(ui, show);
            if !rundown.items().is_empty() {
                ui.separator();
            }
            for (number, item) in (1..).zip(rundown.items()) {
                let running = rundown.item() == Some(number);
                let label = format!("{number}  {}", item.name);
                if ui.selectable_label(running, label).clicked() {
                    action = Some(Action::StartRundownItem { item: number });
                }
            }
            ui.separator();
            if ui.button("Set up…").clicked() {
                self.open = true;
                ui.close();
            }
            action
        });
        menu.1.and_then(|menu| menu.inner)
    }

    pub fn window(&mut self, ctx: &egui::Context, show: &Show) -> Option<Action> {
        if show.rundown().items() != self.seen {
            self.seen = show.rundown().items().to_vec();
            self.draft.clone_from(&self.seen);
        }
        let mut action = None;
        let mut open = self.open;
        egui::Window::new("Rundown")
            .open(&mut open)
            .default_width(560.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| action = steps(ui, show));
                ui.separator();
                egui::ScrollArea::vertical()
                    .max_height(400.0)
                    .show(ui, |ui| self.items(ui, show));
                ui.horizontal(|ui| {
                    if ui.button("+ Item").clicked() {
                        self.draft.push(RundownItem {
                            name: format!("Item {}", self.draft.len() + 1),
                            duration_ms: 60_000,
                            auto_next: false,
                            actions: Vec::new(),
                        });
                    }
                    let ready = self.draft != self.seen && self.draft.iter().all(is_ready);
                    if ui
                        .add_enabled(ready, egui::Button::new("Apply"))
                        .on_disabled_hover_text(
                            "Each item needs a name, and a length to go on by itself",
                        )
                        .clicked()
                    {
                        let items = self.draft.clone();
                        action = Some(Action::SetRundown { items });
                    }
                    let total: u64 = self.draft.iter().map(|i| u64::from(i.duration_ms)).sum();
                    ui.label(format!("{} in all", clock(total / 1000)));
                });
            });
        self.open = open;
        action
    }

    fn items(&mut self, ui: &mut egui::Ui, show: &Show) {
        let tasks = tasks(show);
        let count = self.draft.len();
        let (mut removed, mut swapped) = (None, None);
        egui::Grid::new("rundown").striped(true).show(ui, |ui| {
            for heading in ["", "Name", "Length", "When it starts", "Then", ""] {
                ui.label(heading);
            }
            ui.end_row();
            for (index, item) in self.draft.iter_mut().enumerate() {
                let number = index + 1;
                ui.label(format!("{number}"));
                let name = egui::TextEdit::singleline(&mut item.name);
                ui.add(name.min_size(egui::vec2(150.0, 0.0)))
                    .on_hover_text(format!("Name of item {number}"));
                let mut length = item.duration_ms / 1000;
                let drag = egui::DragValue::new(&mut length)
                    .range(0..=86_400)
                    .custom_formatter(|n, _| format!("{}:{:02}", (n / 60.0).floor(), n % 60.0))
                    .custom_parser(seconds);
                if ui
                    .add(drag)
                    .on_hover_text("Minutes and seconds; 0:00 for open end")
                    .changed()
                {
                    item.duration_ms = length * 1000;
                }
                let picked = tasks.iter().find(|(_, actions)| *actions == item.actions);
                let picked = picked.map_or("Its own actions", |(label, _)| label);
                crate::app::drop_down(ui, ("task", index), picked, |ui| {
                    for (label, actions) in &tasks {
                        ui.selectable_value(&mut item.actions, actions.clone(), label);
                    }
                })
                .on_hover_text(format!("What item {number} does"));
                ui.checkbox(&mut item.auto_next, "Go on by itself");
                ui.horizontal(|ui| {
                    if ui.add_enabled(index > 0, egui::Button::new("Up")).clicked() {
                        swapped = Some((index, index - 1));
                    }
                    let down = egui::Button::new("Down");
                    if ui.add_enabled(number < count, down).clicked() {
                        swapped = Some((index, number));
                    }
                    if ui.button("Remove").clicked() {
                        removed = Some(index);
                    }
                });
                ui.end_row();
            }
        });
        if let Some((from, to)) = swapped {
            self.draft.swap(from, to);
        }
        if let Some(index) = removed {
            self.draft.remove(index);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths_are_typed_as_minutes_or_seconds() {
        assert_eq!(seconds("1:30"), Some(90.0));
        assert_eq!(seconds(" 90 "), Some(90.0));
        assert_eq!(seconds("soon"), None);
        assert_eq!(clock(3605), "60:05");
    }
}
