use std::time::Duration;

use mixora_core::{
    Action, InputId, InputLayer, InputSource, Rgba, Room, Show, Transform, VideoFormat, VirtualSet,
};
use mixora_engine::Engine;
use mixora_render::{Output, RenderError};

const RED: [u8; 4] = [255, 0, 0, 255];
const SET: InputId = InputId(2);

fn room(room: Room) -> InputSource {
    let set = VirtualSet {
        room,
        desk: false,
        ..VirtualSet::default()
    };
    InputSource::VirtualSet { set }
}

fn furnished() -> Show {
    let mut show = Show::new(VideoFormat {
        width: 64,
        height: 36,
        ..VideoFormat::default()
    })
    .unwrap();
    let person = InputLayer::new(
        InputId(1),
        Transform {
            scale: 0.25,
            ..Transform::IDENTITY
        },
    );
    let color = Rgba(RED);
    for action in [
        Action::AddInput {
            name: "Person".into(),
            source: InputSource::Color { color },
        },
        Action::AddInput {
            name: "Set".into(),
            source: room(Room::Stage),
        },
        Action::SetLayers {
            input: SET,
            layers: vec![person],
        },
        Action::SetProgram { input: SET },
    ] {
        show.apply(action).unwrap();
    }
    show
}

#[test]
fn the_camera_and_the_room_change_on_air() {
    let mut engine = match Engine::new(furnished()) {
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
    // Width of the person in the middle row, and the top left corner.
    let look = |engine: &mut Engine| {
        engine
            .run_for(Duration::from_millis(100), |_, _| {})
            .unwrap();
        let pixels = engine.renderer().read_pixels(Output::Program).unwrap();
        let row = pixels.chunks(4).skip(18 * 64).take(64);
        let corner: [u8; 4] = pixels[..4].try_into().unwrap();
        (row.filter(|p| *p == RED).count(), corner)
    };
    let (wide, dark) = look(&mut engine);
    assert_eq!(wide, 16);

    let recall = |name: &str| Action::RecallShot {
        input: SET,
        name: name.into(),
        duration_ms: 0,
    };
    engine.apply(recall("Close")).unwrap();
    assert_eq!(look(&mut engine).0, 32);
    engine.apply(recall("Wide")).unwrap();
    assert_eq!(look(&mut engine), (wide, dark));

    let source = room(Room::Daylight);
    engine
        .apply(Action::SetSource { input: SET, source })
        .unwrap();
    let (person, light) = look(&mut engine);
    assert_eq!(person, wide);
    assert!(light[0] > dark[0].saturating_add(80), "{light:?} {dark:?}");
}
