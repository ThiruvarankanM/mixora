use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// What the show is sending out right now. Not saved in show files.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outputs {
    pub recording: Option<PathBuf>,
    pub recording_sequence: u64,
    pub finalizing: std::collections::BTreeMap<u64, PathBuf>,
    pub last_recording: Option<RecordingResult>,
    /// How much of program is kept in memory for clips; zero when off.
    pub replay_seconds: u32,
    /// Stream destinations, empty when not streaming.
    pub streaming: Vec<String>,
    pub destinations: Vec<DestinationStatus>,
    pub(crate) last_streaming: Vec<String>,
}

impl Outputs {
    /// Whether a stream can start without naming destinations.
    pub fn has_destinations(&self) -> bool {
        !self.last_streaming.is_empty()
    }

    pub const MAX_REPLAY_SECONDS: u32 = 300;

    /// Whether a recording is still using this file.
    pub(crate) fn is_busy(&self, path: &Path) -> bool {
        let mut files = self.recording.iter().chain(self.finalizing.values());
        files.any(|file| file == path)
    }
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

/// Whether `url` names an RTMP, RTMPS or SRT server.
pub(crate) fn is_stream_url(url: &str) -> bool {
    ["rtmp://", "rtmps://", "srt://"].iter().any(|scheme| {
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
    fn streams_go_to_rtmp_and_srt_servers() {
        for url in ["rtmp://a/live", "RTMPS://a/live", "srt://a:9000?streamid=x"] {
            assert!(super::is_stream_url(url), "{url}");
        }
        for url in ["", "srt://", "http://a", "a.mp4"] {
            assert!(!super::is_stream_url(url), "{url}");
        }
    }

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
