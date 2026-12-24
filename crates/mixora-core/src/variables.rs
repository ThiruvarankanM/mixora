use std::fmt;

use serde::{Deserialize, Serialize};

use crate::overlay::overlay_index;
use crate::show::valid_name;
use crate::{ActionError, Event, InputId, Show};

/// A value that automation keeps under a name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Variable {
    Bool(bool),
    Number(f64),
    Text(String),
}

impl fmt::Display for Variable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bool(on) => on.fmt(f),
            Self::Number(n) => n.fmt(f),
            Self::Text(text) => text.fmt(f),
        }
    }
}

/// Something that must be so for a trigger to run its actions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Condition {
    #[serde(rename = "if")]
    pub subject: Subject,
    #[serde(default)]
    pub is: Comparison,
    /// None for nothing, such as an empty overlay channel.
    #[serde(default = "yes")]
    pub value: Option<Variable>,
}

#[allow(clippy::unnecessary_wraps)]
fn yes() -> Option<Variable> {
    Some(Variable::Bool(true))
}

/// What a condition looks at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Subject {
    Variable(String),
    /// The input on air.
    Program,
    Preview,
    /// The input on an overlay channel, counted from one.
    Overlay(usize),
    /// True while recording.
    Recording,
    Streaming,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Comparison {
    #[default]
    Equal,
    NotEqual,
    Above,
    AtLeast,
    Below,
    AtMost,
}

impl Comparison {
    pub const ALL: [Self; 6] = [
        Self::Equal,
        Self::NotEqual,
        Self::Above,
        Self::AtLeast,
        Self::Below,
        Self::AtMost,
    ];

    /// Whether it puts numbers in order.
    pub fn needs_numbers(self) -> bool {
        !matches!(self, Self::Equal | Self::NotEqual)
    }

    fn holds(self, found: Option<&Variable>, wanted: Option<&Variable>) -> bool {
        match (self, found, wanted) {
            (Self::Equal, ..) => found == wanted,
            (Self::NotEqual, ..) => found != wanted,
            (_, Some(Variable::Number(found)), Some(Variable::Number(wanted))) => match self {
                Self::Above => found > wanted,
                Self::AtLeast => found >= wanted,
                Self::Below => found < wanted,
                _ => found <= wanted,
            },
            _ => false,
        }
    }
}

impl Condition {
    pub(crate) fn validate(&self) -> Result<(), ActionError> {
        match &self.subject {
            Subject::Variable(name) if name.trim().is_empty() => {
                return Err(ActionError::EmptyName);
            }
            Subject::Overlay(channel) => {
                overlay_index(*channel)?;
            }
            _ => {}
        }
        if self.is.needs_numbers() && !matches!(self.value, Some(Variable::Number(_))) {
            return Err(ActionError::InvalidCondition);
        }
        Ok(())
    }
}

impl Show {
    /// The variables and their values, by name.
    pub fn variables(&self) -> &std::collections::BTreeMap<String, Variable> {
        &self.variables
    }

    pub(crate) fn holds(&self, condition: &Condition) -> bool {
        let input = |id: Option<InputId>| id.map(|id| Variable::Number(f64::from(id.0)));
        let found = match &condition.subject {
            Subject::Variable(name) => self.variables.get(name.trim()).cloned(),
            Subject::Program => input(self.program),
            Subject::Preview => input(self.preview),
            Subject::Overlay(channel) => input(self.overlays.get(channel - 1).copied().flatten()),
            Subject::Recording => Some(Variable::Bool(self.outputs.recording.is_some())),
            Subject::Streaming => Some(Variable::Bool(!self.outputs.streaming.is_empty())),
        };
        condition.is.holds(found.as_ref(), condition.value.as_ref())
    }

    pub(crate) fn set_variable(
        &mut self,
        name: String,
        value: Variable,
    ) -> Result<Vec<Event>, ActionError> {
        if matches!(value, Variable::Number(n) if !n.is_finite()) {
            return Err(ActionError::NotANumber(name));
        }
        let name = valid_name(name)?;
        let from = self.variables.insert(name.clone(), value.clone());
        Ok(changed(name, from, Some(value)))
    }

    pub(crate) fn add_to_variable(
        &mut self,
        name: String,
        amount: f64,
    ) -> Result<Vec<Event>, ActionError> {
        let name = valid_name(name)?;
        match self.variables.get(&name) {
            Some(Variable::Number(n)) => {
                let sum = Variable::Number(n + amount);
                self.set_variable(name, sum)
            }
            Some(_) => Err(ActionError::NotANumber(name)),
            None => Err(ActionError::UnknownVariable(name)),
        }
    }

    pub(crate) fn remove_variable(&mut self, name: String) -> Result<Vec<Event>, ActionError> {
        match self.variables.remove(&name) {
            Some(value) => Ok(changed(name, Some(value), None)),
            None => Err(ActionError::UnknownVariable(name)),
        }
    }
}

fn changed(name: String, from: Option<Variable>, to: Option<Variable>) -> Vec<Event> {
    if from == to {
        return Vec::new();
    }
    vec![Event::VariableChanged { name, from, to }]
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::{Action, InputSource, Rgba, VideoFormat};

    fn act(show: &mut Show, action: serde_json::Value) -> Result<Vec<Event>, ActionError> {
        let events = show.apply(serde_json::from_value(action).unwrap())?;
        show.observe(&events);
        Ok(events)
    }

    fn show() -> Show {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        for name in ["One", "Two"] {
            show.apply(Action::AddInput {
                name: name.into(),
                source: InputSource::Color { color: Rgba::BLACK },
            })
            .unwrap();
        }
        show
    }

    fn set(name: &str, value: impl Serialize) -> serde_json::Value {
        json!({ "action": "set_variable", "name": name, "value": value })
    }

    /// Runs what is due, the way the engine does, and returns what ran and what was skipped.
    fn step(show: &mut Show) -> (Vec<String>, Vec<String>) {
        let (mut ran, mut skipped) = (Vec::new(), Vec::new());
        for due in show.take_due_actions() {
            if due.skipped {
                skipped.push(due.trigger);
                continue;
            }
            ran.push(due.trigger);
            for action in due.actions {
                let events = show.apply(action).unwrap();
                show.observe(&events);
            }
        }
        (ran, skipped)
    }

    #[test]
    fn variables_are_set_counted_removed_and_saved() {
        let mut show = show();
        let events = act(&mut show, set(" Score ", 2)).unwrap();
        assert_eq!(
            events,
            [Event::VariableChanged {
                name: "Score".into(),
                from: None,
                to: Some(Variable::Number(2.0)),
            }]
        );
        assert_eq!(act(&mut show, set("Score", 2.0)), Ok(vec![]), "no change");
        act(&mut show, set("Guest", "Ada")).unwrap();
        act(&mut show, set("Live", false)).unwrap();
        let add =
            |name, amount| json!({ "action": "add_to_variable", "name": name, "amount": amount });
        act(&mut show, add("Score", -0.5)).unwrap();
        assert_eq!(show.variables()["Score"], Variable::Number(1.5));

        let mut show = Show::from_show_file(&show.to_show_file()).unwrap();
        let shown: Vec<_> = show
            .variables()
            .iter()
            .map(|(n, v)| format!("{n}={v}"))
            .collect();
        assert_eq!(shown, ["Guest=Ada", "Live=false", "Score=1.5"]);

        let before = show.clone();
        for (wrong, error) in [
            (set(" ", 1), ActionError::EmptyName),
            (add("Guest", 1.0), ActionError::NotANumber("Guest".into())),
            (
                add("Goals", 1.0),
                ActionError::UnknownVariable("Goals".into()),
            ),
            (
                json!({ "action": "remove_variable", "name": "Goals" }),
                ActionError::UnknownVariable("Goals".into()),
            ),
        ] {
            assert_eq!(act(&mut show, wrong), Err(error));
        }
        let huge = Action::SetVariable {
            name: "Huge".into(),
            value: Variable::Number(f64::MAX),
        };
        assert_eq!(show, before);
        show.apply(huge).unwrap();
        assert!(act(&mut show, add("Huge", f64::MAX)).is_err());

        let events = act(
            &mut show,
            json!({ "action": "remove_variable", "name": "Live" }),
        );
        assert!(matches!(
            &events.unwrap()[..],
            [Event::VariableChanged { to: None, .. }]
        ));
        assert!(!show.variables().contains_key("Live"));
    }

    #[test]
    fn conditions_compare_the_show_as_it_is() {
        let mut show = show();
        act(&mut show, set("Score", 3)).unwrap();
        act(&mut show, set("Guest", "Ada")).unwrap();
        act(&mut show, json!({ "action": "set_program", "input": 1 })).unwrap();
        act(
            &mut show,
            json!({ "action": "set_overlay", "channel": 2, "input": 2 }),
        )
        .unwrap();
        act(
            &mut show,
            json!({ "action": "start_recording", "path": "a.mp4" }),
        )
        .unwrap();
        let score = json!({ "variable": "Score" });
        let guest = json!({ "variable": "Guest" });
        let nobody = json!({ "variable": "Nobody" });
        for (condition, holds) in [
            (json!({ "if": score, "value": 3 }), true),
            (json!({ "if": score, "is": "not_equal", "value": 3 }), false),
            (json!({ "if": score, "is": "above", "value": 3 }), false),
            (json!({ "if": score, "is": "above", "value": 2.5 }), true),
            (json!({ "if": score, "is": "at_least", "value": 3 }), true),
            (json!({ "if": score, "is": "below", "value": 3 }), false),
            (json!({ "if": score, "is": "below", "value": 4 }), true),
            (json!({ "if": score, "is": "at_most", "value": 3 }), true),
            (json!({ "if": guest, "value": "Ada" }), true),
            (json!({ "if": guest, "value": "Bo" }), false),
            (json!({ "if": guest, "is": "at_most", "value": 9 }), false),
            (json!({ "if": nobody, "is": "below", "value": 9 }), false),
            (json!({ "if": nobody, "value": null }), true),
            (json!({ "if": nobody, "is": "not_equal", "value": 1 }), true),
            (json!({ "if": "program", "value": 1 }), true),
            (json!({ "if": "program", "value": 2 }), false),
            (
                json!({ "if": "preview", "is": "not_equal", "value": 9 }),
                true,
            ),
            (json!({ "if": { "overlay": 2 }, "value": 2 }), true),
            (json!({ "if": { "overlay": 1 }, "value": null }), true),
            (json!({ "if": { "overlay": 900 }, "value": null }), true),
            (json!({ "if": "recording" }), true),
            (json!({ "if": "streaming" }), false),
            (json!({ "if": "streaming", "value": false }), true),
        ] {
            let parsed: Condition = serde_json::from_value(condition.clone()).unwrap();
            assert_eq!(parsed.validate(), Ok(()), "{condition}");
            assert_eq!(show.holds(&parsed), holds, "{condition}");
        }
        for wrong in [
            json!({ "if": { "overlay": 0 }, "value": 1 }),
            json!({ "if": { "variable": " " } }),
            json!({ "if": score, "is": "above", "value": "3" }),
        ] {
            let parsed: Condition = serde_json::from_value(wrong.clone()).unwrap();
            assert!(parsed.validate().is_err(), "{wrong}");
        }
        assert!(serde_json::from_value::<Condition>(json!({ "if": score, "value": [] })).is_err());
    }

    fn goal(only_if: &serde_json::Value) -> serde_json::Value {
        json!({ "action": "set_trigger", "trigger": {
            "name": "Celebrate",
            "when": { "event": "variable_changed", "name": "Score" },
            "delay_ms": 100,
            "only_if": only_if,
            "actions": [{ "action": "set_overlay", "channel": 1, "input": 2 }],
        } })
    }

    #[test]
    fn a_trigger_runs_only_if_every_condition_holds_after_its_wait() {
        let mut show = show();
        let conditions = json!([
            { "if": { "variable": "Score" }, "is": "at_least", "value": 3 },
            { "if": "program", "value": 1 },
        ]);
        act(&mut show, goal(&conditions)).unwrap();
        let mut show = Show::from_show_file(&show.to_show_file()).unwrap();
        let wait = |show: &mut Show| {
            (0..10)
                .map(|_| {
                    show.advance_frame();
                    step(show)
                })
                .find(|(ran, skipped)| !ran.is_empty() || !skipped.is_empty())
                .unwrap()
        };
        let celebrate = vec!["Celebrate".to_owned()];
        act(&mut show, set("Score", 3)).unwrap();
        assert_eq!(wait(&mut show), (vec![], celebrate.clone()));
        assert_eq!(show.overlays()[0], None);
        assert_eq!(step(&mut show), (vec![], vec![]), "skipped once");

        // The camera goes on air while the trigger waits.
        act(&mut show, set("Score", 4)).unwrap();
        act(&mut show, json!({ "action": "set_program", "input": 1 })).unwrap();
        assert_eq!(wait(&mut show), (celebrate, vec![]));
        assert_eq!(show.overlays()[0], Some(InputId(2)));

        let wrong = json!([{ "if": { "overlay": 0 } }]);
        assert!(act(&mut show, goal(&wrong)).is_err());
        let file = show
            .to_show_file()
            .replace("at_least\"", "at_least\", \"extra\": 1");
        assert!(Show::from_show_file(&file).is_err());
    }

    #[test]
    fn two_triggers_take_turns_and_a_count_ends() {
        let mut show = show();
        act(&mut show, set("Lit", false)).unwrap();
        for (name, now, next) in [("On", false, true), ("Off", true, false)] {
            let trigger = json!({ "action": "set_trigger", "trigger": {
                "name": name,
                "when": { "event": "program_changed" },
                "only_if": [{ "if": { "variable": "Lit" }, "value": now }],
                "actions": [set("Lit", next)],
            } });
            act(&mut show, trigger).unwrap();
        }
        for (program, ran) in [(1, "On"), (2, "Off"), (1, "On")] {
            act(
                &mut show,
                json!({ "action": "set_program", "input": program }),
            )
            .unwrap();
            assert_eq!(step(&mut show).0, [ran]);
            assert_eq!(step(&mut show), (vec![], vec![]));
        }

        act(&mut show, set("Round", 0)).unwrap();
        let again = json!({ "action": "set_trigger", "trigger": {
            "name": "Again",
            "when": { "event": "variable_changed", "name": "Round" },
            "only_if": [{ "if": { "variable": "Round" }, "is": "below", "value": 5 }],
            "actions": [{ "action": "add_to_variable", "name": "Round", "amount": 1 }],
        } });
        act(&mut show, again).unwrap();
        // A whole number matches however it is written.
        let done = json!({ "action": "set_trigger", "trigger": {
            "name": "Done",
            "when": { "event": "variable_changed", "name": "Round", "to": 5 },
            "actions": [{ "action": "set_program", "input": 2 }],
        } });
        act(&mut show, done).unwrap();
        act(
            &mut show,
            json!({ "action": "run_trigger", "name": "Again" }),
        )
        .unwrap();
        for _ in 0..20 {
            step(&mut show);
        }
        assert_eq!(show.variables()["Round"], Variable::Number(5.0));
        assert_eq!(show.program(), Some(InputId(2)));
    }
}
