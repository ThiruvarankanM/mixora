use eframe::egui::{Key, Modifiers};
use mixora_core::Action;

pub struct Binding {
    key: Key,
    modifiers: Modifiers,
    target: Target,
}

/// What a custom key does.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    Action(Action),
    Layout(String),
}

impl Binding {
    pub fn matches(&self, key: Key, modifiers: Modifiers) -> bool {
        self.key == key && modifiers.matches_exact(self.modifiers)
    }

    pub fn target(&self) -> &Target {
        &self.target
    }
}

pub fn load(path: &std::path::Path) -> Result<Vec<Binding>, String> {
    parse(&std::fs::read_to_string(path).map_err(|e| e.to_string())?)
}

fn parse(text: &str) -> Result<Vec<Binding>, String> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Entry {
        key: String,
        action: Option<Action>,
        layout: Option<String>,
    }

    let entries: Vec<Entry> = serde_json::from_str(text).map_err(|e| {
        format!(
            "Invalid binding at line {}, column {}",
            e.line(),
            e.column()
        )
    })?;
    let mut bindings = Vec::<Binding>::new();
    for entry in entries {
        let chord = entry.key;
        let target = match (entry.action, entry.layout) {
            (Some(action), None) => Target::Action(action),
            (None, Some(layout)) => Target::Layout(layout),
            _ => return Err(format!("{chord} needs an action or a layout")),
        };
        let mut parts = chord.split('+').map(str::trim);
        let key = parts
            .next_back()
            .and_then(Key::from_name)
            .ok_or_else(|| format!("Unknown key in {chord}"))?;
        let mut modifiers = Modifiers::NONE;
        for part in parts {
            match part {
                "Command" => modifiers.command = true,
                "Shift" => modifiers.shift = true,
                "Alt" => modifiers.alt = true,
                _ => return Err(format!("Unknown modifier in {chord}")),
            }
        }
        if bindings
            .iter()
            .any(|b| b.key == key && b.modifiers == modifiers)
        {
            return Err(format!("Duplicate binding for {chord}"));
        }
        bindings.push(Binding {
            key,
            modifiers,
            target,
        });
    }
    Ok(bindings)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Cut,
    Auto,
    /// Input by its 1-based position in the input list.
    Preview(usize),
    Program(usize),
}

const DIGITS: [Key; 9] = [
    Key::Num1,
    Key::Num2,
    Key::Num3,
    Key::Num4,
    Key::Num5,
    Key::Num6,
    Key::Num7,
    Key::Num8,
    Key::Num9,
];

/// Space cuts, Enter runs Auto, 1-9 cue an input to preview and Cmd/Ctrl+1-9 take it to program.
pub fn command(key: Key, modifiers: Modifiers) -> Option<Command> {
    let plain = modifiers.is_none();
    match key {
        Key::Space if plain => Some(Command::Cut),
        Key::Enter if plain => Some(Command::Auto),
        _ => {
            let number = DIGITS.iter().position(|k| *k == key)? + 1;
            if plain {
                Some(Command::Preview(number))
            } else if modifiers.matches_exact(Modifiers::COMMAND) {
                Some(Command::Program(number))
            } else {
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_bindings_are_exact_and_unique() {
        let entry =
            r#"{"key":"Shift+F2","action":{"action":"set_overlay","channel":1,"input":null}}"#;
        let bindings = parse(&format!("[{entry}]")).unwrap();
        assert!(bindings[0].matches(Key::F2, Modifiers::SHIFT));
        assert!(!bindings[0].matches(Key::F2, Modifiers::NONE));
        assert_eq!(
            *bindings[0].target(),
            Target::Action(Action::SetOverlay {
                channel: 1,
                input: None
            })
        );
        assert!(parse(&format!("[{entry},{entry}]")).is_err());
        assert!(parse(&format!("[{entry}]").replace("Shift", "Oops")).is_err());
    }

    #[test]
    fn every_action_can_be_bound() {
        let actions: Vec<serde_json::Value> =
            serde_json::from_str(include_str!("../../mixora-core/tests/actions.json")).unwrap();
        for action in actions {
            let text = serde_json::json!([{"key": "Alt+F1", "action": action}]).to_string();
            let bindings = parse(&text).unwrap();
            assert!(bindings[0].matches(Key::F1, Modifiers::ALT));
            let expected: Action = serde_json::from_value(action).unwrap();
            assert_eq!(*bindings[0].target(), Target::Action(expected));
        }
    }

    #[test]
    fn a_key_can_switch_to_a_layout() {
        let bindings = parse(r#"[{"key":"F5","layout":"Sound"}]"#).unwrap();
        assert_eq!(*bindings[0].target(), Target::Layout("Sound".into()));
        assert!(parse(r#"[{"key":"F5"}]"#).is_err());
        assert!(parse(r#"[{"key":"F5","layout":"Sound","action":{"action":"cut"}}]"#).is_err());
    }

    #[test]
    fn default_bindings() {
        assert_eq!(command(Key::Space, Modifiers::NONE), Some(Command::Cut));
        assert_eq!(command(Key::Enter, Modifiers::NONE), Some(Command::Auto));
        assert_eq!(
            command(Key::Num3, Modifiers::NONE),
            Some(Command::Preview(3))
        );
        assert_eq!(
            command(Key::Num9, Modifiers::COMMAND),
            Some(Command::Program(9))
        );
    }

    #[test]
    fn other_modifiers_are_not_bound() {
        assert_eq!(command(Key::Space, Modifiers::SHIFT), None);
        assert_eq!(command(Key::Num1, Modifiers::ALT), None);
        assert_eq!(command(Key::Num0, Modifiers::NONE), None);
        assert_eq!(command(Key::A, Modifiers::NONE), None);
    }
}
