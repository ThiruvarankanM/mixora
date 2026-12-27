use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::show::valid_name;
use crate::{
    ActionError, Event, Input, InputId, InputLayer, InputSource, Rgba, Show, Transform,
    TransitionButton,
};

/// A saved framing of an input, such as a close-up in a wide 4K picture.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shot {
    pub name: String,
    #[serde(default)]
    pub transform: Transform,
}

/// An input on its way to another framing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Glide {
    input: InputId,
    from: Transform,
    to: Transform,
    elapsed: u32,
    total: u32,
}

impl Glide {
    #[allow(clippy::cast_precision_loss)]
    fn now(self) -> Transform {
        if self.elapsed >= self.total {
            return self.to;
        }
        let done = self.elapsed as f32 / self.total as f32;
        // Starts and stops gently, like a camera on a head.
        self.from.lerp(self.to, done * done * (3.0 - 2.0 * done))
    }
}

pub(crate) fn valid_shots(shots: &[Shot]) -> bool {
    let mut names = HashSet::new();
    shots
        .iter()
        .all(|s| !s.name.trim().is_empty() && s.transform.is_valid() && names.insert(&s.name))
}

impl Show {
    pub(crate) fn move_input(
        &mut self,
        id: InputId,
        to: Transform,
        duration_ms: u32,
    ) -> Result<Vec<Event>, ActionError> {
        if duration_ms == 0 {
            return self.set_transform(id, to);
        }
        if duration_ms > TransitionButton::MAX_DURATION_MS {
            return Err(ActionError::InvalidMove);
        }
        if !to.is_valid() {
            return Err(ActionError::InvalidTransform);
        }
        let from = self.input_mut(id)?.transform;
        self.stop_glide(id);
        if from == to {
            return Ok(Vec::new());
        }
        self.glides.push(Glide {
            input: id,
            from,
            to,
            elapsed: 0,
            total: self.format.frame_rate.frames_for_millis(duration_ms),
        });
        Ok(vec![Event::InputMoving {
            input: id,
            transform: to,
            duration_ms,
        }])
    }

    pub(crate) fn stop_glide(&mut self, id: InputId) {
        self.glides.retain(|g| g.input != id);
    }

    /// Where the input is, or where it is going.
    pub(crate) fn settled(&self, id: InputId) -> Transform {
        let glide = self.glides.iter().find(|g| g.input == id);
        let placed = || self.input(id).map_or_default(|i| i.transform);
        glide.map_or_else(placed, |g| g.to)
    }

    pub(crate) fn advance_glides(&mut self) -> Vec<Event> {
        for glide in &mut self.glides {
            glide.elapsed += 1;
            if let Some(input) = self.inputs.iter_mut().find(|i| i.id == glide.input) {
                input.transform = glide.now();
            }
        }
        self.glides
            .extract_if(.., |g| g.elapsed >= g.total)
            .map(|g| Event::TransformChanged {
                input: g.input,
                transform: g.to,
            })
            .collect()
    }

    pub(crate) fn save_shot(
        &mut self,
        id: InputId,
        name: String,
    ) -> Result<Vec<Event>, ActionError> {
        let name = valid_name(name)?;
        let transform = self.settled(id);
        let shots = &mut self.input_mut(id)?.shots;
        match shots.iter_mut().find(|s| s.name == name) {
            Some(saved) if saved.transform == transform => return Ok(Vec::new()),
            Some(saved) => saved.transform = transform,
            None => shots.push(Shot { name, transform }),
        }
        Ok(vec![self.shots_changed(id)])
    }

    pub(crate) fn remove_shot(
        &mut self,
        id: InputId,
        name: &str,
    ) -> Result<Vec<Event>, ActionError> {
        self.shot(id, name)?;
        self.input_mut(id)?.shots.retain(|s| s.name != name);
        Ok(vec![self.shots_changed(id)])
    }

    pub(crate) fn recall_shot(
        &mut self,
        id: InputId,
        name: &str,
        duration_ms: u32,
    ) -> Result<Vec<Event>, ActionError> {
        let to = self.shot(id, name)?;
        self.move_input(id, to, duration_ms)
    }

    /// Adds an input that keeps showing this shot, whatever the first input does.
    pub(crate) fn add_shot_input(
        &mut self,
        id: InputId,
        shot: &str,
        name: String,
    ) -> Result<Vec<Event>, ActionError> {
        let transform = self.shot(id, shot)?;
        let input = self.input(id).expect("it has this shot").clone();
        if input.source.virtual_set().is_some() {
            return self.add_angle(input, transform, name);
        }
        let color = Rgba([0; 4]);
        let mut events = self.add_input(name, InputSource::Color { color })?;
        let added = self.inputs.last().expect("just added").id;
        let layers = vec![InputLayer::new(id, transform)];
        events.extend(self.set_layers(added, layers)?);
        Ok(events)
    }

    /// The same virtual set seen by a camera of its own.
    fn add_angle(
        &mut self,
        set: Input,
        camera: Transform,
        name: String,
    ) -> Result<Vec<Event>, ActionError> {
        let mut events = self.add_input(name, set.source)?;
        let angle = self.inputs.last_mut().expect("just added");
        angle.shots = set.shots;
        let added = angle.id;
        events.extend(self.set_transform(added, camera)?);
        events.extend(self.set_layers(added, set.layers)?);
        Ok(events)
    }

    fn shot(&self, id: InputId, name: &str) -> Result<Transform, ActionError> {
        let input = self.input(id).ok_or(ActionError::UnknownInput(id))?;
        let shot = input.shots.iter().find(|s| s.name == name);
        shot.map(|s| s.transform)
            .ok_or_else(|| ActionError::UnknownShot(name.to_owned()))
    }

    fn shots_changed(&self, input: InputId) -> Event {
        let shots = self.input(input).map(|i| i.shots.clone());
        Event::ShotsChanged {
            input,
            shots: shots.unwrap_or_default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Action, VideoFormat};

    const CAMERA: InputId = InputId(1);
    const CLOSE: Transform = Transform {
        x: 0.5,
        y: -0.5,
        scale: 2.0,
        ..Transform::IDENTITY
    };

    fn show() -> Show {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        show.apply(Action::AddInput {
            name: "Wide".into(),
            source: InputSource::Color { color: Rgba::BLACK },
        })
        .unwrap();
        show
    }

    fn go(transform: Transform, duration_ms: u32) -> Action {
        Action::MoveInput {
            input: CAMERA,
            transform,
            duration_ms,
        }
    }

    fn save(name: &str) -> Action {
        Action::SaveShot {
            input: CAMERA,
            name: name.into(),
        }
    }

    fn place(show: &Show) -> Transform {
        show.input(CAMERA).unwrap().transform
    }

    fn frames(show: &Show, ms: u32) -> u32 {
        show.format().frame_rate.frames_for_millis(ms)
    }

    #[test]
    fn a_move_is_smooth_and_never_shows_past_the_edge() {
        let mut show = show();
        let events = show.apply(go(CLOSE, 1000)).unwrap();
        assert!(matches!(events[..], [Event::InputMoving { .. }]));
        assert_eq!(place(&show), Transform::IDENTITY);
        let total = frames(&show, 1000);
        let mut steps = Vec::new();
        for frame in 1..=total {
            let before = place(&show);
            let events = show.advance_frame();
            let now = place(&show);
            assert!(now.scale > before.scale);
            assert!(now.x.abs() <= (now.scale - 1.0) / 2.0 + 1e-6);
            assert_eq!(events.is_empty(), frame < total);
            steps.push(now.scale - before.scale);
        }
        assert_eq!(place(&show), CLOSE);
        assert!(steps[0] < steps[steps.len() / 2] / 4.0);
        assert_eq!(show.advance_frame(), []);
    }

    #[test]
    fn a_new_order_starts_from_where_the_picture_is() {
        let mut show = show();
        show.apply(go(CLOSE, 1000)).unwrap();
        for _ in 0..frames(&show, 500) {
            show.advance_frame();
        }
        let halfway = place(&show);
        show.apply(go(Transform::IDENTITY, 1000)).unwrap();
        assert_eq!(place(&show), halfway);
        show.advance_frame();
        assert!((place(&show).scale - halfway.scale).abs() < 0.01);

        // Placing it by hand ends the move.
        show.apply(go(CLOSE, 0)).unwrap();
        show.advance_frame();
        assert_eq!(place(&show), CLOSE);
    }

    #[test]
    fn shots_are_saved_recalled_and_removed() {
        let mut show = show();
        show.apply(save("Wide")).unwrap();
        show.apply(go(CLOSE, 1000)).unwrap();
        // Saved while moving, a shot is where the move ends.
        show.apply(save(" Close ")).unwrap();
        assert_eq!(show.apply(save("Close")).unwrap(), []);
        assert_eq!(show.input(CAMERA).unwrap().shots[1].transform, CLOSE);

        let mut show = Show::from_show_file(&show.to_show_file()).unwrap();
        assert_eq!(place(&show), CLOSE);
        let recall = |name: &str| Action::RecallShot {
            input: CAMERA,
            name: name.into(),
            duration_ms: 0,
        };
        show.apply(recall("Wide")).unwrap();
        assert_eq!(place(&show), Transform::IDENTITY);
        show.apply(Action::RemoveShot {
            input: CAMERA,
            name: "Wide".into(),
        })
        .unwrap();
        assert_eq!(
            show.apply(recall("Wide")),
            Err(ActionError::UnknownShot("Wide".into()))
        );
        assert_eq!(
            show.apply(go(CLOSE, TransitionButton::MAX_DURATION_MS + 1)),
            Err(ActionError::InvalidMove)
        );
        let twice = show.to_show_file().replace("Close", " ");
        assert!(Show::from_show_file(&twice).is_err());
    }

    #[test]
    fn a_shot_as_an_input_stays_put_while_the_camera_moves() {
        let mut show = show();
        show.apply(go(CLOSE, 0)).unwrap();
        show.apply(save("Close")).unwrap();
        let events = show
            .apply(Action::AddShotInput {
                input: CAMERA,
                shot: "Close".into(),
                name: "Singer".into(),
            })
            .unwrap();
        assert_eq!(events.len(), 2);
        show.apply(go(Transform::IDENTITY, 0)).unwrap();
        let singer = show.inputs().last().unwrap();
        assert_eq!(singer.name, "Singer");
        assert_eq!(singer.layers[0].input, CAMERA);
        assert_eq!(singer.layers[0].transform, CLOSE);
    }

    #[test]
    fn scenes_keep_where_a_move_ends_and_removal_stops_it() {
        let mut show = show();
        show.apply(Action::SetProgram { input: CAMERA }).unwrap();
        show.apply(go(CLOSE, 1000)).unwrap();
        show.apply(Action::SaveScene {
            name: "A".into(),
            keep_overlays: Vec::new(),
        })
        .unwrap();
        assert_eq!(show.scenes()[0].looks[0].transform, CLOSE);
        show.apply(Action::RemoveInput { input: CAMERA }).unwrap();
        assert_eq!(show.advance_frame(), []);
    }
}
