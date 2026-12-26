#![cfg(feature = "gstreamer")]

use std::path::PathBuf;
use std::time::{Duration, Instant};

use mixora_core::{Action, Event, FrameRate, InputId, InputSource, Playback, Show, VideoFormat};
use mixora_engine::Engine;
use mixora_media::{Encoder, VideoSpec};
use mixora_render::{Output, RenderError};

const CLIP: InputId = InputId(1);

fn engine() -> Option<Engine> {
    let show = Show::new(VideoFormat {
        width: 32,
        height: 18,
        frame_rate: FrameRate::FPS_60,
    })
    .unwrap();
    match Engine::new(show) {
        Ok(engine) => Some(engine),
        Err(RenderError::NoAdapter(e)) => {
            assert!(
                std::env::var_os("CI").is_none(),
                "tests must not be skipped in CI"
            );
            eprintln!("skipping GPU test: {e}");
            None
        }
        Err(e) => panic!("{e}"),
    }
}

/// One second of solid red at 10 fps.
fn clip() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/red.avi")
}

/// Runs until program shows pure red, green or blue. Opening media takes seconds on a busy machine.
fn wait_for_color(engine: &mut Engine, channel: usize) {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        engine
            .run_for(Duration::from_millis(100), |_, _| {})
            .unwrap();
        let error = engine.load_error(CLIP);
        assert!(error.is_none(), "{error:?}");
        let pixels = engine.renderer().read_pixels(Output::Program).unwrap();
        if (0..3).all(|c| (pixels[c] > 200) == (c == channel) && (c == channel || pixels[c] < 60)) {
            return;
        }
        assert!(Instant::now() < end, "{:?}", &pixels[..4]);
    }
}

#[test]
fn video_frames_reach_program_while_running() {
    let Some(mut engine) = engine() else {
        return;
    };
    engine
        .apply(Action::AddInput {
            name: "Clip".into(),
            source: InputSource::Video {
                path: clip(),
                playback: Playback::default(),
            },
        })
        .unwrap();
    engine.apply(Action::SetProgram { input: CLIP }).unwrap();
    engine
        .apply(Action::SetPlayback {
            input: CLIP,
            playback: Playback {
                playing: true,
                looping: true,
            },
        })
        .unwrap();
    wait_for_color(&mut engine, 0);

    engine.apply(Action::RemoveInput { input: CLIP }).unwrap();
    engine
        .run_for(Duration::from_millis(50), |_, _| {})
        .unwrap();
}

#[test]
fn image_sequences_reach_program() {
    let Some(mut engine) = engine() else {
        return;
    };
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("engine-sequence");
    std::fs::create_dir_all(&dir).unwrap();
    for n in 1..=3 {
        image::RgbaImage::from_pixel(32, 18, image::Rgba([0, 0, 255, 255]))
            .save(dir.join(format!("shot-{n:02}.png")))
            .unwrap();
    }
    engine
        .apply(Action::AddInput {
            name: "Sequence".into(),
            source: InputSource::ImageSequence {
                path: dir.join("shot-01.png"),
                fps: FrameRate::FPS_25,
                playback: Playback {
                    playing: true,
                    looping: true,
                },
            },
        })
        .unwrap();
    engine.apply(Action::SetProgram { input: CLIP }).unwrap();
    wait_for_color(&mut engine, 2);
}

#[test]
fn web_pages_reach_program() {
    let Some(mut engine) = engine() else {
        return;
    };
    let page = "data:text/html,<body style='background:lime'></body>";
    engine
        .apply(Action::AddInput {
            name: "Page".into(),
            source: InputSource::Browser { url: page.into() },
        })
        .unwrap();
    engine.apply(Action::SetProgram { input: CLIP }).unwrap();
    let mut pixels = Vec::new();
    for _ in 0..120 {
        engine
            .run_for(Duration::from_millis(250), |_, _| {})
            .unwrap();
        if let Some(e) = engine.load_error(CLIP) {
            if e.to_string().contains("no Chrome") {
                assert!(
                    std::env::var_os("CI").is_none(),
                    "tests must not be skipped in CI"
                );
                eprintln!("skipping: {e}");
                return;
            }
            panic!("{e}");
        }
        pixels = engine.renderer().read_pixels(Output::Program).unwrap();
        // The browser is white until it has drawn the page.
        if pixels[1] > 200 && pixels[0] < 60 {
            break;
        }
    }
    let [r, g, b, _] = pixels[..4] else {
        unreachable!()
    };
    assert!(g > 200 && r < 60 && b < 60, "{:?}", &pixels[..4]);
}

#[test]
fn broken_sources_leave_color_bars_on_program() {
    let Some(mut engine) = engine() else {
        return;
    };
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    let corrupt = dir.join("engine-corrupt.mp4");
    std::fs::write(&corrupt, b"not a video").unwrap();
    let playback = Playback {
        playing: true,
        looping: true,
    };
    let sources = [
        InputSource::TestPattern {
            pattern: mixora_core::TestPattern::ColorBars,
        },
        InputSource::Video {
            path: dir.join("engine-missing.mp4"),
            playback,
        },
        InputSource::Video {
            path: corrupt,
            playback,
        },
        InputSource::Browser {
            url: "http://127.0.0.1:9/".into(),
        },
    ];
    let broken = 2..=u32::try_from(sources.len()).unwrap();
    for source in sources {
        engine
            .apply(Action::AddInput {
                name: "Source".into(),
                source,
            })
            .unwrap();
    }
    engine
        .apply(Action::SetProgram { input: InputId(1) })
        .unwrap();
    engine
        .run_for(Duration::from_millis(100), |_, _| {})
        .unwrap();
    let bars = engine.renderer().read_pixels(Output::Program).unwrap();
    assert_ne!(bars[..4], bars[31 * 4..32 * 4]);
    let failed = |engine: &Engine| {
        broken
            .clone()
            .all(|id| engine.load_error(InputId(id)).is_some())
    };
    for _ in 0..80 {
        engine
            .run_for(Duration::from_millis(250), |_, _| {})
            .unwrap();
        assert_eq!(
            engine.renderer().read_pixels(Output::Program).unwrap(),
            bars
        );
        if failed(&engine) {
            break;
        }
    }
    assert!(failed(&engine));
    assert!(engine.load_error(InputId(1)).is_none());
    assert_eq!(engine.show().program(), Some(InputId(1)));
}

#[test]
fn a_dropped_stream_comes_back_by_itself() {
    let Some(mut engine) = engine() else {
        return;
    };
    let port = std::net::UdpSocket::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    engine
        .apply(Action::AddInput {
            name: "Stream".into(),
            source: InputSource::Stream {
                url: format!("srt://127.0.0.1:{port}?mode=listener"),
            },
        })
        .unwrap();
    engine.apply(Action::SetProgram { input: CLIP }).unwrap();
    let events = engine.subscribe();
    let spec = VideoSpec {
        width: 320,
        height: 180,
        fps_num: 30,
        fps_den: 1,
    };
    // Sends one colour until program shows it, redialling as a real sender does.
    let mut send = |channel: usize| {
        let mut pixel = [0, 0, 0, 255];
        pixel[channel] = 255;
        let frame = pixel.repeat(320 * 180);
        let mut sender: Option<Encoder> = None;
        let end = Instant::now() + Duration::from_secs(40);
        loop {
            assert!(Instant::now() < end, "no picture");
            if sender.as_ref().is_none_or(|s| s.error().is_some()) {
                let to = [format!("srt://127.0.0.1:{port}")];
                sender = Some(Encoder::stream(&to, spec, None).unwrap());
            }
            if let Some(sender) = &sender {
                sender.push_frame(frame.clone());
            }
            engine
                .run_for(Duration::from_millis(33), |_, _| {})
                .unwrap();
            let shown = engine.renderer().read_pixels(Output::Program).unwrap();
            if shown[channel] > 180 && shown[(channel + 1) % 3] < 80 {
                break;
            }
        }
    };
    send(0);
    let _ = events.try_iter().count();
    send(1);
    // The frame after the first picture announces the recovery.
    engine
        .run_for(Duration::from_millis(100), |_, _| {})
        .unwrap();
    let seen: Vec<bool> = events
        .try_iter()
        .filter_map(|event| match event {
            Event::InputFailed { input: CLIP, .. } => Some(false),
            Event::InputRecovered { input: CLIP } => Some(true),
            _ => None,
        })
        .collect();
    assert_eq!(seen, [false, true]);
}

#[test]
fn the_backup_takes_over_when_a_stream_dies_on_air() {
    let Some(mut engine) = engine() else {
        return;
    };
    let port = std::net::UdpSocket::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let blue = mixora_core::Rgba([0, 0, 255, 255]);
    let sources = [
        InputSource::Stream {
            url: format!("srt://127.0.0.1:{port}?mode=listener"),
        },
        InputSource::Color { color: blue },
    ];
    for source in sources {
        let name = "Input".into();
        engine.apply(Action::AddInput { name, source }).unwrap();
    }
    let backup = engine.show().inputs().last().unwrap().id;
    engine.apply(Action::SetProgram { input: CLIP }).unwrap();
    let spec = VideoSpec {
        width: 320,
        height: 180,
        fps_num: 30,
        fps_den: 1,
    };
    let red = [255, 0, 0, 255].repeat(320 * 180);
    let end = Instant::now() + Duration::from_secs(40);
    let mut sender: Option<Encoder> = None;
    loop {
        assert!(Instant::now() < end, "no picture");
        if sender.as_ref().is_none_or(|s| s.error().is_some()) {
            let to = [format!("srt://127.0.0.1:{port}")];
            sender = Some(Encoder::stream(&to, spec, None).unwrap());
        }
        sender.as_ref().unwrap().push_frame(red.clone());
        engine
            .run_for(Duration::from_millis(33), |_, _| {})
            .unwrap();
        let shown = engine.renderer().read_pixels(Output::Program).unwrap();
        if shown[0] > 180 && shown[2] < 80 {
            break;
        }
    }
    engine
        .apply(Action::SetBackup {
            input: CLIP,
            backup: Some(backup),
        })
        .unwrap();
    let events = engine.subscribe();
    drop(sender);
    while engine.show().program() != Some(backup) {
        assert!(Instant::now() < end, "the backup did not take over");
        engine
            .run_for(Duration::from_millis(33), |_, _| {})
            .unwrap();
    }
    engine
        .run_for(Duration::from_millis(33), |_, _| {})
        .unwrap();
    let shown = engine.renderer().read_pixels(Output::Program).unwrap();
    assert_eq!(shown[..3], [0, 0, 255]);
    let took_over = Event::BackupTookOver {
        input: CLIP,
        backup,
    };
    assert_eq!(events.try_iter().filter(|e| *e == took_over).count(), 1);
}
