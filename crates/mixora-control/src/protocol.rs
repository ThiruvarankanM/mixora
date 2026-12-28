use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use mixora_core::{Action, TransitionButton, TransitionKind};
use mixora_core::{ActiveTransition, Event, GuestMessage, Input, InputId, Show, VideoFormat};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::Operator;

/// Protocol version sent in every state message.
pub const PROTOCOL_VERSION: u32 = 1;

/// A message from a client. `id` is echoed back in the reply.
#[derive(Debug, Deserialize)]
pub struct Request {
    #[serde(default)]
    pub id: Value,
    #[serde(flatten)]
    pub call: Call,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "method", rename_all = "snake_case")]
pub enum Call {
    Apply {
        action: Box<Action>,
    },
    GetState,
    GetDiagnostics,
    GetMeters,
    GetScopes,
    /// The plugins on the computer that runs Mixora.
    GetPlugins,
    /// Installs a plugin from a zip file on that computer or a web address.
    InstallPlugin {
        from: String,
    },
    UpdatePlugin {
        plugin: String,
    },
    RemovePlugin {
        plugin: String,
    },
    /// Writes the show to the file that the server was started with.
    SaveShow,
}

/// A message from the server.
#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Message {
    /// Full state; sent on connect, on `get_state`, and after a client fell behind.
    State {
        protocol: u32,
        show: Box<State>,
    },
    Diagnostics {
        id: Value,
        data: Value,
    },
    Meters {
        id: Value,
        data: Value,
    },
    Scopes {
        id: Value,
        data: Value,
    },
    Plugins {
        id: Value,
        plugins: Vec<mixora_plugin::Plugin>,
        broken: Vec<BrokenPlugin>,
    },
    Result {
        id: Value,
        events: Vec<Event>,
    },
    Error {
        id: Value,
        message: String,
    },
    /// Who is connected; sent on connect and when someone comes or goes.
    Operators {
        you: Operator,
        operators: Vec<Operator>,
    },
    Event(Event),
}

/// A folder with a plugin that cannot be used.
#[derive(Debug, Serialize)]
pub struct BrokenPlugin {
    pub folder: String,
    pub error: String,
}

#[derive(Debug, Serialize)]
pub struct State {
    pub format: VideoFormat,
    /// The code of their effects is left empty; it is in the show file.
    pub inputs: Vec<Input>,
    pub preview: Option<InputId>,
    pub overlays: Vec<Option<InputId>>,
    pub overlay_effects: Vec<mixora_core::OverlayEffect>,
    pub program: Option<InputId>,
    pub tally: mixora_core::Tallies,
    pub scenes: Vec<String>,
    pub triggers: Vec<String>,
    pub scripts: Vec<ScriptState>,
    pub variables: BTreeMap<String, mixora_core::Variable>,
    /// What was written with each guest.
    pub guest_messages: BTreeMap<InputId, Vec<GuestMessage>>,
    pub rundown: RundownState,
    pub recording_macro: Option<String>,
    pub transition_buttons: Vec<TransitionButton>,
    pub stingers: mixora_core::Stingers,
    /// Their names; their code is in the show file.
    pub custom_transitions: Vec<Option<String>>,
    pub screens: mixora_core::Screens,
    pub omt_outputs: Vec<mixora_core::Feed>,
    pub multiview: mixora_core::Multiview,
    /// Titles that show a timer.
    pub timers: Vec<mixora_core::TimerState>,
    pub data: Vec<DataState>,
    pub transition: Option<TransitionState>,
    pub recording: Option<PathBuf>,
    /// How many destinations the stream goes to; zero when not streaming.
    pub streaming: usize,
    /// Seconds of program kept for clips; zero when off.
    pub replay_seconds: u32,
    pub instant_replay: InstantReplayState,
    pub recording_id: Option<u64>,
    pub input_recordings: Vec<InputRecordingState>,
    pub finalizing: BTreeMap<u64, PathBuf>,
    pub last_recording: Option<mixora_core::RecordingResult>,
    pub recording_results: Vec<mixora_core::RecordingResult>,
    pub destinations: Vec<mixora_core::DestinationStatus>,
}

/// A script without its code.
#[derive(Debug, Serialize)]
pub struct ScriptState {
    pub name: String,
    pub language: mixora_core::ScriptLanguage,
    /// The latest run.
    #[serde(flatten)]
    pub run: mixora_core::ScriptRun,
}

#[derive(Debug, Serialize)]
pub struct InstantReplayState {
    pub recording: bool,
    pub folder: PathBuf,
    pub cameras: Vec<mixora_core::ReplayCamera>,
    /// Cameras, counted from one, that could not be recorded any further.
    pub failed: BTreeSet<usize>,
    pub length_ms: u64,
    /// Where the next moment begins.
    pub marked_ms: Option<u64>,
    pub moments: Vec<mixora_core::ReplayEvent>,
    /// The file moments are being written to.
    pub export: Option<mixora_core::ReplayExport>,
    pub players: BTreeMap<InputId, mixora_core::ReplayPlayer>,
}

#[derive(Debug, Serialize)]
pub struct RundownState {
    pub items: Vec<mixora_core::RundownItem>,
    /// The running item, counted from one.
    pub item: Option<usize>,
    /// How long it has been going.
    pub seconds: Option<u64>,
}

/// A data source without its address, which can hold a password.
#[derive(Debug, Serialize)]
pub struct DataState {
    pub name: String,
    pub columns: Vec<String>,
    /// How many rows there are.
    pub rows: usize,
    /// The current row, counted from one; zero without rows.
    pub row: usize,
    /// The cells of the current row.
    pub values: Vec<String>,
    pub error: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct InputRecordingState {
    pub input: InputId,
    #[serde(flatten)]
    pub recording: mixora_core::InputRecording,
}

#[derive(Debug, Serialize)]
pub struct TransitionState {
    pub kind: TransitionKind,
    pub from: Option<InputId>,
    pub to: InputId,
    pub progress: f32,
}

impl Message {
    pub fn state(show: &Show) -> Self {
        Self::State {
            protocol: PROTOCOL_VERSION,
            show: Box::new(State {
                format: show.format(),
                inputs: inputs(show),
                preview: show.preview(),
                overlays: show.overlays().to_vec(),
                overlay_effects: show.overlay_effects().to_vec(),
                program: show.program(),
                tally: show.tallies(),
                scenes: show.scenes().iter().map(|s| s.name.clone()).collect(),
                triggers: show.triggers().iter().map(|t| t.name.clone()).collect(),
                scripts: scripts(show),
                variables: show.variables().clone(),
                guest_messages: guest_messages(show),
                rundown: RundownState::from(show),
                recording_macro: show.recording_macro().map(str::to_owned),
                transition_buttons: show.transition_buttons().to_vec(),
                stingers: *show.stingers(),
                custom_transitions: custom_transitions(show),
                screens: *show.screens(),
                omt_outputs: show.omt_outputs().to_vec(),
                multiview: show.multiview().clone(),
                timers: show.timers(),
                data: show.data().iter().map(DataState::from).collect(),
                transition: show.transition().map(TransitionState::from),
                recording: show.outputs().recording.clone(),
                streaming: show.outputs().streaming.len(),
                replay_seconds: show.outputs().replay_seconds,
                instant_replay: InstantReplayState::from(show),
                recording_id: show
                    .outputs()
                    .recording
                    .as_ref()
                    .map(|_| show.outputs().recording_id),
                input_recordings: show
                    .outputs()
                    .inputs
                    .iter()
                    .map(|(&input, r)| InputRecordingState {
                        input,
                        recording: r.clone(),
                    })
                    .collect(),
                finalizing: show.outputs().finalizing.clone(),
                last_recording: show.outputs().last_recording.clone(),
                recording_results: show.outputs().recording_results().to_vec(),
                destinations: show.outputs().destinations.clone(),
            }),
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("messages always serialize")
    }
}

fn inputs(show: &Show) -> Vec<Input> {
    let mut inputs = show.inputs().to_vec();
    for effect in inputs.iter_mut().filter_map(|i| i.effect.as_mut()) {
        effect.code.clear();
    }
    inputs
}

fn custom_transitions(show: &Show) -> Vec<Option<String>> {
    let slots = show.custom_transitions().iter();
    slots.map(|t| t.as_ref().map(|t| t.name.clone())).collect()
}

fn scripts(show: &Show) -> Vec<ScriptState> {
    let scripts = show.scripts().iter();
    scripts
        .map(|script| ScriptState {
            name: script.name.clone(),
            language: script.language,
            run: show.script_run(&script.name).cloned().unwrap_or_default(),
        })
        .collect()
}

fn guest_messages(show: &Show) -> BTreeMap<InputId, Vec<GuestMessage>> {
    let chats = show.inputs().iter();
    let chats = chats.map(|input| (input.id, show.guest_messages(input.id).to_vec()));
    chats.filter(|(_, chat)| !chat.is_empty()).collect()
}

impl From<&Show> for InstantReplayState {
    fn from(show: &Show) -> Self {
        let replay = show.instant_replay();
        let inputs = show.inputs().iter();
        Self {
            recording: replay.is_recording(),
            folder: replay.folder().clone(),
            cameras: replay.cameras().to_vec(),
            failed: replay.failed().clone(),
            length_ms: show.replay_length_ms(),
            marked_ms: show.replay_marked_ms(),
            moments: replay.events().to_vec(),
            export: replay.export().cloned(),
            players: inputs
                .filter_map(|input| Some((input.id, show.replay_player(input.id)?)))
                .collect(),
        }
    }
}

impl From<&Show> for RundownState {
    fn from(show: &Show) -> Self {
        Self {
            items: show.rundown().items().to_vec(),
            item: show.rundown().item(),
            seconds: show.rundown_elapsed().map(|t| t.as_secs()),
        }
    }
}

impl From<&mixora_core::Data> for DataState {
    fn from(data: &mixora_core::Data) -> Self {
        let (table, row) = (&data.table, data.row());
        let current = row.checked_sub(1).and_then(|row| table.rows.get(row));
        Self {
            name: data.source.name.clone(),
            columns: table.columns.clone(),
            rows: table.rows.len(),
            row,
            values: current.cloned().unwrap_or_default(),
            error: data.error.clone(),
        }
    }
}

impl From<&ActiveTransition> for TransitionState {
    fn from(t: &ActiveTransition) -> Self {
        Self {
            kind: t.kind,
            from: t.from,
            to: t.to,
            progress: t.progress(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_carry_id_and_tagged_action() {
        let r: Request = serde_json::from_str(
            r#"{"id":7,"method":"apply","action":{"action":"set_preview","input":2}}"#,
        )
        .unwrap();
        assert_eq!(r.id, 7);
        let Call::Apply { action } = r.call else {
            panic!("not an action");
        };
        assert_eq!(*action, Action::SetPreview { input: InputId(2) });
        let r: Request = serde_json::from_str(r#"{"method":"get_state"}"#).unwrap();
        assert!(r.id.is_null() && matches!(r.call, Call::GetState));
    }

    #[test]
    fn events_are_wrapped_with_a_type() {
        let json = Message::Event(Event::InputAdded { input: InputId(3) }).to_json();
        assert_eq!(json, r#"{"type":"event","event":"input_added","input":3}"#);
    }

    #[test]
    fn reconnect_keeps_earlier_recording_failure_after_another_save() {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        for id in 1..=3 {
            show.apply(Action::StartRecording {
                path: format!("{id}.mp4").into(),
                codec: mixora_core::Codec::H264,
            })
            .unwrap();
            if id < 3 {
                show.apply(Action::StopRecording).unwrap();
                show.finish_recording(id, (id == 1).then(|| "full".into()))
                    .unwrap();
            }
        }
        let msg: serde_json::Value =
            serde_json::from_str(&Message::state(&show).to_json()).unwrap();
        let state = &msg["show"];
        assert_eq!(state["recording_id"], 3);
        assert_eq!(state["recording_results"][0], state["last_recording"]);
        assert_eq!(state["recording_results"][0]["recording_id"], 2);
        assert_eq!(state["recording_results"][1]["error"], "full");
    }

    #[test]
    fn state_counts_stream_destinations_without_their_keys() {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        let events = show
            .apply(Action::StartStreaming {
                destinations: vec!["rtmp://a/live/secret-key".into()],
            })
            .unwrap();
        let state = Message::state(&show).to_json();
        assert!(
            state.contains(r#""recording":null,"streaming":1"#),
            "{state}"
        );
        assert!(!state.contains("secret-key"));
        assert!(
            !Message::Event(events[0].clone())
                .to_json()
                .contains("secret-key")
        );
    }
}
