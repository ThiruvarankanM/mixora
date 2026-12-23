use std::time::{Duration, Instant};

use mixora_core::{Action, FrameRate, InputId, InputSource, Rgba, Show, VideoFormat};
use mixora_engine::Engine;
use mixora_render::{Output, RenderError, Renderer};

#[test]
fn every_frame_slot_is_rendered_or_counted_as_dropped() {
    let format = VideoFormat {
        width: 64,
        height: 36,
        frame_rate: FrameRate::FPS_60,
    };
    let mut show = Show::new(format).unwrap();
    show.apply(Action::AddInput {
        name: "Red".into(),
        source: InputSource::Color {
            color: Rgba([255, 0, 0, 255]),
        },
    })
    .unwrap();
    show.apply(Action::AddInput {
        name: "Blue".into(),
        source: InputSource::Color {
            color: Rgba([0, 0, 255, 255]),
        },
    })
    .unwrap();
    show.apply(Action::SetProgram { input: InputId(1) })
        .unwrap();
    show.apply(Action::SetPreview { input: InputId(2) })
        .unwrap();

    let mut engine = match Engine::new(show) {
        Ok(engine) => engine,
        Err(RenderError::NoAdapter(e)) => {
            assert!(
                std::env::var_os("CI").is_none(),
                "tests must not be skipped in CI"
            );
            eprintln!("skipping GPU test: {e}");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    let mut ticks = 0;
    let stats = engine
        .run_for(Duration::from_millis(250), |_, _| ticks += 1)
        .unwrap();
    assert_eq!(stats.rendered + stats.dropped, 15);
    assert_eq!(stats.rendered, ticks);
    assert_eq!(
        engine.renderer().read_pixels(Output::Program).unwrap()[..4],
        [255, 0, 0, 255]
    );
    assert_eq!(
        engine.renderer().read_pixels(Output::Preview).unwrap()[..4],
        [0, 0, 255, 255]
    );

    let mut server = engine.program_only();
    server.apply(Action::Cut).unwrap();
    server
        .run_for(Duration::from_millis(100), |_, _| {})
        .unwrap();
    assert_eq!(server.show().preview(), Some(InputId(1)));
    assert_eq!(
        server.renderer().read_pixels(Output::Program).unwrap()[..4],
        [0, 0, 255, 255]
    );
}

#[test]
fn renderer_must_match_the_show_format() {
    let renderer = match Renderer::new(32, 32) {
        Ok(renderer) => renderer,
        Err(RenderError::NoAdapter(e)) => {
            assert!(
                std::env::var_os("CI").is_none(),
                "tests must not be skipped in CI"
            );
            eprintln!("skipping GPU test: {e}");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    let show = Show::new(VideoFormat::default()).unwrap();
    assert!(matches!(
        Engine::with_renderer(show, renderer),
        Err(RenderError::InvalidSize { .. })
    ));
}

#[test]
fn a_delay_is_counted_in_the_phase_that_caused_it() {
    let show = Show::new(VideoFormat {
        width: 64,
        height: 36,
        frame_rate: FrameRate::FPS_60,
    })
    .unwrap();
    let mut engine = match Engine::new(show) {
        Ok(engine) => engine,
        Err(RenderError::NoAdapter(e)) => {
            assert!(
                std::env::var_os("CI").is_none(),
                "tests must not be skipped in CI"
            );
            eprintln!("skipping GPU test: {e}");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    // A busy machine sleeps longer than asked.
    let mut slept = Duration::ZERO;
    let stats = engine
        .run_for(Duration::from_secs(1), |frame, _| {
            if frame >= 30 && slept.is_zero() {
                let began = Instant::now();
                std::thread::sleep(Duration::from_millis(200));
                slept = began.elapsed();
            }
        })
        .unwrap();
    assert_eq!(stats.rendered + stats.dropped, 60);
    let late = u64::try_from(slept.as_millis()).unwrap() * 60 / 1000;
    assert!(
        (late - 1..=late + 2).contains(&stats.command_misses),
        "slept {slept:?}: {stats:?}"
    );
    assert_eq!(
        stats.wake_misses + stats.command_misses + stats.media_misses + stats.render_misses,
        stats.dropped
    );
}
