use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::{AudioChannel, Codec, InputId, InputSource, Playback, Transform, TransitionKind};

/// A request to change the show. Every UI control, shortcut, API call,
/// trigger and script produces actions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Action {
    AddInput {
        name: String,
        source: InputSource,
    },
    RetryInput {
        input: InputId,
    },
    RemoveInput {
        input: InputId,
    },
    RenameInput {
        input: InputId,
        name: String,
    },
    /// Places the input on the output: position, size, rotation and crop.
    SetTransform {
        input: InputId,
        transform: Transform,
    },
    /// Sets the input's fader, mute and solo.
    SetAudio {
        input: InputId,
        audio: AudioChannel,
    },
    /// Plays, pauses or sets looping on a video input.
    SetPlayback {
        input: InputId,
        playback: Playback,
    },
    /// Jumps a video input to a position from its start.
    Seek {
        input: InputId,
        position_ms: u64,
    },
    /// One-based program overlay channel. None takes it off air.
    SetOverlay {
        channel: usize,
        input: Option<InputId>,
    },
    SetPreview {
        input: InputId,
    },
    /// Puts an input straight on program, keeping preview unchanged.
    SetProgram {
        input: InputId,
    },
    /// Swaps preview and program instantly.
    Cut,
    /// Starts an automatic transition from program to preview.
    Transition {
        kind: TransitionKind,
        duration_ms: u32,
    },
    /// Moves the T-bar. Reaching 1.0 completes the transition.
    SetTransitionPosition {
        kind: TransitionKind,
        position: f32,
    },
    /// Records program with its audio. The file extension picks the container: mp4, mov or mkv.
    StartRecording {
        path: PathBuf,
        #[serde(default)]
        codec: Codec,
    },
    StopRecording,
    /// Streams program with its audio to every RTMP or RTMPS destination at once.
    StartStreaming {
        destinations: Vec<String>,
    },
    StopStreaming,
}
