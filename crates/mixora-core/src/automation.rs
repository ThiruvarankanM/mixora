use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::overlay::overlay_index;
use crate::rundown::check_rundown;
use crate::show::valid_name;
use crate::{
    Action, ActionError, ColorCorrection, Condition, Event, InputId, InputLayer, Key, Mix, Sender,
    Show, Transform,
};

/// The longest a trigger may wait before running.
pub(crate) const MAX_DELAY_MS: u32 = 24 * 60 * 60 * 1000;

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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Look {
    pub input: InputId,
    pub transform: Transform,
    pub color: ColorCorrection,
    pub key: Key,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layers: Vec<InputLayer>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mix: Option<Mix>,
}

impl Scene {
    pub(crate) fn is_valid(&self) -> bool {
        !self.name.trim().is_empty()
            && self.overlays.keys().all(|&c| overlay_index(c).is_ok())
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
    /// Checked after the delay. The actions run only if all of these hold.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub only_if: Vec<Condition>,
    pub actions: Vec<Step>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Step {
    /// Time since the trigger ran.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub after_ms: u32,
    #[serde(flatten)]
    pub action: Action,
}

impl From<Action> for Step {
    fn from(action: Action) -> Self {
        Self {
            after_ms: 0,
            action,
        }
    }
}

#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_zero(ms: &u32) -> bool {
    *ms == 0
}

impl Trigger {
    pub(crate) fn validate(&self) -> Result<(), ActionError> {
        if self.name.trim().is_empty() {
            return Err(ActionError::EmptyName);
        }
        let steps = self.actions.iter().map(|s| s.after_ms);
        if steps.chain([self.delay_ms]).any(|ms| ms > MAX_DELAY_MS) {
            return Err(ActionError::InvalidDelay);
        }
        for pattern in [&self.when, &self.cancel_when] {
            if !pattern.is_empty() && !names_an_event(pattern) {
                return Err(ActionError::UnknownEvent);
            }
        }
        self.only_if.iter().try_for_each(Condition::validate)?;
        self.actions
            .iter()
            .try_for_each(|step| check_saved_action(&step.action))
    }
}

/// Show files are shared, and destinations hold stream keys.
pub(crate) fn check_saved_action(action: &Action) -> Result<(), ActionError> {
    match action {
        Action::StartStreaming { destinations } | Action::SetDestinations { destinations }
            if !destinations.is_empty() =>
        {
            Err(ActionError::StreamKeyInTrigger)
        }
        Action::SetTrigger { trigger } => trigger.validate(),
        Action::SetRundown { items } => check_rundown(items),
        _ => Ok(()),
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
                // 5 and 5.0 are the same number.
                (Value::Number(wanted), Some(Value::Number(found))) => {
                    wanted == found || wanted.as_f64() == found.as_f64()
                }
                (wanted, found) => found == Some(wanted),
            })
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Waiting {
    trigger: String,
    /// Frames since it was started.
    frames: u64,
    /// Actions already handed out; `None` until the delay is over.
    done: Option<usize>,
}

/// Actions to run on this frame.
#[derive(Debug, Clone, PartialEq)]
pub struct Due {
    pub trigger: String,
    /// The delay just ended, so these are the trigger's first actions.
    pub started: bool,
    /// A condition does not hold, so nothing runs.
    pub skipped: bool,
    pub actions: Vec<Action>,
}

/// A macro being recorded from what the operator does.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Macro {
    name: String,
    /// Frames since the first action.
    frames: u64,
    actions: Vec<Step>,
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
        for &channel in keep_overlays {
            overlay_index(channel)?;
        }
        let overlays: BTreeMap<_, _> = (1..)
            .zip(self.overlays.iter().copied())
            .filter(|(channel, _)| !keep_overlays.contains(channel))
            .collect();
        let on_screen = [self.preview, self.program]
            .into_iter()
            .chain(overlays.values().copied())
            .flatten();
        let used = self.shown(on_screen);
        let looks = self
            .inputs
            .iter()
            .filter(|i| used.contains(&i.id))
            .map(|i| Look {
                input: i.id,
                transform: self.settled(i.id),
                color: i.color,
                key: i.key,
                layers: i.layers.clone(),
                mix: i.source.mix().map(Mix::settled),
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
        let mixes = scene.looks.iter();
        let mixes: Vec<_> = mixes
            .filter_map(|l| Some((l.input, l.mix.clone()?)))
            .collect();
        // Check everything first, so a missing source leaves the live shot alone.
        for id in [scene.preview, scene.program]
            .into_iter()
            .chain(scene.overlays.values().copied())
            .flatten()
            .chain(scene.looks.iter().map(|l| l.input))
            .chain(mixes.iter().flat_map(|(_, mix)| mix.inputs()))
        {
            self.ensure_exists(id)?;
        }
        let layers = scene.looks.iter().map(|l| (l.input, l.layers.clone()));
        let before = self.inputs.clone();
        let mut events = self.restore_mixes(mixes);
        match self.replace_layers(layers.collect()) {
            Ok(changed) => events.extend(changed),
            Err(error) => {
                self.inputs = before;
                return Err(error);
            }
        }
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
        trigger.actions.sort_by_key(|step| step.after_ms);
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
        let waiting = Waiting {
            trigger: self.triggers[index].name.clone(),
            frames: 0,
            done: None,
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

    pub(crate) fn frames(&self, ms: u32) -> u64 {
        match ms {
            0 => 0,
            ms => u64::from(self.format.frame_rate.frames_for_millis(ms)),
        }
    }

    /// Actions of the rundown and triggers whose time has come. Each is returned once.
    pub fn take_due_actions(&mut self) -> Vec<Due> {
        let mut due: Vec<_> = self.take_rundown_actions().into_iter().collect();
        for mut waiting in std::mem::take(&mut self.waiting) {
            let Ok(index) = self.trigger_index(&waiting.trigger) else {
                continue;
            };
            let trigger = &self.triggers[index];
            let ready = waiting.frames.checked_sub(self.frames(trigger.delay_ms));
            if let Some(age) = ready {
                let started = waiting.done.is_none();
                if started && !trigger.only_if.iter().all(|c| self.holds(c)) {
                    due.push(Due {
                        trigger: waiting.trigger,
                        started: false,
                        skipped: true,
                        actions: Vec::new(),
                    });
                    continue;
                }
                let done = waiting.done.unwrap_or(0);
                let actions: Vec<Action> = trigger.actions[done..]
                    .iter()
                    .take_while(|step| self.frames(step.after_ms) <= age)
                    .map(|step| step.action.clone())
                    .collect();
                let done = done + actions.len();
                if started || !actions.is_empty() {
                    due.push(Due {
                        trigger: waiting.trigger.clone(),
                        started,
                        skipped: false,
                        actions,
                    });
                }
                if done == trigger.actions.len() {
                    continue;
                }
                waiting.done = Some(done);
            }
            self.waiting.push(waiting);
        }
        due
    }

    pub(crate) fn advance_triggers(&mut self) {
        for waiting in &mut self.waiting {
            waiting.frames += 1;
        }
        if let Some(recording) = &mut self.recording_macro
            && !recording.actions.is_empty()
        {
            recording.frames += 1;
        }
    }

    /// The name of the macro being recorded.
    pub fn recording_macro(&self) -> Option<&str> {
        self.recording_macro.as_ref().map(|m| m.name.as_str())
    }

    pub(crate) fn start_macro(&mut self, name: String) -> Result<Vec<Event>, ActionError> {
        if self.recording_macro.is_some() {
            return Err(ActionError::AlreadyRecordingMacro);
        }
        let name = valid_name(name)?;
        self.recording_macro = Some(Macro {
            name: name.clone(),
            frames: 0,
            actions: Vec::new(),
        });
        Ok(vec![Event::MacroStarted { name }])
    }

    pub(crate) fn stop_macro(&mut self) -> Result<Vec<Event>, ActionError> {
        let Macro { name, actions, .. } = self
            .recording_macro
            .take()
            .ok_or(ActionError::NotRecordingMacro)?;
        let mut events = vec![Event::MacroStopped { name: name.clone() }];
        if !actions.is_empty() {
            events.extend(self.set_trigger(Trigger {
                name,
                when: Map::new(),
                cancel_when: Map::new(),
                delay_ms: 0,
                only_if: Vec::new(),
                actions,
            })?);
        }
        Ok(events)
    }

    /// Adds an action the operator took to the macro being recorded, if any.
    pub fn record_action(&mut self, action: &Action) {
        let rate = self.format.frame_rate;
        let Some(recording) = &mut self.recording_macro else {
            return;
        };
        let action = match action {
            Action::StartMacro { .. } | Action::StopMacro | Action::SetDestinations { .. } => {
                return;
            }
            // Replaying itself would never end.
            Action::RunTrigger { name } if *name == recording.name => return,
            Action::SendGuestMessage {
                from: Sender::Guest,
                ..
            } => return,
            // Saved with the show, so without stream keys.
            Action::StartStreaming { .. } => Action::StartStreaming {
                destinations: Vec::new(),
            },
            action => action.clone(),
        };
        let ms = recording.frames * 1000 * u64::from(rate.den) / u64::from(rate.num);
        let after_ms = u32::try_from(ms).unwrap_or(u32::MAX).min(MAX_DELAY_MS);
        recording.actions.push(Step { after_ms, action });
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
        show.take_due_actions()
            .into_iter()
            .map(|d| d.trigger)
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
            let round = s.take_due_actions();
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

    #[test]
    fn a_macro_replays_what_the_operator_did_with_the_same_timing() {
        let mut s = show(3);
        let operator = |s: &mut Show, action: Action| {
            act(s, action.clone());
            s.record_action(&action);
        };
        act(
            &mut s,
            Action::StartMacro {
                name: "Open".into(),
            },
        );
        wait(&mut s, 25);
        operator(&mut s, Action::SetProgram { input: InputId(2) });
        wait(&mut s, 7);
        operator(&mut s, overlay(1, Some(3)));
        s.record_action(&Action::RunTrigger {
            name: "Open".into(),
        });
        wait(&mut s, 90);
        operator(&mut s, overlay(1, None));
        act(&mut s, Action::StopMacro);
        assert_eq!(s.recording_macro(), None);

        let mut s = Show::from_show_file(&s.to_show_file()).unwrap();
        act(
            &mut s,
            Action::RunTrigger {
                name: "Open".into(),
            },
        );
        let mut replayed = Vec::new();
        for frame in 0..200 {
            for due in s.take_due_actions() {
                assert_eq!(due.started, frame == 0);
                replayed.extend(due.actions.into_iter().map(|a| (frame, a)));
            }
            s.advance_frame();
        }
        assert_eq!(
            replayed,
            [
                (0, Action::SetProgram { input: InputId(2) }),
                (7, overlay(1, Some(3))),
                (97, overlay(1, None)),
            ]
        );
    }

    #[test]
    fn a_macro_never_keeps_stream_keys_and_can_be_stopped_midway() {
        let mut s = show(1);
        act(
            &mut s,
            Action::StartMacro {
                name: "Live".into(),
            },
        );
        let again = Action::StartMacro { name: "B".into() };
        assert_eq!(s.apply(again), Err(ActionError::AlreadyRecordingMacro));
        s.record_action(&Action::StartStreaming {
            destinations: vec!["rtmp://a/live/secret".into()],
        });
        s.record_action(&Action::SetDestinations {
            destinations: vec!["rtmp://a/live/secret".into()],
        });
        wait(&mut s, 60);
        s.record_action(&Action::StopStreaming);
        act(&mut s, Action::StopMacro);
        assert_eq!(
            s.apply(Action::StopMacro),
            Err(ActionError::NotRecordingMacro)
        );
        assert!(!s.to_show_file().contains("secret"));
        act(
            &mut s,
            Action::RunTrigger {
                name: "Live".into(),
            },
        );
        assert_eq!(due(&mut s), ["Live"]);
        assert_eq!(s.apply(Action::CancelTriggers).unwrap().len(), 1);
        assert_eq!(wait(&mut s, 100), [""; 0]);
    }
}
