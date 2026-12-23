use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::show::valid_name;
use crate::{Action, ActionError, ColorCorrection, Event, InputId, Key, Show, Transform};

/// The longest a trigger may wait before running.
const MAX_DELAY_MS: u32 = 24 * 60 * 60 * 1000;

/// A saved shot: what is on air and in preview, and how those inputs look.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scene {
    pub name: String,
    pub preview: Option<InputId>,
    pub program: Option<InputId>,
    /// By channel. Channels that are not listed keep what they show on recall.
    pub overlays: BTreeMap<usize, Option<InputId>>,
    pub looks: Vec<Look>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Look {
    pub input: InputId,
    pub transform: Transform,
    pub color: ColorCorrection,
    pub key: Key,
}

impl Scene {
    pub(crate) fn is_valid(&self) -> bool {
        !self.name.trim().is_empty()
            && self.overlays.keys().all(|c| (1..=8).contains(c))
            && self
                .looks
                .iter()
                .all(|l| l.transform.is_valid() && l.color.is_valid() && l.key.is_valid())
    }
}

/// Runs actions when an event happens, or on request when `when` is empty.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trigger {
    pub name: String,
    /// Fields an event must have, such as `{"event": "program_changed", "to": 2}`.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub when: Map<String, Value>,
    /// An event with these fields stops the trigger while it is waiting.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub cancel_when: Map<String, Value>,
    #[serde(default)]
    pub delay_ms: u32,
    pub actions: Vec<Action>,
}

impl Trigger {
    pub(crate) fn validate(&self) -> Result<(), ActionError> {
        if self.name.trim().is_empty() {
            return Err(ActionError::EmptyName);
        }
        if self.delay_ms > MAX_DELAY_MS {
            return Err(ActionError::InvalidDelay);
        }
        for pattern in [&self.when, &self.cancel_when] {
            if !pattern.is_empty() && !names_an_event(pattern) {
                return Err(ActionError::UnknownEvent);
            }
        }
        self.actions.iter().try_for_each(|action| match action {
            // Show files are shared, and destinations hold stream keys.
            Action::StartStreaming { destinations } if !destinations.is_empty() => {
                Err(ActionError::StreamKeyInTrigger)
            }
            Action::SetTrigger { trigger } => trigger.validate(),
            _ => Ok(()),
        })
    }
}

fn names_an_event(pattern: &Map<String, Value>) -> bool {
    let Some(name) = pattern.get("event").and_then(Value::as_str) else {
        return false;
    };
    match serde_json::from_value::<Event>(serde_json::json!({ "event": name })) {
        Ok(_) => true,
        Err(e) => !e.to_string().starts_with("unknown variant"),
    }
}

/// Whether `event` has every field of `pattern`.
fn matches(pattern: &Map<String, Value>, event: &Map<String, Value>) -> bool {
    !pattern.is_empty()
        && pattern
            .iter()
            .all(|(field, wanted)| match (wanted, event.get(field)) {
                (Value::Object(wanted), Some(Value::Object(found))) => matches(wanted, found),
                (wanted, found) => found == Some(wanted),
            })
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Waiting {
    trigger: String,
    frames: u64,
}

impl Show {
    pub fn scenes(&self) -> &[Scene] {
        &self.scenes
    }

    pub fn triggers(&self) -> &[Trigger] {
        &self.triggers
    }

    pub(crate) fn save_scene(
        &mut self,
        name: String,
        keep_overlays: &[usize],
    ) -> Result<Vec<Event>, ActionError> {
        let name = valid_name(name)?;
        self.ensure_idle()?;
        if keep_overlays.iter().any(|c| !(1..=8).contains(c)) {
            return Err(ActionError::InvalidOverlay);
        }
        let overlays: BTreeMap<_, _> = (1..)
            .zip(self.overlays)
            .filter(|(channel, _)| !keep_overlays.contains(channel))
            .collect();
        let used: Vec<InputId> = [self.preview, self.program]
            .into_iter()
            .chain(overlays.values().copied())
            .flatten()
            .collect();
        let looks = self
            .inputs
            .iter()
            .filter(|i| used.contains(&i.id))
            .map(|i| Look {
                input: i.id,
                transform: i.transform,
                color: i.color,
                key: i.key,
            })
            .collect();
        let scene = Scene {
            name: name.clone(),
            preview: self.preview,
            program: self.program,
            overlays,
            looks,
        };
        match self.scenes.iter_mut().find(|s| s.name == name) {
            Some(saved) => *saved = scene,
            None => self.scenes.push(scene),
        }
        Ok(vec![Event::SceneSaved { name }])
    }

    pub(crate) fn recall_scene(&mut self, name: String) -> Result<Vec<Event>, ActionError> {
        self.ensure_idle()?;
        let scene = self
            .scenes
            .iter()
            .find(|s| s.name == name)
            .cloned()
            .ok_or_else(|| ActionError::UnknownScene(name.clone()))?;
        // Check everything first, so a missing source leaves the live shot alone.
        for id in [scene.preview, scene.program]
            .into_iter()
            .chain(scene.overlays.values().copied())
            .flatten()
            .chain(scene.looks.iter().map(|l| l.input))
        {
            self.ensure_exists(id)?;
        }
        let mut events = Vec::new();
        for look in scene.looks {
            events.extend(self.set_transform(look.input, look.transform)?);
            events.extend(self.set_color(look.input, look.color)?);
            events.extend(self.set_key(look.input, look.key)?);
        }
        for (channel, input) in scene.overlays {
            events.extend(self.set_overlay(channel, input)?);
        }
        if self.program != scene.program {
            let from = std::mem::replace(&mut self.program, scene.program);
            events.push(Event::ProgramChanged {
                from,
                to: scene.program,
            });
        }
        if self.preview != scene.preview {
            let from = std::mem::replace(&mut self.preview, scene.preview);
            events.push(Event::PreviewChanged {
                from,
                to: scene.preview,
            });
        }
        events.push(Event::SceneRecalled { name });
        Ok(events)
    }

    pub(crate) fn remove_scene(&mut self, name: String) -> Result<Vec<Event>, ActionError> {
        let index = self
            .scenes
            .iter()
            .position(|s| s.name == name)
            .ok_or_else(|| ActionError::UnknownScene(name.clone()))?;
        self.scenes.remove(index);
        Ok(vec![Event::SceneRemoved { name }])
    }

    pub(crate) fn set_trigger(&mut self, mut trigger: Trigger) -> Result<Vec<Event>, ActionError> {
        trigger.validate()?;
        trigger.name = valid_name(trigger.name)?;
        let name = trigger.name.clone();
        match self.triggers.iter_mut().find(|t| t.name == name) {
            Some(saved) if *saved == trigger => return Ok(Vec::new()),
            Some(saved) => *saved = trigger,
            None => self.triggers.push(trigger),
        }
        self.waiting.retain(|w| w.trigger != name);
        Ok(vec![Event::TriggerSaved { name }])
    }

    pub(crate) fn remove_trigger(&mut self, name: String) -> Result<Vec<Event>, ActionError> {
        let index = self.trigger_index(&name)?;
        self.triggers.remove(index);
        self.waiting.retain(|w| w.trigger != name);
        Ok(vec![Event::TriggerRemoved { name }])
    }

    pub(crate) fn run_trigger(&mut self, name: &str) -> Result<Vec<Event>, ActionError> {
        let index = self.trigger_index(name)?;
        self.start_waiting(index);
        Ok(Vec::new())
    }

    pub(crate) fn cancel_triggers(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.waiting)
            .into_iter()
            .map(|w| Event::TriggerCancelled { name: w.trigger })
            .collect()
    }

    fn trigger_index(&self, name: &str) -> Result<usize, ActionError> {
        self.triggers
            .iter()
            .position(|t| t.name == name)
            .ok_or_else(|| ActionError::UnknownTrigger(name.to_owned()))
    }

    // Starting again restarts the delay, so only the latest event runs the trigger.
    fn start_waiting(&mut self, index: usize) {
        let trigger = &self.triggers[index];
        let frames = match trigger.delay_ms {
            0 => 0,
            ms => u64::from(self.format.frame_rate.frames_for_millis(ms)),
        };
        let waiting = Waiting {
            trigger: trigger.name.clone(),
            frames,
        };
        self.waiting.retain(|w| w.trigger != waiting.trigger);
        self.waiting.push(waiting);
    }

    /// Starts the triggers that `events` match. Returns the ones the events cancelled.
    pub fn observe(&mut self, events: &[Event]) -> Vec<Event> {
        let mut cancelled = Vec::new();
        if self.triggers.is_empty() {
            return cancelled;
        }
        for event in events {
            let Ok(Value::Object(event)) = serde_json::to_value(event) else {
                continue;
            };
            for index in 0..self.triggers.len() {
                let trigger = &self.triggers[index];
                if matches(&trigger.cancel_when, &event) {
                    let name = trigger.name.clone();
                    if let Some(at) = self.waiting.iter().position(|w| w.trigger == name) {
                        self.waiting.remove(at);
                        cancelled.push(Event::TriggerCancelled { name });
                    }
                }
                if matches(&self.triggers[index].when, &event) {
                    self.start_waiting(index);
                }
            }
        }
        cancelled
    }

    /// Triggers whose delay is over, oldest first. Each is returned once.
    pub fn take_due_triggers(&mut self) -> Vec<Trigger> {
        let (due, waiting) = std::mem::take(&mut self.waiting)
            .into_iter()
            .partition::<Vec<_>, _>(|w| w.frames == 0);
        self.waiting = waiting;
        due.iter()
            .filter_map(|w| self.triggers.iter().find(|t| t.name == w.trigger).cloned())
            .collect()
    }

    pub(crate) fn advance_triggers(&mut self) {
        for waiting in &mut self.waiting {
            waiting.frames = waiting.frames.saturating_sub(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::{InputSource, Rgba, TransitionKind, VideoFormat};

    fn show(inputs: u32) -> Show {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        for n in 1..=inputs {
            show.apply(Action::AddInput {
                name: format!("Input {n}"),
                source: InputSource::Color { color: Rgba::BLACK },
            })
            .unwrap();
        }
        show
    }

    fn overlay(channel: usize, input: Option<u32>) -> Action {
        Action::SetOverlay {
            channel,
            input: input.map(InputId),
        }
    }

    fn recall(name: &str) -> Action {
        Action::RecallScene { name: name.into() }
    }

    fn trigger(json: serde_json::Value) -> Action {
        Action::SetTrigger {
            trigger: serde_json::from_value(json).unwrap(),
        }
    }

    /// Applies an action the way the engine does, feeding its events to the triggers.
    fn act(show: &mut Show, action: Action) -> Vec<Event> {
        let events = show.apply(action).unwrap();
        show.observe(&events)
    }

    fn due(show: &mut Show) -> Vec<String> {
        show.take_due_triggers()
            .into_iter()
            .map(|t| t.name)
            .collect()
    }

    fn wait(show: &mut Show, frames: usize) -> Vec<String> {
        (0..frames)
            .flat_map(|_| {
                show.advance_frame();
                due(show)
            })
            .collect()
    }

    #[test]
    fn recall_restores_the_shot_and_leaves_kept_channels_alone() {
        let mut s = show(5);
        act(&mut s, Action::SetProgram { input: InputId(1) });
        act(&mut s, overlay(1, Some(3)));
        act(&mut s, overlay(2, Some(4)));
        act(&mut s, overlay(3, Some(5)));
        let small = Transform {
            scale: 0.5,
            ..Transform::IDENTITY
        };
        act(
            &mut s,
            Action::SetTransform {
                input: InputId(3),
                transform: small,
            },
        );
        act(
            &mut s,
            Action::SaveScene {
                name: "Interview".into(),
                keep_overlays: vec![3],
            },
        );

        let mut s = Show::from_show_file(&s.to_show_file()).unwrap();
        act(&mut s, Action::SetProgram { input: InputId(2) });
        act(&mut s, overlay(1, None));
        act(&mut s, overlay(2, Some(1)));
        act(&mut s, overlay(3, Some(2)));
        act(
            &mut s,
            Action::SetTransform {
                input: InputId(3),
                transform: Transform::IDENTITY,
            },
        );
        let events = s.apply(recall("Interview")).unwrap();
        assert_eq!(s.program(), Some(InputId(1)));
        assert_eq!(
            s.overlays()[..3],
            [Some(InputId(3)), Some(InputId(4)), Some(InputId(2))]
        );
        assert_eq!(s.input(InputId(3)).unwrap().transform, small);
        assert_eq!(
            events.last(),
            Some(&Event::SceneRecalled {
                name: "Interview".into()
            })
        );
    }

    #[test]
    fn recall_with_a_missing_source_changes_nothing() {
        let mut s = show(3);
        act(&mut s, Action::SetProgram { input: InputId(1) });
        act(&mut s, overlay(1, Some(3)));
        act(
            &mut s,
            Action::SaveScene {
                name: "A".into(),
                keep_overlays: vec![],
            },
        );
        act(&mut s, Action::RemoveInput { input: InputId(3) });
        act(&mut s, Action::SetProgram { input: InputId(2) });
        let mut s = Show::from_show_file(&s.to_show_file()).unwrap();
        let before = s.clone();
        assert_eq!(
            s.apply(recall("A")),
            Err(ActionError::UnknownInput(InputId(3)))
        );
        assert_eq!(s, before);
        assert_eq!(
            s.apply(recall("B")),
            Err(ActionError::UnknownScene("B".into()))
        );
    }

    fn lower_third() -> Action {
        trigger(json!({
            "name": "Lower third",
            "when": { "event": "program_changed", "to": 1 },
            "cancel_when": { "event": "program_changed", "from": 1 },
            "delay_ms": 1000,
            "actions": [{ "action": "set_overlay", "channel": 1, "input": 3 }],
        }))
    }

    #[test]
    fn only_the_latest_entry_runs_a_delayed_trigger() {
        let mut s = show(3);
        act(&mut s, lower_third());
        let cut_to = |input| Action::SetProgram {
            input: InputId(input),
        };
        act(&mut s, cut_to(1));
        assert_eq!(wait(&mut s, 30), [""; 0]);
        let cancelled = act(&mut s, cut_to(2));
        assert_eq!(
            cancelled,
            [Event::TriggerCancelled {
                name: "Lower third".into()
            }]
        );
        assert_eq!(wait(&mut s, 120), [""; 0], "the camera left program");
        act(&mut s, cut_to(1));
        assert_eq!(wait(&mut s, 30), [""; 0]);
        act(&mut s, cut_to(2));
        act(&mut s, cut_to(1));
        assert_eq!(wait(&mut s, 59), [""; 0], "the delay starts again on entry");
        assert_eq!(wait(&mut s, 200), ["Lower third"]);
    }

    #[test]
    fn waiting_triggers_can_be_cancelled_and_run_by_hand() {
        let mut s = show(3);
        act(&mut s, lower_third());
        let run = Action::RunTrigger {
            name: "Lower third".into(),
        };
        act(&mut s, run.clone());
        assert_eq!(s.apply(Action::CancelTriggers).unwrap().len(), 1);
        assert_eq!(wait(&mut s, 120), [""; 0]);
        act(&mut s, run);
        assert_eq!(wait(&mut s, 120), ["Lower third"]);
    }

    #[test]
    fn a_repeating_trigger_runs_once_per_round() {
        let mut s = show(2);
        act(
            &mut s,
            trigger(json!({
                "name": "Loop",
                "when": { "event": "overlay_changed", "channel": 1 },
                "actions": [{ "action": "run_trigger", "name": "Loop" }],
            })),
        );
        act(&mut s, overlay(2, Some(1)));
        assert!(due(&mut s).is_empty(), "another channel does not match");
        act(&mut s, overlay(1, Some(1)));
        for _ in 0..3 {
            let round = s.take_due_triggers();
            assert_eq!(round.len(), 1);
            act(&mut s, round[0].actions[0].clone());
        }
    }

    #[test]
    fn triggers_reject_typos_and_stream_keys() {
        let mut s = show(1);
        let bad = |when, actions| trigger(json!({ "name": "T", "when": when, "actions": actions }));
        assert_eq!(
            s.apply(bad(json!({ "event": "program_chnged" }), json!([]))),
            Err(ActionError::UnknownEvent)
        );
        assert_eq!(
            s.apply(bad(json!({ "to": 1 }), json!([]))),
            Err(ActionError::UnknownEvent)
        );
        let stream =
            json!([{ "action": "start_streaming", "destinations": ["rtmp://a/live/key"] }]);
        assert_eq!(
            s.apply(bad(json!({ "event": "trigger_ran" }), stream)),
            Err(ActionError::StreamKeyInTrigger)
        );
        assert_eq!(s.triggers(), []);
    }

    #[test]
    fn saved_triggers_and_scenes_survive_a_reload() {
        let mut s = show(3);
        act(&mut s, lower_third());
        act(
            &mut s,
            Action::SaveScene {
                name: "Wide".into(),
                keep_overlays: vec![],
            },
        );
        let text = s.to_show_file();
        let loaded = Show::from_show_file(&text).unwrap();
        assert_eq!(loaded, s);
        assert_eq!(loaded.to_show_file(), text);
        let broken = text.replace("\"program_changed\"", "\"program_chnged\"");
        assert!(Show::from_show_file(&broken).is_err());
    }

    #[test]
    fn scenes_wait_for_a_transition_to_end() {
        let mut s = show(2);
        act(&mut s, Action::SetPreview { input: InputId(1) });
        act(
            &mut s,
            Action::SaveScene {
                name: "A".into(),
                keep_overlays: vec![],
            },
        );
        act(
            &mut s,
            Action::Transition {
                kind: TransitionKind::Fade,
                duration_ms: 500,
            },
        );
        assert_eq!(s.apply(recall("A")), Err(ActionError::TransitionInProgress));
    }
}
