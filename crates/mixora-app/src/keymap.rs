use eframe::egui::{Key, Modifiers};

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
