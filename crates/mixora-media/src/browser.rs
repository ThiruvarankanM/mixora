use std::collections::{BTreeMap, VecDeque};
use std::io::ErrorKind;
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde_json::{Value, json};
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

use crate::{Frame, MediaError};

const LOAD_TIME: Duration = Duration::from_secs(30);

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
    scripts: Sender<String>,
    child: Child,
    profile: PathBuf,
}

impl BrowserSource {
    /// Starts rendering `url` at `width` x `height`. Loading happens in the background;
    /// failures show up in [`BrowserSource::error`].
    pub fn open(url: &str, width: u32, height: u32) -> Result<Self, MediaError> {
        Self::start(url, None, width, height)
    }

    /// Opens a web address or HTML file as a graphic. Its first frame comes once the page
    /// has loaded and shows `data`.
    pub fn graphic(
        page: &str,
        data: &BTreeMap<String, String>,
        width: u32,
        height: u32,
    ) -> Result<Self, MediaError> {
        Self::start(&address(page), Some(prepare(data)), width, height)
    }

    /// Hands new data to a graphic.
    pub fn update(&self, data: &BTreeMap<String, String>) {
        self.run(update(data));
    }

    /// Brings a graphic on.
    pub fn play(&self) {
        self.run("if (typeof play === 'function') play()".into());
    }

    /// Takes a graphic off.
    pub fn stop(&self) {
        // Every page has a built-in `stop`, which only ends loading.
        self.run(
            "if (typeof stop === 'function' && !`${stop}`.includes('[native code]')) stop()".into(),
        );
    }

    /// Moves a graphic on to its next step.
    pub fn next(&self) {
        self.run("if (typeof next === 'function') next()".into());
    }

    fn run(&self, script: String) {
        let _ = self.scripts.send(script);
    }

    fn start(
        url: &str,
        prepare: Option<String>,
        width: u32,
        height: u32,
    ) -> Result<Self, MediaError> {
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
        // Drawing on the graphics card can hold up a page's first animation by half a second.
        let steady = prepare.as_ref().map(|_| "--disable-gpu-compositing");
        let child = Command::new(&program)
            .args([
                "--headless=new",
                "--remote-debugging-port=0",
                "--no-first-run",
                "--no-default-browser-check",
                "--hide-scrollbars",
                "--mute-audio",
            ])
            .args(steady)
            .arg(format!("--user-data-dir={}", profile.display()))
            .arg("about:blank")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| fail(format!("cannot start {}: {e}", program.display())))?;
        let (scripts, waiting) = mpsc::channel();
        let source = Self {
            shared: Arc::default(),
            scripts,
            child,
            profile,
        };
        let shared = source.shared.clone();
        let profile = source.profile.clone();
        let page = Page {
            url: url.to_owned(),
            prepare,
            width,
            height,
        };
        thread::Builder::new()
            .name("mixora-browser".into())
            .spawn(move || {
                if let Err(e) = render(&profile, &page, &waiting, &shared) {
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

struct Page {
    url: String,
    // Run once the page has loaded, before its first frame.
    prepare: Option<String>,
    width: u32,
    height: u32,
}

fn address(page: &str) -> String {
    if page.contains("://") || page.starts_with("data:") {
        return page.to_owned();
    }
    let path = std::path::absolute(page).unwrap_or_else(|_| page.into());
    let mut path = path.to_string_lossy().into_owned();
    if cfg!(windows) {
        path = path.replace('\\', "/");
    }
    for (character, escaped) in [("%", "%25"), ("#", "%23"), ("?", "%3F")] {
        path = path.replace(character, escaped);
    }
    format!("file:///{}", path.trim_start_matches('/'))
}

fn update(data: &BTreeMap<String, String>) -> String {
    // Encoded twice: templates are handed JSON text and parse it themselves.
    let text = json!(json!(data).to_string());
    format!("if (typeof update === 'function') update({text})")
}

/// Fails for missing pages, which browsers show as a page of their own.
fn prepare(data: &BTreeMap<String, String>) -> String {
    format!(
        "(async () => {{
            if (location.href === 'about:blank') return false;
            if (document.readyState !== 'complete')
                await new Promise(done => addEventListener('load', done));
            const status = performance.getEntriesByType('navigation')[0]?.responseStatus;
            if (status >= 400) throw new Error(`the page answered ${{status}}`);
            {};
            await document.fonts.ready;
            await new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)));
            return true;
        }})()",
        update(data)
    )
}

fn decode(data: &Value) -> Result<Frame, String> {
    let png = base64::engine::general_purpose::STANDARD
        .decode(data.as_str().unwrap_or_default())
        .map_err(|e| e.to_string())?;
    let rgba = image::load_from_memory_with_format(&png, image::ImageFormat::Png)
        .map_err(|e| e.to_string())?
        .into_rgba8();
    Ok(Frame {
        width: rgba.width(),
        height: rgba.height(),
        rgba: rgba.into_raw(),
    })
}

/// Waits until the page is ready and pictures it.
fn first_frame(cdp: &mut Cdp, session: Option<&str>, prepare: &str) -> Result<Frame, String> {
    loop {
        let params = json!({ "expression": prepare, "awaitPromise": true });
        let done = match cdp.call(session, "Runtime.evaluate", params) {
            // The page was still on its way in, or sent the browser on to another one.
            Err(e) if e.contains("context") => continue,
            done => done?,
        };
        if let Some(details) = done.get("exceptionDetails") {
            let text = details["exception"]["description"]
                .as_str()
                .or(details["text"].as_str());
            let first = text.and_then(|t| t.lines().next()).unwrap_or("unknown");
            return Err(format!("the page failed: {first}"));
        }
        if done["result"]["value"] == true {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    let picture = cdp.call(
        session,
        "Page.captureScreenshot",
        json!({ "format": "png" }),
    )?;
    decode(&picture["data"])
}

fn render(
    profile: &Path,
    page: &Page,
    scripts: &Receiver<String>,
    shared: &Mutex<Shared>,
) -> Result<(), String> {
    let (width, height) = (page.width, page.height);
    let screencast = json!({
        "format": "png", "maxWidth": width, "maxHeight": height,
        // Otherwise Chrome may drop the picture a page comes to rest on.
        "sendLastFrame": true
    });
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
    // A graphic is pictured only once it is ready.
    if page.prepare.is_none() {
        cdp.call(session, "Page.startScreencast", screencast.clone())?;
    } else {
        cdp.deadline = Some(Instant::now() + LOAD_TIME);
    }
    let navigated = cdp.call(session, "Page.navigate", json!({ "url": page.url }))?;
    if let Some(error) = navigated["errorText"].as_str() {
        return Err(error.to_owned());
    }
    if let Some(prepare) = &page.prepare {
        let frame = first_frame(&mut cdp, session, prepare)?;
        lock(shared).frame = Some(frame);
        cdp.deadline = None;
        cdp.call(session, "Page.startScreencast", screencast)?;
    }
    let mut newest = 0.0;
    loop {
        for script in scripts.try_iter() {
            cdp.send(session, "Runtime.evaluate", json!({ "expression": script }))?;
        }
        let Some(message) = cdp.event()? else {
            continue;
        };
        if message["method"] != "Page.screencastFrame" {
            continue;
        }
        let params = &message["params"];
        cdp.send(
            session,
            "Page.screencastFrameAck",
            json!({ "sessionId": params["sessionId"] }),
        )?;
        // Chrome packs pictures in parallel, so an older one can arrive last.
        if let Some(time) = params["metadata"]["timestamp"].as_f64() {
            if time < newest {
                continue;
            }
            newest = time;
        }
        let frame = decode(&params["data"])?;
        lock(shared).frame = Some(frame);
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
    deadline: Option<Instant>,
}

impl Cdp {
    fn connect(endpoint: &str) -> Result<Self, String> {
        let (socket, _) = tungstenite::connect(endpoint).map_err(|e| e.to_string())?;
        // Lets waiting scripts through while the page stands still.
        if let MaybeTlsStream::Plain(stream) = socket.get_ref() {
            stream
                .set_read_timeout(Some(Duration::from_millis(5)))
                .map_err(|e| e.to_string())?;
        }
        Ok(Self {
            socket,
            next_id: 0,
            events: VecDeque::new(),
            deadline: None,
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
            if self.deadline.is_some_and(|end| Instant::now() > end) {
                return Err("the page did not finish loading".into());
            }
            let Some(mut message) = self.read()? else {
                continue;
            };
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

    /// The next message, if there is one yet.
    fn event(&mut self) -> Result<Option<Value>, String> {
        match self.events.pop_front() {
            Some(event) => Ok(Some(event)),
            None => self.read(),
        }
    }

    fn read(&mut self) -> Result<Option<Value>, String> {
        loop {
            match self.socket.read() {
                Ok(Message::Text(text)) => {
                    return serde_json::from_str(&text)
                        .map(Some)
                        .map_err(|e| e.to_string());
                }
                Ok(_) => {}
                Err(tungstenite::Error::Io(e))
                    if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
                {
                    return Ok(None);
                }
                Err(_) => return Err("the browser closed".into()),
            }
        }
    }
}

fn find_browser() -> Option<PathBuf> {
    find_program("MIXORA_BROWSER", INSTALLED, ON_PATH).or_else(|| {
        let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)?;
        let chrome = local.join(r"Google\Chrome\Application\chrome.exe");
        chrome.is_file().then_some(chrome)
    })
}

/// The program that `chosen` names, or else the first of those `installed` or on the `PATH`.
pub(crate) fn find_program(chosen: &str, installed: &[&str], on_path: &[&str]) -> Option<PathBuf> {
    if let Some(path) = std::env::var_os(chosen) {
        return Some(path.into());
    }
    installed
        .iter()
        .map(PathBuf::from)
        .find(|path| path.is_file())
        .or_else(|| {
            let path = std::env::var_os("PATH")?;
            std::env::split_paths(&path)
                .flat_map(|dir| on_path.iter().map(move |name| dir.join(name)))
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
    fn the_newest_frame_is_kept_and_all_are_acknowledged() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let profile =
            std::env::temp_dir().join(format!("mixora-fake-browser-{}", std::process::id()));
        std::fs::create_dir_all(&profile).unwrap();
        let port = listener.local_addr().unwrap().port();
        std::fs::write(profile.join("DevToolsActivePort"), format!("{port}\n/")).unwrap();
        let picture = |color| {
            let mut png = std::io::Cursor::new(Vec::new());
            image::RgbaImage::from_pixel(1, 1, image::Rgba(color))
                .write_to(&mut png, image::ImageFormat::Png)
                .unwrap();
            base64::engine::general_purpose::STANDARD.encode(png.into_inner())
        };
        let (newer, older) = (picture([255, 0, 0, 255]), picture([0, 0, 255, 255]));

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
                    // The older frame comes last, and both before the reply.
                    for (id, data, time) in [(1, &newer, 20.5), (2, &older, 20.4)] {
                        let frame = json!({
                            "method": "Page.screencastFrame",
                            "params": { "sessionId": id, "data": data, "metadata": { "timestamp": time } },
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
        let page = Page {
            url: "http://example.test/".into(),
            prepare: None,
            width: 1,
            height: 1,
        };
        let ended = render(&profile, &page, &mpsc::channel().1, &shared);
        std::fs::remove_dir_all(&profile).unwrap();
        assert_eq!(ended, Err("the browser closed".into()));
        assert_eq!(browser.join().unwrap(), [1, 2]);
        assert_eq!(lock(&shared).frame.take().unwrap().rgba, [255, 0, 0, 255]);
    }

    #[test]
    fn files_become_addresses() {
        assert_eq!(address("https://a.test/b?c#d"), "https://a.test/b?c#d");
        let file = address("50% #1?.html");
        assert!(file.starts_with("file:///"), "{file}");
        assert!(file.ends_with("/50%25 %231%3F.html"), "{file}");
    }
}
