use eframe::egui;
use mixora_core::{Action, Script, ScriptLanguage, Show};

const LANGUAGES: [(ScriptLanguage, &str); 3] = [
    (ScriptLanguage::Lua, "Lua"),
    (ScriptLanguage::JavaScript, "JavaScript"),
    (ScriptLanguage::TypeScript, "TypeScript"),
];

/// The Scripts window: writes, runs and stops the scripts of the show.
#[derive(Debug)]
pub struct Panel {
    pub open: bool,
    /// The script of the show that is being edited; none for a new one.
    editing: Option<String>,
    /// How it was saved when last looked at.
    saved: Script,
    draft: Script,
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            open: false,
            editing: None,
            saved: empty(),
            draft: empty(),
        }
    }
}

fn empty() -> Script {
    Script {
        name: String::new(),
        language: ScriptLanguage::Lua,
        code: String::new(),
    }
}

/// One click runs a script, or stops it while it runs.
pub fn menu(ui: &mut egui::Ui, show: &Show) -> Option<Action> {
    let mut action = None;
    for script in show.scripts() {
        let name = script.name.clone();
        if is_running(show, &name) {
            if ui.button(format!("■ Stop {name}")).clicked() {
                action = Some(Action::StopScript { name });
            }
        } else if ui.button(&name).clicked() {
            action = Some(Action::RunScript { name });
        }
    }
    action
}

fn is_running(show: &Show, name: &str) -> bool {
    show.script_run(name).is_some_and(|run| run.running)
}

impl Panel {
    pub fn window(&mut self, ctx: &egui::Context, show: &Show) -> Vec<Action> {
        let mut actions = Vec::new();
        let mut open = self.open;
        egui::Window::new("Scripts")
            .open(&mut open)
            .default_width(560.0)
            .show(ctx, |ui| self.ui(ui, show, &mut actions));
        self.open = open;
        actions
    }

    fn ui(&mut self, ui: &mut egui::Ui, show: &Show, actions: &mut Vec<Action>) {
        let changed = self.follow(show);
        ui.scope(|ui| self.list(ui, show, changed));
        ui.separator();
        ui.horizontal(|ui| {
            let name = egui::TextEdit::singleline(&mut self.draft.name).hint_text("Script name");
            ui.add(name);
            let language = &mut self.draft.language;
            let shown = LANGUAGES.iter().find(|(l, _)| l == language);
            egui::ComboBox::from_id_salt("language")
                .selected_text(shown.map_or("", |(_, name)| name))
                .show_ui(ui, |ui| {
                    for (value, name) in LANGUAGES {
                        ui.selectable_value(language, value, name);
                    }
                })
                .response
                .on_hover_text("Language");
        });
        egui::ScrollArea::vertical()
            .id_salt("code")
            .max_height(300.0)
            .show(ui, |ui| {
                ui.add(
                    egui::TextEdit::multiline(&mut self.draft.code)
                        .code_editor()
                        .hint_text("mixora.cut()")
                        .desired_rows(14)
                        .desired_width(f32::INFINITY),
                );
            });
        self.buttons(ui, show, changed, actions);
        if let Some(name) = &self.editing {
            ui.scope(|ui| result(ui, show, name));
        }
    }

    /// Takes over changes made elsewhere, unless there are own ones. True if there are.
    fn follow(&mut self, show: &Show) -> bool {
        let editing = self.editing.as_ref();
        let current = editing.and_then(|name| show.scripts().iter().find(|s| s.name == *name));
        let Some(current) = current else {
            return self.draft != empty();
        };
        if self.draft == self.saved {
            self.draft.clone_from(current);
        }
        self.saved.clone_from(current);
        self.draft != self.saved
    }

    fn list(&mut self, ui: &mut egui::Ui, show: &Show, changed: bool) {
        ui.horizontal_wrapped(|ui| {
            // Another one would replace what was not saved yet.
            if changed {
                ui.disable();
            }
            if ui.button("New script").clicked() {
                self.edit(None);
            }
            for script in show.scripts() {
                let picked = self.editing.as_ref() == Some(&script.name);
                if ui.selectable_label(picked, &script.name).clicked() {
                    self.edit(Some(script));
                }
            }
        });
    }

    fn edit(&mut self, script: Option<&Script>) {
        self.editing = script.map(|s| s.name.clone());
        self.saved = script.cloned().unwrap_or_else(empty);
        self.draft = self.saved.clone();
    }

    fn buttons(
        &mut self,
        ui: &mut egui::Ui,
        show: &Show,
        changed: bool,
        actions: &mut Vec<Action>,
    ) {
        let name = self.draft.name.trim().to_owned();
        let own = self.editing.as_ref() == Some(&name);
        let taken = !own && show.scripts().iter().any(|s| s.name == name);
        let usable = !name.is_empty() && !taken;
        let running = self.editing.as_ref().filter(|name| is_running(show, name));
        let running = running.cloned();
        ui.horizontal(|ui| {
            let save = ui.add_enabled(changed && usable, egui::Button::new("Save script"));
            let run = match running {
                Some(name) => {
                    if ui.button("Stop script").clicked() {
                        actions.push(Action::StopScript { name });
                    }
                    false
                }
                None => ui
                    .add_enabled(usable, egui::Button::new("Run script"))
                    .on_hover_text("Saves it first")
                    .clicked(),
            };
            if changed && (save.clicked() || run) {
                self.save(&name, actions);
            }
            if run {
                actions.push(Action::RunScript { name });
            }
            let undo = egui::Button::new("Undo changes");
            if ui.add_enabled(changed, undo).clicked() {
                self.draft = self.saved.clone();
            }
            let remove = egui::Button::new("Remove script");
            if ui.add_enabled(self.editing.is_some(), remove).clicked() {
                let name = self.editing.take();
                actions.extend(name.map(|name| Action::RemoveScript { name }));
                self.edit(None);
            }
            if taken {
                ui.label("Another script has this name.");
            }
        });
    }

    fn save(&mut self, name: &str, actions: &mut Vec<Action>) {
        name.clone_into(&mut self.draft.name);
        actions.push(Action::SetScript {
            script: self.draft.clone(),
        });
        let old = self.editing.replace(name.to_owned());
        let renamed = old.filter(|old| old != name);
        actions.extend(renamed.map(|name| Action::RemoveScript { name }));
    }
}

fn result(ui: &mut egui::Ui, show: &Show, name: &str) {
    let Some(run) = show.script_run(name) else {
        return;
    };
    ui.separator();
    match &run.error {
        Some(error) => ui.colored_label(ui.visuals().error_fg_color, error),
        None if run.running => ui.label("Running"),
        None => ui.label("Finished"),
    };
    egui::ScrollArea::vertical()
        .id_salt("log")
        .max_height(120.0)
        .stick_to_bottom(true)
        .show(ui, |ui| {
            for line in &run.log {
                ui.monospace(line);
            }
        });
}
