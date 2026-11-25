use mixora_core::{Composition, Input, InputId, InputSource, Layer, Rgba, TestPattern, Transform};
use mixora_render::{RenderError, Renderer};

const W: u32 = 70;
const H: u32 = 8;

fn renderer() -> Option<Renderer> {
    match Renderer::new(W, H) {
        Ok(r) => Some(r),
        Err(RenderError::NoAdapter(e)) => {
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
    r.render(composition, inputs).unwrap();
    Some(r.read_pixels().unwrap())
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
