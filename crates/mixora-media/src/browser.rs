use std::collections::VecDeque;
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde_json::{Value, json};
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

use crate::{Frame, MediaError};

#[derive(Debug, Default)]
struct Shared {
    frame: Option<Frame>,
    error: Option<String>,
}

/// A web page rendered with a transparent background by a headless Chrome, Edge,
/// Chromium or Brave already installed on the system.
#[derive(Debug)]
pub struct BrowserSource {
    shared: Arc<Mutex<Shared>>,
    child: Child,
    profile: PathBuf,
}

impl BrowserSource {
    /// Starts rendering `url` at `width` x `height`. Loading happens in the background;
    /// failures show up in [`BrowserSource::error`].
    pub fn open(url: &str, width: u32, height: u32) -> Result<Self, MediaError> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let fail = |message: String| MediaError::Browser {
            url: url.to_owned(),
            message,
        };
        let program = find_browser().ok_or_else(|| {
            fail("no Chrome, Edge, Chromium or Brave found; set MIXORA_BROWSER".into())
        })?;
        let profile = std::env::temp_dir().join(format!(
            "mixora-browser-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let child = Command::new(&program)
            .args([
                "--headless=new",
                "--remote-debugging-port=0",
                "--no-first-run",
                "--no-default-browser-check",
                "--hide-scrollbars",
                "--mute-audio",
            ])
            .arg(format!("--user-data-dir={}", profile.display()))
            .arg("about:blank")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| fail(format!("cannot start {}: {e}", program.display())))?;
        let source = Self {
            shared: Arc::default(),
            child,
            profile,
        };
        let shared = source.shared.clone();
        let profile = source.profile.clone();
        let url = url.to_owned();
        thread::Builder::new()
            .name("mixora-browser".into())
            .spawn(move || {
                if let Err(e) = render(&profile, &url, width, height, &shared) {
                    lock(&shared).error = Some(e);
                }
            })
            .map_err(|e| fail(e.to_string()))?;
        Ok(source)
    }

    /// The newest rendered frame, once. Pages only send a frame when they change.
    pub fn take_frame(&self) -> Option<Frame> {
        lock(&self.shared).frame.take()
    }

    pub fn error(&self) -> Option<String> {
        lock(&self.shared).error.clone()
    }
}

impl Drop for BrowserSource {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.profile);
    }
}

fn lock(shared: &Mutex<Shared>) -> std::sync::MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

fn render(
    profile: &Path,
    url: &str,
    width: u32,
    height: u32,
    shared: &Mutex<Shared>,
) -> Result<(), String> {
    let mut cdp = Cdp::connect(&devtools_endpoint(profile)?)?;
    let target = cdp.call(None, "Target.createTarget", json!({ "url": "about:blank" }))?;
    let attached = cdp.call(
        None,
        "Target.attachToTarget",
        json!({ "targetId": target["targetId"], "flatten": true }),
    )?;
    let session = attached["sessionId"].as_str().map(str::to_owned);
    let session = session.as_deref();
    cdp.call(
        session,
        "Emulation.setDeviceMetricsOverride",
        json!({ "width": width, "height": height, "deviceScaleFactor": 1, "mobile": false }),
    )?;
    cdp.call(
        session,
        "Emulation.setDefaultBackgroundColorOverride",
        json!({ "color": { "r": 0, "g": 0, "b": 0, "a": 0 } }),
    )?;
    cdp.call(session, "Page.enable", json!({}))?;
    cdp.call(
        session,
        "Page.startScreencast",
        json!({ "format": "png", "maxWidth": width, "maxHeight": height }),
    )?;
    let navigated = cdp.call(session, "Page.navigate", json!({ "url": url }))?;
    if let Some(error) = navigated["errorText"].as_str() {
        return Err(error.to_owned());
    }
    loop {
        let message = cdp.event()?;
        if message["method"] != "Page.screencastFrame" {
            continue;
        }
        let params = &message["params"];
        cdp.send(
            session,
            "Page.screencastFrameAck",
            json!({ "sessionId": params["sessionId"] }),
        )?;
        let png = base64::engine::general_purpose::STANDARD
            .decode(params["data"].as_str().unwrap_or_default())
            .map_err(|e| e.to_string())?;
        let rgba = image::load_from_memory_with_format(&png, image::ImageFormat::Png)
            .map_err(|e| e.to_string())?
            .into_rgba8();
        lock(shared).frame = Some(Frame {
            width: rgba.width(),
            height: rgba.height(),
            rgba: rgba.into_raw(),
        });
    }
}

/// The browser writes its DevTools port and path to this file once it is listening.
fn devtools_endpoint(profile: &Path) -> Result<String, String> {
    let file = profile.join("DevToolsActivePort");
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Ok(text) = std::fs::read_to_string(&file)
            && let Some((port, path)) = text.trim().split_once('\n')
        {
            return Ok(format!("ws://127.0.0.1:{}{}", port.trim(), path.trim()));
        }
        if Instant::now() > deadline {
            return Err("the browser did not start".into());
        }
        thread::sleep(Duration::from_millis(50));
    }
}

/// A minimal Chrome DevTools Protocol client.
struct Cdp {
    socket: WebSocket<MaybeTlsStream<TcpStream>>,
    next_id: u64,
    events: VecDeque<Value>,
}

impl Cdp {
    fn connect(endpoint: &str) -> Result<Self, String> {
        let (socket, _) = tungstenite::connect(endpoint).map_err(|e| e.to_string())?;
        Ok(Self {
            socket,
            next_id: 0,
            events: VecDeque::new(),
        })
    }

    fn send(&mut self, session: Option<&str>, method: &str, params: Value) -> Result<u64, String> {
        self.next_id += 1;
        let mut message = json!({ "id": self.next_id, "method": method });
        message["params"] = params;
        if let Some(session) = session {
            message["sessionId"] = session.into();
        }
        self.socket
            .send(Message::text(message.to_string()))
            .map_err(|e| e.to_string())?;
        Ok(self.next_id)
    }

    fn call(
        &mut self,
        session: Option<&str>,
        method: &str,
        params: Value,
    ) -> Result<Value, String> {
        let id = self.send(session, method, params)?;
        loop {
            let mut message = self.read()?;
            if message["id"] == id {
                if let Some(error) = message["error"]["message"].as_str() {
                    return Err(format!("{method}: {error}"));
                }
                return Ok(message["result"].take());
            }
            // Chrome stops sending frames until earlier ones are acknowledged.
            if message["method"].is_string() {
                self.events.push_back(message);
            }
        }
    }

    fn event(&mut self) -> Result<Value, String> {
        match self.events.pop_front() {
            Some(event) => Ok(event),
            None => self.read(),
        }
    }

    fn read(&mut self) -> Result<Value, String> {
        loop {
            match self.socket.read() {
                Ok(Message::Text(text)) => {
                    return serde_json::from_str(&text).map_err(|e| e.to_string());
                }
                Ok(_) => {}
                Err(_) => return Err("the browser closed".into()),
            }
        }
    }
}

fn find_browser() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("MIXORA_BROWSER") {
        return Some(path.into());
    }
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    INSTALLED
        .iter()
        .map(PathBuf::from)
        .chain(local.map(|dir| dir.join(r"Google\Chrome\Application\chrome.exe")))
        .find(|path| path.is_file())
        .or_else(|| {
            let path = std::env::var_os("PATH")?;
            std::env::split_paths(&path)
                .flat_map(|dir| ON_PATH.iter().map(move |name| dir.join(name)))
                .find(|path| path.is_file())
        })
}

#[cfg(target_os = "macos")]
const INSTALLED: &[&str] = &[
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    "/Applications/Chromium.app/Contents/MacOS/Chromium",
    "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
    "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
];
#[cfg(windows)]
const INSTALLED: &[&str] = &[
    r"C:\Program Files\Google\Chrome\Application\chrome.exe",
    r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
    r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
    r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
];
#[cfg(not(any(target_os = "macos", windows)))]
const INSTALLED: &[&str] = &[];

const ON_PATH: &[&str] = &[
    "google-chrome",
    "google-chrome-stable",
    "chromium",
    "chromium-browser",
    "microsoft-edge",
    "brave-browser",
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn frames_sent_before_the_navigation_reply_are_kept_and_acknowledged() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let profile =
            std::env::temp_dir().join(format!("mixora-fake-browser-{}", std::process::id()));
        std::fs::create_dir_all(&profile).unwrap();
        let port = listener.local_addr().unwrap().port();
        std::fs::write(profile.join("DevToolsActivePort"), format!("{port}\n/")).unwrap();
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(1, 1, image::Rgba([255, 0, 0, 255]))
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let data = base64::engine::general_purpose::STANDARD.encode(png.into_inner());

        let browser = thread::spawn(move || {
            let mut socket = tungstenite::accept(listener.accept().unwrap().0).unwrap();
            let mut acknowledged = Vec::new();
            while acknowledged.len() < 2 {
                let request: Value =
                    serde_json::from_str(socket.read().unwrap().to_text().unwrap()).unwrap();
                if request["method"] == "Page.screencastFrameAck" {
                    acknowledged.push(request["params"]["sessionId"].clone());
                    continue;
                }
                if request["method"] == "Page.navigate" {
                    for id in [1, 2] {
                        let frame = json!({
                            "method": "Page.screencastFrame",
                            "params": { "sessionId": id, "data": data },
                        });
                        socket.send(Message::text(frame.to_string())).unwrap();
                    }
                }
                let reply = json!({ "id": request["id"], "result": {} });
                socket.send(Message::text(reply.to_string())).unwrap();
            }
            acknowledged
        });
        let shared = Mutex::new(Shared::default());
        let ended = render(&profile, "http://example.test/", 1, 1, &shared);
        std::fs::remove_dir_all(&profile).unwrap();
        assert_eq!(ended, Err("the browser closed".into()));
        assert_eq!(browser.join().unwrap(), [1, 2]);
        assert_eq!(lock(&shared).frame.take().unwrap().rgba, [255, 0, 0, 255]);
    }
}
