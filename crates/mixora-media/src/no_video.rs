use std::path::Path;
use std::time::Duration;

use crate::{Frame, MediaError};

const NO_SUPPORT: &str = "this build has no video support (enable the `gstreamer` feature)";

pub fn cameras() -> Vec<String> {
    Vec::new()
}

/// Stand-in used when Mixora is built without the `gstreamer` feature. Opening always fails.
#[derive(Debug)]
pub struct VideoPlayer {
    _unconstructible: Box<std::convert::Infallible>,
}

impl VideoPlayer {
    pub fn open(path: &Path) -> Result<Self, MediaError> {
        Err(MediaError::Video {
            path: path.to_owned(),
            message: NO_SUPPORT.into(),
        })
    }

    pub fn camera(device: &str) -> Result<Self, MediaError> {
        Err(MediaError::Camera {
            device: device.to_owned(),
            message: NO_SUPPORT.into(),
        })
    }

    pub fn take_frame(&self) -> Option<Frame> {
        None
    }

    pub fn error(&self) -> Option<String> {
        None
    }

    pub fn set_playing(&self, _playing: bool) {}

    pub fn set_looping(&self, _looping: bool) {}

    pub fn seek(&self, _position: Duration) {}
}
