use std::time::{Duration, Instant};

use mixora_core::{
    Action, CustomEffect, CustomTransition, Event, FrameRate, InputId, InputSource, Rgba, Show,
    TransitionKind, VideoFormat,
};
use mixora_engine::Engine;
use mixora_render::{Output, RenderError};

const KIND: TransitionKind = TransitionKind::Custom(1);
const WIPE: &str = "\
fn transition(uv: vec2f, progress: f32) -> vec4f {
    if uv.x < progress { return to_color(uv); }
    return from_color(uv);
}";
const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];

fn open(show: Show) -> Option<Engine> {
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

/// Red on program, green in preview.
fn show() -> Show {
    let mut show = Show::new(VideoFormat {
        width: 32,
        height: 18,
        frame_rate: FrameRate::FPS_60,
    })
    .unwrap();
    for (name, color) in [("Red", RED), ("Green", GREEN)] {
        let (name, color) = (name.into(), Rgba(color));
        let source = InputSource::Color { color };
        show.apply(Action::AddInput { name, source }).unwrap();
    }
    for action in [
        Action::SetProgram { input: InputId(1) },
        Action::SetPreview { input: InputId(2) },
    ] {
        show.apply(action).unwrap();
    }
    show
}

fn put(code: &str) -> Action {
    let (name, code) = ("Mine".into(), code.into());
    let transition = Some(CustomTransition { name, code });
    Action::SetCustomTransition {
        slot: 1,
        transition,
    }
}

/// The left and right end of the picture with the T-bar in the middle.
fn halfway(engine: &mut Engine) -> [[u8; 4]; 2] {
    let position = 0.5;
    let kind = KIND;
    engine
        .apply(Action::SetTransitionPosition { kind, position })
        .unwrap();
    engine
        .run_for(Duration::from_millis(50), |_, _| {})
        .unwrap();
    let pixels = engine.renderer().read_pixels(Output::Program).unwrap();
    let pixels = pixels.as_chunks::<4>().0;
    [pixels[2], pixels[29]]
}

#[test]
fn a_shader_takes_the_program_across() {
    let Some(mut engine) = open(show()) else {
        return;
    };
    engine.apply(put(WIPE)).unwrap();
    engine.finish_loading();
    assert_eq!(halfway(&mut engine), [GREEN, RED]);

    let saved = engine.show().to_show_file();
    let mut again = open(Show::from_show_file(&saved).unwrap()).unwrap();
    again.finish_loading();
    if again.show().preview().is_none() {
        again
            .apply(Action::SetPreview { input: InputId(2) })
            .unwrap();
    }
    assert_eq!(halfway(&mut again), [GREEN, RED], "ready after opening");

    let (kind, position) = (KIND, 1.0);
    engine
        .apply(Action::SetTransitionPosition { kind, position })
        .unwrap();
    assert_eq!(engine.show().program(), Some(InputId(2)));
}

fn effect(code: &str) -> Action {
    let effect = CustomEffect {
        name: "Mine".into(),
        code: code.into(),
        amount: 1.0,
    };
    Action::SetEffect {
        input: InputId(1),
        effect: Some(effect),
    }
}

fn corner(engine: &mut Engine) -> [u8; 4] {
    engine
        .run_for(Duration::from_millis(50), |_, _| {})
        .unwrap();
    let pixels = engine.renderer().read_pixels(Output::Program).unwrap();
    *pixels.first_chunk().unwrap()
}

#[test]
fn an_effect_changes_an_input_until_it_is_taken_away() {
    let Some(mut engine) = open(show()) else {
        return;
    };
    let seen = engine.subscribe();
    let turned = "fn effect(uv: vec2f, amount: f32) -> vec4f {
        let color = input_color(uv);
        return vec4f(mix(color.rgb, color.gbr, amount), color.a);
    }";
    engine.apply(effect(turned)).unwrap();
    engine.finish_loading();
    let blue = [0, 0, 255, 255];
    assert_eq!(corner(&mut engine), blue);
    let input = InputId(1);
    let amount = |amount| Action::SetEffectAmount { input, amount };
    engine.apply(amount(0.0)).unwrap();
    assert_eq!(corner(&mut engine), RED);
    engine.apply(amount(1.0)).unwrap();
    assert_eq!(corner(&mut engine), blue);

    let saved = engine.show().to_show_file();
    let mut again = open(Show::from_show_file(&saved).unwrap()).unwrap();
    again.finish_loading();
    assert_eq!(corner(&mut again), blue, "ready after opening");

    engine.apply(effect("fn effect() {}")).unwrap();
    engine.finish_loading();
    let failed = |event| {
        matches!(
            event,
            Event::EffectFailed {
                input: InputId(1),
                ..
            }
        )
    };
    assert!(seen.try_iter().any(failed));
    assert_eq!(corner(&mut engine), RED, "a broken one changes nothing");
    engine.apply(effect(turned)).unwrap();
    engine.finish_loading();
    assert_eq!(corner(&mut engine), blue);
    let effect = None;
    engine.apply(Action::SetEffect { input, effect }).unwrap();
    assert_eq!(corner(&mut engine), RED);
}

#[test]
fn a_wrong_shader_is_reported_and_fades() {
    let Some(mut engine) = open(show()) else {
        return;
    };
    let seen = engine.subscribe();
    engine.apply(put(WIPE)).unwrap();
    engine
        .apply(put(&WIPE.replace("to_color", "nothing")))
        .unwrap();
    let started = Instant::now();
    let error = loop {
        engine
            .run_for(Duration::from_millis(50), |_, _| {})
            .unwrap();
        let failed = seen.try_iter().find_map(|event| match event {
            Event::CustomTransitionFailed { slot: 1, error } => Some(error),
            _ => None,
        });
        if let Some(error) = failed {
            break error;
        }
        assert!(started.elapsed() < Duration::from_secs(60), "no answer");
    };
    assert!(error.starts_with("line 2: "), "{error}");
    let [left, right] = halfway(&mut engine);
    assert_eq!(left, right);
    assert!(left[0] > 100 && left[1] > 100, "{left:?}");
}
