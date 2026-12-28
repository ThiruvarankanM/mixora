use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::{ActionError, Event, InputId, Show};

/// What the show is sending out right now. Not saved in show files.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outputs {
    pub recording: Option<PathBuf>,
    /// The current recording of program, or the last one.
    pub recording_id: u64,
    /// Inputs being recorded, each to a file of its own.
    pub inputs: BTreeMap<InputId, InputRecording>,
    /// Counts the recordings of program and of inputs together.
    pub(crate) recording_sequence: u64,
    pub finalizing: BTreeMap<u64, PathBuf>,
    pub last_recording: Option<RecordingResult>,
    // Snapshots share the list until a new file closes.
    completed: Arc<Vec<RecordingResult>>,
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

    pub const RESULT_LIMIT: usize = 32;

    /// Most recently finalized first, including failures and input recordings.
    pub fn recording_results(&self) -> &[RecordingResult] {
        &self.completed
    }

    pub const MAX_REPLAY_SECONDS: u32 = 300;

    /// Whether a recording is still using this file.
    pub(crate) fn is_busy(&self, path: &Path) -> bool {
        let mut inputs = self.inputs.values().map(|recording| &recording.path);
        let mut files = self.recording.iter().chain(self.finalizing.values());
        files.any(|file| file == path) || inputs.any(|file| file == path)
    }

    fn next_recording(&mut self) -> u64 {
        self.recording_sequence += 1;
        self.recording_sequence
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InputRecording {
    pub recording_id: u64,
    pub path: PathBuf,
}

impl Show {
    pub(crate) fn start_recording(
        &mut self,
        path: PathBuf,
        codec: Codec,
    ) -> Result<Vec<Event>, ActionError> {
        if self.outputs.recording.is_some() {
            return Err(ActionError::AlreadyRecording);
        }
        if self.outputs.is_busy(&path) {
            return Err(ActionError::FileBusy);
        }
        let recording_id = self.outputs.next_recording();
        self.outputs.recording_id = recording_id;
        self.outputs.recording = Some(path.clone());
        Ok(vec![Event::RecordingStarted {
            recording_id,
            path,
            codec,
        }])
    }

    pub(crate) fn stop_recording(&mut self) -> Result<Vec<Event>, ActionError> {
        let path = self
            .outputs
            .recording
            .take()
            .ok_or(ActionError::NotRecording)?;
        let recording_id = self.outputs.recording_id;
        self.outputs.finalizing.insert(recording_id, path);
        Ok(vec![Event::RecordingStopped {
            recording_id,
            error: None,
        }])
    }

    pub(crate) fn start_input_recording(
        &mut self,
        input: InputId,
        path: PathBuf,
        codec: Codec,
    ) -> Result<Vec<Event>, ActionError> {
        self.ensure_exists(input)?;
        if self.outputs.inputs.contains_key(&input) {
            return Err(ActionError::AlreadyRecording);
        }
        if self.outputs.is_busy(&path) {
            return Err(ActionError::FileBusy);
        }
        let recording = InputRecording {
            recording_id: self.outputs.next_recording(),
            path: path.clone(),
        };
        let recording_id = recording.recording_id;
        self.outputs.inputs.insert(input, recording);
        Ok(vec![Event::InputRecordingStarted {
            input,
            recording_id,
            path,
            codec,
        }])
    }

    pub(crate) fn stop_input_recording(&mut self, input: InputId) -> Option<Event> {
        let recording = self.outputs.inputs.remove(&input)?;
        let InputRecording { recording_id, path } = recording;
        self.outputs.finalizing.insert(recording_id, path);
        Some(Event::InputRecordingStopped {
            input,
            recording_id,
            error: None,
        })
    }

    pub fn finish_recording(&mut self, recording_id: u64, error: Option<String>) -> Option<Event> {
        let path = self.outputs.finalizing.remove(&recording_id)?;
        let result = RecordingResult {
            recording_id,
            path,
            error,
        };
        let completed = Arc::make_mut(&mut self.outputs.completed);
        completed.truncate(Outputs::RESULT_LIMIT - 1);
        completed.insert(0, result.clone());
        self.outputs.last_recording = Some(result.clone());
        Some(Event::RecordingFinalized { result })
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

/// Whether `url` names an RTMP or SRT server, a WHIP server by its web address, or an HLS file.
pub(crate) fn is_stream_url(url: &str) -> bool {
    let schemes = ["rtmp://", "rtmps://", "srt://", "https://", "http://"];
    schemes.iter().any(|scheme| {
        url.len() > scheme.len()
            && url
                .get(..scheme.len())
                .is_some_and(|s| s.eq_ignore_ascii_case(scheme))
    }) || (!url.contains("://")
        && Path::new(url)
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("m3u8")))
}

#[cfg(test)]
mod tests {
    use crate::{Action, ActionError, Codec, Event, InputId, InputSource, Rgba, Show, VideoFormat};

    #[test]
    fn streams_go_to_servers_and_hls_files() {
        for url in [
            "rtmp://a/live",
            "RTMPS://a/live",
            "srt://a:9000?streamid=x",
            "https://a/whip token",
            "http://a/whip",
            "/var/www/live.m3u8",
            r"C:\web\live.M3U8",
        ] {
            assert!(super::is_stream_url(url), "{url}");
        }
        for url in [
            "",
            "srt://",
            "https://",
            "ftp://a",
            "ftp://a/b.m3u8",
            "a.mp4",
        ] {
            assert!(!super::is_stream_url(url), "{url}");
        }
    }

    #[test]
    fn close_history_follows_completion_order_and_preserves_snapshots() {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        for i in 1..=super::Outputs::RESULT_LIMIT + 2 {
            show.apply(Action::StartRecording {
                path: format!("{i}.mp4").into(),
                codec: Codec::H264,
            })
            .unwrap();
            show.apply(Action::StopRecording).unwrap();
        }
        show.finish_recording(2, Some("full".into())).unwrap();
        let snapshot = show.clone();
        show.finish_recording(1, None).unwrap();
        assert!(show.finish_recording(2, None).is_none());
        let history = show.outputs().recording_results();
        assert_eq!(history.len(), 2);
        assert_eq!(history[0].recording_id, 1);
        assert_eq!(history[1].error.as_deref(), Some("full"));
        assert_eq!(snapshot.outputs().recording_results().len(), 1);
        for id in 3..=u64::try_from(super::Outputs::RESULT_LIMIT).unwrap() + 2 {
            show.finish_recording(id, None).unwrap();
        }
        let history = show.outputs().recording_results();
        assert_eq!(history.len(), super::Outputs::RESULT_LIMIT);
        assert_eq!(history.last().unwrap().recording_id, 3);
        assert_eq!(history.first(), show.outputs().last_recording.as_ref());
    }

    #[test]
    fn inputs_record_beside_program_until_stopped_or_removed() {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        for name in ["One", "Two"] {
            let source = InputSource::Color { color: Rgba::BLACK };
            let name = name.into();
            show.apply(Action::AddInput { name, source }).unwrap();
        }
        let start = |input, path: &str| Action::StartInputRecording {
            input: InputId(input),
            path: path.into(),
            codec: Codec::H264,
        };
        show.apply(start(1, "one.mp4")).unwrap();
        show.apply(Action::StartRecording {
            path: "show.mp4".into(),
            codec: Codec::H264,
        })
        .unwrap();
        show.apply(start(2, "two.mp4")).unwrap();
        let outputs = show.outputs();
        assert_eq!((outputs.recording_id, outputs.inputs.len()), (2, 2));

        let refused = |show: &mut Show, action| show.apply(action).unwrap_err();
        assert_eq!(
            refused(&mut show, start(1, "b.mp4")),
            ActionError::AlreadyRecording
        );
        assert_eq!(
            refused(&mut show, start(3, "b.mp4")),
            ActionError::UnknownInput(InputId(3))
        );
        let stop = |input| Action::StopInputRecording {
            input: InputId(input),
        };
        let stopped = |input, recording_id| Event::InputRecordingStopped {
            input: InputId(input),
            recording_id,
            error: None,
        };
        assert_eq!(show.apply(stop(1)).unwrap(), [stopped(1, 1)]);
        assert_eq!(refused(&mut show, stop(1)), ActionError::NotRecording);
        for busy in ["one.mp4", "two.mp4", "show.mp4"] {
            assert_eq!(
                refused(&mut show, start(1, busy)),
                ActionError::FileBusy,
                "{busy}"
            );
        }

        let removed = Action::RemoveInput { input: InputId(2) };
        assert!(show.apply(removed).unwrap().contains(&stopped(2, 3)));
        assert!(show.outputs().inputs.is_empty());
        assert!(show.outputs().recording.is_some());
        assert_eq!(show.outputs().finalizing.len(), 2);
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
