use std::time::Duration;

use mixora_core::{Action, FrameRate, InputId, InputSource, Rgba, Show, VideoFormat};
use mixora_engine::Engine;
use mixora_render::RenderError;

#[test]
fn every_frame_slot_is_rendered_or_counted_as_dropped() {
    let format = VideoFormat {
        width: 64,
        height: 36,
        frame_rate: FrameRate::FPS_60,
    };
    let mut show = Show::new(format).unwrap();
    show.apply(Action::AddInput {
        name: "Red".into(),
        source: InputSource::Color {
            color: Rgba([255, 0, 0, 255]),
        },
    })
    .unwrap();
    show.apply(Action::SetProgram { input: InputId(1) })
        .unwrap();

    let mut engine = match Engine::new(show) {
        Ok(engine) => engine,
        Err(RenderError::NoAdapter(e)) => {
            eprintln!("skipping GPU test: {e}");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    let mut ticks = 0;
    let stats = engine
        .run_for(Duration::from_millis(250), |_, _| ticks += 1)
        .unwrap();
    assert_eq!(stats.rendered + stats.dropped, 15);
    assert_eq!(stats.rendered, ticks);
    assert_eq!(
        engine.renderer().read_pixels().unwrap()[..4],
        [255, 0, 0, 255]
    );
}
