use serde::{Deserialize, Serialize};

use crate::{Input, InputSource, Rgba, Shot, Transform};

/// A room drawn in three dimensions. Its input's placement is the camera in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VirtualSet {
    pub room: Room,
    /// A desk in front of the people.
    pub desk: bool,
    /// Lights and trim.
    pub color: Rgba,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Room {
    #[default]
    News,
    Daylight,
    Stage,
    /// Nothing but the layers, for a set of your own pictures.
    Empty,
}

impl VirtualSet {
    /// Layers closer than this are in front of the desk.
    pub const DESK: f32 = 0.8;
    /// How far away the back wall is. People are at 1.
    pub const WALL: f32 = 2.0;
    pub const MAX_DISTANCE: f32 = 100.0;
}

impl Default for VirtualSet {
    fn default() -> Self {
        Self {
            room: Room::default(),
            desk: true,
            color: Rgba([40, 140, 255, 255]),
        }
    }
}

impl InputSource {
    pub fn virtual_set(&self) -> Option<VirtualSet> {
        match self {
            Self::VirtualSet { set } => Some(*set),
            _ => None,
        }
    }

    /// The shots a new input starts with.
    pub(crate) fn first_shots(&self) -> Vec<Shot> {
        if self.virtual_set().is_none() {
            return Vec::new();
        }
        let shots = [
            ("Wide", 0.0, 0.0, 1.0),
            ("Close", 0.0, 0.2, 2.0),
            ("Left", 0.15, 0.0, 1.3),
            ("Right", -0.15, 0.0, 1.3),
        ];
        shots
            .map(|(name, x, y, scale)| Shot {
                name: name.to_owned(),
                transform: Transform {
                    x,
                    y,
                    scale,
                    ..Transform::IDENTITY
                },
            })
            .into()
    }
}

impl Input {
    /// Where its picture goes. The camera of a virtual set moves inside the picture instead.
    pub fn placement(&self) -> Transform {
        if self.source.virtual_set().is_none() {
            return self.transform;
        }
        Transform {
            rotation: self.transform.rotation,
            crop: self.transform.crop,
            ..Transform::IDENTITY
        }
    }
}

impl Transform {
    /// The same placement at `distance` in a virtual set, seen by `camera`. Things further
    /// away move less. `None` once the camera has gone past it.
    #[must_use]
    pub fn seen_by(self, camera: Self, distance: f32) -> Option<Self> {
        let left = distance - 1.0 + 1.0 / camera.scale;
        if left < 0.01 {
            return None;
        }
        let scale = distance / left;
        Some(Self {
            x: self.x * scale + camera.x / camera.scale / left,
            y: self.y * scale + camera.y / camera.scale / left,
            scale: self.scale * scale,
            ..self
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Action, InputId, InputLayer, Show, VideoFormat};

    const SET: InputId = InputId(1);

    fn show() -> Show {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        for source in [
            InputSource::VirtualSet {
                set: VirtualSet::default(),
            },
            InputSource::Color { color: Rgba::BLACK },
        ] {
            let name = "Set".into();
            show.apply(Action::AddInput { name, source }).unwrap();
        }
        show
    }

    fn go(shot: &str) -> Action {
        Action::RecallShot {
            input: SET,
            name: shot.into(),
            duration_ms: 0,
        }
    }

    #[test]
    fn far_things_move_less_than_near_ones() {
        let placed = Transform {
            x: 0.1,
            scale: 0.5,
            ..Transform::IDENTITY
        };
        let camera = Transform {
            x: 0.3,
            y: 0.2,
            scale: 2.0,
            ..Transform::IDENTITY
        };
        let seen = |distance| placed.seen_by(camera, distance).unwrap();
        let same = |a: f32, b: f32| (a - b).abs() < 1e-6;
        // People move exactly as in a flat picture.
        assert!(same(seen(1.0).x, 0.1 * 2.0 + 0.3) && same(seen(1.0).y, 0.2));
        assert!(same(seen(1.0).scale, 1.0));
        let scales = [0.6, 1.0, 2.0, 100.0].map(|d| seen(d).scale);
        assert!(scales.is_sorted_by(|a, b| a > b));
        assert!((seen(100.0).x - 0.1).abs() < 0.01);
        assert_eq!(placed.seen_by(camera, 0.5), None);
        for distance in [0.3, 1.0, 5.0] {
            let still = placed.seen_by(Transform::IDENTITY, distance).unwrap();
            assert!(same(still.x, placed.x) && same(still.scale, placed.scale));
        }
    }

    #[test]
    fn a_shot_moves_the_camera_and_not_the_picture() {
        let mut show = show();
        show.apply(Action::SetProgram { input: SET }).unwrap();
        show.apply(go("Close")).unwrap();
        let input = show.input(SET).unwrap();
        assert!(input.transform.scale > 1.0);
        let shown = show.program_composition().layers[0].transform;
        assert_eq!(shown, Transform::IDENTITY);
    }

    #[test]
    fn another_angle_is_an_input_of_its_own() {
        let mut show = show();
        let layers = vec![InputLayer::new(InputId(2), Transform::IDENTITY)];
        show.apply(Action::SetLayers {
            input: SET,
            layers: layers.clone(),
        })
        .unwrap();
        show.apply(Action::AddShotInput {
            input: SET,
            shot: "Left".into(),
            name: "Left".into(),
        })
        .unwrap();
        show.apply(go("Close")).unwrap();
        let left = show.inputs().last().unwrap();
        assert_eq!(left.source, show.input(SET).unwrap().source);
        assert_eq!(left.layers, layers);
        assert_eq!(left.transform, left.shots[2].transform);
    }

    #[test]
    fn distances_are_checked_and_saved() {
        let mut show = show();
        let layer = |distance| InputLayer {
            distance,
            ..InputLayer::new(InputId(2), Transform::IDENTITY)
        };
        let set = |distance| Action::SetLayers {
            input: SET,
            layers: vec![layer(distance)],
        };
        for bad in [0.0, -1.0, f32::NAN, 101.0] {
            assert!(show.apply(set(bad)).is_err());
        }
        show.apply(set(1.9)).unwrap();
        let file = show.to_show_file();
        let show = Show::from_show_file(&file).unwrap();
        assert_eq!(show.input(SET).unwrap().layers, [layer(1.9)]);
        assert_eq!(show.to_show_file(), file);
        assert!(Show::from_show_file(&file.replace("1.9", "0.0")).is_err());
    }
}
