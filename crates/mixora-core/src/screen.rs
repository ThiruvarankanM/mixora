use serde::{Deserialize, Serialize};

use crate::{ActionError, Composition, Event, InputId, Show};

/// What a fullscreen output shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "show", rename_all = "snake_case", deny_unknown_fields)]
pub enum ScreenSource {
    #[default]
    Program,
    Preview,
    Multiview,
    Input {
        input: InputId,
    },
    Black,
}

/// A fullscreen output. Off while it has no display.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Screen {
    pub source: ScreenSource,
    /// Which of this computer's displays to fill, counted from one.
    pub display: Option<usize>,
}

impl ScreenSource {
    pub(crate) fn input(self) -> Option<InputId> {
        match self {
            Self::Input { input } => Some(input),
            _ => None,
        }
    }
}

pub type Screens = [Screen; Screen::COUNT];

impl Screen {
    pub const COUNT: usize = 4;
    pub const MAX_DISPLAY: usize = 16;
}

impl Show {
    pub fn screens(&self) -> &Screens {
        &self.screens
    }

    /// The picture of an input as it would look on air alone.
    pub fn input_composition(&self, input: InputId) -> Composition {
        self.single(self.input(input).map(|i| i.id))
    }

    pub(crate) fn set_screen(
        &mut self,
        number: usize,
        next: Screen,
    ) -> Result<Vec<Event>, ActionError> {
        if let ScreenSource::Input { input } = next.source {
            self.ensure_exists(input)?;
        }
        let allowed = 1..=Screen::MAX_DISPLAY;
        if next.display.is_some_and(|d| !allowed.contains(&d)) {
            return Err(ActionError::InvalidScreen);
        }
        let screen = number
            .checked_sub(1)
            .and_then(|index| self.screens.get_mut(index))
            .ok_or(ActionError::InvalidScreen)?;
        if *screen == next {
            return Ok(Vec::new());
        }
        *screen = next;
        Ok(vec![changed(number, next)])
    }

    /// Screens that showed a removed input turn black, so the desktop behind never appears.
    pub(crate) fn blank_screens_of(&mut self, removed: InputId) -> Vec<Event> {
        let mut events = Vec::new();
        for (index, screen) in self.screens.iter_mut().enumerate() {
            if screen.source == (ScreenSource::Input { input: removed }) {
                screen.source = ScreenSource::Black;
                events.push(changed(index + 1, *screen));
            }
        }
        events
    }
}

fn changed(screen: usize, Screen { source, display }: Screen) -> Event {
    Event::ScreenChanged {
        screen,
        source,
        display,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Action, InputSource, Rgba, VideoFormat};

    const CAMERA: ScreenSource = ScreenSource::Input { input: InputId(1) };

    fn show() -> Show {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        show.apply(Action::AddInput {
            name: "Camera".into(),
            source: InputSource::Color { color: Rgba::BLACK },
        })
        .unwrap();
        show
    }

    fn set(screen: usize, source: ScreenSource, display: Option<usize>) -> Action {
        Action::SetScreen {
            screen,
            source,
            display,
        }
    }

    #[test]
    fn screens_change_on_their_own_and_only_once() {
        let mut show = show();
        let action = set(2, CAMERA, Some(3));
        assert_eq!(show.apply(action.clone()).unwrap().len(), 1);
        assert_eq!(show.screens()[1].source, CAMERA);
        assert_eq!(show.screens()[0], Screen::default());
        assert_eq!(show.apply(action).unwrap(), []);
    }

    #[test]
    fn unknown_screens_displays_and_inputs_are_refused() {
        let mut show = show();
        let before = show.clone();
        for action in [
            set(0, CAMERA, None),
            set(5, CAMERA, None),
            set(1, CAMERA, Some(0)),
            set(1, CAMERA, Some(17)),
            set(1, ScreenSource::Input { input: InputId(9) }, None),
        ] {
            show.apply(action).unwrap_err();
        }
        assert_eq!(show, before);
    }

    #[test]
    fn a_removed_input_leaves_a_black_screen_on() {
        let mut show = show();
        show.apply(set(1, CAMERA, Some(2))).unwrap();
        let events = show
            .apply(Action::RemoveInput { input: InputId(1) })
            .unwrap();
        assert!(events.contains(&Event::ScreenChanged {
            screen: 1,
            source: ScreenSource::Black,
            display: Some(2),
        }));
    }

    #[test]
    fn a_show_file_keeps_the_sources_and_opens_with_every_screen_off() {
        let mut show = show();
        show.apply(set(1, CAMERA, Some(2))).unwrap();
        let text = show.to_show_file();
        let loaded = Show::from_show_file(&text).unwrap();
        assert_eq!(loaded.screens()[0].source, CAMERA);
        assert_eq!(loaded.screens()[0].display, None);
        let dangling = text.replace("\"input\": 1", "\"input\": 9");
        assert!(Show::from_show_file(&dangling).is_err());
    }
}
