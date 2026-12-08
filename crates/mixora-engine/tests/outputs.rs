#[cfg(feature = "gstreamer")]
use std::ops::ControlFlow;
use std::path::PathBuf;
#[cfg(feature = "gstreamer")]
use std::time::Duration;

use mixora_core::{Action, Codec, Event, FrameRate, Show, VideoFormat};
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
            path,
            codec: Codec::H264
        }
    );
    assert!(
        matches!(&events[1], Event::RecordingStopped { error: Some(_) }),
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
        [Event::RecordingStopped { error: None }]
    );
    drop(engine);
    assert!(std::fs::metadata(&path).unwrap().len() > 1000);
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
    assert_eq!(engine.show().outputs().streaming.len(), 2);
}
