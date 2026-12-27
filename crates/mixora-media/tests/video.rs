#![cfg(feature = "gstreamer")]

mod servers;

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};

use gstreamer as gst;
use gstreamer::prelude::*;
use mixora_media::{Frame, MediaError, VideoPlayer};

/// A one second, 10 fps, solid red 64x36 clip.
fn clip() -> &'static PathBuf {
    static CLIP: OnceLock<PathBuf> = OnceLock::new();
    CLIP.get_or_init(|| red("red.avi", 64, 36, "jpegenc ! avimux"))
}

/// Encodes a one second, 10 fps, solid red clip through `encode`, which ends in a muxer.
fn red(name: &str, width: u32, height: u32, encode: &str) -> PathBuf {
    red_frames(name, width, height, 10, encode)
}

fn red_frames(name: &str, width: u32, height: u32, frames: u32, encode: &str) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    gst::init().unwrap();
    let pipeline = gst::parse::launch(&format!(
        "videotestsrc num-buffers={frames} pattern=solid-color foreground-color=0xffff0000 \
         ! video/x-raw,width={width},height={height},framerate=10/1 ! videoconvert ! {encode} \
         ! filesink location=\"{}\"",
        // The pipeline parser reads backslashes as escapes.
        path.display().to_string().replace('\\', "/")
    ))
    .unwrap();
    pipeline.set_state(gst::State::Playing).unwrap();
    let bus = pipeline.bus().unwrap();
    let done = bus.timed_pop_filtered(
        gst::ClockTime::from_seconds(10),
        &[gst::MessageType::Eos, gst::MessageType::Error],
    );
    assert!(matches!(done.unwrap().view(), gst::MessageView::Eos(_)));
    pipeline.set_state(gst::State::Null).unwrap();
    path
}

fn assert_red(frame: &Frame) {
    let [r, g, b, a] = frame.rgba[..4] else {
        unreachable!()
    };
    assert!(
        r > 200 && g < 60 && b < 60 && a == 255,
        "{:?}",
        &frame.rgba[..4]
    );
}

fn next_frame(player: &VideoPlayer, within: Duration) -> Option<Frame> {
    let end = Instant::now() + within;
    while Instant::now() < end {
        if let Some(frame) = player.take_frame() {
            return Some(frame);
        }
        thread::sleep(Duration::from_millis(5));
    }
    None
}

#[test]
fn shows_the_first_frame_while_paused() {
    let player = VideoPlayer::open(clip(), None).unwrap();
    let frame = next_frame(&player, Duration::from_secs(15)).expect("first frame");
    assert_eq!((frame.width, frame.height), (64, 36));
    assert_red(&frame);
}

fn missing_element(encode: &str) -> Option<&str> {
    encode
        .split(" ! ")
        .filter_map(|e| e.split(' ').next())
        .find(|e| !e.contains('/') && gst::ElementFactory::find(e).is_none())
}

#[test]
fn plays_editing_and_modern_codecs() {
    gst::init().unwrap();
    let av1 = ["av1enc", "svtav1enc", "rav1enc"]
        .into_iter()
        .find(|encoder| missing_element(encoder).is_none())
        .unwrap_or("av1enc");
    // Matroska from GStreamer has no AV1 codec data, which crashes Apple's decoder.
    let av1_mkv = format!("{av1} ! av1parse ! matroskamux");
    let av1_mp4 = format!("{av1} ! av1parse ! mp4mux");
    let clips = [
        ("h264.mp4", 64, 36, "x264enc ! h264parse ! mp4mux"),
        ("h264.mov", 64, 36, "x264enc ! h264parse ! qtmux"),
        ("h264.mkv", 64, 36, "x264enc ! h264parse ! matroskamux"),
        ("prores.mov", 64, 36, "avenc_prores_ks ! qtmux"),
        (
            "dnxhd.mxf",
            1280,
            720,
            "video/x-raw,format=Y42B ! avenc_dnxhd profile=dnxhr_lb ! mxfmux",
        ),
        ("hevc.mkv", 64, 36, "x265enc ! h265parse ! matroskamux"),
        ("av1.mkv", 320, 180, &av1_mkv),
        ("av1.mp4", 320, 180, &av1_mp4),
    ];
    let mut missing = Vec::new();
    for (name, width, height, encode) in clips {
        if let Some(element) = missing_element(encode) {
            eprintln!("skipping {name}: {element} is not installed");
            missing.push(element);
            continue;
        }
        let player = VideoPlayer::open(&red(name, width, height, encode), None).unwrap();
        let frame = next_frame(&player, Duration::from_secs(15))
            .unwrap_or_else(|| panic!("{name} shows no frame"));
        assert_eq!((frame.width, frame.height), (width, height), "{name}");
        assert_red(&frame);
        assert!(
            next_frame(&player, Duration::from_millis(200)).is_none(),
            "{name} did not stay paused"
        );
        player.seek(Duration::from_millis(500));
        assert_red(
            &next_frame(&player, Duration::from_secs(5))
                .unwrap_or_else(|| panic!("{name} seek failed")),
        );
        player.set_looping(true);
        player.set_playing(true);
        thread::sleep(Duration::from_millis(1200));
        let _ = player.take_frame();
        assert_red(
            &next_frame(&player, Duration::from_secs(3))
                .unwrap_or_else(|| panic!("{name} loop failed")),
        );
        player.set_playing(false);
        player.seek(Duration::ZERO);
        assert_red(
            &next_frame(&player, Duration::from_secs(5))
                .unwrap_or_else(|| panic!("{name} restart failed")),
        );
        assert_eq!(player.error(), None, "{name}");
    }
    assert!(
        missing.is_empty() || std::env::var_os("CI").is_none(),
        "tests must not be skipped in CI, but these are missing: {missing:?}"
    );
}

#[test]
fn stops_at_the_end_unless_looping() {
    let player = VideoPlayer::open(clip(), None).unwrap();
    player.set_playing(true);
    thread::sleep(Duration::from_millis(1600));
    while player.take_frame().is_some() {}
    assert!(next_frame(&player, Duration::from_millis(400)).is_none());

    player.seek(Duration::ZERO);
    assert!(
        next_frame(&player, Duration::from_secs(2)).is_some(),
        "seek restarts"
    );

    player.set_looping(true);
    thread::sleep(Duration::from_millis(1600));
    assert!(
        next_frame(&player, Duration::from_millis(400)).is_some(),
        "loops"
    );
    assert_eq!(player.error(), None);
}

/// A clip with 1.5 seconds of video and 2 seconds of sound, or only the sound.
fn sounding(name: &str, encode: &str) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let pipeline = gst::parse::launch(&format!(
        "audiotestsrc num-buffers=96 samplesperbuffer=1000 ! audio/x-raw,rate=48000,channels=2 \
         ! audioconvert ! audioresample ! {encode} ! filesink name=file {}",
        if encode.ends_with("name=mux") {
            "videotestsrc num-buffers=45 ! video/x-raw,width=64,height=36,framerate=30/1 \
             ! videoconvert ! x264enc ! h264parse ! queue ! mux."
        } else {
            ""
        }
    ))
    .unwrap()
    .downcast::<gst::Pipeline>()
    .unwrap();
    let file = pipeline.by_name("file").unwrap();
    file.set_property("location", path.to_str().unwrap());
    pipeline.set_state(gst::State::Playing).unwrap();
    let done = pipeline.bus().unwrap().timed_pop_filtered(
        gst::ClockTime::from_seconds(10),
        &[gst::MessageType::Eos, gst::MessageType::Error],
    );
    assert!(matches!(done.unwrap().view(), gst::MessageView::Eos(_)));
    pipeline.set_state(gst::State::Null).unwrap();
    path
}

#[test]
fn a_file_is_finished_once_it_has_been_heard_to_the_end() {
    gst::init().unwrap();
    let files = [
        ("end.mp4", "avenc_aac ! aacparse ! queue ! mp4mux name=mux"),
        ("end.mov", "avenc_aac ! aacparse ! queue ! qtmux name=mux"),
        (
            "end.mkv",
            "avenc_aac ! aacparse ! queue ! matroskamux name=mux",
        ),
        ("end.wav", "wavenc"),
        ("end.mp3", "lamemp3enc"),
        ("end.flac", "flacenc"),
        ("end.ogg", "vorbisenc ! oggmux"),
        ("end.opus", "opusenc ! oggmux"),
        ("end.m4a", "avenc_aac ! aacparse ! mp4mux"),
        (
            "end.aac",
            "avenc_aac ! aacparse ! audio/mpeg,stream-format=adts",
        ),
    ];
    for (name, encode) in files {
        if let Some(element) = missing_element(encode) {
            assert!(std::env::var_os("CI").is_none(), "{element} is missing");
            eprintln!("skipping {name}: {element} is not installed");
            continue;
        }
        let player = VideoPlayer::open(&sounding(name, encode), None).unwrap();
        thread::sleep(Duration::from_millis(100));
        assert!(!player.finished(), "{name} has not played yet");
        let start = Instant::now();
        player.set_playing(true);
        while !player.finished() && start.elapsed() < Duration::from_secs(10) {
            player.advance(Instant::now());
            thread::sleep(Duration::from_millis(5));
        }
        let took = start.elapsed().as_secs_f64();
        assert!((1.85..4.0).contains(&took), "{name} took {took} s");
        player.seek(Duration::ZERO);
        assert!(!player.finished(), "{name} starts over");
        assert_eq!(player.error(), None, "{name}");
    }
}

#[test]
fn loops_without_losing_time() {
    let player = VideoPlayer::open(&red("loop.avi", 64, 36, "jpegenc ! avimux"), None).unwrap();
    player.set_looping(true);
    player.set_playing(true);
    thread::sleep(Duration::from_millis(350));
    let _ = player.take_frame();
    let mut shown = Vec::new();
    let end = Instant::now() + Duration::from_secs(10);
    while shown.len() <= 40 && Instant::now() < end {
        if player.take_frame().is_some() {
            shown.push(Instant::now());
        }
        thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(shown.len(), 41);
    // A busy machine notices single frames late, so the promptest of each loop counts.
    let promptest = |loop_frames: &[Instant], due: f64| {
        (0..10)
            .zip(loop_frames)
            .map(|(i, at)| (*at - shown[0]).as_secs_f64() - due - f64::from(i) * 0.1)
            .fold(f64::INFINITY, f64::min)
    };
    let drift = promptest(&shown[30..], 3.0) - promptest(&shown, 0.0);
    assert!(drift.abs() < 0.06, "three loops drifted {drift} s");
    assert_eq!(player.stats().late, Some(0));
}

#[test]
fn pausing_holds_the_picture_and_resuming_continues() {
    let player = VideoPlayer::open(&red("pause.avi", 64, 36, "jpegenc ! avimux"), None).unwrap();
    player.set_playing(true);
    thread::sleep(Duration::from_millis(350));
    player.set_playing(false);
    thread::sleep(Duration::from_millis(200));
    let _ = player.take_frame();
    assert!(next_frame(&player, Duration::from_millis(400)).is_none());
    player.set_playing(true);
    assert!(next_frame(&player, Duration::from_secs(2)).is_some());
}

#[test]
fn pausing_near_the_end_can_still_resume() {
    let player = VideoPlayer::open(&red("tail.avi", 64, 36, "jpegenc ! avimux"), None).unwrap();
    player.set_playing(true);
    thread::sleep(Duration::from_millis(720));
    player.set_playing(false);
    let _ = player.take_frame();
    assert!(next_frame(&player, Duration::from_millis(400)).is_none());
    player.set_playing(true);
    assert!(next_frame(&player, Duration::from_secs(2)).is_some());
}

#[test]
fn a_clip_closes_at_any_moment() {
    const CLOSES: usize = 600;
    gst::init().unwrap();
    let encode = "video/x-raw,format=I420 ! x264enc ! h264parse ! mp4mux";
    if let Some(name) = missing_element(encode) {
        eprintln!("skipping: {name} is not installed");
        return;
    }
    let path = red_frames("closing.mp4", 640, 360, 150, encode);
    let (closed, count) = std::sync::mpsc::channel();
    for _ in 0..4 {
        let (path, closed) = (path.clone(), closed.clone());
        thread::spawn(move || {
            for close in 0..CLOSES / 4 {
                let player = VideoPlayer::open(&path, None).unwrap();
                if close % 2 == 0 {
                    assert!(next_frame(&player, Duration::from_secs(5)).is_some());
                }
                if close % 4 < 2 {
                    player.seek(Duration::ZERO);
                }
                thread::sleep(Duration::from_micros(close as u64 * 997 % 4096));
                drop(player);
                closed.send(()).unwrap();
            }
        });
    }
    for close in 0..CLOSES {
        assert!(
            count.recv_timeout(Duration::from_secs(20)).is_ok(),
            "stuck after {close} closes"
        );
    }
}

#[test]
fn missing_files_fail_to_open() {
    let result = VideoPlayer::open(&PathBuf::from("does/not/exist.mp4"), None);
    assert!(matches!(result, Err(MediaError::Io { .. })), "{result:?}");
}

#[test]
fn undecodable_files_report_an_error() {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("garbage.mp4");
    std::fs::write(&path, b"not a video").unwrap();
    let player = match VideoPlayer::open(&path, None) {
        Err(MediaError::Video { .. }) => return,
        result => result.unwrap(),
    };
    let end = Instant::now() + Duration::from_secs(5);
    while player.error().is_none() && Instant::now() < end {
        thread::sleep(Duration::from_millis(10));
    }
    assert!(player.error().is_some());
}

#[test]
fn plays_numbered_images_as_a_clip() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("sequence");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for index in 1..=5 {
        let image = image::RgbaImage::from_pixel(64, 36, image::Rgba([255, 0, 0, 255]));
        image
            .save(dir.join(format!("frame-{index:03}.png")))
            .unwrap();
    }
    let player = VideoPlayer::image_sequence(&dir.join("frame-001.png"), 10, 1).unwrap();
    let frame = next_frame(&player, Duration::from_secs(15)).expect("first frame");
    assert_eq!((frame.width, frame.height), (64, 36));
    assert_red(&frame);
    player.set_playing(true);
    let mut frames = 0;
    let end = Instant::now() + Duration::from_secs(2);
    while Instant::now() < end {
        frames += usize::from(player.take_frame().is_some());
        thread::sleep(Duration::from_millis(20));
    }
    assert!(frames >= 3, "{frames} frames");
    assert_eq!(player.error(), None);
}

#[test]
fn numbered_frames_arrive_in_order_on_time_and_seek_exactly() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("numbered");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for index in 0..20_u8 {
        image::RgbaImage::from_pixel(64, 36, image::Rgba([index * 12, 0, 0, 255]))
            .save(dir.join(format!("frame-{index:03}.png")))
            .unwrap();
    }
    let number = |frame: &Frame| (u32::from(frame.rgba[0]) + 6) / 12;
    let player = VideoPlayer::image_sequence(&dir.join("frame-000.png"), 10, 1).unwrap();
    let first = next_frame(&player, Duration::from_secs(15)).expect("first frame");
    assert_eq!(number(&first), 0);

    player.set_playing(true);
    let mut shown = Vec::new();
    let end = Instant::now() + Duration::from_secs(10);
    while shown.last().is_none_or(|(n, _)| *n < 19) {
        assert!(Instant::now() < end, "stopped after {shown:?}");
        if let Some(frame) = player.take_frame() {
            shown.push((number(&frame), Instant::now()));
        }
        thread::sleep(Duration::from_millis(5));
    }
    assert!(shown.is_sorted_by_key(|(n, _)| *n), "{shown:?}");
    let (from, to) = (shown[0], shown[shown.len() - 1]);
    let expected = f64::from(to.0 - from.0) * 0.1;
    let took = (to.1 - from.1).as_secs_f64();
    assert!((took - expected).abs() < 0.15, "{took} s, not {expected} s");

    player.set_playing(false);
    player.seek(Duration::from_millis(750));
    assert!(wait_for_frame(&player, |frame| number(frame) == 7));
    assert_eq!(player.error(), None);
}

#[test]
fn plays_animated_gifs() {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("anim.gif");
    let file = std::fs::File::create(&path).unwrap();
    let mut encoder = image::codecs::gif::GifEncoder::new(file);
    for color in [[255, 0, 0, 255], [0, 0, 255, 255]] {
        let image = image::RgbaImage::from_pixel(64, 36, image::Rgba(color));
        let delay = image::Delay::from_numer_denom_ms(100, 1);
        encoder
            .encode_frame(image::Frame::from_parts(image, 0, 0, delay))
            .unwrap();
    }
    drop(encoder);
    let player = VideoPlayer::open(&path, None).unwrap();
    let frame = next_frame(&player, Duration::from_secs(15)).expect("first frame");
    assert_red(&frame);
    player.set_playing(true);
    let is_blue = |frame: &Frame| frame.rgba[2] > 200 && frame.rgba[0] < 60;
    assert!(
        wait_for_frame(&player, is_blue),
        "the last frame never showed"
    );
    player.set_looping(true);
    player.seek(Duration::ZERO);
    assert!(
        wait_for_frame(&player, |frame| !is_blue(frame)),
        "seeking back never showed the first frame"
    );
}

/// Whether a frame matching `check` arrives within 5 seconds.
fn wait_for_frame(player: &VideoPlayer, check: impl Fn(&Frame) -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end {
        if player.take_frame().is_some_and(|frame| check(&frame)) {
            return true;
        }
        thread::sleep(Duration::from_millis(10));
    }
    false
}

/// Serves the files in `dir` over HTTP and returns the address.
fn serve(dir: PathBuf) -> String {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", server.local_addr().unwrap());
    thread::spawn(move || {
        for mut stream in server.incoming().flatten() {
            let dir = dir.clone();
            thread::spawn(move || {
                let mut request = [0; 4096];
                let read = stream.read(&mut request).unwrap_or(0);
                let request = String::from_utf8_lossy(&request[..read]);
                let name = request.split([' ', '?']).nth(1).unwrap_or("/");
                let body = std::fs::read(dir.join(&name[1..])).unwrap_or_default();
                let status = if body.is_empty() {
                    "404 Not Found"
                } else {
                    "200 OK"
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(&body);
            });
        }
    });
    address
}

#[test]
fn plays_hls_streams() {
    red("hls.ts", 64, 36, "x264enc ! h264parse ! mpegtsmux");
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    std::fs::write(
        dir.join("hls.m3u8"),
        "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:1\n#EXTINF:1.0,\nhls.ts\n#EXT-X-ENDLIST\n",
    )
    .unwrap();
    let player = VideoPlayer::stream(&format!("{}/hls.m3u8", serve(dir)), None).unwrap();
    let frame = next_frame(&player, Duration::from_secs(15));
    let frame = frame.unwrap_or_else(|| panic!("no frame: {:?}", player.error()));
    assert_eq!((frame.width, frame.height), (64, 36));
    assert_red(&frame);
}

#[test]
fn plays_rtsp_and_rtmp_cameras() {
    for url in [servers::rtsp(), servers::rtmp()] {
        let player = VideoPlayer::stream(&url, None).unwrap();
        for _ in 0..10 {
            let frame = next_frame(&player, Duration::from_secs(15));
            let frame = frame.unwrap_or_else(|| panic!("no frame: {url} {:?}", player.error()));
            assert_eq!((frame.width, frame.height), (64, 36), "{url}");
            assert_red(&frame);
        }
        assert!(player.is_delivering());
    }
}

#[test]
fn unreachable_streams_report_an_error() {
    for url in [
        "rtsp://127.0.0.1:9/camera",
        "rtmp://127.0.0.1:9/live/key",
        "http://127.0.0.1:9/index.m3u8",
        "srt://127.0.0.1:9",
        "omt://127.0.0.1:9",
    ] {
        let end = Instant::now() + Duration::from_secs(15);
        let Ok(player) = VideoPlayer::stream(url, None) else {
            continue;
        };
        while player.error().is_none() {
            assert!(Instant::now() < end, "no error for {url}");
            thread::sleep(Duration::from_millis(20));
        }
    }
}

#[test]
fn stream_addresses_must_name_a_network_protocol() {
    for url in ["", "file:///etc/hosts", "clip.mp4"] {
        assert!(matches!(
            VideoPlayer::stream(url, None),
            Err(MediaError::Stream { .. })
        ));
    }
}
