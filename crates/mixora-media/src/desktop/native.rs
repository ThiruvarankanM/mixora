use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use pinray::{
    BackendPreference, CaptureEvent, CaptureSession, CaptureSource, FrameData, PinrayError,
    SourceId, VideoCaptureTarget,
};

use super::{Picture, choose};
use crate::{DesktopSources, DesktopTarget, DesktopWindow};

const FPS: u32 = 60;
const PAUSE: Duration = Duration::from_secs(1);
/// Parts of the desktop itself, which the system lists as windows.
const DESKTOP: [&str; 2] = ["Window Server", "Dock"];

type Windows = (Vec<SourceId>, Vec<DesktopWindow>);

/// macOS grants the permission only to the next start, and must not be asked every few seconds.
static REFUSED: AtomicBool = AtomicBool::new(false);

fn explain(error: &PinrayError) -> String {
    let message = error.to_string();
    if cfg!(target_os = "macos") && message.contains("permission") {
        REFUSED.store(true, Ordering::Relaxed);
        return refusal();
    }
    message
}

fn refusal() -> String {
    "allow Mixora to record the screen in System Settings, Privacy & Security, then start it again"
        .into()
}

fn list() -> Result<Vec<CaptureSource>, String> {
    if REFUSED.load(Ordering::Relaxed) {
        return Err(refusal());
    }
    pinray::enumerate_sources().map_err(|e| explain(&e))
}

fn screens(sources: &[CaptureSource]) -> impl Iterator<Item = (&SourceId, &str)> {
    sources.iter().filter_map(|source| match source {
        CaptureSource::Display(d) => Some((&d.id, d.name.trim_start_matches(r"\\.\"))),
        _ => None,
    })
}

fn windows(sources: &[CaptureSource]) -> Windows {
    sources
        .iter()
        .filter_map(|source| match source {
            CaptureSource::Window(w) if !w.title.is_empty() => {
                let app = w.app_name.clone().unwrap_or_default();
                let title = w.title.clone();
                (!DESKTOP.contains(&app.as_str()))
                    .then(|| (w.id.clone(), DesktopWindow { app, title }))
            }
            _ => None,
        })
        .unzip()
}

pub(super) fn sources() -> Result<DesktopSources, String> {
    let sources = list()?;
    Ok(DesktopSources {
        screens: screens(&sources).map(|(_, name)| name.to_owned()).collect(),
        windows: windows(&sources).1,
        asks: false,
    })
}

pub(crate) struct Grabber {
    session: CaptureSession,
    window: Option<SourceId>,
}

impl Grabber {
    pub fn open(target: &DesktopTarget) -> Result<Self, String> {
        let sources = list()?;
        let (target, window) = match target {
            DesktopTarget::Screen(name) => {
                let (id, _) = screens(&sources)
                    .find(|(_, screen)| name.is_empty() || screen == name)
                    .ok_or("no such screen")?;
                (VideoCaptureTarget::Display(id.clone()), None)
            }
            DesktopTarget::Window(window) => {
                let (ids, windows) = windows(&sources);
                let id = ids[choose(&windows, window)?].clone();
                (VideoCaptureTarget::Window(id.clone()), Some(id))
            }
        };
        // The other way to copy a screen on Windows leaves out the mouse pointer.
        let backend = if cfg!(target_os = "windows") {
            BackendPreference::WindowsWgc
        } else {
            BackendPreference::Auto
        };
        let mut session = CaptureSession::builder()
            .backend_preference(backend)
            .video_target(target)
            .frame_rate(Some(FPS))
            .build()
            .map_err(|e| explain(&e))?;
        session.start().map_err(|e| explain(&e))?;
        Ok(Self { session, window })
    }

    /// The next picture, or `None` when nothing has changed for a while.
    pub fn next(&mut self) -> Result<Option<Picture>, String> {
        let frame = match self.session.next_event(Some(PAUSE)) {
            Ok(CaptureEvent::Video(frame)) => frame,
            Ok(CaptureEvent::End) => return Err("the capture ended".into()),
            Ok(_) => return Ok(None),
            Err(PinrayError::Timeout(_)) => return self.still_open().map(|()| None),
            Err(e) => return Err(explain(&e)),
        };
        let (width, height) = (frame.width, frame.height);
        let bgra = if frame.stride == width * 4 {
            match frame.data {
                FrameData::Host(bytes) => Some(bytes),
                _ => None,
            }
        } else {
            frame.to_tight_bytes()
        };
        let whole = width as usize * height as usize * 4;
        Ok(bgra.filter(|b| b.len() == whole).map(|bgra| Picture {
            width,
            height,
            opaque: self.window.is_none(),
            bgra,
        }))
    }

    /// A closed window sends nothing more, just like one that does not change.
    fn still_open(&self) -> Result<(), String> {
        let Some(window) = &self.window else {
            return Ok(());
        };
        let open = list()?
            .iter()
            .any(|source| matches!(source, CaptureSource::Window(w) if w.id == *window));
        if open {
            Ok(())
        } else {
            Err("the window was closed".into())
        }
    }
}

impl Drop for Grabber {
    fn drop(&mut self) {
        let _ = self.session.stop();
    }
}
