use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::bus::{Buses, are_channels};
use crate::data::{Data, valid_sources};
use crate::script::Scripts;
use crate::stinger::can_sting;
use crate::{
    CustomTransition, CustomTransitions, DataSource, Input, InputId, InputSource, Multiview,
    OutputBuses, OverlayEffect, RundownItem, Scene, Screen, ScreenSource, Script, Show, Stingers,
    TransitionButton, Trigger, Variable, VideoFormat,
};

/// Current show file format version.
pub const SHOW_FILE_VERSION: u32 = 1;

#[derive(Debug, Error)]
pub enum ShowFileError {
    #[error("show file is not valid JSON: {0}")]
    Parse(#[from] serde_json::Error),
    #[error("show file version {found} is not supported (expected {SHOW_FILE_VERSION})")]
    UnsupportedVersion { found: u32 },
    #[error("show file has an invalid video format")]
    InvalidFormat,
    #[error("show file contains {0} more than once")]
    DuplicateInput(InputId),
    #[error("show file references {0}, which is not defined")]
    UnknownInput(InputId),
    #[error("{0} has an out-of-range transform")]
    InvalidTransform(InputId),
    #[error("{0} has an invalid shot")]
    InvalidShot(InputId),
    #[error("{0} has an out-of-range audio setting")]
    InvalidAudio(InputId),
    #[error("{0} has an out-of-range colour or key setting")]
    InvalidLook(InputId),
    #[error("{0} has an effect without a name, with too much code or a wrong amount")]
    InvalidEffect(InputId),
    #[error("{0} has an invalid title")]
    InvalidTitle(InputId),
    #[error("{0} has an invalid graphic")]
    InvalidGraphic(InputId),
    #[error("{0} has an invalid playlist")]
    InvalidPlaylist(InputId),
    #[error("{0} has an invalid guest key")]
    InvalidGuest(InputId),
    #[error("{0} is its own backup")]
    InvalidBackup(InputId),
    #[error("{0} has a camera without a valid address")]
    InvalidPtz(InputId),
    #[error("{0} has an empty name")]
    EmptyName(InputId),
    #[error("next_id {next_id} must be greater than every input id")]
    InvalidNextId { next_id: u32 },
    #[error("scene {0:?} is not valid or saved twice")]
    InvalidScene(String),
    #[error("show file has too many transition buttons or one that is too long")]
    InvalidTransitionButtons,
    #[error("a stinger is out of range or its input is not a clip")]
    InvalidStinger,
    #[error("a data source is not valid or saved twice")]
    InvalidData,
    #[error("{0} has channels a sound device cannot have")]
    InvalidChannels(InputId),
    #[error("a bus fader, device or left out input is not allowed")]
    InvalidBus,
    #[error("an overlay effect is not allowed")]
    InvalidOverlayEffect,
    #[error("a show can have up to 1000 overlay channels")]
    TooManyOverlays,
    #[error("multiview: {0}")]
    InvalidMultiview(String),
    #[error("layers: {0}")]
    InvalidLayers(String),
    #[error("a custom transition has no name or too much code")]
    InvalidCustomTransition,
    #[error("a script is not valid or saved twice")]
    InvalidScript,
    #[error("rundown: {0}")]
    InvalidRundown(String),
    #[error("a variable needs a name without spaces around it")]
    InvalidVariable,
    #[error("trigger {name:?}: {reason}")]
    InvalidTrigger { name: String, reason: String },
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ShowFile {
    mixora_show: u32,
    format: VideoFormat,
    inputs: Vec<Input>,
    preview: Option<InputId>,
    program: Option<InputId>,
    #[serde(default)]
    overlays: Vec<Option<InputId>>,
    #[serde(default, skip_serializing_if = "all_default")]
    overlay_effects: Vec<OverlayEffect>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    scenes: Vec<Scene>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    triggers: Vec<Trigger>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    scripts: Vec<Script>,
    #[serde(default, skip_serializing_if = "is_default")]
    variables: BTreeMap<String, Variable>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    rundown: Vec<RundownItem>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    data: Vec<DataSource>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    transition_buttons: Vec<TransitionButton>,
    #[serde(default, skip_serializing_if = "is_default")]
    stingers: Stingers,
    #[serde(default, skip_serializing_if = "is_default")]
    custom_transitions: CustomTransitions,
    #[serde(default, skip_serializing_if = "is_default")]
    buses: Buses,
    #[serde(default, skip_serializing_if = "is_default")]
    output_buses: OutputBuses,
    // Which display a screen fills belongs to one computer, so it is not saved.
    #[serde(default, skip_serializing_if = "is_default")]
    screens: [ScreenSource; Screen::COUNT],
    #[serde(default, skip_serializing_if = "is_default")]
    multiview: Multiview,
    next_id: u32,
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

fn all_default<T: Default + PartialEq>(values: &[T]) -> bool {
    values.iter().all(is_default)
}

#[derive(Deserialize)]
struct VersionProbe {
    mixora_show: u32,
}

impl Show {
    /// Serializes the persistent part of the show as pretty JSON.
    /// A running transition is not saved; the file captures the settled state.
    pub fn to_show_file(&self) -> String {
        let file = ShowFile {
            mixora_show: SHOW_FILE_VERSION,
            format: self.format,
            inputs: self.settled_inputs(),
            preview: self.preview,
            program: self.program,
            overlays: self.overlays.clone(),
            overlay_effects: self.overlay_effects.clone(),
            scenes: self.scenes.clone(),
            triggers: self.triggers.clone(),
            scripts: self.scripts.saved.clone(),
            variables: self.variables.clone(),
            rundown: self.rundown.items.clone(),
            data: self.data.iter().map(|d| d.source.clone()).collect(),
            transition_buttons: self.transition_buttons.clone(),
            stingers: self.stingers,
            custom_transitions: self.custom_transitions.clone(),
            buses: self.buses.clone(),
            output_buses: self.output_buses,
            screens: self.screens.map(|s| s.source),
            multiview: self.multiview.clone(),
            next_id: self.next_id,
        };
        serde_json::to_string_pretty(&file).expect("show file serialization cannot fail")
    }

    fn settled_inputs(&self) -> Vec<Input> {
        let mut inputs = self.inputs.clone();
        for input in &mut inputs {
            input.transform = self.settled(input.id);
            if let Some(mix) = input.source.mix_mut() {
                *mix = mix.settled();
            }
        }
        inputs
    }

    /// Parses and validates a show file. Untrusted input: every reference is checked.
    pub fn from_show_file(text: &str) -> Result<Self, ShowFileError> {
        let probe: VersionProbe = serde_json::from_str(text)?;
        if probe.mixora_show != SHOW_FILE_VERSION {
            return Err(ShowFileError::UnsupportedVersion {
                found: probe.mixora_show,
            });
        }
        let mut file: ShowFile = serde_json::from_str(text)?;
        if !file.format.is_valid() {
            return Err(ShowFileError::InvalidFormat);
        }
        let mut ids = HashSet::with_capacity(file.inputs.len());
        for input in &file.inputs {
            if !ids.insert(input.id) {
                return Err(ShowFileError::DuplicateInput(input.id));
            }
            check_input(input)?;
            if input.id.0 >= file.next_id {
                return Err(ShowFileError::InvalidNextId {
                    next_id: file.next_id,
                });
            }
        }
        crate::layers::check_layers(&file.inputs)
            .map_err(|e| ShowFileError::InvalidLayers(e.to_string()))?;
        for id in [file.preview, file.program]
            .into_iter()
            .chain(file.overlays.iter().copied())
            .flatten()
            .chain(file.screens.into_iter().filter_map(ScreenSource::input))
            .chain(file.inputs.iter().filter_map(|i| i.backup))
        {
            if !ids.contains(&id) {
                return Err(ShowFileError::UnknownInput(id));
            }
        }
        check_automation(&file.scenes, &file.triggers)?;
        if file
            .variables
            .keys()
            .any(|name| name.is_empty() || name.trim() != name)
        {
            return Err(ShowFileError::InvalidVariable);
        }
        crate::rundown::check_rundown(&file.rundown)
            .map_err(|e| ShowFileError::InvalidRundown(e.to_string()))?;
        if !valid_sources(&file.data) {
            return Err(ShowFileError::InvalidData);
        }
        if !TransitionButton::all_valid(&file.transition_buttons) {
            return Err(ShowFileError::InvalidTransitionButtons);
        }
        cue_stingers(&file.stingers, &mut file.inputs)?;
        if !file
            .custom_transitions
            .iter()
            .flatten()
            .all(CustomTransition::is_valid)
        {
            return Err(ShowFileError::InvalidCustomTransition);
        }
        if !file.overlay_effects.iter().all(|e| e.is_valid()) {
            return Err(ShowFileError::InvalidOverlayEffect);
        }
        if !file.buses.iter().all(|(bus, s)| s.suit(*bus, &file.inputs)) {
            return Err(ShowFileError::InvalidBus);
        }
        let mut show = Self::new(file.format).map_err(|_| ShowFileError::InvalidFormat)?;
        show.inputs = file.inputs;
        show.preview = file.preview;
        show.program = file.program;
        let channels = file.overlays.len().max(file.overlay_effects.len());
        if channels > OverlayEffect::MAX_CHANNELS {
            return Err(ShowFileError::TooManyOverlays);
        }
        show.overlays = file.overlays;
        show.overlay_effects = file.overlay_effects;
        show.add_overlays(channels.max(OverlayEffect::CHANNELS));
        show.scenes = file.scenes;
        show.triggers = file.triggers;
        show.scripts = Scripts::new(file.scripts).ok_or(ShowFileError::InvalidScript)?;
        show.variables = file.variables;
        show.rundown.items = file.rundown;
        show.data = file.data.into_iter().map(Data::new).collect();
        show.transition_buttons = file.transition_buttons;
        show.stingers = file.stingers;
        show.custom_transitions = file.custom_transitions;
        show.buses = file.buses;
        show.output_buses = file.output_buses;
        show.screens = file.screens.map(|source| Screen {
            source,
            display: None,
        });
        show.next_id = file.next_id;
        show.set_multiview(file.multiview)
            .map_err(|e| ShowFileError::InvalidMultiview(e.to_string()))?;
        Ok(show)
    }
}

fn check_input(input: &Input) -> Result<(), ShowFileError> {
    if input.name.trim().is_empty() {
        return Err(ShowFileError::EmptyName(input.id));
    }
    if input.backup == Some(input.id) {
        return Err(ShowFileError::InvalidBackup(input.id));
    }
    if input.ptz.as_ref().is_some_and(|c| c.target().is_none()) {
        return Err(ShowFileError::InvalidPtz(input.id));
    }
    if !input.transform.is_valid() {
        return Err(ShowFileError::InvalidTransform(input.id));
    }
    if !crate::shot::valid_shots(&input.shots) {
        return Err(ShowFileError::InvalidShot(input.id));
    }
    if !input.audio.is_valid() {
        return Err(ShowFileError::InvalidAudio(input.id));
    }
    if !input.color.is_valid() || !input.key.is_valid() {
        return Err(ShowFileError::InvalidLook(input.id));
    }
    if input.effect.as_ref().is_some_and(|e| !e.is_valid()) {
        return Err(ShowFileError::InvalidEffect(input.id));
    }
    if matches!(&input.source, InputSource::Title { title } if !title.is_valid()) {
        return Err(ShowFileError::InvalidTitle(input.id));
    }
    if matches!(&input.source, InputSource::Graphic { graphic } if !graphic.is_valid()) {
        return Err(ShowFileError::InvalidGraphic(input.id));
    }
    if matches!(&input.source, InputSource::Playlist { playlist, .. } if !playlist.is_valid()) {
        return Err(ShowFileError::InvalidPlaylist(input.id));
    }
    if matches!(&input.source, InputSource::Guest { key, .. } if !InputSource::is_valid_guest_key(key))
    {
        return Err(ShowFileError::InvalidGuest(input.id));
    }
    if matches!(&input.source, InputSource::AudioDevice { channels, .. } if !are_channels(channels))
    {
        return Err(ShowFileError::InvalidChannels(input.id));
    }
    Ok(())
}

fn check_automation(scenes: &[Scene], triggers: &[Trigger]) -> Result<(), ShowFileError> {
    let mut names = HashSet::new();
    for scene in scenes {
        if !scene.is_valid() || !names.insert(&scene.name) {
            return Err(ShowFileError::InvalidScene(scene.name.clone()));
        }
    }
    let mut names = HashSet::new();
    for trigger in triggers {
        let fail = |reason: String| ShowFileError::InvalidTrigger {
            name: trigger.name.clone(),
            reason,
        };
        trigger.validate().map_err(|e| fail(e.to_string()))?;
        if !names.insert(&trigger.name) {
            return Err(fail("saved twice".into()));
        }
    }
    Ok(())
}

/// Checks the stingers and leaves their clips waiting.
fn cue_stingers(stingers: &Stingers, inputs: &mut [Input]) -> Result<(), ShowFileError> {
    for stinger in stingers.iter().flatten() {
        let clip = inputs.iter_mut().find(|i| i.id == stinger.input);
        let clip = clip.ok_or(ShowFileError::UnknownInput(stinger.input))?;
        if !stinger.is_valid() || !can_sting(&clip.source) {
            return Err(ShowFileError::InvalidStinger);
        }
        if let InputSource::Video { playback, .. } | InputSource::ImageSequence { playback, .. } =
            &mut clip.source
        {
            playback.playing = false;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Action, InputSource, Rgba, TestPattern, TransitionKind};

    fn sample() -> Show {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        show.apply(Action::AddInput {
            name: "Bars".into(),
            source: InputSource::TestPattern {
                pattern: TestPattern::ColorBars,
            },
        })
        .unwrap();
        show.apply(Action::AddInput {
            name: "Black".into(),
            source: InputSource::Color { color: Rgba::BLACK },
        })
        .unwrap();
        show.apply(Action::SetProgram { input: InputId(1) })
            .unwrap();
        show.apply(Action::SetPreview { input: InputId(2) })
            .unwrap();
        show
    }

    #[test]
    fn round_trips() {
        let show = sample();
        let loaded = Show::from_show_file(&show.to_show_file()).unwrap();
        assert_eq!(loaded, show);
    }

    #[test]
    fn saving_a_loaded_file_changes_nothing() {
        let text = sample().to_show_file();
        let again = Show::from_show_file(&text).unwrap().to_show_file();
        assert_eq!(again, text);
        assert!(
            text.lines().count() > 10,
            "one value per line keeps diffs small"
        );
    }

    #[test]
    fn file_is_readable_text() {
        let text = sample().to_show_file();
        assert!(text.contains("\"mixora_show\": 1"));
        assert!(text.contains("\"name\": \"Bars\""));
        assert!(text.contains("\"type\": \"test_pattern\""));
    }

    #[test]
    fn running_transition_is_not_saved() {
        let mut show = sample();
        show.apply(Action::Transition {
            kind: TransitionKind::Fade,
            duration_ms: 1000,
        })
        .unwrap();
        let loaded = Show::from_show_file(&show.to_show_file()).unwrap();
        assert!(loaded.transition().is_none());
        assert_eq!(loaded.program(), Some(InputId(1)));
    }

    fn edit(f: impl FnOnce(&mut serde_json::Value)) -> String {
        let mut v: serde_json::Value = serde_json::from_str(&sample().to_show_file()).unwrap();
        f(&mut v);
        v.to_string()
    }

    #[test]
    fn rejects_future_versions() {
        let text = edit(|v| v["mixora_show"] = 2.into());
        assert!(matches!(
            Show::from_show_file(&text),
            Err(ShowFileError::UnsupportedVersion { found: 2 })
        ));
    }

    #[test]
    fn rejects_dangling_references() {
        let text = edit(|v| v["program"] = 99.into());
        assert!(matches!(
            Show::from_show_file(&text),
            Err(ShowFileError::UnknownInput(InputId(99)))
        ));
    }

    #[test]
    fn rejects_duplicate_ids() {
        let text = edit(|v| v["inputs"][1]["id"] = 1.into());
        assert!(matches!(
            Show::from_show_file(&text),
            Err(ShowFileError::DuplicateInput(InputId(1)))
        ));
    }

    #[test]
    fn rejects_next_id_that_would_reuse_ids() {
        let text = edit(|v| v["next_id"] = 2.into());
        assert!(matches!(
            Show::from_show_file(&text),
            Err(ShowFileError::InvalidNextId { next_id: 2 })
        ));
    }

    #[test]
    fn rejects_invalid_transform_and_accepts_missing_one() {
        let bad = edit(|v| v["inputs"][0]["transform"]["scale"] = 0.into());
        assert!(matches!(
            Show::from_show_file(&bad),
            Err(ShowFileError::InvalidTransform(InputId(1)))
        ));
        let missing = edit(|v| {
            v["inputs"][0].as_object_mut().unwrap().remove("transform");
        });
        assert_eq!(Show::from_show_file(&missing).unwrap(), sample());
    }

    #[test]
    fn rejects_invalid_look() {
        for (field, value) in [
            ("color", serde_json::json!({"contrast": 9.0})),
            (
                "key",
                serde_json::json!({"type": "luma", "low": 0.9, "high": 0.1}),
            ),
        ] {
            let bad = edit(|v| v["inputs"][0][field] = value);
            assert!(matches!(
                Show::from_show_file(&bad),
                Err(ShowFileError::InvalidLook(InputId(1)))
            ));
        }
    }

    #[test]
    fn rejects_invalid_format_and_unknown_fields() {
        let zero = edit(|v| v["format"]["frame_rate"]["den"] = 0.into());
        assert!(matches!(
            Show::from_show_file(&zero),
            Err(ShowFileError::InvalidFormat)
        ));
        let extra = edit(|v| v["surprise"] = true.into());
        assert!(matches!(
            Show::from_show_file(&extra),
            Err(ShowFileError::Parse(_))
        ));
    }

    #[test]
    fn rejects_invalid_audio_and_accepts_missing_one() {
        let bad = edit(|v| v["inputs"][1]["audio"]["gain_db"] = 50.into());
        assert!(matches!(
            Show::from_show_file(&bad),
            Err(ShowFileError::InvalidAudio(InputId(2)))
        ));
        let missing = edit(|v| {
            v["inputs"][1].as_object_mut().unwrap().remove("audio");
        });
        assert_eq!(Show::from_show_file(&missing).unwrap(), sample());
    }

    #[test]
    fn opens_a_show_saved_before_overlays() {
        let old = r#"{
          "mixora_show": 1,
          "format": {"width": 1920, "height": 1080, "frame_rate": {"num": 60, "den": 1}},
          "inputs": [
            {"id": 3, "name": "Bars", "source": {"type": "test_pattern", "pattern": "color_bars"}},
            {"id": 7, "name": "Black", "source": {"type": "color", "color": [0, 0, 0, 255]}}
          ],
          "preview": 7,
          "program": 3,
          "next_id": 9
        }"#;
        let show = Show::from_show_file(old).unwrap();
        assert_eq!(show.overlays(), [None; 8]);
        assert_eq!(show.program(), Some(InputId(3)));
        assert_eq!(show.preview(), Some(InputId(7)));
        let saved = show.to_show_file();
        assert_eq!(Show::from_show_file(&saved).unwrap(), show);
    }

    #[test]
    fn edits_survive_a_reload_and_ids_are_never_reused() {
        let mut show = sample();
        let transform = crate::Transform {
            scale: 0.5,
            x: -0.25,
            ..Default::default()
        };
        let audio = crate::AudioChannel {
            gain_db: -6.0,
            muted: true,
            follow_video: true,
            delay_ms: 120,
            eq: crate::Equalizer {
                low_db: -3.0,
                ..Default::default()
            },
            gate_db: Some(-50.0),
            compressor: Some(crate::Compressor::default()),
            ..Default::default()
        };
        let color = crate::ColorCorrection {
            saturation: 0.0,
            ..Default::default()
        };
        for action in [
            Action::RemoveInput { input: InputId(2) },
            Action::AddInput {
                name: "Red".into(),
                source: InputSource::Color { color: Rgba::BLACK },
            },
            Action::SetTransform {
                input: InputId(3),
                transform,
            },
            Action::SetAudio {
                input: InputId(3),
                audio,
            },
            Action::SetColor {
                input: InputId(3),
                color,
            },
            Action::SetKey {
                input: InputId(3),
                key: crate::Key::GREEN_SCREEN,
            },
            Action::SetPreview { input: InputId(3) },
            Action::SetOverlay {
                channel: 2,
                input: Some(InputId(1)),
            },
        ] {
            show.apply(action).unwrap();
        }
        let mut loaded = Show::from_show_file(&show.to_show_file()).unwrap();
        assert_eq!(loaded, show);
        let input = loaded.input(InputId(3)).unwrap();
        assert_eq!((input.transform, input.audio), (transform, audio));
        assert_eq!((input.color, input.key), (color, crate::Key::GREEN_SCREEN));
        assert_eq!(loaded.preview(), Some(InputId(3)));
        loaded
            .apply(Action::AddInput {
                name: "Next".into(),
                source: InputSource::Color { color: Rgba::BLACK },
            })
            .unwrap();
        assert!(loaded.input(InputId(4)).is_some());
    }

    #[test]
    fn running_outputs_and_stream_keys_stay_out_of_the_file() {
        let idle = sample().to_show_file();
        let mut show = sample();
        show.apply(Action::StartStreaming {
            destinations: vec!["rtmp://example.test/live/secret-key".into()],
        })
        .unwrap();
        show.apply(Action::StartRecording {
            path: "take-one.mp4".into(),
            codec: crate::Codec::H264,
        })
        .unwrap();
        assert_eq!(show.to_show_file(), idle);
        let loaded = Show::from_show_file(&show.to_show_file()).unwrap();
        assert_eq!(loaded.outputs(), sample().outputs());
    }
}
