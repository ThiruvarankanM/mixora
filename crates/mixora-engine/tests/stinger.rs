#![cfg(feature = "gstreamer")]

use std::path::{Path, PathBuf};
use std::time::Duration;

use mixora_core::{
    Action, FrameRate, InputId, InputSource, Playback, Rgba, Show, Stinger, TransitionKind,
    VideoFormat,
};
use mixora_engine::Engine;
use mixora_render::{Output, RenderError};

const CLIP: InputId = InputId(3);

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

/// Red on program, green in preview and a clip that is only solid blue in its middle third.
fn open(path: &Path) -> Option<Engine> {
    let show = Show::new(VideoFormat {
        width: 32,
        height: 18,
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
            return None;
        }
        Err(e) => panic!("{e}"),
    };
    let color = |r, g| InputSource::Color {
        color: Rgba([r, g, 0, 255]),
    };
    let clip = InputSource::Video {
        path: path.to_owned(),
        playback: Playback::default(),
    };
    for (name, source) in [
        ("Red", color(255, 0)),
        ("Green", color(0, 255)),
        ("Clip", clip),
    ] {
        let name = name.into();
        engine.apply(Action::AddInput { name, source }).unwrap();
    }
    let stinger = Some(Stinger {
        input: CLIP,
        cut_ms: 300,
        duration_ms: 600,
    });
    for action in [
        Action::SetProgram { input: InputId(1) },
        Action::SetPreview { input: InputId(2) },
        Action::SetStinger { slot: 1, stinger },
    ] {
        engine.apply(action).unwrap();
    }
    Some(engine)
}

fn color(engine: &Engine) -> char {
    let pixels = engine.renderer().read_pixels(Output::Program).unwrap();
    let bright = [pixels[0], pixels[1], pixels[2]].map(|c| c > 128);
    match bright {
        [true, false, false] => 'r',
        [false, true, false] => 'g',
        [false, false, true] => 'b',
        _ => '?',
    }
}

/// The colours seen on program while the stinger runs, without repeats.
fn sting(engine: &mut Engine) -> String {
    let mut seen = Vec::new();
    engine
        .run_for(Duration::from_millis(900), |frame, engine| {
            if frame == 0 {
                let kind = TransitionKind::Stinger(1);
                let duration_ms = 0;
                engine
                    .apply(Action::Transition { kind, duration_ms })
                    .unwrap();
            } else {
                seen.push(color(engine));
            }
        })
        .unwrap();
    assert!(engine.show().transition().is_none());
    seen.dedup();
    seen.into_iter().collect()
}

/// A busy computer may skip the start, but never shows the change itself.
fn assert_hidden(seen: &str, expected: &str, name: &str) {
    assert!(
        seen.len() > 1 && expected.ends_with(seen),
        "{name}: {seen}, not {expected}"
    );
}

fn check(name: &str) {
    let Some(mut engine) = open(&fixture(name)) else {
        return;
    };
    engine.finish_loading();
    assert!(engine.load_error(CLIP).is_none(), "{name} did not open");
    engine
        .run_for(Duration::from_millis(300), |_, _| {})
        .unwrap();
    assert_hidden(&sting(&mut engine), "rbg", name);
    engine
        .run_for(Duration::from_millis(300), |_, _| {})
        .unwrap();
    assert_hidden(&sting(&mut engine), "gbr", name);
}

#[test]
fn a_prores_clip_hides_the_change() {
    check("sting.mov");
}

#[test]
fn a_webm_clip_hides_the_change() {
    check("sting.webm");
}
