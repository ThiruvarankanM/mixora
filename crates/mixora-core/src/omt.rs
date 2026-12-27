use serde::{Deserialize, Serialize};

use crate::{ActionError, Event, InputId, Show};

/// A picture of the show that other programs on the network can receive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "show", rename_all = "snake_case", deny_unknown_fields)]
pub enum Feed {
    /// With the sound of the master bus.
    Program,
    Preview,
    Multiview,
    /// With its own sound, before its fader.
    Input {
        input: InputId,
    },
}

impl Show {
    /// What is offered as OMT sources now. Not saved in show files.
    pub fn omt_outputs(&self) -> &[Feed] {
        &self.omt_outputs
    }

    pub(crate) fn set_omt_output(
        &mut self,
        feed: Feed,
        on: bool,
    ) -> Result<Vec<Event>, ActionError> {
        if let Feed::Input { input } = feed {
            self.ensure_exists(input)?;
        }
        if on && !self.omt_outputs.contains(&feed) {
            self.omt_outputs.push(feed);
            return Ok(vec![Event::OmtOutputChanged {
                feed,
                on,
                error: None,
            }]);
        }
        let stopped = if on {
            None
        } else {
            self.end_omt_output(feed, None)
        };
        Ok(stopped.into_iter().collect())
    }

    /// Turns `feed` off, saying why if it failed.
    pub fn end_omt_output(&mut self, feed: Feed, error: Option<String>) -> Option<Event> {
        let index = self.omt_outputs.iter().position(|f| *f == feed)?;
        self.omt_outputs.remove(index);
        Some(Event::OmtOutputChanged {
            feed,
            on: false,
            error,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Action, InputSource, Rgba, VideoFormat};

    const CAMERA: Feed = Feed::Input { input: InputId(1) };

    fn show() -> Show {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        show.apply(Action::AddInput {
            name: "Camera".into(),
            source: InputSource::Color { color: Rgba::BLACK },
        })
        .unwrap();
        show
    }

    fn set(show: &mut Show, feed: Feed, on: bool) -> Result<Vec<Event>, ActionError> {
        show.apply(Action::SetOmtOutput { feed, on })
    }

    fn off(feed: Feed, error: Option<&str>) -> Event {
        Event::OmtOutputChanged {
            feed,
            on: false,
            error: error.map(Into::into),
        }
    }

    #[test]
    fn outputs_are_turned_on_and_off_once() {
        let mut show = show();
        assert_eq!(set(&mut show, Feed::Program, true).unwrap().len(), 1);
        assert_eq!(set(&mut show, Feed::Program, true).unwrap(), []);
        set(&mut show, CAMERA, true).unwrap();
        assert_eq!(show.omt_outputs(), [Feed::Program, CAMERA]);
        let events = set(&mut show, Feed::Program, false).unwrap();
        assert_eq!(events, [off(Feed::Program, None)]);
        assert_eq!(set(&mut show, Feed::Program, false).unwrap(), []);
        assert_eq!(show.omt_outputs(), [CAMERA]);
    }

    #[test]
    fn an_output_ends_with_its_input_or_a_failure() {
        let mut show = show();
        let missing = Feed::Input { input: InputId(9) };
        assert!(set(&mut show, missing, true).is_err());
        set(&mut show, CAMERA, true).unwrap();
        set(&mut show, Feed::Preview, true).unwrap();
        let events = show
            .apply(Action::RemoveInput { input: InputId(1) })
            .unwrap();
        assert!(events.contains(&off(CAMERA, None)));
        let failed = show.end_omt_output(Feed::Preview, Some("no port".into()));
        assert_eq!(failed, Some(off(Feed::Preview, Some("no port"))));
        assert_eq!(show.omt_outputs(), []);
    }

    #[test]
    fn a_show_file_opens_with_every_output_off() {
        let mut show = show();
        set(&mut show, Feed::Program, true).unwrap();
        let loaded = Show::from_show_file(&show.to_show_file()).unwrap();
        assert_eq!(loaded.omt_outputs(), []);
    }
}
