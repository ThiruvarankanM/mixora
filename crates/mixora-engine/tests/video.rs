#![cfg(feature = "gstreamer")]

use std::path::PathBuf;
use std::time::Duration;

use mixora_core::{Action, FrameRate, InputId, InputSource, Playback, Show, VideoFormat};
use mixora_engine::Engine;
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
    engine
        .run_for(Duration::from_millis(1500), |_, _| {})
        .unwrap();
    assert!(
        engine.load_error(CLIP).is_none(),
        "{:?}",
        engine.load_error(CLIP)
    );
    let pixels = engine.renderer().read_pixels(Output::Program).unwrap();
    let [r, g, b, _] = pixels[..4] else {
        unreachable!()
    };
    assert!(r > 200 && g < 60 && b < 60, "{:?}", &pixels[..4]);

    engine.apply(Action::RemoveInput { input: CLIP }).unwrap();
    engine
        .run_for(Duration::from_millis(50), |_, _| {})
        .unwrap();
}
