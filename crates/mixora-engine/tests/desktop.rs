#![cfg(feature = "gstreamer")]

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use mixora_core::{Action, FrameRate, InputId, InputSource, Show, VideoFormat};
use mixora_engine::Engine;
use mixora_render::Output;

const TITLE: &str = "Mixora capture test";

/// A real window filled with red.
struct Window(Child);

impl Window {
    fn open(dir: &Path) -> Self {
        let page = dir.join("red.html");
        let html = format!("<title>{TITLE}</title><body style='background:#f00'>");
        std::fs::write(&page, html).unwrap();
        let browser = std::env::var_os("MIXORA_BROWSER").expect("MIXORA_BROWSER names a browser");
        let address = page.display().to_string().replace('\\', "/");
        let window = Command::new(browser)
            .args([
                "--no-first-run",
                "--no-default-browser-check",
                "--use-mock-keychain",
                "--password-store=basic",
                "--window-position=60,60",
                "--window-size=600,500",
            ])
            .arg(format!("--user-data-dir={}", dir.join("profile").display()))
            .arg(format!("--app=file:///{}", address.trim_start_matches('/')))
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        Self(window)
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(60), "{what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn shows_red(engine: &mut Engine) -> bool {
    engine
        .run_for(Duration::from_millis(20), |_, _| {})
        .unwrap();
    let pixels = engine.renderer().read_pixels(Output::Program).unwrap();
    // Screens have colour profiles, so red is not exactly red.
    let red = |p: &&[u8]| p[0] > 180 && p[1] < 100 && p[2] < 100;
    pixels.chunks(4).filter(red).count() > 100
}

fn engine() -> Engine {
    let format = VideoFormat {
        width: 64,
        height: 64,
        frame_rate: FrameRate::FPS_60,
    };
    Engine::new(Show::new(format).unwrap()).unwrap()
}

fn show_red(engine: &mut Engine, input: InputId, source: InputSource) {
    let name = format!("{source:?}");
    engine
        .apply(Action::AddInput {
            name: name.clone(),
            source,
        })
        .unwrap();
    engine.apply(Action::SetProgram { input }).unwrap();
    engine.finish_loading();
    let error = engine.load_error(input).map(ToString::to_string);
    assert_eq!(error, None, "{name}");
    until(&name, || shows_red(engine));
}

/// `scripts/check-wayland.sh` makes the desktop for this.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "records the screen"]
fn a_shared_wayland_screen_stays_on_while_nothing_moves() {
    assert!(mixora_media::desktop_asks());
    let mut engine = engine();
    let screen = String::new();
    show_red(&mut engine, InputId(1), InputSource::Screen { screen });
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(10) {
        assert!(shows_red(&mut engine));
        let error = engine.load_error(InputId(1)).map(ToString::to_string);
        assert_eq!(error, None);
    }
}

/// CI runs this with `--ignored`.
#[test]
#[ignore = "opens a window and records the screen"]
fn a_screen_and_a_window_are_shown_until_the_window_closes() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("desktop");
    // CI caches this folder, and an old browser profile in it stays locked.
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut window = Window::open(&dir);
    let (mut found, mut listed) = (None, None);
    until("the window is listed", || {
        let sources = mixora_media::desktop_sources().unwrap();
        assert_ne!(sources.screens, Vec::<String>::new());
        let windows = &sources.windows;
        found = windows.iter().find(|w| w.title.contains(TITLE)).cloned();
        let now = (windows.len(), window.0.try_wait().unwrap());
        if listed.replace(now) != Some(now) {
            println!("browser ended: {:?}, open: {windows:?}", now.1);
        }
        found.is_some()
    });
    let found = found.unwrap();
    println!("capturing {found:?}");

    let mut engine = engine();
    let sources = [
        InputSource::Screen {
            screen: String::new(),
        },
        InputSource::Window {
            app: found.app,
            title: found.title,
        },
    ];
    for (input, source) in [InputId(1), InputId(2)].into_iter().zip(sources) {
        show_red(&mut engine, input, source);
    }

    drop(window);
    until("the closed window is reported", || {
        shows_red(&mut engine);
        engine.load_error(InputId(2)).is_some()
    });
    assert!(engine.load_error(InputId(1)).is_none());

    let _window = Window::open(&dir);
    until("the window comes back by itself", || {
        shows_red(&mut engine) && engine.load_error(InputId(2)).is_none()
    });
}
