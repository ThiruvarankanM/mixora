#![cfg(feature = "gstreamer")]

use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use mixora_core::{Action, Event, Feed, FrameRate, InputId, InputSource, Rgba, Show, VideoFormat};
use mixora_engine::{Controller, Engine};
use mixora_omt::{Outgoing, Picture, Reach, Receiver, Sender, Tally};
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
                rgba: Box::new([230, 20, 20, 255].repeat(32 * 16)),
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

const RED: [u8; 3] = [230, 20, 20];
const BLUE: [u8; 3] = [20, 20, 230];

/// Whether part of `picture` is `color`, as well as it can be after coding.
fn has(picture: &Picture, color: [u8; 3]) -> bool {
    let mut pixels = picture.rgba.as_chunks::<4>().0.iter();
    pixels.any(|p| p.iter().zip(color).all(|(a, b)| a.abs_diff(b) < 50))
}

fn wait(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !done() {
        assert!(Instant::now() < end, "{what}");
        thread::sleep(Duration::from_millis(20));
    }
}

/// Connects to `feed` until it shows all of `colors`, and returns the last picture.
fn watch(controller: &Controller, feed: Feed, colors: &[[u8; 3]]) -> Picture {
    let on = true;
    controller.apply(Action::SetOmtOutput { feed, on }).unwrap();
    let mut port = None;
    wait("not open", || {
        port = controller
            .diagnostics()
            .unwrap()
            .omt
            .get(&feed)
            .map(|s| s.port);
        port.is_some()
    });
    let place = ([127, 0, 0, 1], port.unwrap()).into();
    let last = Arc::new(Mutex::new(None));
    let here = last.clone();
    let _receiver = Receiver::connect(&[place], false, move |event| {
        if let mixora_omt::Event::Picture(_, picture) = event {
            *here.lock().unwrap() = Some(picture);
        }
    })
    .unwrap();
    let mut seen = None;
    wait(&format!("{feed:?} never showed {colors:?}"), || {
        seen = last.lock().unwrap().take().or(seen.take());
        seen.as_ref()
            .is_some_and(|picture| colors.iter().all(|c| has(picture, *c)))
    });
    assert_eq!(controller.diagnostics().unwrap().omt[&feed].viewers, 1);
    seen.unwrap()
}

fn offers_every_picture(engine: Engine) {
    let mut engine = engine.hide_omt();
    for (name, [r, g, b]) in [("Red", RED), ("Blue", BLUE)] {
        let color = Rgba([r, g, b, 255]);
        let source = InputSource::Color { color };
        let name = name.into();
        engine.apply(Action::AddInput { name, source }).unwrap();
    }
    engine.apply(Action::SetProgram { input: CAMERA }).unwrap();
    engine.apply(Action::SetPreview { input: COLOR }).unwrap();
    let events = engine.subscribe();
    let handle = engine.start();
    let controller = handle.controller();
    let input = Feed::Input { input: COLOR };
    let picture = watch(&controller, Feed::Program, &[RED]);
    assert_eq!((picture.width, picture.height), (32, 18));
    assert!(!has(&picture, BLUE));
    assert!(!has(&watch(&controller, Feed::Preview, &[BLUE]), RED));
    assert!(!has(&watch(&controller, input, &[BLUE]), RED));
    watch(&controller, Feed::Multiview, &[RED, BLUE]);

    let off = Action::RemoveInput { input: COLOR };
    controller.apply(off).unwrap();
    wait("still offered", || {
        !controller.diagnostics().unwrap().omt.contains_key(&input)
    });
    assert!(
        events
            .try_iter()
            .all(|event| !matches!(event, Event::OmtOutputChanged { error: Some(_), .. }))
    );
    handle.stop().unwrap();
}

#[test]
fn every_picture_of_the_show_can_be_received() {
    if let Some(engine) = engine() {
        offers_every_picture(engine);
    }
}

#[test]
fn a_server_without_a_window_offers_the_same() {
    if let Some(engine) = engine() {
        offers_every_picture(engine.program_only());
    }
}
