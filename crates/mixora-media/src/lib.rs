//! Media decoding for Mixora. Turns files into frames the renderer can upload.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use thiserror::Error;

#[cfg(feature = "gstreamer")]
mod audio;
mod browser;
#[cfg(feature = "gstreamer")]
mod buses;
#[cfg(all(feature = "gstreamer", not(target_os = "linux")))]
mod channels;
#[cfg(all(feature = "gstreamer", target_os = "linux"))]
#[path = "pulse.rs"]
mod channels;
#[cfg(feature = "gstreamer")]
mod desktop;
#[cfg(feature = "gstreamer")]
mod effects;
#[cfg(feature = "gstreamer")]
mod encode;
mod footage;
#[cfg(feature = "gstreamer")]
mod footage_recorder;
#[cfg(feature = "gstreamer")]
mod gif_source;
#[cfg(feature = "gstreamer")]
mod guest;
#[cfg(feature = "gstreamer")]
mod hls;
#[cfg(feature = "gstreamer")]
mod loudness;
#[cfg(feature = "gstreamer")]
mod omt;
mod pdf;
#[cfg(feature = "gstreamer")]
mod reel;
#[cfg(feature = "gstreamer")]
mod replay;
#[cfg(feature = "gstreamer")]
mod returns;
mod slides;
mod title;
#[cfg(feature = "gstreamer")]
mod tracks;
#[cfg(feature = "gstreamer")]
mod video;
#[cfg(not(feature = "gstreamer"))]
#[path = "no_video.rs"]
mod video;
#[cfg(feature = "gstreamer")]
mod whip;

#[cfg(feature = "gstreamer")]
pub use audio::AudioFeed;
pub use browser::BrowserSource;
#[cfg(feature = "gstreamer")]
pub use buses::AudioMixer;
#[cfg(feature = "gstreamer")]
pub use desktop::{desktop_asks, desktop_sources};
#[cfg(feature = "gstreamer")]
pub use encode::Encoder;
pub use footage::{Footage, FootagePlayer, FootageWriter};
#[cfg(feature = "gstreamer")]
pub use footage_recorder::FootageRecorder;
#[cfg(feature = "gstreamer")]
pub use guest::{GuestHub, Guests};
#[cfg(feature = "gstreamer")]
pub use omt::{OmtOutput, omt_sources};
pub use pdf::PdfPainter;
#[cfg(feature = "gstreamer")]
pub use reel::write_reel;
#[cfg(feature = "gstreamer")]
pub use returns::Listener;
pub use slides::{Slides, is_presentation};
pub use title::{TitleItem, TitlePainter};
#[cfg(not(feature = "gstreamer"))]
pub use video::{
    AudioFeed, AudioMixer, Encoder, FootageRecorder, GuestHub, Guests, Listener, OmtOutput,
    desktop_asks, desktop_sources, omt_sources, write_reel,
};
pub use video::{VideoPlayer, audio_devices, audio_outputs, cameras};

// Starts GStreamer, adding the plugins an installer placed next to the app.
#[cfg(feature = "gstreamer")]
fn gst_init() -> Result<(), gstreamer::glib::Error> {
    static BUNDLED: std::sync::Once = std::sync::Once::new();
    gstreamer::init()?;
    BUNDLED.call_once(|| {
        let exe = std::env::current_exe().ok();
        if let Some(dir) = exe
            .as_deref()
            .and_then(Path::parent)
            .map(|d| d.join("gstreamer-1.0"))
            && dir.is_dir()
        {
            gstreamer::Registry::get().scan_path(dir);
        }
    });
    Ok(())
}

/// A sound device that can be picked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SoundPort {
    pub name: String,
    /// How many channels it has, if it says so.
    pub channels: Option<u8>,
}

/// A sound device and which of its channels to use.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SoundDevice {
    /// Empty for the system's default device.
    pub name: String,
    /// A left and a right counted from one, one for mono, or none for the usual ones.
    pub channels: Vec<u8>,
}

impl SoundDevice {
    /// The usual channels of the device named `name`.
    pub fn named(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            channels: Vec::new(),
        }
    }
}

/// Fails when a device with `count` channels lacks one of the `picked` ones.
#[cfg(feature = "gstreamer")]
fn within(picked: &[u8], count: u8) -> Result<(), String> {
    match picked.iter().find(|c| !(1..=count).contains(c)) {
        Some(channel) => Err(format!(
            "there is no channel {channel}, the device has {count}"
        )),
        None => Ok(()),
    }
}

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

/// What `VideoPlayer::desktop` shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DesktopTarget {
    /// A screen by name, or the first one when empty.
    Screen(String),
    Window(DesktopWindow),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DesktopWindow {
    pub app: String,
    pub title: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DesktopSources {
    pub screens: Vec<String>,
    pub windows: Vec<DesktopWindow>,
}

/// How a recording compresses video: H.264 with AAC, or ProRes with PCM for editing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Codec {
    #[default]
    H264,
    ProRes,
}

/// Size and rate of the frames handed to an [`Encoder`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoSpec {
    pub width: u32,
    pub height: u32,
    pub fps_num: u32,
    pub fps_den: u32,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct VideoStats {
    /// File video buffers discarded by the sink before reaching our mailbox.
    pub late: Option<u64>,
    pub received: u64,
    pub replaced: u64,
    pub age_ms: Option<u128>,
    pub size: Option<(u32, u32)>,
}

/// The connection of a guest over the last second.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct GuestStats {
    pub round_trip: Option<Duration>,
    /// Bits per second from the guest.
    pub receiving: u64,
    /// Bits per second to the guest.
    pub sending: u64,
    /// The part of what the guest sent that got lost, from 0 to 1.
    pub lost_receiving: Option<f32>,
    pub lost_sending: Option<f32>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct EncoderStats {
    pub input_format: &'static str,
    pub video_factory: &'static str,
    pub submitted: u64,
    pub skipped: u64,
    pub video_ms: Option<u64>,
    pub audio_ms: Option<u64>,
}

impl EncoderStats {
    pub fn skew_ms(self) -> Option<i64> {
        Some(i64::try_from(self.audio_ms?).ok()? - i64::try_from(self.video_ms?).ok()?)
    }
}

/// Peak and RMS loudness in dBFS, the loudest channel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Level {
    pub peak_db: f32,
    pub rms_db: f32,
}

impl Level {
    pub const FLOOR_DB: f32 = -96.0;
    pub const SILENT: Self = Self {
        peak_db: Self::FLOOR_DB,
        rms_db: Self::FLOOR_DB,
    };
}

/// Loudness by EBU R128, in LUFS. What has not been heard long enough is `None`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Loudness {
    /// Over the last 0.4 seconds.
    pub momentary: Option<f32>,
    /// Over the last 3 seconds.
    pub short_term: Option<f32>,
    /// Since the last reset, without the quiet parts.
    pub integrated: Option<f32>,
    /// Between quiet and loud parts since the last reset, in LU.
    pub range: Option<f32>,
    /// The highest peak since the last reset, in dBTP.
    pub true_peak_db: Option<f32>,
}

/// A bus sent back to the guest in a strip, without the guest.
#[derive(Debug, Clone, PartialEq)]
pub struct Return {
    pub key: u32,
    pub bus: u32,
    pub listener: Listener,
}

/// How an OMT output is doing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OmtStats {
    pub port: u16,
    pub viewers: usize,
    /// Frames that a receiver was too slow for.
    pub missed: u64,
    /// Whether receivers have it in their preview or on air.
    pub preview: bool,
    pub program: bool,
}

/// Sound an [`AudioMixer`] can give to an output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sound {
    Bus(u32),
    /// One input as it came in, before its effects and fader.
    Input(u32),
}

/// A mixer and which of its sounds an output takes, each as a track of its own.
pub type SoundOf<'a> = (&'a AudioMixer, Vec<Sound>);

/// What an [`AudioMixer`] does to one input's sound before its fader.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Effects {
    /// Low, middle and high.
    pub eq_db: [f32; 3],
    pub gate_db: Option<f32>,
    pub compressor: Option<Compressor>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Compressor {
    pub threshold_db: f32,
    pub ratio: f32,
    pub makeup_db: f32,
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
    #[error("cannot save {path}: {source}")]
    Save {
        path: PathBuf,
        source: image::ImageError,
    },
    #[error("cannot play {path}: {message}")]
    Video { path: PathBuf, message: String },
    #[error("cannot show {path}: {message}")]
    Pdf { path: PathBuf, message: String },
    /// Leaves the address out because it can hold a password.
    #[error("cannot open stream: {message}")]
    Stream { message: String },
    #[error("cannot open camera {device:?}: {message}")]
    Camera { device: String, message: String },
    #[error("cannot capture the desktop: {0}")]
    Desktop(String),
    #[error("cannot open audio device {device:?}: {message}")]
    AudioDevice { device: String, message: String },
    #[error("cannot show {url}: {message}")]
    Browser { url: String, message: String },
    #[error("guests: {0}")]
    Guests(String),
    #[error("OMT: {0}")]
    Omt(String),
    #[error("audio mixer: {0}")]
    Audio(String),
    #[error("cannot encode: {0}")]
    Encode(String),
}

/// Why a guest could not come in.
#[derive(Debug, Error)]
pub enum JoinError {
    #[error("no guest has this link")]
    NoGuest,
    #[error("someone else is using this link now")]
    Taken,
    #[error("cannot connect: {0}")]
    Offer(String),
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

/// Where a file is written until it is complete, beside `path`.
fn partial(path: &Path) -> PathBuf {
    static SAVED: AtomicU64 = AtomicU64::new(0);
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(format!(
        ".{}-{}.part",
        std::process::id(),
        SAVED.fetch_add(1, Ordering::Relaxed)
    ));
    path.with_file_name(name)
}

fn without_alpha(rgba: &[u8]) -> Vec<u8> {
    let pixels = rgba.as_chunks::<4>().0.iter();
    pixels.flat_map(|p| [p[0], p[1], p[2]]).collect()
}

/// A JPEG file of RGBA8 pixels, without their alpha.
pub fn jpeg(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let mut file = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut file, 75)
        .encode(
            &without_alpha(rgba),
            width,
            height,
            image::ExtendedColorType::Rgb8,
        )
        .expect("memory takes any picture that JPEG can hold");
    file
}

/// Writes RGBA8 pixels, without their alpha, in the format of the path's extension.
/// The file appears only once it is complete.
pub fn save_image(path: &Path, width: u32, height: u32, rgba: &[u8]) -> Result<(), MediaError> {
    let rgb = without_alpha(rgba);
    let partial = partial(path);
    let written = image::ImageFormat::from_path(path)
        .and_then(|format| {
            image::save_buffer_with_format(
                &partial,
                &rgb,
                width,
                height,
                image::ExtendedColorType::Rgb8,
                format,
            )
        })
        .and_then(|()| Ok(std::fs::rename(&partial, path)?));
    written.map_err(|source| {
        let _ = std::fs::remove_file(&partial);
        MediaError::Save {
            path: path.to_owned(),
            source,
        }
    })
}
