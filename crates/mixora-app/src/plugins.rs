use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};

use eframe::egui;
use mixora_core::{Action, CustomTransition, InputId, Script, Show};
use mixora_plugin::{Control, Plugin, PluginError, Service};

use crate::app::{drop_down, pick};

/// The Plugins window, and the panels that plugins bring along.
#[derive(Debug)]
pub struct Plugins {
    folder: PathBuf,
    open: bool,
    found: Vec<Plugin>,
    broken: Vec<(String, PluginError)>,
    /// Where to install a plugin from.
    address: String,
    /// The plugin whose removal needs a second click.
    removing: Option<String>,
    /// Tells how a change went when it is done.
    work: Option<Receiver<Result<String, String>>>,
    told: Option<Result<String, String>>,
    /// The input that gets an effect.
    input: Option<InputId>,
    /// Typed stream keys by plugin and service; never saved.
    keys: BTreeMap<(String, String), String>,
    /// The open panels by plugin and name.
    panels: BTreeMap<(String, String), Panel>,
}

#[derive(Debug)]
enum Change {
    Install(String),
    Update(String),
    Remove(String),
}

impl Change {
    fn run(self, folder: &Path) -> Result<String, PluginError> {
        Ok(match self {
            Self::Install(from) => {
                let new = mixora_plugin::install(folder, &from)?;
                format!("Installed {} {}", new.name, new.version)
            }
            Self::Update(id) => match mixora_plugin::update(folder, &id)? {
                Some(new) => format!("Updated {} to {}", new.name, new.version),
                None => "This is the newest version".into(),
            },
            Self::Remove(name) => {
                mixora_plugin::remove(folder, &name)?;
                format!("Removed {name}")
            }
        })
    }
}

#[derive(Debug, Default)]
struct Panel {
    input: Option<InputId>,
    /// Where each slider and switch is.
    values: Vec<f64>,
}

/// What was clicked in one frame.
#[derive(Debug, Default)]
pub struct Clicked {
    pub actions: Vec<Action>,
    pub destination: Option<String>,
    pub error: Option<String>,
}

impl Plugins {
    pub fn new(folder: PathBuf) -> Self {
        Self {
            folder,
            open: false,
            found: Vec::new(),
            broken: Vec::new(),
            address: String::new(),
            removing: None,
            work: None,
            told: None,
            input: None,
            keys: BTreeMap::new(),
            panels: BTreeMap::new(),
        }
    }

    pub fn button(&mut self, ui: &mut egui::Ui) {
        if ui.button("Plugins").clicked() {
            self.open = !self.open;
            if self.open {
                self.read();
            }
        }
    }

    fn read(&mut self) {
        (self.found, self.broken) = mixora_plugin::read_all(&self.folder);
    }

    /// Downloads can take a while, so changes are made in the background.
    fn start(&mut self, ctx: &egui::Context, change: Change) {
        let (done, work) = mpsc::channel();
        let (folder, ctx) = (self.folder.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = done.send(change.run(&folder).map_err(|e| e.to_string()));
            ctx.request_repaint();
        });
        (self.work, self.told, self.removing) = (Some(work), None, None);
    }

    fn finish(&mut self) {
        let Some(result) = self.work.as_ref().map(Receiver::try_recv) else {
            return;
        };
        self.told = match result {
            Ok(told) => Some(told),
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Some(Err("It did not work".into())),
        };
        self.work = None;
        if matches!(self.told, Some(Ok(_))) {
            self.address.clear();
        }
        self.read();
    }

    pub fn windows(&mut self, ctx: &egui::Context, show: &Show) -> Clicked {
        self.finish();
        let mut clicked = Clicked::default();
        let mut open = self.open;
        egui::Window::new("Plugins")
            .open(&mut open)
            .default_width(460.0)
            .show(ctx, |ui| self.list(ui, show, &mut clicked));
        self.open = open;
        self.show_panels(ctx, show, &mut clicked);
        clicked
    }

    fn list(&mut self, ui: &mut egui::Ui, show: &Show, clicked: &mut Clicked) {
        ui.horizontal_wrapped(|ui| {
            if ui.button("Read again").clicked() {
                self.read();
            }
            ui.label(format!("Folder: {}", self.folder.display()));
        });
        let mut change = self.install(ui);
        if self.found.is_empty() && self.broken.is_empty() {
            ui.label("There are no plugins in it.");
        }
        egui::ScrollArea::vertical().show(ui, |ui| {
            for plugin in &self.found {
                ui.push_id(&plugin.about.id, |ui| {
                    ui.separator();
                    about(ui, plugin);
                    ui.add_enabled_ui(self.work.is_none(), |ui| {
                        ui.horizontal(|ui| {
                            let id = &plugin.about.id;
                            if remove(ui, id, &mut self.removing) {
                                change = Some(Change::Remove(id.clone()));
                            }
                            if plugin.about.update.is_some() && ui.button("Update").clicked() {
                                change = Some(Change::Update(id.clone()));
                            }
                        });
                    });
                    parts(ui, show, plugin, clicked);
                    effects(ui, show, plugin, &mut self.input, clicked);
                    for service in &plugin.outputs {
                        let key = (plugin.about.id.clone(), service.name.clone());
                        output(ui, service, self.keys.entry(key).or_default(), clicked);
                    }
                    panel_buttons(ui, plugin, &mut self.panels);
                });
            }
            for (folder, error) in &self.broken {
                ui.push_id(folder, |ui| {
                    ui.separator();
                    ui.strong(folder);
                    ui.colored_label(ui.visuals().error_fg_color, error.to_string());
                    ui.add_enabled_ui(self.work.is_none(), |ui| {
                        if remove(ui, folder, &mut self.removing) {
                            change = Some(Change::Remove(folder.clone()));
                        }
                    });
                });
            }
        });
        if let Some(change) = change {
            self.start(ui.ctx(), change);
        }
    }

    fn install(&mut self, ui: &mut egui::Ui) -> Option<Change> {
        let mut from = None;
        ui.add_enabled_ui(self.work.is_none(), |ui| {
            ui.horizontal(|ui| {
                if ui.button("Install from file…").clicked() {
                    let file = pick("Plugin", &["zip"]);
                    from = file.map(|(_, path)| path.to_string_lossy().into_owned());
                }
                let field = egui::TextEdit::singleline(&mut self.address);
                ui.add(field.hint_text("https:// address of a zip file"));
                let ready = !self.address.trim().is_empty();
                let button = ui.add_enabled(ready, egui::Button::new("Install"));
                if button.clicked() {
                    from = Some(self.address.clone());
                }
            });
        });
        match (&self.work, &self.told) {
            (Some(_), _) => ui.label("Working…"),
            (None, Some(Ok(news))) => ui.label(news),
            (None, Some(Err(error))) => ui.colored_label(ui.visuals().error_fg_color, error),
            (None, None) => ui.label("Only install plugins from people you trust."),
        };
        from.map(Change::Install)
    }

    fn show_panels(&mut self, ctx: &egui::Context, show: &Show, clicked: &mut Clicked) {
        self.panels.retain(|(id, name), state| {
            let plugin = self.found.iter().find(|p| p.about.id == *id);
            let panel = plugin.and_then(|p| p.panels.iter().find(|p| p.name == *name));
            let Some(panel) = panel else {
                return false;
            };
            let mut open = true;
            egui::Window::new(name)
                .id(egui::Id::unique(("plugin", id, name)))
                .open(&mut open)
                .resizable(false)
                .show(ctx, |ui| {
                    if let Err(error) = state.ui(ui, show, panel, &mut clicked.actions) {
                        clicked.error = Some(error);
                    }
                });
            open
        });
    }
}

fn about(ui: &mut egui::Ui, plugin: &Plugin) {
    let about = &plugin.about;
    ui.horizontal_wrapped(|ui| {
        ui.strong(&about.name);
        ui.label(&about.version);
        if !about.author.is_empty() {
            ui.label(format!("by {}", about.author));
        }
    });
    if !about.description.is_empty() {
        ui.label(&about.description);
    }
}

/// Whether to remove a plugin, which takes two clicks.
fn remove(ui: &mut egui::Ui, name: &str, removing: &mut Option<String>) -> bool {
    let sure = removing.as_deref() == Some(name);
    let label = if sure {
        "Click again to remove"
    } else {
        "Remove"
    };
    let clicked = ui.button(label).clicked();
    if clicked && !sure {
        *removing = Some(name.to_owned());
    }
    clicked && sure
}

/// Everything that one click adds to the show.
fn parts(ui: &mut egui::Ui, show: &Show, plugin: &Plugin, clicked: &mut Clicked) {
    if !plugin.inputs.is_empty() {
        ui.horizontal_wrapped(|ui| {
            ui.label("Add input");
            for input in &plugin.inputs {
                if ui.button(&input.name).clicked() {
                    clicked.actions.push(input.clone().action());
                }
            }
        });
    }
    if !plugin.transitions.is_empty() {
        ui.horizontal_wrapped(|ui| {
            ui.label("Add transition");
            for new in &plugin.transitions {
                clicked.actions.extend(transition(ui, show, new));
            }
        });
    }
    if !plugin.scripts.is_empty() {
        ui.horizontal_wrapped(|ui| {
            ui.label("Add script");
            for new in &plugin.scripts {
                clicked.actions.extend(script(ui, show, new));
            }
        });
    }
}

fn transition(ui: &mut egui::Ui, show: &Show, new: &CustomTransition) -> Option<Action> {
    let slots = show.custom_transitions();
    let there = slots.iter().any(|slot| slot.as_ref() == Some(new));
    let empty = slots.iter().position(Option::is_none);
    let button = ui
        .add_enabled(!there && empty.is_some(), egui::Button::new(&new.name))
        .on_disabled_hover_text(if there {
            "The show has it already"
        } else {
            "Empty a slot under Custom transitions first"
        });
    let slot = empty.filter(|_| button.clicked())? + 1;
    let transition = Some(new.clone());
    Some(Action::SetCustomTransition { slot, transition })
}

fn script(ui: &mut egui::Ui, show: &Show, new: &Script) -> Option<Action> {
    let taken = show.scripts().iter().any(|script| script.name == new.name);
    let button = ui
        .add_enabled(!taken, egui::Button::new(&new.name))
        .on_disabled_hover_text("The show has a script with this name");
    let script = new.clone();
    button.clicked().then_some(Action::SetScript { script })
}

fn effects(
    ui: &mut egui::Ui,
    show: &Show,
    plugin: &Plugin,
    input: &mut Option<InputId>,
    clicked: &mut Clicked,
) {
    if plugin.effects.is_empty() {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        ui.label("Put on");
        let input = pick_input(ui, show, "Input for the effect", input);
        for effect in &plugin.effects {
            let button = ui.add_enabled(input.is_some(), egui::Button::new(&effect.name));
            if let Some(input) = input
                && button.clicked()
            {
                let effect = Some(effect.clone());
                clicked.actions.push(Action::SetEffect { input, effect });
            }
        }
    });
}

fn output(ui: &mut egui::Ui, service: &Service, key: &mut String, clicked: &mut Clicked) {
    ui.horizontal(|ui| {
        ui.label(format!("Stream to {}", service.name));
        let field = egui::TextEdit::singleline(key)
            .hint_text("Stream key")
            .password(true);
        ui.add(field.desired_width(160.0));
        let add = egui::Button::new("Add to Stream");
        if ui.add_enabled(!key.trim().is_empty(), add).clicked() {
            clicked.destination = Some(service.destination(key));
            key.clear();
        }
    });
}

fn panel_buttons(
    ui: &mut egui::Ui,
    plugin: &Plugin,
    panels: &mut BTreeMap<(String, String), Panel>,
) {
    if plugin.panels.is_empty() {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        ui.label("Open panel");
        for panel in &plugin.panels {
            let key = (plugin.about.id.clone(), panel.name.clone());
            let open = panels.contains_key(&key);
            if ui.selectable_label(open, &panel.name).clicked() && panels.remove(&key).is_none() {
                panels.insert(key, Panel::default());
            }
        }
    });
}

/// Lets the operator pick an input; gives the picked one while the show has it.
fn pick_input(
    ui: &mut egui::Ui,
    show: &Show,
    label: &str,
    picked: &mut Option<InputId>,
) -> Option<InputId> {
    let current = picked.and_then(|id| show.input(id));
    let name = current.map_or("Pick an input", |input| input.name.as_str());
    drop_down(ui, label, name, |ui| {
        for input in show.inputs() {
            ui.selectable_value(picked, Some(input.id), &input.name);
        }
    })
    .on_hover_text(label);
    current.map(|input| input.id)
}

impl Panel {
    fn ui(
        &mut self,
        ui: &mut egui::Ui,
        show: &Show,
        panel: &mixora_plugin::Panel,
        actions: &mut Vec<Action>,
    ) -> Result<(), String> {
        let mut input = None;
        if panel.needs_input() {
            input = pick_input(ui, show, "Input for the panel", &mut self.input);
            if input.is_none() {
                ui.disable();
            }
        }
        self.values.resize(panel.controls.len(), 0.0);
        for (control, value) in panel.controls.iter().zip(&mut self.values) {
            actions.extend(draw(ui, control, value, input)?);
        }
        Ok(())
    }
}

fn draw(
    ui: &mut egui::Ui,
    control: &Control,
    value: &mut f64,
    input: Option<InputId>,
) -> Result<Vec<Action>, String> {
    match control {
        Control::Button { label, .. } => {
            if ui.button(label).clicked() {
                return control.press(input);
            }
        }
        Control::Switch { label, .. } => {
            let mut on = *value > 0.5;
            if ui.checkbox(&mut on, label).changed() {
                *value = f64::from(u8::from(on));
                return control.turn(on, input);
            }
        }
        Control::Slider {
            label,
            min,
            max,
            whole,
            ..
        } => {
            let mut slider = egui::Slider::new(value, *min..=*max).text(label);
            if *whole {
                slider = slider.integer();
            }
            if ui.add(slider).changed() {
                return control.slide(*value, input);
            }
        }
    }
    Ok(Vec::new())
}
