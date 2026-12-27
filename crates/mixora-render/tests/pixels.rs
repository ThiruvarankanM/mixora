use mixora_core::{
    AudioChannel, Blend, ColorCorrection, Composition, CustomEffect, Input, InputId, InputLayer,
    InputSource, Key, Layer, Motion, MotionEffect, Rect, Rgba, Room, TestPattern, Transform,
    VirtualSet,
};
use mixora_render::{Output, Part, Piece, RenderError, Renderer, Run};

const W: u32 = 70;
const H: u32 = 8;

fn renderer() -> Option<Renderer> {
    match Renderer::new(W, H) {
        Ok(r) => Some(r),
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

fn color(id: u32, rgba: [u8; 4]) -> Input {
    Input {
        id: InputId(id),
        name: format!("color {id}"),
        source: InputSource::Color { color: Rgba(rgba) },
        transform: Transform::IDENTITY,
        color: ColorCorrection::NEUTRAL,
        key: Key::None,
        effect: None,
        audio: AudioChannel::UNITY,
        layers: Vec::new(),
        shots: Vec::new(),
        backup: None,
        ptz: None,
    }
}

fn bars(id: u32) -> Input {
    Input {
        id: InputId(id),
        name: "bars".into(),
        source: InputSource::TestPattern {
            pattern: TestPattern::ColorBars,
        },
        transform: Transform::IDENTITY,
        color: ColorCorrection::NEUTRAL,
        key: Key::None,
        effect: None,
        audio: AudioChannel::UNITY,
        layers: Vec::new(),
        shots: Vec::new(),
        backup: None,
        ptz: None,
    }
}

fn layers(layers: &[(u32, f32)]) -> Composition {
    Composition {
        layers: layers
            .iter()
            .map(|&(id, opacity)| Layer {
                opacity,
                ..Layer::new(InputId(id))
            })
            .collect(),
        ..Composition::default()
    }
}

fn pixel(pixels: &[u8], x: u32, y: u32) -> [u8; 4] {
    let i = ((y * W + x) * 4) as usize;
    pixels[i..i + 4].try_into().unwrap()
}

fn close(a: [u8; 4], b: [u8; 4]) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 1)
}

fn draw(composition: &Composition, inputs: &[Input]) -> Option<Vec<u8>> {
    let mut r = renderer()?;
    r.render(Output::Program, composition, inputs);
    Some(r.read_pixels(Output::Program).unwrap())
}

#[test]
fn empty_composition_is_black() {
    let Some(px) = draw(&Composition::default(), &[]) else {
        return;
    };
    assert_eq!(px.len(), (W * H * 4) as usize);
    assert!(px.as_chunks::<4>().0.iter().all(|p| *p == [0, 0, 0, 255]));
}

#[test]
fn solid_color_fills_frame() {
    let inputs = [color(1, [200, 40, 10, 255])];
    let Some(px) = draw(&layers(&[(1, 1.0)]), &inputs) else {
        return;
    };
    assert!(
        px.as_chunks::<4>()
            .0
            .iter()
            .all(|p| *p == [200, 40, 10, 255])
    );
}

#[test]
fn color_bars_have_seven_bars() {
    let Some(px) = draw(&layers(&[(1, 1.0)]), &[bars(1)]) else {
        return;
    };
    let expected = [
        [191, 191, 191, 255],
        [191, 191, 0, 255],
        [0, 191, 191, 255],
        [0, 191, 0, 255],
        [191, 0, 191, 255],
        [191, 0, 0, 255],
        [0, 0, 191, 255],
    ];
    for (bar, want) in (0u32..).zip(expected) {
        let x = bar * 10 + 5;
        assert!(
            close(pixel(&px, x, H / 2), want),
            "bar {bar}: {:?}",
            pixel(&px, x, H / 2)
        );
    }
}

#[test]
fn fade_blends_layers() {
    let inputs = [color(1, [0, 0, 0, 255]), color(2, [200, 100, 0, 255])];
    let Some(px) = draw(&layers(&[(1, 1.0), (2, 0.5)]), &inputs) else {
        return;
    };
    assert!(
        close(pixel(&px, 0, 0), [100, 50, 0, 255]),
        "{:?}",
        pixel(&px, 0, 0)
    );
}

#[test]
fn unknown_inputs_are_skipped() {
    let inputs = [color(1, [10, 20, 30, 255])];
    let Some(px) = draw(&layers(&[(1, 1.0), (9, 1.0)]), &inputs) else {
        return;
    };
    assert_eq!(pixel(&px, 3, 3), [10, 20, 30, 255]);
}

#[test]
fn rejects_zero_size() {
    match Renderer::new(0, 10) {
        Err(RenderError::InvalidSize { .. } | RenderError::NoAdapter(_)) => {}
        other => panic!("unexpected: {other:?}"),
    }
}

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const BLACK: [u8; 4] = [0, 0, 0, 255];
const RED_BLUE: [u8; 8] = [255, 0, 0, 255, 0, 0, 255, 255];

fn one(layer: Layer, inputs: &[Input]) -> Option<Vec<u8>> {
    draw(
        &Composition {
            layers: vec![layer],
            ..Composition::default()
        },
        inputs,
    )
}

fn moved(transform: Transform) -> Layer {
    Layer {
        transform,
        ..Layer::new(InputId(1))
    }
}

const GREEN: [u8; 4] = [0, 200, 0, 255];

#[test]
fn half_scale_leaves_black_border() {
    let layer = moved(Transform {
        scale: 0.5,
        ..Transform::IDENTITY
    });
    let Some(px) = one(layer, &[color(1, GREEN)]) else {
        return;
    };
    assert_eq!(pixel(&px, 35, 4), GREEN);
    assert_eq!(pixel(&px, 2, 0), BLACK);
    assert_eq!(pixel(&px, 67, 7), BLACK);
}

#[test]
fn x_offset_moves_right() {
    let layer = moved(Transform {
        x: 0.25,
        ..Transform::IDENTITY
    });
    let Some(px) = one(layer, &[color(1, GREEN)]) else {
        return;
    };
    assert_eq!(pixel(&px, 10, 4), BLACK);
    assert_eq!(pixel(&px, 60, 4), GREEN);
}

#[test]
fn crop_removes_source_without_moving_it() {
    let layer = moved(Transform {
        crop: Rect {
            left: 0.5,
            ..Rect::FULL
        },
        ..Transform::IDENTITY
    });
    let Some(px) = one(layer, &[color(1, GREEN)]) else {
        return;
    };
    assert_eq!(pixel(&px, 10, 4), BLACK);
    assert_eq!(pixel(&px, 60, 4), GREEN);
}

#[test]
fn clip_hides_output_area() {
    let layer = Layer {
        clip: Rect {
            right: 0.5,
            ..Rect::FULL
        },
        ..Layer::new(InputId(1))
    };
    let Some(px) = one(layer, &[color(1, GREEN)]) else {
        return;
    };
    assert_eq!(pixel(&px, 10, 4), GREEN);
    assert_eq!(pixel(&px, 60, 4), BLACK);
}

fn textured() -> Option<Renderer> {
    let mut r = renderer()?;
    r.set_frame(InputId(1), 2, 1, &RED_BLUE).unwrap();
    Some(r)
}

#[test]
fn frame_is_fitted_keeping_aspect() {
    let Some(mut r) = textured() else {
        return;
    };
    r.render(Output::Program, &layers(&[(1, 1.0)]), &[color(1, GREEN)]);
    let px = r.read_pixels(Output::Program).unwrap();
    // 2x1 fitted into 70x8 is 16x8, centered at x 27..43.
    assert_eq!(pixel(&px, 28, 4), RED);
    assert_eq!(pixel(&px, 41, 4), BLUE);
    assert_eq!(pixel(&px, 2, 4), BLACK);
    assert_eq!(pixel(&px, 67, 4), BLACK);
}

#[test]
fn rotation_turns_clockwise() {
    let Some(mut r) = textured() else {
        return;
    };
    let layer = moved(Transform {
        rotation: 90.0,
        ..Transform::IDENTITY
    });
    let composition = Composition {
        layers: vec![layer],
        ..Composition::default()
    };
    r.render(Output::Program, &composition, &[color(1, GREEN)]);
    let px = r.read_pixels(Output::Program).unwrap();
    let (top, bottom) = (pixel(&px, 35, 0), pixel(&px, 35, 7));
    assert!(top[0] > 200 && top[2] < 40, "top {top:?}");
    assert!(bottom[2] > 200 && bottom[0] < 40, "bottom {bottom:?}");
}

#[test]
fn removed_frame_falls_back_to_source() {
    let Some(mut r) = textured() else {
        return;
    };
    r.remove_frame(InputId(1));
    r.render(Output::Program, &layers(&[(1, 1.0)]), &[color(1, GREEN)]);
    assert_eq!(pixel(&r.read_pixels(Output::Program).unwrap(), 2, 4), GREEN);
}

#[test]
fn rejects_frame_with_wrong_length() {
    let Some(mut r) = renderer() else {
        return;
    };
    assert!(matches!(
        r.set_frame(InputId(1), 2, 2, &RED_BLUE),
        Err(RenderError::FrameLength {
            expected: 16,
            actual: 8
        })
    ));
}

#[test]
fn image_without_frame_is_skipped() {
    let image = Input {
        id: InputId(2),
        name: "logo".into(),
        source: InputSource::Image {
            path: "missing.png".into(),
        },
        transform: Transform::IDENTITY,
        color: ColorCorrection::NEUTRAL,
        key: Key::None,
        effect: None,
        audio: AudioChannel::UNITY,
        layers: Vec::new(),
        shots: Vec::new(),
        backup: None,
        ptz: None,
    };
    let inputs = [color(1, GREEN), image];
    let Some(px) = draw(&layers(&[(1, 1.0), (2, 1.0)]), &inputs) else {
        return;
    };
    assert_eq!(pixel(&px, 3, 3), GREEN);
}

#[test]
fn program_and_preview_are_separate_outputs() {
    let Some(mut r) = renderer() else {
        return;
    };
    let inputs = [color(1, GREEN), color(2, RED)];
    r.render(Output::Program, &layers(&[(1, 1.0)]), &inputs);
    r.render(Output::Preview, &layers(&[(2, 1.0)]), &inputs);
    assert_eq!(pixel(&r.read_pixels(Output::Program).unwrap(), 0, 0), GREEN);
    assert_eq!(pixel(&r.read_pixels(Output::Preview).unwrap(), 0, 0), RED);
}

#[test]
fn reused_readback_returns_the_latest_padded_frame() {
    let Some(mut renderer) = renderer() else {
        return;
    };
    let inputs = [color(1, GREEN), color(2, RED)];
    for (id, expected) in [(1, GREEN), (2, RED), (1, GREEN)] {
        renderer.render(Output::Program, &layers(&[(id, 1.0)]), &inputs);
        let frame = renderer.program_frame().unwrap();
        assert_eq!(pixel(frame.as_ref(), 69, 7), expected);
    }
}

#[test]
fn retained_program_frame_survives_new_submissions_and_cross_thread_release() {
    let mut renderer = match Renderer::new(64, H) {
        Ok(r) => r,
        Err(RenderError::NoAdapter(_)) => return,
        Err(e) => panic!("{e}"),
    };
    let inputs = [color(1, GREEN), color(2, RED)];
    renderer.render(Output::Program, &layers(&[(1, 1.0)]), &inputs);
    let first = renderer.program_frame().unwrap();
    let stream = first.clone();
    drop(first);
    for _ in 0..6 {
        let next = renderer
            .render_program_frame(&layers(&[(2, 1.0)]), &inputs)
            .unwrap();
        assert_eq!(next.as_ref()[..4], RED);
    }
    std::thread::spawn(move || assert_eq!(stream.as_ref()[..4], GREEN))
        .join()
        .unwrap();
}

#[test]
fn queued_program_frames_keep_their_own_pixels_and_padding() {
    let Some(mut renderer) = renderer() else {
        return;
    };
    let inputs = [color(1, GREEN), color(2, RED)];
    let first = renderer.submit_program(&layers(&[(1, 1.0)]), &inputs);
    let second = renderer.submit_program(&layers(&[(2, 1.0)]), &inputs);
    assert_eq!(pixel(first.resolve().unwrap().as_ref(), 69, 7), GREEN);
    assert_eq!(pixel(second.resolve().unwrap().as_ref(), 69, 7), RED);
}

#[test]
fn successive_uploads_are_visible_in_their_own_submission() {
    let Some(mut renderer) = renderer() else {
        return;
    };
    let inputs = [color(1, RED)];
    let program = layers(&[(1, 1.0)]);
    for _ in 0..3 {
        renderer
            .set_frame(InputId(1), 64, 8, &GREEN.repeat(512))
            .unwrap();
        let green = renderer.submit_program(&program, &inputs);
        renderer
            .set_frame(InputId(1), 64, 8, &RED.repeat(512))
            .unwrap();
        let red = renderer.submit_program(&program, &inputs);
        assert_eq!(pixel(green.resolve().unwrap().as_ref(), 35, 4), GREEN);
        assert_eq!(pixel(red.resolve().unwrap().as_ref(), 35, 4), RED);
    }
}

#[test]
fn nv12_planes_use_limited_range_bt709_and_reuse_buffers() {
    let Some(mut odd) = renderer() else { return };
    assert!(!odd.prepare_nv12());
    assert!(odd.submit_nv12().is_none());
    let mut r = Renderer::new(36, 18).unwrap();
    assert!(r.prepare_nv12());
    for (rgb, y, uv) in [
        ([0, 0, 0, 255], 16, [128, 128]),
        ([255, 255, 255, 255], 235, [128, 128]),
        ([255, 0, 0, 255], 63, [102, 240]),
        ([0, 0, 255, 255], 32, [240, 118]),
        ([0, 255, 0, 255], 173, [42, 26]),
    ] {
        r.render(Output::Program, &layers(&[(1, 1.0)]), &[color(1, rgb)]);
        let frame = r.submit_nv12().unwrap().resolve().unwrap();
        let (luma, chroma) = frame.as_ref().split_at(36 * 18);
        assert!(luma.iter().all(|value| value.abs_diff(y) <= 1));
        assert_eq!(chroma.len(), 36 * 9);
        assert!(
            chroma
                .as_chunks::<2>()
                .0
                .iter()
                .all(|pair| pair[0].abs_diff(uv[0]) <= 1 && pair[1].abs_diff(uv[1]) <= 1)
        );
    }
}

fn over_blue(top: Input) -> Option<Vec<u8>> {
    let inputs = [color(1, [0, 0, 255, 255]), top];
    draw(&layers(&[(1, 1.0), (2, 1.0)]), &inputs)
}

fn keyed(id: u32, key: Key) -> Input {
    Input { key, ..bars(id) }
}

#[test]
fn chroma_key_removes_only_the_chosen_color() {
    let key = Key::Chroma {
        color: Rgba([0, 191, 0, 255]),
        similarity: 0.3,
        smoothness: 0.05,
        spill: 0.0,
    };
    let Some(px) = over_blue(keyed(2, key)) else {
        return;
    };
    assert_eq!(
        pixel(&px, 35, 4),
        [0, 0, 255, 255],
        "green shows the layer below"
    );
    for (x, want) in [
        (5, [191, 191, 191, 255]),
        (15, [191, 191, 0, 255]),
        (45, [191, 0, 191, 255]),
        (55, [191, 0, 0, 255]),
    ] {
        assert!(close(pixel(&px, x, 4), want), "{x}: {:?}", pixel(&px, x, 4));
    }
}

#[test]
fn spill_removal_neutralises_tint_and_keeps_brightness() {
    let key = Key::Chroma {
        color: Rgba([0, 255, 0, 255]),
        similarity: 0.1,
        smoothness: 0.0,
        spill: 1.0,
    };
    let tinted = Input {
        key,
        ..color(2, [100, 140, 100, 255])
    };
    let Some(px) = over_blue(tinted) else {
        return;
    };
    let got = pixel(&px, 35, 4);
    assert!(close(got, [129, 129, 129, 255]), "{got:?}");
}

#[test]
fn luma_key_removes_dark_or_bright_pixels() {
    let key = |low, high| Key::Luma {
        low,
        high,
        smoothness: 0.0,
    };
    // Relative brightness: grey bar 0.75, red bar 0.16.
    let Some(dark_removed) = over_blue(keyed(2, key(0.3, 1.0))) else {
        return;
    };
    assert!(close(pixel(&dark_removed, 5, 4), [191, 191, 191, 255]));
    assert_eq!(pixel(&dark_removed, 55, 4), [0, 0, 255, 255]);
    let bright_removed = over_blue(keyed(2, key(0.0, 0.3))).unwrap();
    assert_eq!(pixel(&bright_removed, 5, 4), [0, 0, 255, 255]);
    assert!(close(pixel(&bright_removed, 55, 4), [191, 0, 0, 255]));
}

#[test]
fn color_correction_changes_each_control() {
    let neutral = ColorCorrection::NEUTRAL;
    let cases = [
        (
            ColorCorrection {
                brightness: 0.2,
                ..neutral
            },
            [151, 91, 71, 255],
        ),
        (
            ColorCorrection {
                contrast: 2.0,
                ..neutral
            },
            [73, 0, 0, 255],
        ),
        (
            ColorCorrection {
                saturation: 0.0,
                ..neutral
            },
            [51, 51, 51, 255],
        ),
        (
            ColorCorrection {
                gamma: 2.0,
                ..neutral
            },
            [160, 101, 71, 255],
        ),
        (
            ColorCorrection {
                gain: [0.5, 2.0, 1.0],
                ..neutral
            },
            [50, 80, 20, 255],
        ),
    ];
    for (correction, want) in cases {
        let input = Input {
            color: correction,
            ..color(1, [100, 40, 20, 255])
        };
        let Some(px) = draw(&layers(&[(1, 1.0)]), &[input]) else {
            return;
        };
        let got = pixel(&px, 35, 4);
        assert!(close(got, want), "{correction:?}: {got:?}");
    }
}

#[test]
fn frame_alpha_shows_the_layer_below() {
    let Some(mut r) = renderer() else {
        return;
    };
    let mut frame = [255, 0, 0, 255].repeat((W * H) as usize);
    for texel in frame
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .take((W * H / 2) as usize)
    {
        texel[3] = 0;
    }
    r.set_frame(InputId(2), W, H, &frame).unwrap();
    let inputs = [color(1, [0, 0, 255, 255]), color(2, [0; 4])];
    r.render(Output::Program, &layers(&[(1, 1.0), (2, 1.0)]), &inputs);
    let px = r.read_pixels(Output::Program).unwrap();
    assert_eq!(pixel(&px, 35, 1), [0, 0, 255, 255]);
    assert_eq!(pixel(&px, 35, 6), [255, 0, 0, 255]);
}

fn holding(input: Input, inside: &[(u32, f32, f32)]) -> Input {
    let layer = |&(id, x, scale): &(u32, f32, f32)| {
        let transform = Transform {
            x,
            scale,
            ..Transform::IDENTITY
        };
        InputLayer::new(InputId(id), transform)
    };
    Input {
        layers: inside.iter().map(layer).collect(),
        ..input
    }
}

#[test]
fn an_input_with_layers_moves_and_fades_as_one_picture() {
    let mut whole = holding(color(1, [255, 0, 0, 255]), &[(2, 0.25, 0.5)]);
    whole.transform = Transform {
        x: 0.25,
        scale: 0.5,
        ..Transform::IDENTITY
    };
    let inputs = [
        whole,
        color(2, [0, 0, 255, 255]),
        color(3, [0, 255, 0, 255]),
    ];
    let mut shot = layers(&[(3, 1.0), (1, 0.5)]);
    shot.layers[1].transform = inputs[0].transform;
    let Some(px) = draw(&shot, &inputs) else {
        return;
    };
    // Below the fade is only green: the red under the blue must not shine through.
    for (x, want) in [
        (17, [0, 255, 0, 255]),
        (40, [128, 128, 0, 255]),
        (61, [0, 128, 128, 255]),
    ] {
        assert!(close(pixel(&px, x, 4), want), "{x}: {:?}", pixel(&px, x, 4));
    }
}

#[test]
fn see_through_inputs_keep_their_colour_inside_others() {
    let half = [255, 128, 0, 128];
    let inputs = [
        color(1, [0, 0, 255, 255]),
        color(2, half),
        holding(color(3, [0; 4]), &[(2, 0.0, 1.0)]),
        holding(color(4, [0; 4]), &[(3, 0.0, 1.0)]),
    ];
    let shots = [2, 3, 4].map(|id| draw(&layers(&[(1, 1.0), (id, 1.0)]), &inputs));
    let [Some(plain), Some(once), Some(twice)] = shots else {
        return;
    };
    let want = pixel(&plain, 35, 4);
    assert!(close(pixel(&once, 35, 4), want));
    assert!(close(pixel(&twice, 35, 4), want));
}

#[test]
fn hundreds_of_layers_and_deep_nesting_are_drawn() {
    let mut inputs = vec![color(1, [255, 0, 0, 255]), color(2, [0, 0, 255, 255])];
    // Each input holds the one before it, so the blue is thirty pictures deep.
    inputs.extend((3..33).map(|id| holding(color(id, [0; 4]), &[(id - 1, 0.0, 1.0)])));
    let mut shot = vec![(1, 1.0); 500];
    shot.push((32, 1.0));
    let Some(px) = draw(&layers(&shot), &inputs) else {
        return;
    };
    assert_eq!(pixel(&px, 35, 4), [0, 0, 255, 255]);
}

#[test]
fn many_full_inputs_fit_in_one_frame() {
    let mut inputs: Vec<_> = (1..=20)
        .map(|id| holding(color(id, [0, 0, 0, 255]), &[(21, 0.0, 1.0); 10]))
        .collect();
    inputs.push(color(21, [0, 255, 0, 255]));
    let shot: Vec<_> = (1..=20).map(|id| (id, 1.0)).collect();
    if let Some(px) = draw(&layers(&shot), &inputs) {
        assert_eq!(pixel(&px, 35, 4), [0, 255, 0, 255]);
    }
}

#[test]
fn a_screen_is_put_together_from_outputs_inputs_and_colors() {
    let Some(mut r) = renderer() else { return };
    let inputs = [color(1, [255, 0, 0, 255]), color(2, [0, 0, 255, 255])];
    r.add_screens();
    r.render(Output::Program, &layers(&[(1, 1.0)]), &inputs);
    let half = |left: f32, top: f32| Rect {
        left,
        top,
        right: left + 0.5,
        bottom: top + 0.5,
    };
    let mut cut = Layer::new(InputId(2));
    cut.transform = cut.transform.within(half(0.5, 0.0));
    cut.clip = Rect {
        right: 0.75,
        ..half(0.5, 0.0)
    };
    let pieces = [
        Piece::Output(Output::Program, half(0.0, 0.0)),
        Piece::Input(cut),
        Piece::Color(Rgba([0, 255, 0, 255]), half(0.0, 0.5)),
        Piece::Input(Layer::new(InputId(9))),
        Piece::Frame(InputId(9)),
    ];
    r.render_pieces(Output::Screen(3), &pieces, &inputs);
    let px = r.read_pixels(Output::Screen(3)).unwrap();
    assert_eq!(pixel(&px, 10, 2), [255, 0, 0, 255]);
    assert_eq!(pixel(&px, 34, 3), [255, 0, 0, 255]);
    assert_eq!(pixel(&px, 36, 2), [0, 0, 255, 255]);
    assert_eq!(pixel(&px, 60, 2), [0, 0, 0, 255]);
    assert_eq!(pixel(&px, 10, 4), [0, 255, 0, 255]);
    assert_eq!(pixel(&px, 60, 6), [0, 0, 0, 255]);
    // Program itself is untouched.
    let program = r.read_pixels(Output::Program).unwrap();
    assert_eq!(pixel(&program, 60, 6), [255, 0, 0, 255]);
}

#[test]
fn title_parts_come_on_one_after_another() {
    let Some(mut r) = renderer() else { return };
    let part = |left: i32, rgba: [u8; 4], effect, delay_ms| Part {
        motion: Motion {
            effect,
            delay_ms,
            duration_ms: 100,
        },
        run: None,
        left,
        top: 2,
        width: 20,
        height: 4,
        rgba: rgba.repeat(80),
    };
    let parts = [
        part(10, [255, 0, 0, 255], MotionEffect::Wipe, 0),
        part(40, [0, 255, 0, 255], MotionEffect::FromRight, 100),
        part(20, [0, 0, 255, 128], MotionEffect::Cut, 300),
    ];
    let title = InputId(1);
    // Stands in for a title, whose own picture is never used.
    let inputs = [color(1, [255; 4]), color(2, [100, 100, 100, 255])];
    r.set_parts(title, &parts).unwrap();
    let mut at = |time: Option<f32>| {
        let composition = Composition {
            moving: time.map(|time| (title, time)).into_iter().collect(),
            ..layers(&[(2, 1.0), (1, 1.0)])
        };
        r.render(Output::Program, &composition, &inputs);
        let px = r.read_pixels(Output::Program).unwrap();
        [12, 25, 45, 66].map(|x| pixel(&px, x, 3))
    };
    let grey = [100, 100, 100, 255];
    let (red, green) = ([255, 0, 0, 255], [0, 255, 0, 255]);
    assert_eq!(at(Some(0.0)), [grey; 4]);
    // An eighth of the wipe is left at 50 ms, and three quarters are at 10 ms.
    assert_eq!(at(Some(10.0)), [red, grey, grey, grey]);
    assert_eq!(at(Some(50.0)), [red, red, grey, grey]);
    assert_eq!(at(Some(110.0)), [red, red, grey, green]);
    assert_eq!(at(Some(250.0)), [red, red, green, grey]);
    let settled = at(None);
    assert!(close(settled[1], [127, 0, 128, 255]), "{settled:?}");
    assert_eq!([settled[0], settled[2], settled[3]], [red, green, grey]);
    // Rows above and below stay clear.
    let px = r.read_pixels(Output::Program).unwrap();
    assert_eq!([pixel(&px, 12, 1), pixel(&px, 12, 6)], [grey; 2]);

    r.set_frame(title, 1, 1, &[255; 4]).unwrap();
    r.render(Output::Program, &layers(&[(1, 1.0)]), &inputs);
    let px = r.read_pixels(Output::Program).unwrap();
    assert_eq!(pixel(&px, 35, 4), [255; 4]);
}

#[test]
fn a_running_line_goes_round_inside_its_area() {
    let Some(mut r) = renderer() else { return };
    let (red, green, clear) = ([255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 0, 255]);
    let run = Run {
        left: 10.0,
        right: 50.0,
        speed: 10.0,
        length: 45.0,
    };
    // A line of 30 pixels in two pieces.
    let part = |left: i32, rgba: [u8; 4]| Part {
        motion: Motion::default(),
        run: Some(run),
        left,
        top: 2,
        width: 15,
        height: 4,
        rgba: rgba.repeat(60),
    };
    let title = InputId(1);
    let inputs = [color(1, [255; 4])];
    r.set_parts(title, &[part(0, red), part(15, green)])
        .unwrap();
    let mut at = |ms: Option<f64>| {
        let composition = Composition {
            running: ms.map(|ms| (title, ms)).into_iter().collect(),
            ..layers(&[(1, 1.0)])
        };
        r.render(Output::Program, &composition, &inputs);
        let px = r.read_pixels(Output::Program).unwrap();
        [8, 12, 28, 48, 52].map(|x| pixel(&px, x, 3))
    };
    assert_eq!(at(None), [clear, red, green, clear, clear]);
    assert_eq!(at(Some(0.0)), [clear; 5]);
    assert_eq!(at(Some(500.0)), [clear, clear, clear, red, clear]);
    assert_eq!(at(Some(2000.0)), [clear, clear, clear, green, clear]);
    assert_eq!(at(Some(4000.0)), [clear, red, green, clear, clear]);
    // The next one comes in as the first goes out, and so on for days.
    let later = [clear, green, clear, red, clear];
    assert_eq!(at(Some(5500.0)), later);
    assert_eq!(at(Some(5500.0 + 4500.0 * 1_000_000.0)), later);
}

#[test]
fn a_small_copy_shows_the_whole_program() {
    let Some(mut r) = renderer() else { return };
    r.render(Output::Program, &layers(&[(1, 1.0)]), &[bars(1)]);
    let full = r.read_pixels(Output::Program).unwrap();
    let small = r
        .submit_small(Output::Program, W / 2, H / 2)
        .resolve()
        .unwrap();
    let small = small.as_ref();
    assert_eq!(small.len(), (W / 2 * H / 2 * 4) as usize);
    for bar in 0..7 {
        let start = ((W * H / 4 / 2 + bar * 5 + 2) * 4) as usize;
        let copied: [u8; 4] = small[start..start + 4].try_into().unwrap();
        assert!(close(copied, pixel(&full, bar * 10 + 5, H / 2)));
    }
    let large = r.submit_small(Output::Program, W * 2, H * 2);
    let large = large.resolve().unwrap();
    let last: [u8; 4] = *large.as_ref().last_chunk().unwrap();
    assert!(close(last, pixel(&full, W - 1, H - 1)));
}

const WIPE: &str = "\
fn transition(uv: vec2f, progress: f32) -> vec4f {
    if uv.x < progress { return to_color(uv); }
    return from_color(uv);
}";

fn blend(from: Option<u32>, to: u32, progress: f32, over: &[(u32, f32)]) -> Composition {
    Composition {
        blend: Some(Blend {
            slot: 1,
            progress,
            from: from.map(|id| Layer::new(InputId(id))),
            to: Layer::new(InputId(to)),
        }),
        ..layers(over)
    }
}

#[test]
fn a_custom_transition_makes_the_picture() {
    let Some(mut r) = renderer() else { return };
    let (red, blue) = ([255, 0, 0, 255], [0, 0, 255, 255]);
    // A picture with a layer is drawn in a pass of its own first.
    let mut to = color(2, [0, 0, 0, 255]);
    to.layers
        .push(InputLayer::new(InputId(4), Transform::IDENTITY));
    let inputs = [
        color(1, red),
        to,
        color(3, [0, 255, 0, 255]),
        color(4, blue),
    ];
    let show = |r: &mut Renderer, c: &Composition| {
        r.render(Output::Program, c, &inputs);
        r.read_pixels(Output::Program).unwrap()
    };

    let half = blend(Some(1), 2, 0.5, &[]);
    let faded = show(&mut r, &half);
    assert!(
        close(pixel(&faded, 10, 4), [127, 0, 128, 255]),
        "a fade before it is ready"
    );

    let blender = r.compiler().transition(WIPE).unwrap();
    r.set_blender(1, Some(blender));
    let px = show(&mut r, &half);
    assert_eq!([pixel(&px, 10, 4), pixel(&px, 60, 4)], [blue, red]);
    let px = show(&mut r, &blend(None, 2, 0.5, &[]));
    assert_eq!(
        [pixel(&px, 10, 4), pixel(&px, 60, 4)],
        [blue, [0, 0, 0, 255]]
    );
    let mut over = blend(Some(1), 2, 0.5, &[(3, 1.0)]);
    over.layers[0].transform.crop.right = 0.1;
    let px = show(&mut r, &over);
    let across = [3, 10, 60].map(|x| pixel(&px, x, 4));
    assert_eq!(
        across,
        [[0, 255, 0, 255], blue, red],
        "overlays stay on top"
    );

    r.set_blender(1, None);
    assert_eq!(show(&mut r, &half), faded);
}

#[test]
fn an_effect_changes_the_finished_picture_of_an_input() {
    let Some(mut r) = renderer() else { return };
    let (red, green, blue) = ([255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255]);
    let affected = |id, rgba, amount| Input {
        effect: Some(CustomEffect {
            name: "Mine".into(),
            code: String::new(),
            amount,
        }),
        ..color(id, rgba)
    };
    let show = |r: &mut Renderer, inputs: &[Input]| {
        r.render(Output::Program, &layers(&[(2, 1.0), (1, 1.0)]), inputs);
        let px = r.read_pixels(Output::Program).unwrap();
        [2, 40, 68].map(|x| pixel(&px, x, 4))
    };
    let mut top = affected(1, red, 0.5);
    let below = color(2, green);
    let inputs = [top.clone(), below.clone()];
    assert_eq!(show(&mut r, &inputs), [red; 3], "not ready yet");

    let hides = "fn effect(uv: vec2f, amount: f32) -> vec4f {
        let color = input_color(uv);
        if uv.x < amount { return vec4f(color.bgr, color.a); }
        return vec4f(color.rgb, 0.0);
    }";
    let hides = r.compiler().effect(hides).unwrap();
    r.set_effect(InputId(1), Some(hides));
    assert_eq!(show(&mut r, &inputs), [blue, green, green]);
    top.effect.as_mut().unwrap().amount = 0.0;
    assert_eq!(show(&mut r, &[top.clone(), below.clone()]), [green; 3]);

    // Layers belong to the input's picture, and an effect keeps what was half clear.
    let mut half = affected(1, [200, 0, 0, 128], 1.0);
    half.layers
        .push(InputLayer::new(InputId(3), Transform::IDENTITY));
    half.layers[0].transform.crop.left = 0.9;
    let inputs = [half, below, color(3, blue)];
    let before = show(&mut r, &inputs);
    let same = "fn effect(uv: vec2f, amount: f32) -> vec4f { return input_color(uv); }";
    r.set_effect(InputId(1), Some(r.compiler().effect(same).unwrap()));
    let after = show(&mut r, &inputs);
    assert_eq!(before[2], red);
    assert_eq!(after[2], blue);
    assert!(close(after[0], [100, 127, 0, 255]), "{after:?}");

    let timed = "fn effect(uv: vec2f, amount: f32) -> vec4f {
        return vec4f(seconds() / 10.0, output_size() / 100.0, 1.0);
    }";
    r.set_effect(InputId(1), Some(r.compiler().effect(timed).unwrap()));
    r.set_seconds(5.0);
    let now = show(&mut r, &inputs)[0];
    assert!(close(now, [128, 179, 20, 255]), "{now:?}");
}

#[test]
fn mistakes_in_a_custom_transition_name_their_line() {
    let Some(r) = renderer() else { return };
    let compile = |code: &str| r.compiler().transition(code).unwrap_err();
    let wrong =
        compile("fn transition(uv: vec2f, progress: f32) -> vec4f {\n    return nothing(uv);\n}");
    assert!(
        wrong.starts_with("line 2: ") && wrong.contains("nothing"),
        "{wrong}"
    );
    let wrong = compile("// Nothing here");
    assert!(
        wrong.contains("transition") && !wrong.contains("line"),
        "{wrong}"
    );
    let wrong = compile("fn transition(uv: vec2f, progress: f32) -> f32 { return 1.0; }");
    assert!(wrong.contains("vec4"), "{wrong}");
    let own = "@group(3) @binding(0) var<uniform> mine: vec4f;\n\
        fn transition(uv: vec2f, progress: f32) -> vec4f { return mine; }";
    let wrong = compile(own);
    assert!(
        wrong.contains("missing") && !wrong.contains('\n'),
        "{wrong}"
    );
}

#[test]
fn the_example_in_the_guide_works() {
    let Some(mut r) = renderer() else { return };
    let guide = include_str!("../../../docs/how-to/switching.md");
    let (_, code) = guide.split_once("```wgsl\n").unwrap();
    let (code, _) = code.split_once("```").unwrap();
    r.set_blender(1, Some(r.compiler().transition(code).unwrap()));
    let (red, blue) = ([255, 0, 0, 255], [0, 0, 255, 255]);
    let inputs = [color(1, red), color(2, blue)];
    let across = |r: &mut Renderer, progress| {
        r.render(Output::Program, &blend(Some(1), 2, progress, &[]), &inputs);
        let px = r.read_pixels(Output::Program).unwrap();
        [0, W / 2, W - 1].map(|x| pixel(&px, x, 0))
    };
    assert_eq!(across(&mut r, 0.0), [red, red, red]);
    assert_eq!(across(&mut r, 0.5), [red, blue, red]);
    assert_eq!(across(&mut r, 1.0), [blue, blue, blue]);
}

#[test]
fn the_example_effect_in_the_guide_works() {
    let Some(mut r) = renderer() else { return };
    let guide = include_str!("../../../docs/how-to/colour-and-keying.md");
    let (_, code) = guide.split_once("```wgsl\n").unwrap();
    let (code, _) = code.split_once("```").unwrap();
    r.set_effect(InputId(1), Some(r.compiler().effect(code).unwrap()));
    let input = Input {
        effect: Some(CustomEffect {
            name: "Negative".into(),
            code: code.into(),
            amount: 1.0,
        }),
        ..color(1, [255, 0, 0, 255])
    };
    r.render(Output::Program, &layers(&[(1, 1.0)]), &[input]);
    let px = r.read_pixels(Output::Program).unwrap();
    assert_eq!(pixel(&px, 5, 5), [0, 255, 255, 255]);
}

fn set(room: Room, desk: bool) -> Input {
    let set = VirtualSet {
        room,
        desk,
        ..VirtualSet::default()
    };
    Input {
        source: InputSource::VirtualSet { set },
        ..color(1, [0; 4])
    }
}

#[test]
fn near_things_in_a_virtual_set_move_more_and_the_desk_is_in_front() {
    let Ok(mut r) = Renderer::new(64, 36) else {
        return;
    };
    let pixel = |px: &[u8], x: usize, y: usize| -> [u8; 4] {
        px[(y * 64 + x) * 4..][..4].try_into().unwrap()
    };
    let mut own = set(Room::Empty, false);
    let place = |id, x, y, distance| InputLayer {
        distance,
        ..InputLayer::new(
            InputId(id),
            Transform {
                x,
                y,
                scale: 0.2,
                ..Transform::IDENTITY
            },
        )
    };
    own.layers = vec![place(2, -0.2, -0.3, 1.0), place(3, -0.2, 0.3, 100.0)];
    let mut inputs = vec![own, color(2, [255, 0, 0, 255]), color(3, [0, 0, 255, 255])];
    let mut shown = |inputs: &[Input]| {
        r.render(Output::Program, &layers(&[(1, 1.0)]), inputs);
        r.read_pixels(Output::Program).unwrap()
    };
    let (red, blue, black) = ([255, 0, 0, 255], [0, 0, 255, 255], [0, 0, 0, 255]);
    let still = shown(&inputs);
    assert_eq!([pixel(&still, 14, 7), pixel(&still, 14, 28)], [red, blue]);
    // The camera goes in and to the left.
    inputs[0].transform = Transform {
        x: 0.35,
        y: 0.3,
        scale: 2.0,
        ..Transform::IDENTITY
    };
    let moved = shown(&inputs);
    // The far one hardly moved. The near one is twice as large, and further right and down.
    assert_eq!([pixel(&moved, 14, 28), pixel(&moved, 14, 7)], [blue, black]);
    assert_eq!([pixel(&moved, 28, 7), pixel(&moved, 28, 12)], [red, red]);

    inputs[0] = set(Room::News, true);
    let person = |distance| InputLayer {
        distance,
        ..InputLayer::new(InputId(2), Transform::IDENTITY)
    };
    inputs[0].layers = vec![person(1.0)];
    let behind = shown(&inputs);
    assert_eq!(pixel(&behind, 32, 10), red);
    assert_ne!(pixel(&behind, 32, 33), red);
    inputs[0].layers = vec![person(0.7)];
    assert_eq!(pixel(&shown(&inputs), 32, 33), red);
}

#[test]
fn every_room_fills_the_picture_from_every_camera() {
    let Ok(mut r) = Renderer::new(960, 540) else {
        return;
    };
    let folder = std::env::var_os("MIXORA_LOOK").map(std::path::PathBuf::from);
    for room in [Room::News, Room::Daylight, Room::Stage] {
        for (name, x, y, scale) in [
            ("wide", 0.0, 0.0, 1.0),
            ("close", 0.0, 0.2, 2.0),
            ("left", 0.15, 0.0, 1.3),
            ("away", 0.1, 0.05, 0.6),
            ("in", -3.0, -2.0, 8.0),
        ] {
            let mut input = set(room, true);
            input.transform = Transform {
                x,
                y,
                scale,
                ..Transform::IDENTITY
            };
            // Without the room, what is under the set would shine through.
            let under = color(2, [255, 0, 255, 255]);
            r.render(
                Output::Program,
                &layers(&[(2, 1.0), (1, 1.0)]),
                &[input, under],
            );
            let px = r.read_pixels(Output::Program).unwrap();
            assert!(px.chunks(4).all(|p| p != [255, 0, 255, 255]), "{room:?}");
            let first = &px[..4];
            assert!(px.chunks(4).any(|p| p != first), "{room:?} {name}");
            if let Some(folder) = &folder {
                std::fs::write(folder.join(format!("{room:?}-{name}.rgba")), &px).unwrap();
            }
        }
    }
}
