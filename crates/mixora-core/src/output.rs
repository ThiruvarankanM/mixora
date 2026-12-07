use std::path::PathBuf;

/// What the show is sending out right now. Not saved in show files.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outputs {
    pub recording: Option<PathBuf>,
    /// Stream destinations, empty when not streaming.
    pub streaming: Vec<String>,
}

/// Whether `url` names an RTMP or RTMPS server.
pub(crate) fn is_stream_url(url: &str) -> bool {
    ["rtmp://", "rtmps://"]
        .iter()
        .any(|scheme| url.len() > scheme.len() && url[..scheme.len()].eq_ignore_ascii_case(scheme))
}
