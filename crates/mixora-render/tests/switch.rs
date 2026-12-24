use mixora_core::{
    Action, FrameRate, InputId, InputSource, Mix, Rect, Rgba, Show, Transform, TransitionKind,
    VideoFormat,
};
use mixora_render::{Output, RenderError, Renderer};

const W: u32 = 64;
const H: u32 = 36;
const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

fn show(frame_rate: FrameRate) -> Show {
    let mut show = Show::new(VideoFormat {
        width: W,
        height: H,
        frame_rate,
    })
    .unwrap();
    for color in [RED, BLUE] {
        show.apply(Action::AddInput {
            name: "color".into(),
            source: InputSource::Color { color: Rgba(color) },
        })
        .unwrap();
    }
    for action in [
        Action::SetProgram { input: InputId(1) },
        Action::SetPreview { input: InputId(2) },
    ] {
        show.apply(action).unwrap();
    }
    show
}

fn renderer() -> Option<Renderer> {
    match Renderer::new(W, H) {
        Ok(renderer) => Some(renderer),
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

fn program(renderer: &mut Renderer, show: &Show) -> Vec<u8> {
    renderer.render(Output::Program, &show.program_composition(), show.inputs());
    renderer.read_pixels(Output::Program).unwrap()
}

fn preview(renderer: &mut Renderer, show: &Show) -> Vec<u8> {
    renderer.render(Output::Preview, &show.preview_composition(), show.inputs());
    renderer.read_pixels(Output::Preview).unwrap()
}

fn pixel(pixels: &[u8], (x, y): (u32, u32)) -> [u8; 4] {
    let i = ((y * W + x) * 4) as usize;
    pixels[i..i + 4].try_into().unwrap()
}

#[test]
fn every_effect_shows_the_right_first_middle_and_last_frame() {
    use TransitionKind::{AlphaFade, Fade, Fly, Merge, Slide, Wipe, Zoom};
    let Some(mut renderer) = renderer() else {
        return;
    };
    let mixed = [128, 0, 128, 255];
    let (left, right, center, corner) = ((8, 18), (56, 18), (32, 18), (2, 2));
    let middles = [
        (Fade, [(left, mixed), (right, mixed)]),
        (AlphaFade, [(left, mixed), (right, mixed)]),
        (Wipe, [(left, BLUE), (right, RED)]),
        (Slide, [(left, RED), (right, BLUE)]),
        (Zoom, [(center, mixed), (corner, RED)]),
        (Fly, [(corner, BLUE), (center, RED)]),
        (
            Merge,
            [(left, [64, 0, 128, 255]), (right, [64, 0, 128, 255])],
        ),
    ];
    for rate in [FrameRate::FPS_60, FrameRate::FPS_59_94] {
        for (duration_ms, frames) in [(500, 30), (1000, 60)] {
            for (kind, middle) in middles {
                let what = format!("{kind:?} {duration_ms} ms at {rate:?}");
                let mut show = show(rate);
                let before = program(&mut renderer, &show);
                let cued = preview(&mut renderer, &show);
                show.apply(Action::Transition { kind, duration_ms })
                    .unwrap();
                assert_eq!(program(&mut renderer, &show), before, "first: {what}");
                let mut count = 0;
                while show.transition().is_some() {
                    if count == frames / 2 {
                        let pixels = program(&mut renderer, &show);
                        for (at, expected) in middle {
                            let got = pixel(&pixels, at);
                            assert!(
                                got.iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 2),
                                "middle: {what} at {at:?}: {got:?}, expected {expected:?}"
                            );
                        }
                    }
                    show.advance_frame();
                    count += 1;
                    assert!(count <= frames, "too long: {what}");
                }
                assert_eq!(count, frames, "{what}");
                assert_eq!(program(&mut renderer, &show), cued, "last: {what}");
            }
        }
    }
}

#[test]
fn an_alpha_fade_to_a_see_through_input_never_jumps() {
    let Some(mut renderer) = renderer() else {
        return;
    };
    let mut show = show(FrameRate::FPS_60);
    let source = InputSource::Color {
        color: Rgba([0, 0, 255, 0]),
    };
    let name = "title".into();
    show.apply(Action::AddInput { name, source }).unwrap();
    show.apply(Action::SetPreview { input: InputId(3) })
        .unwrap();
    show.apply(Action::Transition {
        kind: TransitionKind::AlphaFade,
        duration_ms: 500,
    })
    .unwrap();
    let mut red = 255;
    loop {
        let [now, _, blue, _] = pixel(&program(&mut renderer, &show), (32, 18));
        assert!(red - now <= 10, "{red} to {now}");
        assert_eq!(blue, 0);
        red = now;
        if show.transition().is_none() {
            break;
        }
        show.advance_frame();
    }
    assert_eq!(red, 0);
}

#[test]
fn a_placed_cue_stays_off_air_until_it_is_cut() {
    let Some(mut renderer) = renderer() else {
        return;
    };
    let mut show = show(FrameRate::FPS_60);
    let on_air = program(&mut renderer, &show);
    let plain = preview(&mut renderer, &show);
    show.apply(Action::SetTransform {
        input: InputId(2),
        transform: Transform {
            x: 0.2,
            scale: 0.5,
            rotation: 90.0,
            crop: Rect {
                left: 0.5,
                ..Rect::FULL
            },
            ..Transform::IDENTITY
        },
    })
    .unwrap();
    let placed = preview(&mut renderer, &show);
    assert_ne!(placed, plain);
    assert_eq!(program(&mut renderer, &show), on_air);
    show.apply(Action::Cut).unwrap();
    assert_eq!(program(&mut renderer, &show), placed);
    assert_eq!(preview(&mut renderer, &show), on_air);
}

#[test]
fn a_mix_changes_its_picture_without_letting_the_one_below_through() {
    let Some(mut renderer) = renderer() else {
        return;
    };
    let mixed = [128, 0, 128, 255];
    for (kind, left, right) in [
        (TransitionKind::Fade, mixed, mixed),
        (TransitionKind::AlphaFade, mixed, mixed),
        (TransitionKind::Wipe, BLUE, RED),
    ] {
        let mut show = show(FrameRate::FPS_60);
        let green = InputSource::Color {
            color: Rgba([0, 255, 0, 255]),
        };
        let mix = InputSource::Mix {
            mix: Mix {
                preview: Some(InputId(2)),
                program: Some(InputId(1)),
                transition: None,
            },
        };
        for source in [green, mix] {
            let name = "Input".into();
            show.apply(Action::AddInput { name, source }).unwrap();
        }
        let (below, mix) = (InputId(3), InputId(4));
        show.apply(Action::SetProgram { input: below }).unwrap();
        let channel = 1;
        let input = Some(mix);
        show.apply(Action::SetOverlay { channel, input }).unwrap();
        for _ in 0..60 {
            show.advance_frame();
        }
        let mut check = |show: &Show, want: [[u8; 4]; 2]| {
            let pixels = program(&mut renderer, show);
            for (at, want) in [(8, 18), (56, 18)].into_iter().zip(want) {
                let got = pixel(&pixels, at);
                let close = got.iter().zip(want).all(|(a, b)| a.abs_diff(b) <= 2);
                assert!(close, "{kind:?} at {at:?}: {got:?}, expected {want:?}");
            }
        };
        check(&show, [RED, RED]);
        let position = 0.5;
        show.apply(Action::SetMixPosition {
            mix,
            kind,
            position,
        })
        .unwrap();
        check(&show, [left, right]);
        let position = 1.0;
        show.apply(Action::SetMixPosition {
            mix,
            kind,
            position,
        })
        .unwrap();
        check(&show, [BLUE, BLUE]);
    }
}
