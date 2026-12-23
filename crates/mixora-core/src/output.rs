use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// What the show is sending out right now. Not saved in show files.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outputs {
    pub recording: Option<PathBuf>,
    pub recording_sequence: u64,
    pub finalizing: std::collections::BTreeMap<u64, PathBuf>,
    pub last_recording: Option<RecordingResult>,
    /// Stream destinations, empty when not streaming.
    pub streaming: Vec<String>,
    pub destinations: Vec<DestinationStatus>,
    pub(crate) last_streaming: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DestinationStatus {
    Connecting,
    Transmitting,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordingResult {
    pub recording_id: u64,
    pub path: PathBuf,
    pub error: Option<String>,
}

/// How a recording compresses video: H.264 for delivery, ProRes in MOV for editing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Codec {
    #[default]
    #[serde(rename = "h264")]
    H264,
    #[serde(rename = "prores")]
    ProRes,
}

/// Whether `url` names an RTMP or RTMPS server.
pub(crate) fn is_stream_url(url: &str) -> bool {
    ["rtmp://", "rtmps://"].iter().any(|scheme| {
        url.len() > scheme.len()
            && url
                .get(..scheme.len())
                .is_some_and(|s| s.eq_ignore_ascii_case(scheme))
    })
}

#[cfg(test)]
mod tests {
    use crate::{Action, Codec};

    #[test]
    fn recordings_default_to_h264() {
        let action: Action =
            serde_json::from_str(r#"{"action":"start_recording","path":"a.mp4"}"#).unwrap();
        assert!(matches!(
            action,
            Action::StartRecording {
                codec: Codec::H264,
                ..
            }
        ));
        let action: Action =
            serde_json::from_str(r#"{"action":"start_recording","path":"a.mov","codec":"prores"}"#)
                .unwrap();
        assert!(matches!(
            action,
            Action::StartRecording {
                codec: Codec::ProRes,
                ..
            }
        ));
    }
}
