use std::fmt;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::{AudioChannel, Transform};

/// Stable identifier of an input. Never reused within a show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct InputId(pub u32);

impl fmt::Display for InputId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "input#{}", self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rgba(pub [u8; 4]);

impl Rgba {
    pub const BLACK: Self = Self([0, 0, 0, 255]);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TestPattern {
    ColorBars,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum InputSource {
    Color {
        color: Rgba,
    },
    TestPattern {
        pattern: TestPattern,
    },
    /// A still image file. Decoding happens outside the core, in mixora-media.
    Image {
        path: PathBuf,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Input {
    pub id: InputId,
    pub name: String,
    pub source: InputSource,
    #[serde(default)]
    pub transform: Transform,
    #[serde(default)]
    pub audio: AudioChannel,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_source_is_tagged_json() {
        let source = InputSource::Image {
            path: "logos/station.png".into(),
        };
        let json = serde_json::to_string(&source).unwrap();
        assert_eq!(json, r#"{"type":"image","path":"logos/station.png"}"#);
        assert_eq!(serde_json::from_str::<InputSource>(&json).unwrap(), source);
    }
}
