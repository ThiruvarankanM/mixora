use std::thread;
use std::time::{Duration, Instant};

use mixora_core::{
    Action, ActionError, Codec, Event, FrameRate, InputId, InputSource, Rgba, Script,
    ScriptLanguage, Show, TransitionKind, VideoFormat,
};
use mixora_engine::{ControlError, Engine, EngineHandle, Output};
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

fn trigger(json: serde_json::Value) -> Action {
    Action::SetTrigger {
        trigger: serde_json::from_value(json).unwrap(),
    }
}

/// Events in order, up to and including the first that `last` accepts.
fn events_until(events: &std::sync::mpsc::Receiver<Event>, last: fn(&Event) -> bool) -> Vec<Event> {
    let mut seen = Vec::new();
    loop {
        let event = events
            .recv_timeout(Duration::from_secs(10))
            .unwrap_or_else(|e| panic!("{e}: {seen:?}"));
        // Sent by the engine between frames, so at any point of a test.
        if matches!(
            event,
            Event::MinuteStarted { .. } | Event::TallyChanged { .. }
        ) {
            continue;
        }
        let done = last(&event);
        seen.push(event);
        if done {
            return seen;
        }
    }
}

#[test]
fn a_trigger_runs_after_its_delay_and_reports_failures() {
    let Some(handle) = spawn() else { return };
    let control = handle.controller();
    for name in ["Camera", "Lower third"] {
        control.apply(color(name)).unwrap();
    }
    control
        .apply(trigger(serde_json::json!({
            "name": "Lower third",
            "when": { "event": "program_changed", "to": 1 },
            "delay_ms": 200,
            "actions": [
                { "action": "set_overlay", "channel": 1, "input": 2 },
                { "action": "set_overlay", "channel": 2, "input": 99 },
            ],
        })))
        .unwrap();
    let events = control.subscribe().unwrap();
    let start = Instant::now();
    control
        .apply(Action::SetProgram { input: InputId(1) })
        .unwrap();
    let seen = events_until(&events, |e| matches!(e, Event::TriggerFailed { .. }));
    assert!(start.elapsed() >= Duration::from_millis(180));
    assert_eq!(
        seen[1..3],
        [
            Event::TriggerRan {
                name: "Lower third".into()
            },
            Event::OverlayChanged {
                channel: 1,
                input: Some(InputId(2))
            }
        ]
    );
}

#[test]
fn a_trigger_is_skipped_until_its_condition_holds() {
    let Some(handle) = spawn() else { return };
    let control = handle.controller();
    let apply = |action| {
        let action: Action = serde_json::from_value(action).unwrap();
        control.apply(action).unwrap();
    };
    control.apply(color("Camera")).unwrap();
    apply(serde_json::json!({ "action": "set_variable", "name": "Goals", "value": 0 }));
    control
        .apply(trigger(serde_json::json!({
            "name": "Goal",
            "when": { "event": "variable_changed", "name": "Goals" },
            "only_if": [{ "if": { "variable": "Goals" }, "is": "at_least", "value": 2 }],
            "actions": [{ "action": "set_program", "input": 1 }],
        })))
        .unwrap();
    let events = control.subscribe().unwrap();
    let goal = serde_json::json!({ "action": "add_to_variable", "name": "Goals", "amount": 1 });
    apply(goal.clone());
    let seen = events_until(&events, |e| matches!(e, Event::TriggerSkipped { .. }));
    assert!(!seen.iter().any(|e| matches!(e, Event::TriggerRan { .. })));
    assert_eq!(control.show().unwrap().program(), None);
    apply(goal);
    events_until(&events, |e| matches!(e, Event::ProgramChanged { .. }));
}

#[test]
fn a_trigger_that_restarts_itself_leaves_the_operator_in_control() {
    let Some(handle) = spawn() else { return };
    let control = handle.controller();
    control.apply(color("Camera")).unwrap();
    control
        .apply(trigger(serde_json::json!({
            "name": "Loop",
            "when": { "event": "trigger_ran", "name": "Loop" },
            "actions": [],
        })))
        .unwrap();
    let events = control.subscribe().unwrap();
    control
        .apply(Action::RunTrigger {
            name: "Loop".into(),
        })
        .unwrap();
    thread::sleep(Duration::from_millis(200));
    control
        .apply(Action::SetProgram { input: InputId(1) })
        .unwrap();
    control
        .apply(Action::RemoveTrigger {
            name: "Loop".into(),
        })
        .unwrap();
    let stats = handle.stop().unwrap();
    let rounds = events
        .try_iter()
        .filter(|e| matches!(e, Event::TriggerRan { .. }))
        .count() as u64;
    assert!((2..=stats.rendered).contains(&rounds), "{rounds} rounds");
}

#[test]
fn a_trigger_opens_a_recording_in_the_background() {
    let Some(handle) = spawn() else { return };
    let control = handle.controller();
    control
        .apply(trigger(serde_json::json!({
            "name": "Record",
            "actions": [
                { "action": "start_recording", "path": "trigger.unsupported" },
                { "action": "start_streaming", "destinations": [] },
            ],
        })))
        .unwrap();
    let events = control.subscribe().unwrap();
    control
        .apply(Action::RunTrigger {
            name: "Record".into(),
        })
        .unwrap();
    let seen = events_until(&events, |e| matches!(e, Event::TriggerFailed { .. }));
    assert!(matches!(seen[1], Event::RecordingStarted { .. }));
    assert!(
        matches!(seen[2], Event::RecordingStopped { error: Some(_), .. }),
        "{seen:?}"
    );
}

#[test]
fn a_macro_records_the_operator_but_not_triggers() {
    let Some(handle) = spawn() else { return };
    let control = handle.controller();
    for name in ["Camera", "Title"] {
        control.apply(color(name)).unwrap();
    }
    control
        .apply(trigger(serde_json::json!({
            "name": "Title",
            "when": { "event": "program_changed", "to": 1 },
            "actions": [{ "action": "set_overlay", "channel": 1, "input": 2 }],
        })))
        .unwrap();
    let start = Action::StartMacro {
        name: "Open".into(),
    };
    control.apply(start).unwrap();
    let events = control.subscribe().unwrap();
    let cut = Action::SetProgram { input: InputId(1) };
    control.apply(cut.clone()).unwrap();
    events_until(&events, |e| matches!(e, Event::OverlayChanged { .. }));
    assert!(control.apply(Action::Cut).is_err());
    control.apply(Action::StopMacro).unwrap();
    let show = control.show().unwrap();
    let recorded = show.triggers().iter().find(|t| t.name == "Open").unwrap();
    assert_eq!(recorded.actions, [cut.into()]);
}

#[test]
fn a_script_acts_until_it_is_stopped() {
    let Some(handle) = spawn() else { return };
    let control = handle.controller();
    let name = || "Opening".to_owned();
    let script = Script {
        name: name(),
        language: ScriptLanguage::Lua,
        code: String::new(),
    };
    control.apply(Action::SetScript { script }).unwrap();
    let events = control.subscribe().unwrap();
    let start = || {
        let started = control.apply(Action::RunScript { name: name() }).unwrap();
        let [Event::ScriptStarted { run, .. }] = started[..] else {
            panic!("{started:?}");
        };
        run
    };
    let run = start();
    control.apply_script(run, color("Camera")).unwrap();
    control.log_script(run, "ready".into()).unwrap();
    let seen = events_until(&events, |e| matches!(e, Event::ScriptLogged { .. }));
    assert!(seen.iter().any(|e| matches!(e, Event::InputAdded { .. })));
    let recording = Action::StartRecording {
        path: "script.unsupported".into(),
        codec: Codec::default(),
    };
    control.apply_script(run, recording.clone()).unwrap();
    control.apply(Action::StopScript { name: name() }).unwrap();
    for action in [color("Late"), recording] {
        let late = control.apply_script(run, action);
        assert_eq!(late, Err(ActionError::ScriptStopped.into()));
    }
    assert!(control.log_script(run, "late".into()).is_err());
    assert_eq!(control.show().unwrap().inputs().len(), 1);

    let run = start();
    control.finish_script(run, Some("line 1".into())).unwrap();
    let failed = |e: &Event| matches!(e, Event::ScriptStopped { error: Some(_), .. });
    events_until(&events, failed);
}

#[test]
fn scopes_measure_program_and_preview() {
    let Some(handle) = spawn() else { return };
    let control = handle.controller();
    for (name, color) in [("Red", [200, 0, 0, 255]), ("Gray", [100, 100, 100, 255])] {
        let (name, color) = (name.into(), Rgba(color));
        let source = InputSource::Color { color };
        control.apply(Action::AddInput { name, source }).unwrap();
    }
    let (red, gray) = (InputId(1), InputId(2));
    control.apply(Action::SetProgram { input: red }).unwrap();
    control.apply(Action::SetPreview { input: gray }).unwrap();
    let measure = |output, channel: usize, level: usize| {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let scopes = control.scopes(output).unwrap();
            let all = scopes.histogram[0].iter().sum::<u32>();
            if scopes.histogram[channel][level] == all {
                return scopes;
            }
            assert!(Instant::now() < deadline, "{output:?} never came");
            thread::sleep(Duration::from_millis(10));
        }
    };
    let program = measure(Output::Program, 1, 200);
    assert!(program.waveform.iter().all(|column| column[43] == 288));
    assert!(program.average_color()[1] > 0.35, "far to the red");
    let preview = measure(Output::Preview, 1, 100);
    assert_eq!(preview.vectorscope[128][128], 512 * 288, "no colour");
}
