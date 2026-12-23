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
