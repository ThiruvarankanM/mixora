#![cfg(feature = "gstreamer")]

use std::path::PathBuf;
use std::time::Duration;

use mixora_core::{
    Action, FrameRate, InputId, InputSource, Multiview, MultiviewLayout, Playback, Rgba,
    ScreenSource, Show, VideoFormat, View,
};
use mixora_engine::{AudioMixer, Engine};
use mixora_render::{Output, RenderError};

const W: usize = 640;
const H: usize = 360;
const RED: [u8; 4] = [200, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 200, 255];

/// Input 1 is red and on program, input 2 is blue and on preview.
fn engine() -> Option<Engine> {
    let format = VideoFormat {
        width: 640,
        height: 360,
        frame_rate: FrameRate::FPS_30,
    };
    let mut show = Show::new(format).unwrap();
    for (name, color) in [("Red", RED), ("Blue", BLUE)] {
        show.apply(Action::AddInput {
            name: name.into(),
            source: InputSource::Color { color: Rgba(color) },
        })
        .unwrap();
    }
    show.apply(Action::SetProgram { input: InputId(1) })
        .unwrap();
    show.apply(Action::SetPreview { input: InputId(2) })
        .unwrap();
    match Engine::with_audio(show, Some(AudioMixer::new(false).unwrap())) {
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

fn show_on(engine: &mut Engine, screen: usize, source: ScreenSource) {
    engine
        .apply(Action::SetScreen {
            screen,
            source,
            display: Some(1),
        })
        .unwrap();
}

fn run(engine: &mut Engine, ms: u64) {
    engine
        .run_for(Duration::from_millis(ms), |_, _| {})
        .unwrap();
}

fn picture(engine: &Engine, screen: usize) -> Vec<[u8; 4]> {
    let output = Output::Screen(screen - 1);
    let pixels = engine.renderer().read_pixels(output).unwrap();
    pixels.as_chunks::<4>().0.to_vec()
}

fn input(id: u32) -> View {
    View::Input { input: InputId(id) }
}

#[test]
fn every_screen_shows_its_own_source() {
    let Some(mut engine) = engine() else { return };
    let center = H / 2 * W + W / 2;
    show_on(&mut engine, 1, ScreenSource::Input { input: InputId(2) });
    show_on(&mut engine, 2, ScreenSource::Input { input: InputId(1) });
    show_on(&mut engine, 3, ScreenSource::Black);
    run(&mut engine, 100);
    assert_eq!(picture(&engine, 1)[center], BLUE);
    assert_eq!(picture(&engine, 2)[center], RED);
    assert_eq!(picture(&engine, 3)[center], [0, 0, 0, 255]);

    // A cut changes program, not a screen that shows an input.
    engine.apply(Action::Cut).unwrap();
    run(&mut engine, 100);
    let program = engine.renderer().read_pixels(Output::Program).unwrap();
    assert_eq!(program[..4], BLUE);
    assert_eq!(picture(&engine, 1)[center], BLUE);
    assert_eq!(picture(&engine, 2)[center], RED);
}

#[test]
fn the_multiview_shows_pictures_borders_names_clocks_and_meters() {
    let Some(mut engine) = engine() else { return };
    let tone = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tone.wav");
    let playback = Playback {
        playing: true,
        looping: true,
    };
    engine
        .apply(Action::AddInput {
            name: "Tone".into(),
            source: InputSource::Audio {
                path: tone,
                playback,
            },
        })
        .unwrap();
    let mut multiview = Multiview {
        layout: MultiviewLayout::Four,
        views: vec![View::Program, input(2), input(3), View::Clock],
        ..Multiview::default()
    };
    engine
        .apply(Action::SetMultiview {
            multiview: multiview.clone(),
        })
        .unwrap();
    show_on(&mut engine, 1, ScreenSource::Multiview);
    run(&mut engine, 1500);
    let shown = picture(&engine, 1);
    let at = |x: usize, y: usize| shown[y * W + x];
    assert_eq!(at(100, 80), RED);
    assert_eq!(at(420, 80), BLUE);
    let [r, g, b, _] = at(100, 0);
    assert!(r > 200 && g < 60 && b < 60, "program border {r} {g} {b}");
    let [r, g, b, _] = at(420, 0);
    assert!(g > 150 && r < 80 && b < 100, "preview border {r} {g} {b}");
    let white = |from: (usize, usize), to: (usize, usize)| {
        (from.1..to.1)
            .flat_map(|y| (from.0..to.0).map(move |x| (x, y)))
            .filter(|&(x, y)| at(x, y).iter().all(|v| *v > 200))
            .count()
    };
    assert!(white((330, 155), (630, 178)) > 20, "no name under the blue");
    assert!(white((330, 220), (630, 320)) > 100, "no clock");
    // The tone's meter stands at the right of its tile, the silent input has none.
    let green = |x: usize, rows: std::ops::Range<usize>| {
        rows.filter(|&y| at(x, y)[1] > 150 && at(x, y)[0] < 80)
            .count()
    };
    assert!(green(308, 190..350) > 20, "no meter");
    assert_eq!(green(628, 10..150), 0);

    multiview.hide_labels = true;
    multiview.hide_meters = true;
    engine.apply(Action::SetMultiview { multiview }).unwrap();
    run(&mut engine, 500);
    let plain = picture(&engine, 1);
    assert_eq!(plain[170 * W + 480], BLUE);
    assert_eq!(plain[320 * W + 308], [0, 0, 0, 255]);
}
