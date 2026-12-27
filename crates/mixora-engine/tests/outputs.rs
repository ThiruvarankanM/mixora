#[cfg(feature = "gstreamer")]
use std::ops::ControlFlow;
use std::path::PathBuf;
#[cfg(feature = "gstreamer")]
use std::time::Duration;

use mixora_core::{Action, Codec, Event, FrameRate, InputId, InputSource, Rgba, Show, VideoFormat};
use mixora_engine::Engine;
use mixora_render::{RenderError, Renderer};

fn engine() -> Option<Engine> {
    let show = Show::new(VideoFormat {
        width: 320,
        height: 180,
        frame_rate: FrameRate::FPS_30,
    })
    .unwrap();
    let renderer = match Renderer::new(320, 180) {
        Ok(renderer) => renderer,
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
    #[cfg(feature = "gstreamer")]
    let audio = Some(mixora_engine::AudioMixer::new(false).unwrap());
    #[cfg(not(feature = "gstreamer"))]
    let audio = None;
    Some(Engine::with_parts(show, renderer, audio).unwrap())
}

fn out(name: &str) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_file(&path);
    path
}

#[test]
fn failed_recording_stops_and_says_why() {
    let Some(mut engine) = engine() else {
        return;
    };
    let path = out("engine.avi");
    let events = engine
        .apply(Action::StartRecording {
            path: path.clone(),
            codec: Codec::H264,
        })
        .unwrap();
    assert_eq!(
        events[0],
        Event::RecordingStarted {
            recording_id: 1,
            path,
            codec: Codec::H264
        }
    );
    assert!(
        matches!(&events[1], Event::RecordingStopped { error: Some(_), .. }),
        "{events:?}"
    );
    assert_eq!(engine.show().outputs().recording, None);
}

#[cfg(feature = "gstreamer")]
#[test]
fn recording_writes_program_to_a_file() {
    let Some(mut engine) = engine() else {
        return;
    };
    let events = engine.subscribe();
    let path = out("engine.mp4");
    engine
        .apply(Action::StartRecording {
            path: path.clone(),
            codec: Codec::H264,
        })
        .unwrap();
    engine.run_for(Duration::from_secs(1), |_, _| {}).unwrap();
    assert_eq!(
        engine.apply(Action::StopRecording).unwrap(),
        [Event::RecordingStopped {
            recording_id: 1,
            error: None
        }]
    );
    drop(engine);
    assert!(events.try_iter().any(|event| matches!(event, Event::RecordingFinalized {result} if result.path == path && result.error.is_none())));
    assert!(std::fs::metadata(&path).unwrap().len() > 1000);
}

#[test]
fn a_failed_input_recording_stops_alone_and_says_why() {
    let Some(mut engine) = engine() else {
        return;
    };
    add(&mut engine, "Green", GREEN);
    let events = engine
        .apply(record_input(1, &out("input.avi"), Codec::H264))
        .unwrap();
    assert!(
        matches!(
            &events[1],
            Event::InputRecordingStopped { error: Some(_), .. }
        ),
        "{events:?}"
    );
    let outputs = engine.show().outputs();
    assert!(outputs.inputs.is_empty() && outputs.finalizing.is_empty());
}

#[cfg(feature = "gstreamer")]
const RED: InputSource = InputSource::Color {
    color: Rgba([255, 0, 0, 255]),
};
const GREEN: InputSource = InputSource::Color {
    color: Rgba([0, 255, 0, 255]),
};

fn add(engine: &mut Engine, name: &str, source: InputSource) {
    let name = name.into();
    engine.apply(Action::AddInput { name, source }).unwrap();
}

fn record_input(input: u32, path: &std::path::Path, codec: Codec) -> Action {
    Action::StartInputRecording {
        input: InputId(input),
        path: path.into(),
        codec,
    }
}

#[cfg(feature = "gstreamer")]
fn video(path: &std::path::Path) -> InputSource {
    InputSource::Video {
        path: path.into(),
        playback: mixora_core::Playback {
            playing: true,
            looping: true,
        },
    }
}

#[cfg(feature = "gstreamer")]
fn is_green(path: &std::path::Path) -> bool {
    let mut engine = engine().unwrap();
    add(&mut engine, "Recording", video(path));
    let input = InputId(1);
    engine.apply(Action::SetPreview { input }).unwrap();
    engine.apply(Action::Cut).unwrap();
    engine.finish_loading();
    let mut green = false;
    engine
        .run_for(Duration::from_secs(1), |_, engine| {
            let picture = mixora_render::Output::Program;
            let pixels = engine.renderer().read_pixels(picture).unwrap();
            let [r, g, b, _] = pixels[320 * 90 * 4..][..4] else {
                unreachable!()
            };
            green |= g > 200 && r < 60 && b < 60;
        })
        .unwrap();
    green
}

#[cfg(feature = "gstreamer")]
#[test]
fn inputs_off_air_are_recorded_beside_program() {
    let Some(mut engine) = engine() else {
        return;
    };
    let (first, second, program) = (out("green.mp4"), out("again.mov"), out("red.mp4"));
    add(&mut engine, "Green", GREEN);
    add(&mut engine, "Red", RED);
    let input = InputId(2);
    engine.apply(Action::SetPreview { input }).unwrap();
    engine.apply(Action::Cut).unwrap();
    engine.apply(record_input(1, &first, Codec::H264)).unwrap();
    engine
        .apply(Action::StartRecording {
            path: program.clone(),
            codec: Codec::H264,
        })
        .unwrap();
    engine.run_for(Duration::from_secs(1), |_, _| {}).unwrap();
    drop(engine);
    assert!(is_green(&first) && !is_green(&program));

    // A server draws no off-air video unless something needs it.
    let mut engine = self::engine().unwrap().program_only();
    let events = engine.subscribe();
    add(&mut engine, "File", video(&first));
    add(&mut engine, "Red", RED);
    let input = InputId(2);
    engine.apply(Action::SetPreview { input }).unwrap();
    engine.apply(Action::Cut).unwrap();
    engine.finish_loading();
    engine
        .apply(record_input(1, &second, Codec::ProRes))
        .unwrap();
    engine.run_for(Duration::from_secs(1), |_, _| {}).unwrap();
    engine
        .apply(Action::RemoveInput { input: InputId(1) })
        .unwrap();
    drop(engine);
    let result = events.try_iter().find_map(|event| match event {
        Event::RecordingFinalized { result } => Some(result),
        _ => None,
    });
    let result = result.expect("the recording ends with its input");
    assert_eq!((result.path, result.error), (second.clone(), None));
    assert!(is_green(&second));
}

#[cfg(feature = "gstreamer")]
#[test]
fn refused_stream_stops_and_says_why() {
    let Some(mut engine) = engine() else {
        return;
    };
    let events = engine.subscribe();
    engine
        .apply(Action::StartStreaming {
            destinations: vec!["rtmp://127.0.0.1:9/live/key".into()],
        })
        .unwrap();
    engine
        .run(|frame, engine| {
            if frame > 150 || engine.show().outputs().streaming.is_empty() {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        })
        .unwrap();
    assert_eq!(engine.show().outputs().streaming, Vec::<String>::new());
    assert!(
        events
            .try_iter()
            .any(|e| matches!(e, Event::StreamingStopped { error: Some(_) }))
    );
}

#[cfg(feature = "gstreamer")]
#[test]
fn a_lost_destination_is_reported_while_the_stream_goes_on() {
    let Some(mut engine) = engine() else {
        return;
    };
    // Accepts the connection and never answers, so that destination stays up.
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = silent.local_addr().unwrap().port();
    let events = engine.subscribe();
    engine
        .apply(Action::StartStreaming {
            destinations: vec![
                format!("rtmp://127.0.0.1:{port}/live/key"),
                "rtmp://127.0.0.1:9/live/key".into(),
            ],
        })
        .unwrap();
    let mut lost = Vec::new();
    engine
        .run(|frame, _| {
            lost.extend(events.try_iter().filter_map(|e| match e {
                Event::StreamDestinationLost { destination, .. } => Some(destination),
                _ => None,
            }));
            if frame > 150 || !lost.is_empty() {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        })
        .unwrap();
    assert_eq!(lost, [1]);
    assert_eq!(
        engine.show().outputs().destinations,
        [
            mixora_core::DestinationStatus::Connecting,
            mixora_core::DestinationStatus::Failed
        ]
    );
    assert_eq!(engine.show().outputs().streaming.len(), 2);
}

#[cfg(feature = "gstreamer")]
#[test]
fn concurrent_record_commands_open_only_one_file() {
    use mixora_core::ActionError;
    use mixora_engine::ControlError;

    let Some(engine) = engine() else { return };
    let handle = engine.start();
    let paths = [out("first-controller.mp4"), out("second-controller.mp4")];
    let workers = paths.clone().map(|path| {
        let controller = handle.controller();
        std::thread::spawn(move || {
            controller.apply(Action::StartRecording {
                path,
                codec: Codec::H264,
            })
        })
    });
    let results = workers.map(|worker| worker.join().unwrap());
    let active = handle
        .controller()
        .show()
        .unwrap()
        .outputs()
        .recording
        .clone()
        .unwrap();
    for (path, result) in paths.iter().zip(results) {
        if *path == active {
            assert!(matches!(
                result.unwrap().as_slice(),
                [Event::RecordingStarted { .. }]
            ));
        } else {
            assert_eq!(
                result,
                Err(ControlError::Action(ActionError::AlreadyRecording))
            );
            assert!(!path.exists());
        }
    }
    assert!(
        handle
            .controller()
            .diagnostics()
            .unwrap()
            .recording_queue
            .is_some()
    );
    handle.controller().apply(Action::StopRecording).unwrap();
    handle.stop().unwrap();
    assert!(active.exists());
}

#[cfg(all(feature = "gstreamer", target_os = "linux"))]
#[test]
fn full_device_reports_one_failure_and_next_file_closes_on_shutdown() {
    let Some(mut engine) = engine() else {
        return;
    };
    let events = engine.subscribe();
    let full = out("full.mp4");
    std::os::unix::fs::symlink("/dev/full", &full).unwrap();
    let next = out("after-full.mp4");
    for path in [&full, &next] {
        engine
            .apply(Action::StartRecording {
                path: path.clone(),
                codec: Codec::H264,
            })
            .unwrap();
        engine.run_for(Duration::from_secs(1), |_, _| {}).unwrap();
        if path == &full && engine.show().outputs().recording.is_some() {
            engine.apply(Action::StopRecording).unwrap();
        }
    }
    drop(engine);
    let mut results: Vec<_> = events
        .try_iter()
        .filter_map(|event| match event {
            Event::RecordingFinalized { result } => Some(result),
            _ => None,
        })
        .collect();
    results.sort_by_key(|result| result.recording_id);
    assert_eq!(results.len(), 2);
    assert_eq!(results[0].recording_id, 1);
    assert_eq!(results[0].path, full);
    assert!(results[0].error.is_some());
    assert_eq!(results[1].recording_id, 2);
    assert_eq!(results[1].path, next);
    assert_eq!(results[1].error, None);
    assert!(std::fs::metadata(next).unwrap().len() > 1000);
    std::fs::remove_file(full).unwrap();
}

#[cfg(feature = "gstreamer")]
#[test]
fn stopping_after_one_headless_frame_drains_it_before_finalization() {
    let Some(engine) = engine() else {
        return;
    };
    let mut engine = engine.program_only();
    let events = engine.subscribe();
    let path = out("one-frame.mp4");
    engine
        .apply(Action::StartRecording {
            path: path.clone(),
            codec: Codec::H264,
        })
        .unwrap();
    engine
        .run(|index, engine| {
            if index == 0 {
                ControlFlow::Continue(())
            } else {
                engine.apply(Action::StopRecording).unwrap();
                ControlFlow::Break(())
            }
        })
        .unwrap();
    drop(engine);
    let errors: Vec<_> = events
        .try_iter()
        .filter_map(|event| match event {
            Event::RecordingFinalized { result } if result.path == path => Some(result.error),
            _ => None,
        })
        .collect();
    // A busy encoder may drop the only picture, which must be reported.
    if let [Some(error)] = errors.as_slice() {
        assert!(error.contains("no picture was recorded"), "{error}");
        return;
    }
    assert_eq!(errors, [None]);
    // Release immediately after preroll to exercise decoder teardown.
    for _ in 0..5 {
        let player = mixora_media::VideoPlayer::open(&path, None).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while player.take_frame().is_none() {
            assert!(
                std::time::Instant::now() < deadline,
                "missing frame: {:?}",
                player.error()
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(player.stats().late, Some(0));
    }
}

#[cfg(feature = "gstreamer")]
#[test]
fn a_clip_is_saved_while_the_replay_keeps_running() {
    let Some(mut engine) = engine() else {
        return;
    };
    let events = engine.subscribe();
    let (good, bad) = (out("replay.mp4"), out("no-such-folder").join("clip.mp4"));
    engine.apply(Action::SetReplay { seconds: 10 }).unwrap();
    assert_eq!(engine.apply(Action::SetReplay { seconds: 10 }), Ok(vec![]));
    let (mut asked, mut seen) = (false, Vec::new());
    engine
        .run(|frame, engine| {
            // Late frames are skipped, so frame 60 itself may never come.
            if frame >= 60 && !asked {
                asked = true;
                for path in [&good, &bad] {
                    let path = path.clone();
                    engine.apply(Action::SaveClip { path, seconds: 1 }).unwrap();
                }
            }
            seen.extend(events.try_iter());
            // A slow computer may not have encoded anything yet.
            let early = |e: &Event| matches!(e, Event::ClipFailed { error, .. } if error.contains("nothing has been kept"));
            for event in seen.extract_if(.., |e| early(e)) {
                if let Event::ClipFailed { path, .. } = event {
                    engine.apply(Action::SaveClip { path, seconds: 1 }).unwrap();
                }
            }
            let answers = seen
                .iter()
                .filter(|e| matches!(e, Event::ClipSaved { .. } | Event::ClipFailed { .. }))
                .count();
            if answers == 2 || frame > 1800 {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        })
        .unwrap();
    assert!(
        seen.contains(&Event::ClipSaved { path: good.clone() }),
        "{seen:?}"
    );
    assert!(
        seen.iter()
            .any(|e| matches!(e, Event::ClipFailed { path, .. } if *path == bad)),
        "{seen:?}"
    );
    assert!(std::fs::metadata(&good).unwrap().len() > 0);
    assert_eq!(engine.show().outputs().replay_seconds, 10);
    engine.apply(Action::SetReplay { seconds: 0 }).unwrap();
    let late = Action::SaveClip {
        path: good,
        seconds: 1,
    };
    assert!(engine.apply(late).is_err());
    seen.extend(events.try_iter());
    assert!(seen.contains(&Event::ReplayChanged {
        seconds: 0,
        error: None
    }));
}
