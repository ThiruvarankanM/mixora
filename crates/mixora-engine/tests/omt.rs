#![cfg(feature = "gstreamer")]

use std::time::{Duration, Instant};

use mixora_core::{Action, FrameRate, InputId, InputSource, Rgba, Show, VideoFormat};
use mixora_engine::Engine;
use mixora_omt::{Outgoing, Reach, Sender, Tally};
use mixora_render::{Output, RenderError};

const CAMERA: InputId = InputId(1);
const COLOR: InputId = InputId(2);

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

#[test]
fn a_source_is_shown_and_told_when_it_is_on_air() {
    let Some(mut engine) = engine() else {
        return;
    };
    let sender = Sender::open("Camera", Reach::ThisComputer).unwrap();
    let start = Instant::now();
    let until = |engine: &mut Engine, what: &str, done: &dyn Fn(&Engine) -> bool| {
        let end = Instant::now() + Duration::from_secs(20);
        while !done(engine) {
            assert!(Instant::now() < end, "{what}");
            assert!(engine.load_error(CAMERA).is_none());
            sender.show(Outgoing {
                width: 32,
                height: 16,
                rate: (25, 1),
                at: start.elapsed(),
                rgba: [230, 20, 20, 255].repeat(32 * 16),
            });
            engine
                .run_for(Duration::from_millis(40), |_, _| {})
                .unwrap();
        }
    };
    for (name, source) in [
        (
            "Camera",
            InputSource::Stream {
                url: format!("omt://127.0.0.1:{}", sender.port()),
            },
        ),
        (
            "Color",
            InputSource::Color {
                color: Rgba([0, 0, 255, 255]),
            },
        ),
    ] {
        let name = name.into();
        engine.apply(Action::AddInput { name, source }).unwrap();
    }
    let told = |preview, program| {
        let sender = &sender;
        move |_: &Engine| sender.tally() == Tally { preview, program }
    };
    engine.apply(Action::SetProgram { input: CAMERA }).unwrap();
    until(&mut engine, "on air", &told(false, true));
    until(&mut engine, "red", &|engine| {
        let pixels = engine.renderer().read_pixels(Output::Program).unwrap();
        let middle = &pixels[(9 * 32 + 16) * 4..][..3];
        middle[0] > 200 && middle[1] < 60 && middle[2] < 60
    });
    engine.apply(Action::SetProgram { input: COLOR }).unwrap();
    engine.apply(Action::SetPreview { input: CAMERA }).unwrap();
    until(&mut engine, "next", &told(true, false));
    engine.apply(Action::SetPreview { input: COLOR }).unwrap();
    until(&mut engine, "not shown", &told(false, false));
}
