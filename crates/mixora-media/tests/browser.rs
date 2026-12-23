use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::thread;
use std::time::{Duration, Instant};

use mixora_media::{BrowserSource, Frame, MediaError};

const PAGE: &str =
    "<body style='margin:0'><div style='width:50%;height:100%;background:red'></div></body>";

/// Longer than the browser itself may take to start.
const PATIENCE: Duration = Duration::from_secs(60);

/// The first frame painted red at its top left, the page's own content.
fn page_frame(url: &str) -> Option<Frame> {
    let browser = match BrowserSource::open(url, 64, 36) {
        Ok(browser) => browser,
        Err(MediaError::Browser { message, .. }) if message.starts_with("no Chrome") => {
            assert!(
                std::env::var_os("CI").is_none(),
                "tests must not be skipped in CI"
            );
            eprintln!("skipping: {message}");
            return None;
        }
        Err(e) => panic!("{e}"),
    };
    let end = Instant::now() + PATIENCE;
    loop {
        if let Some(frame) = browser.take_frame()
            && frame.rgba[..4] == [255, 0, 0, 255]
        {
            return Some(frame);
        }
        assert_eq!(browser.error(), None);
        assert!(Instant::now() < end, "no frame");
        thread::sleep(Duration::from_millis(20));
    }
}

const GRAPHIC: &str = "<body style='margin:0'><div id='box' style='height:100%'></div><script>
    const box = document.getElementById('box');
    function update(text) { box.style.background = JSON.parse(text).color; }
    function play() { box.style.background = 'rgb(0,255,0)'; }
    function next() { box.style.background = 'rgb(0,0,255)'; }
    function stop() { box.style.background = 'none'; }
</script>";

fn data(color: &str) -> BTreeMap<String, String> {
    [("color".to_owned(), color.to_owned())].into()
}

fn wait_for(browser: &BrowserSource, pixel: [u8; 4]) {
    let end = Instant::now() + PATIENCE;
    while browser.take_frame().is_none_or(|f| f.rgba[..4] != pixel) {
        assert_eq!(browser.error(), None);
        assert!(Instant::now() < end, "never {pixel:?}");
        thread::sleep(Duration::from_millis(5));
    }
}

fn wait_for_error(browser: &BrowserSource) -> String {
    let end = Instant::now() + PATIENCE;
    loop {
        assert!(browser.take_frame().is_none(), "a failed page has no frame");
        if let Some(error) = browser.error() {
            return error;
        }
        assert!(Instant::now() < end, "no error");
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn graphics_start_ready_and_do_as_they_are_told() {
    let file = std::env::temp_dir().join(format!("mixora graphic #{}.html", std::process::id()));
    std::fs::write(&file, GRAPHIC).unwrap();
    let Ok(graphic) = BrowserSource::graphic(file.to_str().unwrap(), &data("red"), 64, 36) else {
        return;
    };
    let end = Instant::now() + PATIENCE;
    let first = loop {
        assert_eq!(graphic.error(), None);
        assert!(Instant::now() < end, "no frame");
        if let Some(frame) = graphic.take_frame() {
            break frame;
        }
        thread::sleep(Duration::from_millis(5));
    };
    assert_eq!((first.width, first.height), (64, 36));
    assert_eq!(
        first.rgba[..4],
        [255, 0, 0, 255],
        "the data is there at once"
    );
    graphic.play();
    wait_for(&graphic, [0, 255, 0, 255]);
    graphic.next();
    wait_for(&graphic, [0, 0, 255, 255]);
    graphic.update(&data("white"));
    wait_for(&graphic, [255; 4]);
    graphic.stop();
    wait_for(&graphic, [0; 4]);
    std::fs::remove_file(file).unwrap();
}

#[test]
fn the_example_graphic_comes_on_and_goes_off() {
    let page = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/graphics/name.html"
    );
    let data = [("name".to_owned(), "Ada".to_owned())].into();
    let Ok(graphic) = BrowserSource::graphic(page, &data, 640, 360) else {
        return;
    };
    // Low on the left edge of the bar.
    let bar = (320 * 640 + 39) * 4;
    for (tell, wanted) in [
        (None, [0; 4]),
        (Some(true), [242, 183, 5, 255]),
        (Some(false), [0; 4]),
    ] {
        match tell {
            Some(true) => graphic.play(),
            Some(false) => graphic.stop(),
            None => {}
        }
        let end = Instant::now() + PATIENCE;
        while graphic
            .take_frame()
            .is_none_or(|f| f.rgba[bar..bar + 4] != wanted)
        {
            assert_eq!(graphic.error(), None);
            assert!(Instant::now() < end, "never {wanted:?}");
            thread::sleep(Duration::from_millis(5));
        }
    }
}

#[test]
fn graphics_that_cannot_be_shown_report_why() {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let missing = format!("http://{}/", server.local_addr().unwrap());
    thread::spawn(move || {
        for mut stream in server.incoming().flatten() {
            let _ = stream.read(&mut [0; 4096]);
            let _ = stream.write_all(
                b"HTTP/1.1 404 Not Found\r\ncontent-length: 4\r\nconnection: close\r\n\r\nGone",
            );
        }
    });
    let broken =
        "data:text/html,<script>function update() { throw new Error('bad data') }</script>";
    for (page, wanted) in [
        ("no such graphic.html", "ERR_FILE_NOT_FOUND"),
        (&missing, "the page answered 404"),
        (broken, "bad data"),
    ] {
        let Ok(graphic) = BrowserSource::graphic(page, &data("red"), 64, 36) else {
            return;
        };
        let error = wait_for_error(&graphic);
        assert!(error.contains(wanted), "{error}");
    }
}

fn assert_half_red(frame: &Frame) {
    assert_eq!((frame.width, frame.height), (64, 36));
    let right = frame.rgba.len() - 4;
    assert_eq!(
        frame.rgba[right + 3],
        0,
        "the page background is transparent"
    );
}

#[test]
fn renders_pages_with_a_transparent_background() {
    if let Some(frame) = page_frame(&format!("data:text/html,{PAGE}")) {
        assert_half_red(&frame);
    }
}

#[test]
fn renders_pages_served_over_http() {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", server.local_addr().unwrap());
    thread::spawn(move || {
        for mut stream in server.incoming().flatten() {
            // Browsers may open spare connections that never send a request.
            thread::spawn(move || {
                let _ = stream.read(&mut [0; 4096]);
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\ncontent-type: text/html\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{PAGE}",
                    PAGE.len()
                );
            });
        }
    });
    if let Some(frame) = page_frame(&url) {
        assert_half_red(&frame);
    }
}

#[test]
fn unreachable_pages_report_an_error() {
    let Ok(browser) = BrowserSource::open("http://127.0.0.1:9/", 64, 36) else {
        return;
    };
    let end = Instant::now() + PATIENCE;
    while browser.error().is_none() {
        assert!(Instant::now() < end, "no error");
        thread::sleep(Duration::from_millis(20));
    }
    assert!(
        browser.error().unwrap().contains("ERR_"),
        "{:?}",
        browser.error()
    );
}
