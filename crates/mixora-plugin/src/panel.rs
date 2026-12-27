use mixora_core::{Action, InputId, Script};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Stands for the number of the input that was picked for the panel.
const INPUT: &str = "{input}";
/// Stands for where the slider is.
const VALUE: &str = "{value}";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Panel {
    pub name: String,
    pub controls: Vec<Control>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Control {
    Button {
        label: String,
        actions: Vec<Value>,
    },
    Switch {
        label: String,
        on: Vec<Value>,
        off: Vec<Value>,
    },
    Slider {
        label: String,
        min: f64,
        max: f64,
        /// Only whole numbers.
        #[serde(default)]
        whole: bool,
        actions: Vec<Value>,
    },
}

impl Panel {
    /// Whether an input has to be picked before the panel can be used.
    pub fn needs_input(&self) -> bool {
        let mut actions = self.controls.iter().flat_map(Control::templates);
        actions.any(|action| holds(action, INPUT))
    }

    pub(crate) fn check(&self) -> Result<(), String> {
        if self.name.trim().is_empty() {
            return Err("it has no name".into());
        }
        self.controls
            .iter()
            .try_for_each(|c| c.check().map_err(|e| format!("{}: {e}", c.label())))
    }
}

impl Control {
    pub fn label(&self) -> &str {
        match self {
            Self::Button { label, .. }
            | Self::Switch { label, .. }
            | Self::Slider { label, .. } => label,
        }
    }

    fn templates(&self) -> impl Iterator<Item = &Value> {
        let (first, second): (&[Value], &[Value]) = match self {
            Self::Button { actions, .. } | Self::Slider { actions, .. } => (actions, &[]),
            Self::Switch { on, off, .. } => (on, off),
        };
        first.iter().chain(second)
    }

    fn check(&self) -> Result<(), String> {
        if self.label().trim().is_empty() {
            return Err("it has no label".into());
        }
        let mut values = vec![None];
        if let Self::Slider { min, max, .. } = self {
            if min >= max {
                return Err("min has to be less than max".into());
            }
            values = [*min, min.midpoint(*max), *max].map(Some).to_vec();
        }
        for value in values {
            for action in self.templates() {
                let mut action = self.fill(action, Some(InputId(1)), value)?;
                let mut files = false;
                action.each_file(&mut |path| files |= !path.as_os_str().is_empty());
                if files {
                    return Err("actions in a panel cannot name files".into());
                }
                Script::may_do(&action).map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }

    fn fill(
        &self,
        action: &Value,
        input: Option<InputId>,
        value: Option<f64>,
    ) -> Result<Action, String> {
        let mut action = action.clone();
        let whole = matches!(self, Self::Slider { whole: true, .. });
        put(
            &mut action,
            INPUT,
            &input.map_or(Value::Null, |id| id.0.into()),
        );
        if let Some(value) = value {
            #[expect(clippy::cast_possible_truncation, reason = "sliders are far smaller")]
            let value = if whole {
                Value::from(value.round() as i64)
            } else {
                value.into()
            };
            put(&mut action, VALUE, &value);
        }
        serde_json::from_value(action).map_err(|e| e.to_string())
    }

    /// What a button does.
    pub fn press(&self, input: Option<InputId>) -> Result<Vec<Action>, String> {
        match self {
            Self::Button { actions, .. } => self.all(actions, input, None),
            _ => Ok(Vec::new()),
        }
    }

    /// What a switch does when it is turned on or off.
    pub fn turn(&self, on: bool, input: Option<InputId>) -> Result<Vec<Action>, String> {
        match self {
            Self::Switch { on: actions, .. } if on => self.all(actions, input, None),
            Self::Switch { off, .. } => self.all(off, input, None),
            _ => Ok(Vec::new()),
        }
    }

    /// What a slider does when it is moved.
    pub fn slide(&self, value: f64, input: Option<InputId>) -> Result<Vec<Action>, String> {
        match self {
            Self::Slider {
                min, max, actions, ..
            } => self.all(actions, input, Some(value.clamp(*min, *max))),
            _ => Ok(Vec::new()),
        }
    }

    fn all(
        &self,
        actions: &[Value],
        input: Option<InputId>,
        value: Option<f64>,
    ) -> Result<Vec<Action>, String> {
        let actions = actions.iter().map(|a| self.fill(a, input, value));
        actions.collect()
    }
}

fn holds(value: &Value, name: &str) -> bool {
    match value {
        Value::String(text) => text == name,
        Value::Array(list) => list.iter().any(|v| holds(v, name)),
        Value::Object(fields) => fields.values().any(|v| holds(v, name)),
        _ => false,
    }
}

fn put(value: &mut Value, name: &str, with: &Value) {
    match value {
        Value::String(text) if text == name => value.clone_from(with),
        Value::Array(list) => list.iter_mut().for_each(|v| put(v, name, with)),
        Value::Object(fields) => fields.values_mut().for_each(|v| put(v, name, with)),
        _ => {}
    }
}
