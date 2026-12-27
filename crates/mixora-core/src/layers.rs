use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::{ActionError, Event, Input, InputId, Mix, Show, Transform, VirtualSet};

/// Another input drawn on top of an input's own picture.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InputLayer {
    pub input: InputId,
    /// Placement inside the picture, used instead of that input's own.
    #[serde(default)]
    pub transform: Transform,
    /// How far away it is in a virtual set, where people are at 1. Other inputs ignore it.
    #[serde(default = "with_people", skip_serializing_if = "is_with_people")]
    pub distance: f32,
}

fn with_people() -> f32 {
    1.0
}

#[allow(clippy::trivially_copy_pass_by_ref, clippy::float_cmp)]
fn is_with_people(distance: &f32) -> bool {
    *distance == with_people()
}

impl InputLayer {
    pub fn new(input: InputId, transform: Transform) -> Self {
        Self {
            input,
            transform,
            distance: with_people(),
        }
    }

    fn is_valid(&self) -> bool {
        self.transform.is_valid()
            && self.distance > 0.0
            && self.distance <= VirtualSet::MAX_DISTANCE
    }
}

/// Checks the layers of all inputs together. No input may be inside itself.
pub(crate) fn check_layers(inputs: &[Input]) -> Result<(), ActionError> {
    let ids: HashSet<_> = inputs.iter().map(|i| i.id).collect();
    let mut open: Vec<_> = inputs.iter().collect();
    for input in &open {
        if let Some(missing) = input.uses().find(|id| !ids.contains(id)) {
            return Err(ActionError::UnknownInput(missing));
        }
        if !input.layers.iter().all(InputLayer::is_valid) {
            return Err(ActionError::InvalidTransform);
        }
    }
    while !open.is_empty() {
        let waiting: HashSet<_> = open.iter().map(|i| i.id).collect();
        open.retain(|i| i.uses().any(|id| waiting.contains(&id)));
        if open.len() == waiting.len() {
            return Err(ActionError::InvalidLayers);
        }
    }
    Ok(())
}

impl Input {
    /// The inputs in its picture and how much of each there is.
    fn inside(&self) -> impl Iterator<Item = (InputId, f32)> {
        let mixed = self.source.mix().map_or_default(Mix::shares);
        mixed
            .into_iter()
            .chain(self.layers.iter().map(|l| (l.input, 1.0)))
    }

    /// The inputs it shows or, as a mix, has ready in its preview.
    fn uses(&self) -> impl Iterator<Item = InputId> {
        let mixed = self.source.mix().into_iter().flat_map(Mix::inputs);
        mixed.chain(self.layers.iter().map(|l| l.input))
    }
}

impl Show {
    /// Whether `inner` is `outer`, or anywhere inside it. Inputs may not be inside themselves.
    pub fn has_inside(&self, outer: InputId, inner: InputId) -> bool {
        let mut open = vec![outer];
        let mut seen = HashSet::new();
        while let Some(id) = open.pop() {
            if id == inner {
                return true;
            }
            if seen.insert(id)
                && let Some(input) = self.input(id)
            {
                open.extend(input.uses());
            }
        }
        false
    }

    /// These inputs and everything drawn inside them.
    pub fn shown(&self, inputs: impl IntoIterator<Item = InputId>) -> HashSet<InputId> {
        let mut open: Vec<_> = inputs.into_iter().collect();
        let mut shown = HashSet::new();
        while let Some(id) = open.pop() {
            if shown.insert(id)
                && let Some(input) = self.input(id)
            {
                open.extend(input.inside().map(|(id, _)| id));
            }
        }
        shown
    }

    /// How much of each input is on air, also inside other inputs.
    pub(crate) fn on_air(&self) -> HashMap<InputId, f32> {
        let mut levels = HashMap::new();
        for input in &self.inputs {
            self.raise(input.id, self.on_program(input.id), &mut levels);
        }
        levels
    }

    fn raise(&self, id: InputId, level: f32, levels: &mut HashMap<InputId, f32>) {
        if level <= levels.get(&id).copied().unwrap_or(0.0) {
            return;
        }
        levels.insert(id, level);
        if let Some(input) = self.input(id) {
            for (inner, share) in input.inside() {
                self.raise(inner, level * share, levels);
            }
        }
    }

    pub(crate) fn set_layers(
        &mut self,
        input: InputId,
        layers: Vec<InputLayer>,
    ) -> Result<Vec<Event>, ActionError> {
        self.ensure_exists(input)?;
        self.replace_layers(vec![(input, layers)])
    }

    /// Changes several inputs at once, or none of them if the result is not allowed.
    pub(crate) fn replace_layers(
        &mut self,
        changes: Vec<(InputId, Vec<InputLayer>)>,
    ) -> Result<Vec<Event>, ActionError> {
        let mut old = Vec::new();
        for (id, layers) in changes {
            if let Some(input) = self.inputs.iter_mut().find(|i| i.id == id)
                && input.layers != layers
            {
                old.push((id, std::mem::replace(&mut input.layers, layers)));
            }
        }
        if let Err(error) = check_layers(&self.inputs) {
            for (id, layers) in old {
                if let Some(input) = self.inputs.iter_mut().find(|i| i.id == id) {
                    input.layers = layers;
                }
            }
            return Err(error);
        }
        Ok(old
            .into_iter()
            .filter_map(|(id, _)| self.input(id))
            .map(layers_changed)
            .collect())
    }

    /// Takes a removed input out of the inputs that show it.
    pub(crate) fn drop_layers_of(&mut self, removed: InputId) -> Vec<Event> {
        let mut events = Vec::new();
        for input in &mut self.inputs {
            let before = input.layers.len();
            input.layers.retain(|l| l.input != removed);
            if input.layers.len() != before {
                events.push(layers_changed(input));
            }
        }
        events
    }
}

fn layers_changed(input: &Input) -> Event {
    Event::LayersChanged {
        input: input.id,
        layers: input.layers.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Action, AudioChannel, InputSource, Rgba, VideoFormat};

    fn show_with(count: u32) -> Show {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        for n in 1..=count {
            show.apply(Action::AddInput {
                name: format!("Input {n}"),
                source: InputSource::Color { color: Rgba::BLACK },
            })
            .unwrap();
        }
        show
    }

    fn set(input: u32, layers: &[u32]) -> Action {
        let layers = layers
            .iter()
            .map(|&id| InputLayer::new(InputId(id), Transform::IDENTITY));
        Action::SetLayers {
            input: InputId(input),
            layers: layers.collect(),
        }
    }

    #[test]
    fn layers_nest_deep_but_never_loop() {
        let mut show = show_with(8);
        assert_eq!(show.apply(set(1, &[1])), Err(ActionError::InvalidLayers));
        for n in 1..=6 {
            assert_eq!(show.apply(set(n, &[n + 1])).unwrap().len(), 1);
            assert_eq!(show.apply(set(n, &[n + 1])).unwrap(), []);
        }
        let before = show.clone();
        for bad in [set(4, &[1]), set(6, &[7, 6]), set(7, &[1])] {
            assert_eq!(show.apply(bad), Err(ActionError::InvalidLayers));
        }
        assert_eq!(
            show.apply(set(1, &[9])),
            Err(ActionError::UnknownInput(InputId(9)))
        );
        assert_eq!(show, before);
        assert_eq!(show.apply(set(7, &[8; 100])).unwrap().len(), 1);
    }

    #[test]
    fn removing_an_input_takes_it_out_of_other_inputs() {
        let mut show = show_with(3);
        show.apply(set(1, &[2, 3, 2])).unwrap();
        let events = show.apply(Action::RemoveInput { input: InputId(2) });
        let Action::SetLayers { input, layers } = set(1, &[3]) else {
            unreachable!()
        };
        assert_eq!(
            events.unwrap(),
            [
                Event::LayersChanged { input, layers },
                Event::InputRemoved { input: InputId(2) }
            ]
        );
    }

    #[test]
    fn sound_that_follows_video_is_heard_inside_other_inputs() {
        let mut show = show_with(3);
        show.apply(Action::SetAudio {
            input: InputId(3),
            audio: AudioChannel {
                follow_video: true,
                ..AudioChannel::UNITY
            },
        })
        .unwrap();
        show.apply(set(1, &[2])).unwrap();
        show.apply(set(2, &[3])).unwrap();
        let gain = |show: &Show| show.audio_gains()[2].1;
        assert!(gain(&show).abs() < f32::EPSILON);
        show.apply(Action::SetProgram { input: InputId(1) })
            .unwrap();
        assert!((gain(&show) - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn scenes_and_show_files_keep_layers() {
        let mut show = show_with(3);
        show.apply(set(1, &[2])).unwrap();
        show.apply(Action::SetPreview { input: InputId(1) })
            .unwrap();
        let mut show = Show::from_show_file(&show.to_show_file()).unwrap();
        show.apply(Action::SaveScene {
            name: "Two".into(),
            keep_overlays: Vec::new(),
        })
        .unwrap();
        // The other way round would be a loop if the scene were applied one input at a time.
        show.apply(set(1, &[])).unwrap();
        show.apply(set(2, &[1])).unwrap();
        show.apply(Action::RecallScene { name: "Two".into() })
            .unwrap();
        assert_eq!(show.input(InputId(1)).unwrap().layers.len(), 1);
        assert_eq!(show.input(InputId(2)).unwrap().layers, []);

        let loops = show
            .to_show_file()
            .replacen(r#""input": 2"#, r#""input": 1"#, 1);
        assert!(Show::from_show_file(&loops).is_err());
    }
}
