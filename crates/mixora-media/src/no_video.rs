use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::{
    Codec, Effects, Frame, JoinError, Level, MediaError, SoundDevice, SoundOf, SoundPort, VideoSpec,
};

const NO_SUPPORT: &str = "this build has no video support (enable the `gstreamer` feature)";

pub fn cameras() -> Vec<String> {
    Vec::new()
}

pub fn audio_devices() -> Vec<SoundPort> {
    Vec::new()
}

pub fn audio_outputs() -> Vec<SoundPort> {
    Vec::new()
}

pub fn omt_sources() -> Result<Vec<String>, String> {
    Err(NO_SUPPORT.into())
}

/// Stand-in used without the `gstreamer` feature. Opening always fails.
#[derive(Debug)]
pub struct OmtOutput {
    _unconstructible: Box<std::convert::Infallible>,
}

impl OmtOutput {
    pub fn open(
        _name: &str,
        _sound: Option<(&AudioMixer, crate::Sound)>,
        _announced: bool,
    ) -> Result<Self, MediaError> {
        Err(MediaError::Omt(NO_SUPPORT.into()))
    }

    pub fn is_watched(&self) -> bool {
        false
    }

    pub fn show(
        &self,
        _rgba: impl AsRef<[u8]> + Send + 'static,
        _spec: VideoSpec,
        _captured: std::time::Instant,
    ) {
    }

    pub fn stats(&self) -> crate::OmtStats {
        crate::OmtStats::default()
    }
}

pub fn desktop_asks() -> bool {
    false
}

pub fn desktop_sources() -> Result<crate::DesktopSources, MediaError> {
    Err(MediaError::Desktop(NO_SUPPORT.into()))
}

#[derive(Debug, Clone)]
pub enum AudioFeed {}

/// Stand-in used without the `gstreamer` feature. Starting always fails.
#[derive(Debug)]
pub struct AudioMixer {
    _unconstructible: Box<std::convert::Infallible>,
}

impl AudioMixer {
    pub const MASTER: u32 = 0;

    pub fn new(_play: bool) -> Result<Self, MediaError> {
        Err(MediaError::Audio(NO_SUPPORT.into()))
    }

    pub fn add(&self, _key: u32) -> Result<AudioFeed, MediaError> {
        Err(MediaError::Audio(NO_SUPPORT.into()))
    }

    pub fn remove(&self, _key: u32) {}

    pub fn set_gain(&self, _key: u32, _gain: f32) {}

    pub fn set_delay(&self, _key: u32, _delay_ms: u32) {}

    pub fn set_effects(&self, _key: u32, _effects: Effects) {}

    pub fn level(&self, _key: u32) -> Level {
        Level::SILENT
    }

    pub fn master_level(&self) -> Level {
        Level::SILENT
    }

    pub fn set_buses(&self, _key: u32, _buses: u32) {}

    pub fn set_returns(&self, _returns: Vec<crate::Return>) {}

    pub fn set_bus_gain(&self, _bus: u32, _gain: f32) {}

    pub fn set_device(&self, _bus: u32, _device: Option<SoundDevice>) {}

    pub fn device_errors(&self) -> std::collections::BTreeMap<u32, String> {
        std::collections::BTreeMap::new()
    }

    pub fn bus_level(&self, _bus: u32) -> Level {
        Level::SILENT
    }

    pub fn loudness(&self, _bus: u32) -> crate::Loudness {
        crate::Loudness::default()
    }

    pub fn reset_loudness(&self, _bus: u32) {}
}

/// Stand-in used without the `gstreamer` feature. Starting always fails.
#[derive(Debug)]
pub struct FootageRecorder {
    never: Box<std::convert::Infallible>,
}

impl FootageRecorder {
    pub fn create(_folder: &Path, _camera: usize, _spec: VideoSpec) -> Result<Self, MediaError> {
        Err(MediaError::Encode(NO_SUPPORT.into()))
    }

    pub fn footage(&self) -> crate::Footage {
        match *self.never {}
    }

    pub fn has_room(&self) -> bool {
        false
    }

    pub fn push(&self, _frame: u64, _rgba: impl AsRef<[u8]> + Send + 'static) {}

    pub fn error(&self) -> Option<String> {
        None
    }

    pub fn finish(self) -> JoinHandle<Result<(), MediaError>> {
        thread::spawn(|| Ok(()))
    }
}

/// Stand-in used without the `gstreamer` feature. Always fails.
pub fn write_reel(
    _path: &Path,
    _spec: VideoSpec,
    _pictures: impl Iterator<Item = (Arc<[Option<crate::Footage>]>, u64)>,
    _stop: &AtomicBool,
) -> Result<(), MediaError> {
    Err(MediaError::Encode(NO_SUPPORT.into()))
}

/// Stand-in used without the `gstreamer` feature. Starting always fails.
#[derive(Debug)]
pub struct Encoder {
    _unconstructible: Box<std::convert::Infallible>,
}

impl Encoder {
    pub fn stats(&self) -> crate::EncoderStats {
        crate::EncoderStats::default()
    }
    pub fn record(
        _path: &Path,
        _spec: VideoSpec,
        _codec: Codec,
        _audio: Option<SoundOf<'_>>,
    ) -> Result<Self, MediaError> {
        Err(MediaError::Encode(NO_SUPPORT.into()))
    }

    pub fn stream(
        _destinations: &[String],
        _spec: VideoSpec,
        _audio: Option<SoundOf<'_>>,
    ) -> Result<Self, MediaError> {
        Err(MediaError::Encode(NO_SUPPORT.into()))
    }

    pub fn record_with_input(
        path: &Path,
        spec: VideoSpec,
        codec: Codec,
        audio: Option<SoundOf<'_>>,
        _nv12: bool,
    ) -> Result<Self, MediaError> {
        Self::record(path, spec, codec, audio)
    }

    pub fn stream_with_input(
        destinations: &[String],
        spec: VideoSpec,
        audio: Option<SoundOf<'_>>,
        _nv12: bool,
    ) -> Result<Self, MediaError> {
        Self::stream(destinations, spec, audio)
    }

    pub fn replay(
        _length: Duration,
        _spec: VideoSpec,
        _audio: Option<SoundOf<'_>>,
        _nv12: bool,
    ) -> Result<Self, MediaError> {
        Err(MediaError::Encode(NO_SUPPORT.into()))
    }

    pub fn save_clip(&self, _path: &Path, _length: Duration) -> JoinHandle<Result<(), MediaError>> {
        thread::spawn(|| Err(MediaError::Encode(NO_SUPPORT.into())))
    }

    pub fn uses_nv12(&self) -> bool {
        false
    }

    pub fn push_captured_frame(
        &self,
        _rgba: impl AsRef<[u8]> + Send + 'static,
        _captured: std::time::Instant,
    ) {
    }

    pub fn push_frame(&self, _rgba: impl AsRef<[u8]> + Send + 'static) {}

    pub fn error(&self) -> Option<String> {
        None
    }

    pub fn queue_depth(&self) -> (u64, u64) {
        (0, 0)
    }

    pub fn sending(&self, _index: usize) -> bool {
        false
    }

    pub fn lost_destinations(&self) -> Vec<(usize, String)> {
        Vec::new()
    }

    pub fn finish(self) -> JoinHandle<Result<(), MediaError>> {
        thread::spawn(|| Ok(()))
    }
}

#[derive(Debug, Clone, Default)]
pub struct Guests {}

#[derive(Debug, Clone, PartialEq)]
pub enum Listener {}

impl Guests {
    pub fn stats(&self, _key: &str) -> Option<crate::GuestStats> {
        None
    }

    pub fn knows(&self, _key: &str) -> bool {
        false
    }

    pub fn are_watching(&self) -> bool {
        false
    }

    pub fn show(
        &self,
        _rgba: impl AsRef<[u8]> + Send + 'static,
        _spec: VideoSpec,
        _captured: std::time::Instant,
    ) {
    }

    pub fn listener(&self, _key: &str) -> Option<Listener> {
        None
    }
}

/// Stand-in used without the `gstreamer` feature. Starting always fails.
#[derive(Debug)]
pub struct GuestHub {
    _unconstructible: Box<std::convert::Infallible>,
}

impl GuestHub {
    pub fn start(_socket: std::net::UdpSocket) -> Result<Self, MediaError> {
        Err(MediaError::Guests(NO_SUPPORT.into()))
    }

    pub fn join(
        &self,
        _guests: &Guests,
        _key: &str,
        _offer: &str,
        _again: Option<u64>,
        _hosts: &[std::net::IpAddr],
    ) -> Result<(String, u64), JoinError> {
        Err(JoinError::NoGuest)
    }

    pub fn leave(&self, _key: &str, _id: u64) {}
}

/// Stand-in used when Mixora is built without the `gstreamer` feature. Opening always fails.
#[derive(Debug)]
pub struct VideoPlayer {
    _unconstructible: Box<std::convert::Infallible>,
}

impl VideoPlayer {
    pub fn is_delivering(&self) -> bool {
        false
    }

    pub fn stats(&self) -> crate::VideoStats {
        crate::VideoStats::default()
    }
    pub fn open(path: &Path, _audio: Option<AudioFeed>) -> Result<Self, MediaError> {
        Err(MediaError::Video {
            path: path.to_owned(),
            message: NO_SUPPORT.into(),
        })
    }

    pub fn image_sequence(first: &Path, _fps_num: u32, _fps_den: u32) -> Result<Self, MediaError> {
        Self::open(first, None)
    }

    pub fn stream(_url: &str, _audio: Option<AudioFeed>) -> Result<Self, MediaError> {
        Err(MediaError::Stream {
            message: NO_SUPPORT.into(),
        })
    }

    pub fn camera(device: &str) -> Result<Self, MediaError> {
        Err(MediaError::Camera {
            device: device.to_owned(),
            message: NO_SUPPORT.into(),
        })
    }

    pub fn desktop(_target: &crate::DesktopTarget) -> Result<Self, MediaError> {
        Err(MediaError::Desktop(NO_SUPPORT.into()))
    }

    pub fn guest(
        _guests: &Guests,
        _key: &str,
        _audio: Option<AudioFeed>,
    ) -> Result<Self, MediaError> {
        Err(MediaError::Guests(NO_SUPPORT.into()))
    }

    pub fn audio_device(device: &SoundDevice, _audio: AudioFeed) -> Result<Self, MediaError> {
        Err(MediaError::AudioDevice {
            device: device.name.clone(),
            message: NO_SUPPORT.into(),
        })
    }

    pub fn advance(&self, _at: std::time::Instant) {}

    pub fn with_latest_frame<T>(
        &self,
        _at: std::time::Instant,
        _upload: impl FnOnce(u32, u32, &[u8]) -> T,
    ) -> Option<T> {
        None
    }

    pub fn take_frame(&self) -> Option<Frame> {
        None
    }

    pub fn error(&self) -> Option<String> {
        None
    }

    pub fn finished(&self) -> bool {
        false
    }

    pub fn set_tally(&self, _preview: bool, _program: bool) {}

    pub fn set_playing(&self, _playing: bool) {}

    pub fn set_looping(&self, _looping: bool) {}

    pub fn seek(&self, _position: Duration) {}
}
