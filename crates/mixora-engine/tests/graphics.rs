use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use mixora_core::{Action, Event, Graphic, InputId, InputSource, Rgba, Show, VideoFormat};
use mixora_engine::Engine;
use mixora_render::{Output, RenderError};

const WHITE: InputId = InputId(1);
const NAME: InputId = InputId(2);
const PATIENCE: Duration = Duration::from_secs(60);

/// Colours the left half and leaves the rest clear, once it has been told to play.
fn page(color: &str) -> String {
    format!(
        "<body style='margin:0'><div id='box' style='width:50%;height:100vh'></div><script>
        const box = document.getElementById('box');
        function update(text) {{ box.style.opacity = JSON.parse(text).opacity; }}
        function play() {{ box.style.background = '{color}'; }}
        function next() {{ box.style.background = 'black'; }}
        function stop() {{ box.style.background = 'none'; }}
        </script>"
    )
}

fn answer(mut stream: TcpStream, repaired: &AtomicBool) {
    let mut request = [0; 4096];
    let length = stream.read(&mut request).unwrap_or(0);
    let request = String::from_utf8_lossy(&request[..length]);
    let (status, body) = if request.starts_with("GET /red ") {
        ("200 OK", page("rgb(255,0,0)"))
    } else if request.starts_with("GET /slow ") {
        thread::sleep(Duration::from_millis(800));
        ("200 OK", page("rgb(0,255,0)"))
    } else if request.starts_with("GET /broken ") && repaired.load(Ordering::Relaxed) {
        ("200 OK", page("rgb(0,0,255)"))
    } else {
        ("404 Not Found", "<body style='background:gray'>Gone".into())
    };
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\ncontent-type: text/html\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
}

fn graphic(address: &str, page: &str) -> Graphic {
    Graphic {
        page: format!("http://{address}/{page}"),
        data: [("opacity".to_owned(), "1".to_owned())].into(),
        leave_ms: 500,
    }
}

/// Runs until `done`, and returns each new colour the left half had. The right half stays white.
fn watch(engine: &mut Engine, done: impl Fn(&Engine, [u8; 3]) -> bool) -> Vec<[u8; 3]> {
    let mut seen = Vec::new();
    let end = Instant::now() + PATIENCE;
    loop {
        engine
            .run_for(Duration::from_millis(17), |_, _| {})
            .unwrap();
        let pixels = engine.renderer().read_pixels(Output::Program).unwrap();
        let left = [pixels[0], pixels[1], pixels[2]];
        let right = &pixels[31 * 4..31 * 4 + 3];
        assert_eq!(right, [255; 3], "the page is transparent");
        if seen.last() != Some(&left) {
            seen.push(left);
        }
        if done(engine, left) {
            return seen;
        }
        let error = engine.load_error(NAME);
        assert!(Instant::now() < end, "saw {seen:?}, {error:?}");
    }
}

#[test]
fn a_graphic_is_replaced_only_when_the_new_one_is_ready() {
    let format = VideoFormat {
        width: 32,
        height: 18,
        ..VideoFormat::default()
    };
    let mut engine = match Engine::new(Show::new(format).unwrap()) {
        Ok(engine) => engine,
        Err(RenderError::NoAdapter(e)) if std::env::var_os("CI").is_none() => {
            eprintln!("skipping: {e}");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = server.local_addr().unwrap().to_string();
    let repaired = Arc::new(AtomicBool::new(false));
    let flag = repaired.clone();
    thread::spawn(move || {
        for stream in server.incoming().flatten() {
            let flag = flag.clone();
            thread::spawn(move || answer(stream, &flag));
        }
    });
    let events = engine.subscribe();
    let apply = |engine: &mut Engine, action| engine.apply(action).unwrap();
    for (name, source) in [
        (
            "White",
            InputSource::Color {
                color: Rgba([255; 4]),
            },
        ),
        (
            "Name",
            InputSource::Graphic {
                graphic: graphic(&address, "red"),
            },
        ),
    ] {
        let name = name.into();
        apply(&mut engine, Action::AddInput { name, source });
    }
    apply(&mut engine, Action::SetProgram { input: WHITE });
    let put = |input| Action::SetOverlay { channel: 1, input };
    apply(&mut engine, put(Some(NAME)));
    engine.finish_loading();
    if let Some(e) = engine.load_error(NAME) {
        assert!(
            e.to_string().contains("no Chrome") && std::env::var_os("CI").is_none(),
            "{e}"
        );
        eprintln!("skipping: {e}");
        return;
    }
    let (white, red, green, blue) = ([255; 3], [255, 0, 0], [0, 255, 0], [0, 0, 255]);
    let until = |wanted| move |_: &Engine, left| left == wanted;
    watch(&mut engine, until(red));

    let set = |page: &str| Action::SetGraphic {
        input: NAME,
        graphic: graphic(&address, page),
    };
    apply(&mut engine, set("slow"));
    assert_eq!(watch(&mut engine, until(green)), [red, green]);

    apply(&mut engine, set("broken"));
    let failed = |engine: &Engine, _| engine.load_error(NAME).is_some();
    assert_eq!(watch(&mut engine, failed), [green]);
    let error = engine.load_error(NAME).unwrap().to_string();
    assert!(error.contains("the page answered 404"), "{error}");

    repaired.store(true, Ordering::Relaxed);
    apply(&mut engine, Action::RetryInput { input: NAME });
    assert_eq!(watch(&mut engine, until(blue)), [green, blue]);
    watch(&mut engine, |engine, _| engine.load_error(NAME).is_none());
    let events: Vec<_> = events.try_iter().collect();
    assert!(events.contains(&Event::InputRecovered { input: NAME }));

    let mut clear = graphic(&address, "broken");
    clear.data.insert("opacity".into(), "0".into());
    let input = NAME;
    let graphic = clear.clone();
    apply(&mut engine, Action::SetGraphic { input, graphic });
    assert_eq!(watch(&mut engine, until(white)), [blue, white]);
    clear.data.insert("opacity".into(), "1".into());
    let graphic = clear;
    apply(&mut engine, Action::SetGraphic { input, graphic });
    apply(&mut engine, Action::NextGraphicStep { input });
    watch(&mut engine, until([0; 3]));

    // The page is told to go off while it is still on the overlay channel.
    apply(&mut engine, put(None));
    watch(&mut engine, until(white));
    apply(&mut engine, put(Some(NAME)));
    watch(&mut engine, until(blue));
}
