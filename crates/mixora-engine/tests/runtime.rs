use std::thread;
use std::time::{Duration, Instant};

use mixora_core::{
    Action, ActionError, Event, FrameRate, InputId, InputSource, Rgba, Show, TransitionKind,
    VideoFormat,
};
use mixora_engine::{ControlError, Engine, EngineHandle};
use mixora_render::RenderError;

fn spawn() -> Option<EngineHandle> {
    let show = Show::new(VideoFormat {
        width: 32,
        height: 18,
        frame_rate: FrameRate::FPS_60,
    })
    .unwrap();
    match Engine::spawn(show) {
        Ok(handle) => Some(handle),
        Err(RenderError::NoAdapter(e)) => {
            eprintln!("skipping GPU test: {e}");
            None
        }
        Err(e) => panic!("{e}"),
    }
}

fn color(name: &str) -> Action {
    Action::AddInput {
        name: name.into(),
        source: InputSource::Color { color: Rgba::BLACK },
    }
}

#[test]
fn source_errors_reach_the_controller_and_clear_on_removal() {
    let Some(handle) = spawn() else { return };
    let control = handle.controller();
    control
        .apply(Action::AddInput {
            name: "Unavailable".into(),
            source: InputSource::Image {
                path: "missing-directory/missing-image.png".into(),
            },
        })
        .unwrap();
    let input = InputId(1);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !control
        .diagnostics()
        .unwrap()
        .input_errors
        .contains_key(&input)
    {
        assert!(Instant::now() < deadline, "missing input error");
    }
    control.apply(Action::RemoveInput { input }).unwrap();
    assert!(
        !control
            .diagnostics()
            .unwrap()
            .input_errors
            .contains_key(&input)
    );
}

#[test]
fn controllers_apply_actions_and_read_state() {
    let Some(handle) = spawn() else {
        return;
    };
    let control = handle.controller();
    assert_eq!(
        control.apply(color("Cam")).unwrap(),
        vec![Event::InputAdded { input: InputId(1) }]
    );
    assert_eq!(
        control.apply(Action::Cut),
        Err(ControlError::Action(ActionError::NothingInPreview))
    );
    assert_eq!(control.show().unwrap().inputs()[0].name, "Cam");

    handle.stop().unwrap();
    assert_eq!(control.show(), Err(ControlError::Stopped));
}

#[test]
fn subscribers_see_events_from_other_controllers_and_the_clock() {
    let Some(handle) = spawn() else {
        return;
    };
    let events = handle.controller().subscribe().unwrap();
    let control = handle.controller();
    let worker = thread::spawn(move || {
        control.apply(color("A")).unwrap();
        control.apply(color("B")).unwrap();
        control
            .apply(Action::SetProgram { input: InputId(1) })
            .unwrap();
        control
            .apply(Action::SetPreview { input: InputId(2) })
            .unwrap();
        control
            .apply(Action::Transition {
                kind: TransitionKind::Fade,
                duration_ms: 50,
            })
            .unwrap();
    });
    worker.join().unwrap();

    let completed = events
        .iter()
        .find(|e| matches!(e, Event::TransitionCompleted { .. }));
    assert!(completed.is_some());
    assert_eq!(
        handle.controller().show().unwrap().program(),
        Some(InputId(2))
    );
    drop(handle);
    // Ends only once the stopped engine closes the channel.
    let rest: Vec<Event> = events.iter().collect();
    assert!(
        rest.iter()
            .any(|e| matches!(e, Event::ProgramChanged { .. }))
    );
}

#[test]
fn controllers_read_live_stats() {
    let Some(engine) = spawn() else {
        return;
    };
    let control = engine.controller();
    let deadline = Instant::now() + Duration::from_secs(5);
    while control.stats().unwrap().rendered == 0 {
        assert!(Instant::now() < deadline, "no frame rendered");
        thread::yield_now();
    }
    let stopped = engine.stop().unwrap();
    assert!(stopped.rendered > 0);
}
