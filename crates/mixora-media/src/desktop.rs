use std::thread;

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;

use crate::{DesktopSources, DesktopWindow, MediaError};

#[cfg(not(target_os = "linux"))]
#[path = "desktop/native.rs"]
mod system;
#[cfg(target_os = "linux")]
#[path = "desktop/x11.rs"]
mod system;
#[cfg(target_os = "linux")]
mod wayland;

pub(crate) use system::Grabber;
#[cfg(target_os = "linux")]
pub(crate) use wayland::Portal;

/// Blue, green, red and alpha, or padding when `opaque`.
#[derive(Debug)]
pub(crate) struct Picture {
    pub width: u32,
    pub height: u32,
    pub opaque: bool,
    pub bgra: Vec<u8>,
}

/// Whether the system lets the user choose each time a screen or window opens, as Wayland does.
pub fn desktop_asks() -> bool {
    cfg!(target_os = "linux")
        && std::env::var_os("WAYLAND_DISPLAY").is_some_and(|display| !display.is_empty())
}

/// The screens and windows that `VideoPlayer::desktop` can show.
/// macOS asks for permission to record the screen the first time. Empty if `desktop_asks`.
pub fn desktop_sources() -> Result<DesktopSources, MediaError> {
    if desktop_asks() {
        return Ok(DesktopSources::default());
    }
    system::sources().map_err(MediaError::Desktop)
}

/// The place of `wanted`, or else of the first window of the same program.
fn choose(windows: &[DesktopWindow], wanted: &DesktopWindow) -> Result<usize, String> {
    windows
        .iter()
        .position(|w| w == wanted)
        .or_else(|| windows.iter().position(|w| w.app == wanted.app))
        .ok_or_else(|| format!("{:?} has no open window", wanted.app))
}

pub(crate) fn source() -> gst_app::AppSrc {
    let source = gst_app::AppSrc::builder()
        .is_live(true)
        .do_timestamp(true)
        .format(gst::Format::Time)
        .build();
    source.set_property_from_str("leaky-type", "downstream");
    source.set_property("max-buffers", 2_u64);
    source
}

/// Hands pictures from `grabber` to `source` until its pipeline stops.
pub(crate) fn feed(
    mut grabber: Grabber,
    source: gst_app::AppSrc,
    on_picture: impl Fn() + Send + 'static,
    on_lost: impl FnOnce(String) + Send + 'static,
) -> Result<(), String> {
    let run = move || {
        let mut format = None;
        while source.current_state() != gst::State::Null {
            match grabber.next() {
                Ok(Some(picture)) => {
                    let new = (picture.width, picture.height, picture.opaque);
                    if format.replace(new) != Some(new) {
                        source.set_caps(caps(&picture).as_ref());
                    }
                    let buffer = gst::Buffer::from_mut_slice(picture.bgra);
                    if source.push_buffer(buffer).is_err() {
                        return;
                    }
                    on_picture();
                }
                Ok(None) => {}
                Err(why) => return on_lost(why),
            }
        }
    };
    thread::Builder::new()
        .name("mixora-desktop".into())
        .spawn(run)
        .map(drop)
        .map_err(|e| e.to_string())
}

fn caps(picture: &Picture) -> Option<gst::Caps> {
    let format = if picture.opaque {
        gst_video::VideoFormat::Bgrx
    } else {
        gst_video::VideoFormat::Bgra
    };
    gst_video::VideoInfo::builder(format, picture.width, picture.height)
        .build()
        .and_then(|info| info.to_caps())
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_is_found_by_title_and_then_by_program() {
        let window = |app: &str, title: &str| DesktopWindow {
            app: app.into(),
            title: title.into(),
        };
        let windows = [
            window("Mail", "Talk"),
            window("Keynote", "Notes"),
            window("Keynote", "Talk"),
        ];
        assert_eq!(choose(&windows, &window("Keynote", "Talk")), Ok(2));
        assert_eq!(choose(&windows, &window("Keynote", "Talk, edited")), Ok(1));
        assert!(choose(&windows, &window("Safari", "Talk")).is_err());
    }
}
