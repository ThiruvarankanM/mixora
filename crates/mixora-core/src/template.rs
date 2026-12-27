use serde::{Deserialize, Serialize};

use crate::{
    Action, ActionError, Event, InputId, InputLayer, InputSource, Rgba, Show, TestPattern, Title,
    Transform,
};

/// The inputs a show starts with.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Template {
    #[default]
    Basic,
    Interview,
    Presentation,
    Sports,
}

impl Template {
    pub const ALL: [Self; 4] = [
        Self::Basic,
        Self::Interview,
        Self::Presentation,
        Self::Sports,
    ];

    /// The inputs that wait for a camera.
    pub fn cameras(self) -> &'static [&'static str] {
        match self {
            Self::Basic => &[],
            Self::Interview => &["Camera 1", "Camera 2"],
            Self::Presentation => &["Camera"],
            Self::Sports => &["Camera 1", "Camera 2", "Camera 3"],
        }
    }
}

const BLACK: InputSource = InputSource::Color { color: Rgba::BLACK };

fn at(x: f32, y: f32, scale: f32) -> Transform {
    Transform {
        x,
        y,
        scale,
        ..Transform::IDENTITY
    }
}

impl Show {
    pub(crate) fn use_template(&mut self, template: Template) -> Result<Vec<Event>, ActionError> {
        if !self.inputs().is_empty() {
            return Err(ActionError::ShowNotEmpty);
        }
        let mut events = Vec::new();
        let mut cameras = Vec::new();
        for name in template.cameras() {
            let title = Title::placeholder(name);
            cameras.push(self.place(name, InputSource::Title { title }, &mut events)?);
        }
        match (template, &cameras[..]) {
            (Template::Interview, &[left, right]) => {
                let both = [(left, at(-0.25, 0.0, 0.48)), (right, at(0.25, 0.0, 0.48))];
                self.arrange("Side by side", &both, &mut events)?;
            }
            (Template::Presentation, &[camera]) => {
                let title = Title::placeholder("Slides");
                let slides = self.place("Slides", InputSource::Title { title }, &mut events)?;
                let both = [
                    (slides, at(-0.13, 0.0, 0.72)),
                    (camera, at(0.37, 0.24, 0.24)),
                ];
                self.arrange("Slides and camera", &both, &mut events)?;
            }
            (Template::Sports, _) => {
                let title = Title::scoreboard("HOME", "AWAY");
                self.place("Scoreboard", InputSource::Title { title }, &mut events)?;
            }
            _ => {
                let pattern = TestPattern::ColorBars;
                self.place(
                    "Color Bars",
                    InputSource::TestPattern { pattern },
                    &mut events,
                )?;
                self.place("Black", BLACK, &mut events)?;
            }
        }
        if let Some(&input) = cameras.first() {
            let title = Title::lower_third("Name", "Role").animated();
            self.place("Name", InputSource::Title { title }, &mut events)?;
            let title = Title::countdown();
            let start = self.place("Starting soon", InputSource::Title { title }, &mut events)?;
            events.extend(self.apply(Action::SetPreview { input })?);
            events.extend(self.apply(Action::SetProgram { input: start })?);
        }
        Ok(events)
    }

    fn place(
        &mut self,
        name: &str,
        source: InputSource,
        events: &mut Vec<Event>,
    ) -> Result<InputId, ActionError> {
        let name = name.into();
        events.extend(self.apply(Action::AddInput { name, source })?);
        Ok(self.inputs().last().expect("just added").id)
    }

    fn arrange(
        &mut self,
        name: &str,
        layers: &[(InputId, Transform)],
        events: &mut Vec<Event>,
    ) -> Result<(), ActionError> {
        let layers = layers
            .iter()
            .map(|&(input, transform)| InputLayer::new(input, transform))
            .collect();
        let input = self.place(name, BLACK, events)?;
        events.extend(self.apply(Action::SetLayers { input, layers })?);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::VideoFormat;

    #[test]
    fn every_template_fills_an_empty_show_once() {
        for template in Template::ALL {
            let mut show = Show::new(VideoFormat::default()).unwrap();
            let events = show.apply(Action::UseTemplate { template }).unwrap();
            for input in show.inputs() {
                assert!(events.contains(&Event::InputAdded { input: input.id }));
            }
            for camera in template.cameras() {
                assert!(show.inputs().iter().any(|i| i.name == *camera));
            }
            let loaded = Show::from_show_file(&show.to_show_file()).unwrap();
            assert_eq!(loaded, show, "{template:?}");
            let again = show.apply(Action::UseTemplate { template });
            assert_eq!(again, Err(ActionError::ShowNotEmpty));
            assert_eq!(loaded, show);
        }
    }

    #[test]
    fn a_camera_fills_its_place_in_the_layouts() {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        let template = Template::Interview;
        show.apply(Action::UseTemplate { template }).unwrap();
        let camera = show.preview().unwrap();
        let source = InputSource::Camera {
            device: String::new(),
        };
        let input = camera;
        show.apply(Action::SetSource { input, source }).unwrap();
        let layout = show.inputs().iter().find(|i| i.name == "Side by side");
        assert_eq!(layout.unwrap().layers[0].input, camera);
    }
}
