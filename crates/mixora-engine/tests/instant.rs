#![cfg(feature = "gstreamer")]

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use mixora_core::{
    Action, Event, FrameRate, InputId, InputSource, ReplayCamera, Rgba, Show, VideoFormat,
};
use mixora_engine::Engine;
use mixora_render::{Output, RenderError, Renderer};

const RED: [u8; 4] = [220, 20, 20, 255];
const GREEN: [u8; 4] = [20, 200, 40, 255];
const BLUE: [u8; 4] = [30, 30, 210, 255];
const BLACK: [u8; 4] = [0, 0, 0, 255];
const CAMERA: InputId = InputId(1);
const OTHER: InputId = InputId(2);
const REPLAY: InputId = InputId(3);

/// Two cameras and a replay input on air.
fn engine() -> Option<Engine> {
    let show = Show::new(VideoFormat {
        width: 320,
        height: 180,
        frame_rate: FrameRate::FPS_30,
    });
    let renderer = match Renderer::new(320, 180) {
        Ok(renderer) => renderer,
        Err(RenderError::NoAdapter(e)) => {
            assert!(std::env::var_os("CI").is_none(), "{e}");
            return None;
        }
        Err(e) => panic!("{e}"),
    };
    let mut engine = Engine::with_parts(show.unwrap(), renderer, None).unwrap();
    let color = |color| InputSource::Color { color: Rgba(color) };
    let replay = InputSource::Replay { angles: vec![1] };
    for source in [color(RED), color(BLUE), replay] {
        let name = "Input".into();
        engine.apply(Action::AddInput { name, source }).unwrap();
    }
    let input = REPLAY;
    engine.apply(Action::SetPreview { input }).unwrap();
    engine.apply(Action::Cut).unwrap();
    Some(engine)
}

fn folder(name: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("instant-{name}"));
    let _ = std::fs::remove_dir_all(&folder);
    folder
}

fn camera(input: InputId, folder: Option<PathBuf>) -> ReplayCamera {
    ReplayCamera { input, folder }
}

fn start(engine: &mut Engine, folder: &Path, cameras: Vec<ReplayCamera>) {
    let folder = folder.into();
    let action = Action::StartInstantReplay { folder, cameras };
    engine.apply(action).unwrap();
}

fn run(engine: &mut Engine, seconds: f32) {
    let duration = Duration::from_secs_f32(seconds);
    engine.run_for(duration, |_, _| {}).unwrap();
}

fn turn(engine: &mut Engine, color: [u8; 4]) {
    let source = InputSource::Color { color: Rgba(color) };
    let input = CAMERA;
    engine.apply(Action::SetSource { input, source }).unwrap();
}

/// Runs until program shows the colours at these places.
fn shows(engine: &mut Engine, expected: &[((usize, usize), [u8; 4])]) {
    let mut found = Vec::new();
    for _ in 0..50 {
        run(engine, 0.1);
        let pixels = engine.renderer().read_pixels(Output::Program).unwrap();
        found.clear();
        found.extend(expected.iter().map(|((x, y), _)| {
            let at = (y * 320 + x) * 4;
            pixels[at..at + 4].to_vec()
        }));
        let near = |(a, b): (&u8, &u8)| a.abs_diff(*b) <= 6;
        let right =
            |(found, (_, color)): (&Vec<u8>, &(_, [u8; 4]))| found.iter().zip(color).all(near);
        if found.iter().zip(expected).all(right) {
            return;
        }
    }
    panic!("{found:?} instead of {expected:?}");
}

fn seek(engine: &mut Engine, position_ms: u64) {
    let input = REPLAY;
    let action = Action::Seek { input, position_ms };
    engine.apply(action).unwrap();
}

const MIDDLE: (usize, usize) = (160, 90);

#[test]
fn an_earlier_moment_is_shown_while_and_after_recording() {
    let Some(mut engine) = engine() else { return };
    start(&mut engine, &folder("earlier"), vec![camera(CAMERA, None)]);
    run(&mut engine, 2.0);
    turn(&mut engine, GREEN);
    run(&mut engine, 1.0);
    let input = REPLAY;
    let playing = false;
    let pause = Action::SetReplayPlaying { input, playing };
    engine.apply(pause).unwrap();
    seek(&mut engine, 1500);
    shows(&mut engine, &[(MIDDLE, RED)]);
    let end = engine.show().replay_length_ms() - 300;
    seek(&mut engine, end);
    shows(&mut engine, &[(MIDDLE, GREEN)]);

    engine.apply(Action::StopInstantReplay).unwrap();
    seek(&mut engine, 1500);
    shows(&mut engine, &[(MIDDLE, RED)]);

    // Backwards from the green end into the red start.
    seek(&mut engine, end);
    shows(&mut engine, &[(MIDDLE, GREEN)]);
    let speed = -4.0;
    engine
        .apply(Action::SetReplaySpeed { input, speed })
        .unwrap();
    let playing = true;
    let play = Action::SetReplayPlaying { input, playing };
    engine.apply(play).unwrap();
    shows(&mut engine, &[(MIDDLE, RED)]);
}

#[test]
fn cameras_are_kept_in_their_own_folders_and_shown_together() {
    let Some(mut engine) = engine() else { return };
    let (first, second) = (folder("first"), folder("second"));
    let cameras = vec![camera(CAMERA, None), camera(OTHER, Some(second.clone()))];
    start(&mut engine, &first, cameras);
    run(&mut engine, 2.0);
    let (input, angles) = (REPLAY, vec![2, 1, 1, 2]);
    engine
        .apply(Action::SetReplayAngles { input, angles })
        .unwrap();
    seek(&mut engine, 1500);
    let quad = [
        ((80, 45), BLUE),
        ((240, 45), RED),
        ((80, 135), RED),
        ((240, 135), BLUE),
    ];
    shows(&mut engine, &quad);
    let angles = vec![1, 2];
    engine
        .apply(Action::SetReplayAngles { input, angles })
        .unwrap();
    let pair = [((80, 90), RED), ((240, 90), BLUE), ((80, 10), BLACK)];
    shows(&mut engine, &pair);
    drop(engine);

    let names = |folder: &Path| {
        let files = std::fs::read_dir(folder).unwrap();
        let mut names: Vec<_> = files.map(|file| file.unwrap().file_name()).collect();
        names.sort();
        names
    };
    assert_eq!(names(&first), ["camera-1.index", "camera-1.mjpeg"]);
    assert_eq!(names(&second), ["camera-2.index", "camera-2.mjpeg"]);
}

#[test]
fn a_camera_that_cannot_be_stored_fails_alone() {
    let Some(mut engine) = engine() else { return };
    let events = engine.subscribe();
    let (good, bad) = (folder("good"), folder("bad"));
    std::fs::write(&bad, "a file, not a folder").unwrap();
    let cameras = vec![camera(CAMERA, Some(bad)), camera(OTHER, None)];
    start(&mut engine, &good, cameras);
    run(&mut engine, 2.0);
    let failed: Vec<_> = events
        .try_iter()
        .filter_map(|event| match event {
            Event::ReplayCameraFailed { camera, .. } => Some(camera),
            _ => None,
        })
        .collect();
    assert_eq!(failed, [1]);
    assert!(engine.show().instant_replay().is_recording());
    let (input, angles) = (REPLAY, vec![2]);
    engine
        .apply(Action::SetReplayAngles { input, angles })
        .unwrap();
    seek(&mut engine, 1500);
    shows(&mut engine, &[(MIDDLE, BLUE)]);
}

/// Runs until the export has ended and returns everything that was said about it.
fn export(engine: &mut Engine, path: &Path, meanwhile: impl FnOnce(&mut Engine)) -> Vec<Event> {
    let events = engine.subscribe();
    let moments = engine.show().instant_replay().events().iter();
    let action = Action::ExportReplayEvents {
        path: path.into(),
        events: moments.map(|moment| moment.id).collect(),
        input: None,
    };
    engine.apply(action).unwrap();
    meanwhile(engine);
    for _ in 0..200 {
        if engine.show().instant_replay().export().is_none() {
            break;
        }
        run(engine, 0.1);
    }
    let about = |event: &Event| {
        matches!(
            event,
            Event::ReplayExportStarted { .. }
                | Event::ReplayExportProgressed { .. }
                | Event::ReplayExported { .. }
                | Event::ReplayExportStopped { .. }
        )
    };
    events.try_iter().filter(about).collect()
}

#[test]
fn moments_are_exported_while_the_cameras_are_recorded() {
    let Some(mut engine) = engine() else { return };
    let folder = folder("export");
    start(&mut engine, &folder, vec![camera(CAMERA, None)]);
    run(&mut engine, 2.0);
    let (seconds, input) = (1, None);
    for _ in 0..2 {
        engine
            .apply(Action::AddReplayEvent { seconds, input })
            .unwrap();
    }
    let path = folder.join("reel.mp4");
    let said = export(&mut engine, &path, |_| {});
    assert!(matches!(said[0], Event::ReplayExportStarted { .. }));
    let saved = Event::ReplayExported { path: path.clone() };
    assert_eq!(said.last(), Some(&saved), "{said:?}");
    assert!(engine.show().instant_replay().is_recording());
    assert!(std::fs::metadata(&path).unwrap().len() > 0);

    let nowhere = folder.join("missing").join("reel.mp4");
    let said = export(&mut engine, &nowhere, |_| {});
    let failed = |event: &Event| matches!(event, Event::ReplayExportStopped { path, error: Some(_) } if *path == nowhere);
    assert!(said.last().is_some_and(failed), "{said:?}");
}

#[test]
fn a_stopped_export_leaves_no_file_and_the_next_one_works() {
    let Some(mut engine) = engine() else { return };
    let folder = folder("stopped");
    start(&mut engine, &folder, vec![camera(CAMERA, None)]);
    run(&mut engine, 1.5);
    let (seconds, input) = (1, None);
    engine
        .apply(Action::AddReplayEvent { seconds, input })
        .unwrap();
    let mut event = engine.show().instant_replay().events()[0].clone();
    // Slow enough to still be going when it is stopped.
    event.speed = 0.001;
    engine
        .apply(Action::SetReplayEvent {
            event: event.clone(),
        })
        .unwrap();
    let path = folder.join("reel.mp4");
    let stop = |engine: &mut Engine| {
        run(engine, 0.3);
        engine.apply(Action::StopReplayExport).unwrap();
    };
    let said = export(&mut engine, &path, stop);
    let stopped = Event::ReplayExportStopped {
        path: path.clone(),
        error: None,
    };
    assert_eq!(said.last(), Some(&stopped), "{said:?}");

    event.speed = 1.0;
    engine.apply(Action::SetReplayEvent { event }).unwrap();
    let said = export(&mut engine, &path, |_| {});
    let saved = Event::ReplayExported { path: path.clone() };
    assert_eq!(said.last(), Some(&saved), "{said:?}");
    let files = std::fs::read_dir(&folder).unwrap();
    assert_eq!(files.count(), 3, "two of the camera and the reel");
}

/// Runs until program shows about this colour, as a stream changes it a little.
fn receives(engine: &mut Engine, color: [u8; 4]) {
    let end = Instant::now() + Duration::from_secs(40);
    loop {
        run(engine, 0.1);
        let pixels = engine.renderer().read_pixels(Output::Program).unwrap();
        let at = (MIDDLE.1 * 320 + MIDDLE.0) * 4;
        let found = &pixels[at..at + 4];
        if found.iter().zip(color).all(|(a, b)| a.abs_diff(b) <= 40) {
            return;
        }
        assert!(Instant::now() < end, "{found:?} instead of {color:?}");
    }
}

#[test]
fn a_second_mixora_replays_for_the_main_one() {
    let (Some(mut main), Some(mut second)) = (engine(), engine()) else {
        return;
    };
    let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let address = format!("srt://{}", socket.local_addr().unwrap());
    drop(socket);
    let (input, url) = (CAMERA, format!("{address}?mode=listener"));
    let source = InputSource::Stream { url };
    main.apply(Action::SetSource { input, source }).unwrap();
    main.apply(Action::SetProgram { input }).unwrap();
    run(&mut main, 1.0);

    let cameras = vec![camera(CAMERA, None)];
    start(&mut second, &folder("second-machine"), cameras);
    run(&mut second, 2.0);
    turn(&mut second, GREEN);
    let second = second.start();
    let operator = second.controller();
    let destinations = vec![address];
    operator
        .apply(Action::StartStreaming { destinations })
        .unwrap();
    receives(&mut main, GREEN);

    let (input, playing) = (REPLAY, false);
    operator
        .apply(Action::SetReplayPlaying { input, playing })
        .unwrap();
    let position_ms = 1000;
    operator.apply(Action::Seek { input, position_ms }).unwrap();
    receives(&mut main, RED);
    operator.apply(Action::FollowReplay { input }).unwrap();
    receives(&mut main, GREEN);
    second.stop().unwrap();
}
