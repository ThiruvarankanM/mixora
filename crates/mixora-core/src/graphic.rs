use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{ActionError, Event, InputId, InputSource, Show};

/// An HTML page made to go on air. It is told what to show and when to come on and go off.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Graphic {
    /// A web address or an HTML file.
    pub page: String,
    /// Handed to the page's `update` function as JSON text.
    #[serde(default)]
    pub data: BTreeMap<String, String>,
    /// How long the page takes to go off an overlay channel by itself.
    #[serde(default)]
    pub leave_ms: u32,
}

impl Graphic {
    pub const MAX_LEAVE_MS: u32 = 60_000;

    pub fn is_valid(&self) -> bool {
        !self.page.trim().is_empty() && self.leave_ms <= Self::MAX_LEAVE_MS
    }
}

impl Show {
    pub(crate) fn graphic(&self, id: InputId) -> Result<&Graphic, ActionError> {
        self.ensure_exists(id)?;
        match self.input(id).map(|input| &input.source) {
            Some(InputSource::Graphic { graphic }) => Ok(graphic),
            _ => Err(ActionError::NotAGraphic(id)),
        }
    }

    pub(crate) fn set_graphic(
        &mut self,
        id: InputId,
        graphic: Graphic,
    ) -> Result<Vec<Event>, ActionError> {
        if !graphic.is_valid() {
            return Err(ActionError::InvalidGraphic);
        }
        if *self.graphic(id)? == graphic {
            return Ok(Vec::new());
        }
        self.input_mut(id)?.source = InputSource::Graphic {
            graphic: graphic.clone(),
        };
        Ok(vec![Event::GraphicChanged { input: id, graphic }])
    }

    pub(crate) fn step_graphic(&self, id: InputId) -> Result<Vec<Event>, ActionError> {
        self.graphic(id)?;
        Ok(vec![Event::GraphicStepped { input: id }])
    }

    /// Every graphic, and whether it should be on: it is on air and not on its way off.
    pub fn graphics(&self) -> Vec<(InputId, &Graphic, bool)> {
        let graphics: Vec<_> = self
            .inputs
            .iter()
            .filter_map(|input| match &input.source {
                InputSource::Graphic { graphic } => Some((input.id, graphic)),
                _ => None,
            })
            .collect();
        if graphics.is_empty() {
            return Vec::new();
        }
        let (shown, leaving) = self.shown_and_leaving();
        graphics
            .into_iter()
            .map(|(id, graphic)| (id, graphic, shown.contains(&id) && !leaving.contains(&id)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Action, Rgba, VideoFormat};

    const NAME: InputId = InputId(1);
    const BLACK: InputId = InputId(2);

    fn show(leave_ms: u32) -> Show {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        let graphic = Graphic {
            page: "name.html".into(),
            leave_ms,
            ..Graphic::default()
        };
        for source in [
            InputSource::Graphic { graphic },
            InputSource::Color { color: Rgba::BLACK },
        ] {
            let name = "Name".into();
            show.apply(Action::AddInput { name, source }).unwrap();
        }
        show
    }

    fn put(show: &mut Show, input: Option<InputId>) {
        show.apply(Action::SetOverlay { channel: 1, input })
            .unwrap();
    }

    fn is_on(show: &Show) -> bool {
        show.graphics()[0].2
    }

    #[test]
    fn a_graphic_stays_until_its_page_has_gone_off() {
        let mut show = show(500);
        assert!(!is_on(&show));
        put(&mut show, Some(NAME));
        assert!(is_on(&show));
        put(&mut show, None);
        assert!(!is_on(&show));
        for _ in 0..29 {
            assert_eq!(show.advance_frame(), []);
        }
        assert_eq!(show.program_composition().layers.len(), 1);
        let left = Event::OverlayLeft {
            channel: 1,
            input: NAME,
        };
        assert_eq!(show.advance_frame(), [left]);
        assert_eq!(show.program_composition().layers.len(), 0);

        put(&mut show, Some(NAME));
        put(&mut show, None);
        put(&mut show, Some(NAME));
        assert!(is_on(&show));
    }

    #[test]
    fn a_graphic_without_a_leaving_time_goes_at_once() {
        let mut show = show(0);
        put(&mut show, Some(NAME));
        put(&mut show, None);
        assert_eq!(show.program_composition().layers.len(), 0);
        show.apply(Action::SetPreview { input: NAME }).unwrap();
        assert!(!is_on(&show));
        show.apply(Action::Cut).unwrap();
        assert!(is_on(&show));
    }

    #[test]
    fn graphics_are_changed_checked_and_saved() {
        let mut show = show(500);
        let graphic = Graphic {
            page: "https://example.com/name".into(),
            data: [("name".to_owned(), "Ada".to_owned())].into(),
            leave_ms: 250,
        };
        let set = |input, graphic: &Graphic| Action::SetGraphic {
            input,
            graphic: graphic.clone(),
        };
        let changed = Event::GraphicChanged {
            input: NAME,
            graphic: graphic.clone(),
        };
        assert_eq!(show.apply(set(NAME, &graphic)), Ok(vec![changed]));
        assert_eq!(show.apply(set(NAME, &graphic)), Ok(vec![]));
        let next = |input| Action::NextGraphicStep { input };
        assert_eq!(
            show.apply(next(NAME)),
            Ok(vec![Event::GraphicStepped { input: NAME }])
        );
        for action in [set(BLACK, &graphic), next(BLACK)] {
            assert_eq!(show.apply(action), Err(ActionError::NotAGraphic(BLACK)));
        }
        let text = show.to_show_file();
        assert_eq!(Show::from_show_file(&text).unwrap(), show);
        assert!(Show::from_show_file(&text.replace("250", "60001")).is_err());

        for wrong in [
            Graphic {
                page: " ".into(),
                ..graphic.clone()
            },
            Graphic {
                leave_ms: 60_001,
                ..graphic
            },
        ] {
            assert_eq!(
                show.apply(set(NAME, &wrong)),
                Err(ActionError::InvalidGraphic)
            );
            let name = "Wrong".into();
            let source = InputSource::Graphic { graphic: wrong };
            assert_eq!(
                show.apply(Action::AddInput { name, source }),
                Err(ActionError::InvalidGraphic)
            );
        }
    }
}
