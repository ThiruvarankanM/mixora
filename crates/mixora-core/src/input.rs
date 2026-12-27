use std::fmt;
use std::num::NonZeroUsize;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::{
    AudioChannel, ColorCorrection, CustomEffect, FrameRate, Graphic, InputLayer, Key, Mix,
    Playlist, PtzCamera, Shot, Title, Transform, VirtualSet,
};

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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
    /// A PDF file, one page at a time.
    Pdf {
        path: PathBuf,
        /// Counted from one.
        #[serde(default = "first_page")]
        page: NonZeroUsize,
        /// Zero until the file has been opened.
        #[serde(default)]
        pages: usize,
    },
    /// A video file, decoded outside the core.
    Video {
        path: PathBuf,
        #[serde(default)]
        playback: Playback,
    },
    /// Numbered stills played as a clip, named by its first frame such as `frame-0001.png`.
    ImageSequence {
        path: PathBuf,
        #[serde(default = "sequence_rate")]
        fps: FrameRate,
        #[serde(default)]
        playback: Playback,
    },
    /// Text and boxes on a transparent background.
    Title {
        title: Title,
    },
    /// A web page at the show's resolution; transparent where the page has no background.
    Browser {
        url: String,
    },
    /// An HTML template with its data; it comes on and goes off by itself.
    Graphic {
        graphic: Graphic,
    },
    /// A network stream: `rtsp://`, `rtmp://`, `srt://`, `omt://`, or HLS over `http://`, also
    /// encrypted.
    Stream {
        url: String,
    },
    /// A capture device by name; empty means the system default camera.
    Camera {
        #[serde(default)]
        device: String,
    },
    /// One of this computer's screens by name; empty means the system's first.
    Screen {
        #[serde(default)]
        screen: String,
    },
    /// A window of another program. Another window of `app` stands in when none has `title`.
    Window {
        #[serde(default)]
        app: String,
        #[serde(default)]
        title: String,
    },
    /// Someone sending camera and microphone from a browser.
    Guest {
        /// The secret part of the guest's link.
        key: String,
        /// In the waiting room: nobody hears the guest until the producer lets them in.
        #[serde(default)]
        waiting: bool,
    },
    /// An audio file, decoded outside the core.
    Audio {
        path: PathBuf,
        #[serde(default)]
        playback: Playback,
    },
    /// Files played one after another.
    Playlist {
        #[serde(flatten)]
        playlist: Playlist,
        #[serde(default)]
        playback: Playback,
    },
    /// A switcher of its own between other inputs.
    Mix {
        #[serde(flatten)]
        mix: Mix,
    },
    /// A room in three dimensions with the layers in it.
    VirtualSet {
        #[serde(flatten)]
        set: VirtualSet,
    },
    /// Pictures of the instant replay: one camera, or up to four at once.
    Replay {
        /// Cameras of the replay, counted from one.
        #[serde(default = "first_angle")]
        angles: Vec<usize>,
    },
    /// An audio capture device by name; empty means the system default input.
    AudioDevice {
        #[serde(default)]
        device: String,
        /// Channels of the device, counted from one: a left and a right, one for mono, or none
        /// for all of them.
        #[serde(default)]
        channels: Vec<u8>,
    },
}

impl InputSource {
    /// Keys end up in links, so they are plain, and long enough that nobody guesses one.
    pub(crate) fn is_valid_guest_key(key: &str) -> bool {
        (16..=64).contains(&key.len())
            && key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    }
}

fn first_angle() -> Vec<usize> {
    vec![1]
}

fn first_page() -> NonZeroUsize {
    NonZeroUsize::MIN
}

fn sequence_rate() -> FrameRate {
    FrameRate::FPS_30
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Playback {
    pub playing: bool,
    /// Restart from the beginning at the end instead of holding the last frame.
    pub looping: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Input {
    pub id: InputId,
    pub name: String,
    pub source: InputSource,
    #[serde(default)]
    pub transform: Transform,
    #[serde(default)]
    pub color: ColorCorrection,
    #[serde(default)]
    pub key: Key,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effect: Option<CustomEffect>,
    #[serde(default)]
    pub audio: AudioChannel,
    /// Drawn over the picture, bottom to top.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layers: Vec<InputLayer>,
    /// Saved placements to move between.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shots: Vec<Shot>,
    /// Takes its place on air when it fails.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup: Option<InputId>,
    /// The camera behind this input, if it can be turned from here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ptz: Option<PtzCamera>,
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

    #[test]
    fn video_playback_defaults_to_paused_without_loop() {
        let json = r#"{"type":"video","path":"clips/intro.mp4"}"#;
        let source = serde_json::from_str::<InputSource>(json).unwrap();
        assert_eq!(
            source,
            InputSource::Video {
                path: "clips/intro.mp4".into(),
                playback: Playback::default(),
            }
        );
    }

    #[test]
    fn image_sequences_default_to_30_fps() {
        let json = r#"{"type":"image_sequence","path":"shots/frame-0001.png"}"#;
        let source = serde_json::from_str::<InputSource>(json).unwrap();
        assert_eq!(
            source,
            InputSource::ImageSequence {
                path: "shots/frame-0001.png".into(),
                fps: FrameRate::FPS_30,
                playback: Playback::default(),
            }
        );
    }

    #[test]
    fn browser_source_is_tagged_json() {
        let json = r#"{"type":"browser","url":"https://example.com/lower-third"}"#;
        assert_eq!(
            serde_json::from_str::<InputSource>(json).unwrap(),
            InputSource::Browser {
                url: "https://example.com/lower-third".into()
            }
        );
    }

    #[test]
    fn camera_defaults_to_the_system_camera() {
        let source = serde_json::from_str::<InputSource>(r#"{"type":"camera"}"#).unwrap();
        assert_eq!(
            source,
            InputSource::Camera {
                device: String::new()
            }
        );
    }

    #[test]
    fn audio_devices_give_all_their_channels_unless_some_are_picked() {
        let parse = |text| serde_json::from_str::<InputSource>(text).unwrap();
        let picked = |channels| InputSource::AudioDevice {
            device: String::new(),
            channels,
        };
        assert_eq!(parse(r#"{"type":"audio_device"}"#), picked(vec![]));
        assert_eq!(
            parse(r#"{"type":"audio_device","channels":[3,4]}"#),
            picked(vec![3, 4])
        );
    }

    #[test]
    fn screens_and_windows_are_tagged_json() {
        let screen = serde_json::from_str::<InputSource>(r#"{"type":"screen"}"#).unwrap();
        assert_eq!(
            screen,
            InputSource::Screen {
                screen: String::new()
            }
        );
        let json = r#"{"type":"window","app":"Keynote","title":"Talk"}"#;
        let window = InputSource::Window {
            app: "Keynote".into(),
            title: "Talk".into(),
        };
        assert_eq!(serde_json::from_str::<InputSource>(json).unwrap(), window);
        assert_eq!(serde_json::to_string(&window).unwrap(), json);
    }
}
