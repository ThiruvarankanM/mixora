//! Media decoding for Mixora. Turns files into frames the renderer can upload.

use std::path::{Path, PathBuf};

use thiserror::Error;

#[cfg(feature = "gstreamer")]
mod video;
#[cfg(not(feature = "gstreamer"))]
#[path = "no_video.rs"]
mod video;

pub use video::{VideoPlayer, cameras};

/// A decoded picture as tightly packed RGBA8 rows with straight alpha.
#[derive(Clone, PartialEq, Eq)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl std::fmt::Debug for Frame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Frame")
            .field("width", &self.width)
            .field("height", &self.height)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Error)]
pub enum MediaError {
    #[error("cannot read {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("cannot decode {path}: {source}")]
    Decode {
        path: PathBuf,
        source: image::ImageError,
    },
    #[error("cannot play {path}: {message}")]
    Video { path: PathBuf, message: String },
    #[error("cannot open camera {device:?}: {message}")]
    Camera { device: String, message: String },
}

/// Decodes a PNG, JPEG, GIF (first frame) or WebP file. The format is detected
/// from the file contents, not the extension.
pub fn load_image(path: &Path) -> Result<Frame, MediaError> {
    let decode = |source| MediaError::Decode {
        path: path.to_owned(),
        source,
    };
    let reader = image::ImageReader::open(path)
        .and_then(image::ImageReader::with_guessed_format)
        .map_err(|source| MediaError::Io {
            path: path.to_owned(),
            source,
        })?;
    let rgba = reader.decode().map_err(decode)?.into_rgba8();
    Ok(Frame {
        width: rgba.width(),
        height: rgba.height(),
        rgba: rgba.into_raw(),
    })
}
