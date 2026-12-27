use eframe::egui;
use mixora_core::{Action, Comparison, Condition, InputId, Show, Subject, Trigger, Variable};

/// Sets the values that conditions look at.
#[derive(Debug, Default)]
pub struct Variables {
    name: String,
    value: String,
}

impl Variables {
    pub fn ui(&mut self, ui: &mut egui::Ui, show: &Show, actions: &mut Vec<Action>) {
        ui.strong("Variables");
        ui.scope(|ui| list(ui, show, actions));
        ui.horizontal(|ui| {
            let field = |text, hint| {
                egui::TextEdit::singleline(text)
                    .hint_text(hint)
                    .desired_width(120.0)
            };
            ui.add(field(&mut self.name, "Variable name"));
            ui.label("=");
            ui.add(field(&mut self.value, "Value"));
            let named = !self.name.trim().is_empty();
            if ui
                .add_enabled(named, egui::Button::new("Set"))
                .on_hover_text("A number, true, false or any text")
                .clicked()
            {
                actions.push(Action::SetVariable {
                    name: self.name.clone(),
                    value: parse(&self.value),
                });
            }
        });
    }
}

fn list(ui: &mut egui::Ui, show: &Show, actions: &mut Vec<Action>) {
    for (name, value) in show.variables() {
        ui.horizontal(|ui| {
            ui.label(format!("{name} = {value}"));
            if let Variable::Number(_) = value {
                for (sign, amount) in [("−", -1.0), ("+", 1.0)] {
                    if ui
                        .small_button(sign)
                        .on_hover_text(format!("{name} {sign} 1"))
                        .clicked()
                    {
                        actions.push(Action::AddToVariable {
                            name: name.clone(),
                            amount,
                        });
                    }
                }
            }
            if ui.small_button("Remove").clicked() {
                actions.push(Action::RemoveVariable { name: name.clone() });
            }
        });
    }
}

pub fn parse(text: &str) -> Variable {
    let text = text.trim();
    if let Ok(on) = text.parse() {
        return Variable::Bool(on);
    }
    match text.parse::<f64>() {
        Ok(n) if n.is_finite() => Variable::Number(n),
        _ => Variable::Text(text.to_owned()),
    }
}

/// Adds conditions to one trigger.
#[derive(Debug)]
pub struct Conditions {
    /// The trigger being changed.
    pub trigger: String,
    subject: Subject,
    is: Comparison,
    text: String,
    input: Option<InputId>,
    on: bool,
}

impl Conditions {
    pub fn new(trigger: String) -> Self {
        Self {
            trigger,
            subject: Subject::Program,
            is: Comparison::Equal,
            text: String::new(),
            input: None,
            on: true,
        }
    }

    /// Returns the trigger when it was changed.
    pub fn ui(&mut self, ui: &mut egui::Ui, show: &Show, trigger: &Trigger) -> Option<Trigger> {
        let mut changed = None;
        ui.indent("conditions", |ui| {
            for (index, condition) in trigger.only_if.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(describe(condition, show));
                    if ui
                        .small_button("Remove")
                        .on_hover_text("Remove condition")
                        .clicked()
                    {
                        let mut trigger = trigger.clone();
                        trigger.only_if.remove(index);
                        changed = Some(trigger);
                    }
                });
            }
            ui.horizontal(|ui| {
                self.fields(ui, show);
                let condition = self.condition();
                if ui
                    .add_enabled(condition.is_some(), egui::Button::new("Add condition"))
                    .on_disabled_hover_text("Type a number")
                    .clicked()
                {
                    let mut trigger = trigger.clone();
                    trigger.only_if.extend(condition);
                    changed = Some(trigger);
                }
            });
        });
        changed
    }

    fn fields(&mut self, ui: &mut egui::Ui, show: &Show) {
        egui::ComboBox::from_id_salt("subject")
            .selected_text(subject_name(&self.subject))
            .show_ui(ui, |ui| {
                let variables = show.variables().keys().cloned().map(Subject::Variable);
                let overlays = (1..=show.overlays().len()).map(Subject::Overlay);
                let fixed = [
                    Subject::Program,
                    Subject::Preview,
                    Subject::Recording,
                    Subject::Streaming,
                ];
                for subject in variables.chain(fixed).chain(overlays) {
                    let name = subject_name(&subject);
                    ui.selectable_value(&mut self.subject, subject, name);
                }
            })
            .response
            .on_hover_text("What to look at");
        let ordered = matches!(self.subject, Subject::Variable(_));
        if !ordered && self.is.needs_numbers() {
            self.is = Comparison::Equal;
        }
        egui::ComboBox::from_id_salt("comparison")
            .selected_text(comparison_name(self.is))
            .show_ui(ui, |ui| {
                for is in Comparison::ALL {
                    if ordered || !is.needs_numbers() {
                        ui.selectable_value(&mut self.is, is, comparison_name(is));
                    }
                }
            })
            .response
            .on_hover_text("How to compare");
        match self.subject {
            Subject::Variable(_) => {
                let field = egui::TextEdit::singleline(&mut self.text);
                ui.add(field.hint_text("Wanted value").desired_width(100.0));
            }
            Subject::Recording | Subject::Streaming => {
                ui.checkbox(&mut self.on, "on");
            }
            Subject::Program | Subject::Preview | Subject::Overlay(_) => {
                let name = |id| show.input(id).map_or("nothing", |i| i.name.as_str());
                egui::ComboBox::from_id_salt("wanted input")
                    .selected_text(self.input.map_or("nothing", name))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.input, None, "nothing");
                        for input in show.inputs() {
                            ui.selectable_value(&mut self.input, Some(input.id), &input.name);
                        }
                    })
                    .response
                    .on_hover_text("Wanted input");
            }
        }
    }

    /// None while the value does not suit the comparison.
    fn condition(&self) -> Option<Condition> {
        let value = match self.subject {
            Subject::Variable(_) => Some(parse(&self.text)),
            Subject::Recording | Subject::Streaming => Some(Variable::Bool(self.on)),
            Subject::Program | Subject::Preview | Subject::Overlay(_) => {
                self.input.map(|id| Variable::Number(id.0.into()))
            }
        };
        let suits = !self.is.needs_numbers() || matches!(value, Some(Variable::Number(_)));
        suits.then(|| Condition {
            subject: self.subject.clone(),
            is: self.is,
            value,
        })
    }
}

fn subject_name(subject: &Subject) -> String {
    match subject {
        Subject::Variable(name) => name.clone(),
        Subject::Program => "Program".into(),
        Subject::Preview => "Preview".into(),
        Subject::Overlay(channel) => format!("Overlay {channel}"),
        Subject::Recording => "Recording".into(),
        Subject::Streaming => "Streaming".into(),
    }
}

fn comparison_name(is: Comparison) -> &'static str {
    match is {
        Comparison::Equal => "is",
        Comparison::NotEqual => "is not",
        Comparison::Above => "is above",
        Comparison::AtLeast => "is at least",
        Comparison::Below => "is below",
        Comparison::AtMost => "is at most",
    }
}

fn describe(condition: &Condition, show: &Show) -> String {
    let input = |number: &Variable| {
        let is_it = |id: InputId| Variable::Number(id.0.into()) == *number;
        let found = show.inputs().iter().find(|i| is_it(i.id));
        found.map_or_else(|| format!("input {number}"), |i| i.name.clone())
    };
    let value = match (&condition.subject, &condition.value) {
        (_, None) => "nothing".into(),
        (Subject::Program | Subject::Preview | Subject::Overlay(_), Some(number)) => input(number),
        (Subject::Recording | Subject::Streaming, Some(Variable::Bool(on))) => {
            if *on { "on" } else { "off" }.into()
        }
        (_, Some(value)) => value.to_string(),
    };
    let subject = subject_name(&condition.subject);
    format!("{subject} {} {value}", comparison_name(condition.is))
}
